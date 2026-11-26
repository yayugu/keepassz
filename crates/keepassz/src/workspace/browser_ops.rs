//! Vault-side handling of KeePassXC-Browser requests for the unlocked workspace.
//!
//! Policy: an associated browser is trusted. Filling, saving/updating logins (already confirmed
//! in the extension's own banner), creating groups, and passkeys never ask in the app. Only
//! connecting a new browser and the (extension-UI-less) delete request show a prompt.

use gpui_kit::Context;
use keepassz_core::browser::{
    BrowserAssociation, BrowserPasskeyOutcome, CallContext, ErrorCode, HostReply, HostRequest,
    HostResult, LoginQuery, LoginUpdateCheck, matching::url_host,
};
use keepassz_core::{PasswordOptions, generate_password};
use uuid::Uuid;

use super::{VaultWorkspace, WorkspaceEvent};
use crate::browser::{BrowserStep, PromptDecision, PromptKind};

impl VaultWorkspace {
    pub fn vault_name(&self) -> String {
        self.unlocked.vault.name().to_string()
    }

    pub fn browser_associations(&self) -> Vec<BrowserAssociation> {
        self.unlocked.vault.browser_associations()
    }

    pub fn remove_browser_association(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.unlocked.vault.browser_remove_association(id) {
            self.persist_vault(Some(format!("Disconnected “{id}”")), cx);
        }
    }

    /// Answer a browser request immediately, or describe the prompt the user must answer.
    pub fn browser_request(
        &mut self,
        request: HostRequest,
        ctx: &CallContext,
        cx: &mut Context<Self>,
    ) -> BrowserStep {
        BrowserStep::Done(match request {
            HostRequest::DatabaseHash => {
                Ok(HostReply::Hash(self.unlocked.vault.browser_database_hash()))
            }
            HostRequest::Associate { id_key } => {
                let base = if ctx.client.browser.is_empty() {
                    "Browser"
                } else {
                    ctx.client.browser.as_str()
                };
                return BrowserStep::Prompt(PromptKind::Associate {
                    browser: ctx.client.browser.clone(),
                    suggested_name: self.unlocked.vault.browser_suggest_association_name(base),
                    id_key,
                });
            }
            HostRequest::TestAssociate { id, key } => match self.unlocked.vault.browser_key(&id) {
                Some(k) if k == key => Ok(HostReply::Ok),
                _ => Err(ErrorCode::AssociationFailed),
            },
            HostRequest::GetLogins {
                url,
                submit_url,
                http_auth,
                keys,
            } => {
                let vault = &self.unlocked.vault;
                let found = vault.browser_find_logins(&LoginQuery {
                    site_url: url.clone(),
                    form_url: submit_url.clone(),
                    http_auth,
                    keys,
                });
                if !found.connected || found.logins.is_empty() {
                    Err(ErrorCode::NoLoginsFound)
                } else {
                    let ids: Vec<Uuid> = found.logins.iter().map(|c| c.id).collect();
                    Ok(HostReply::Logins(
                        vault
                            .browser_sort_logins(&ids, &url, &submit_url)
                            .into_iter()
                            .filter_map(|id| vault.browser_login_json(id))
                            .collect(),
                    ))
                }
            }
            HostRequest::SetLogin {
                url,
                login,
                password,
                uuid,
                group_uuid,
                ..
            } => Ok(HostReply::Saved(self.browser_set_login(
                &url, &login, &password, uuid, group_uuid, cx,
            ))),
            HostRequest::GeneratePassword => Ok(HostReply::Password(generate_password(
                &PasswordOptions::default(),
            ))),
            HostRequest::GetTotp { uuid } => {
                Ok(HostReply::Totp(self.unlocked.vault.browser_totp(uuid)))
            }
            HostRequest::LockDatabase => {
                cx.emit(WorkspaceEvent::Lock);
                Ok(HostReply::Ok)
            }
            HostRequest::GetGroups => {
                Ok(HostReply::Groups(self.unlocked.vault.browser_groups_json()))
            }
            HostRequest::CreateGroup { path } => {
                let existing = self.unlocked.vault.browser_find_group_path(&path);
                match existing.map(Ok).unwrap_or_else(|| {
                    self.unlocked
                        .vault
                        .browser_create_group_path(&path)
                        .inspect(|(name, _)| {
                            self.persist_vault(Some(format!("Created group “{name}”")), cx);
                        })
                }) {
                    Ok((name, uuid)) => Ok(HostReply::Group { name, uuid }),
                    Err(_) => Err(ErrorCode::CannotCreateNewGroup),
                }
            }
            HostRequest::DeleteEntry { uuid } => match self.unlocked.vault.get_entry(uuid) {
                Ok(detail) if !detail.in_trash => {
                    return BrowserStep::Prompt(PromptKind::DeleteEntry {
                        id: uuid,
                        title: detail.title,
                    });
                }
                _ => Ok(HostReply::Deleted(false)),
            },
            HostRequest::PasskeyRegister {
                public_key,
                origin,
                related_origins,
                group_name,
                ..
            } => {
                let outcome = self.unlocked.vault.browser_passkey_register(
                    &public_key,
                    &origin,
                    &related_origins,
                    &group_name,
                );
                if let BrowserPasskeyOutcome::Registered {
                    entry_id, rp_id, ..
                } = &outcome
                {
                    self.selected_id = Some(*entry_id);
                    self.persist_vault(Some(format!("Saved passkey for {rp_id}")), cx);
                }
                Ok(HostReply::Passkey(outcome.response()))
            }
            HostRequest::PasskeyGet {
                public_key,
                origin,
                related_origins,
                keys,
            } => {
                self.note_activity();
                let outcome = self.unlocked.vault.browser_passkey_get(
                    &public_key,
                    &origin,
                    &related_origins,
                    &keys,
                );
                if let BrowserPasskeyOutcome::Asserted { rp_id, .. } = &outcome {
                    self.show_toast(format!("Signed in to {rp_id} with a passkey"), cx);
                }
                Ok(HostReply::Passkey(outcome.response()))
            }
        })
    }

    /// `set-login`: the extension's banner already asked the user, so save right away.
    fn browser_set_login(
        &mut self,
        url: &str,
        login: &str,
        password: &str,
        uuid: Option<Uuid>,
        group_uuid: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> bool {
        let vault = &mut self.unlocked.vault;
        if let Some(id) = uuid {
            match vault.browser_check_update(id, login, password) {
                LoginUpdateCheck::NotFound => {}
                LoginUpdateCheck::NoUsername | LoginUpdateCheck::Unchanged => return false,
                LoginUpdateCheck::Changed { title, .. } => {
                    if vault.browser_update_login(id, login, password).is_err() {
                        return false;
                    }
                    self.selected_id = Some(id);
                    self.persist_vault(Some(format!("Updated “{title}”")), cx);
                    return true;
                }
            }
        }
        match vault.browser_add_login(url, login, password, group_uuid) {
            Ok(id) => {
                self.selected_id = Some(id);
                self.persist_vault(Some(format!("Saved login for {}", url_host(url))), cx);
                true
            }
            Err(_) => false,
        }
    }

    /// Apply the user's answer to a prompt and produce the reply for the browser.
    pub fn browser_resolve(
        &mut self,
        kind: PromptKind,
        decision: PromptDecision,
        cx: &mut Context<Self>,
    ) -> HostResult {
        self.note_activity();
        match (kind, decision) {
            (PromptKind::Associate { id_key, .. }, PromptDecision::Associate { name }) => {
                self.unlocked
                    .vault
                    .browser_store_association(&name, &id_key);
                self.persist_vault(Some(format!("Connected browser “{name}”")), cx);
                cx.emit(WorkspaceEvent::BrowserAssociationsChanged);
                Ok(HostReply::Associated { id: name })
            }
            (PromptKind::DeleteEntry { id, title }, PromptDecision::Confirm) => {
                let ok = self.unlocked.vault.move_to_trash(id).is_ok();
                if ok {
                    if self.selected_id == Some(id) {
                        self.selected_id = None;
                    }
                    self.persist_vault(Some(format!("Moved “{title}” to Trash")), cx);
                }
                Ok(HostReply::Deleted(ok))
            }
            (PromptKind::DeleteEntry { .. }, _) => Ok(HostReply::Deleted(false)),
            (PromptKind::Associate { .. }, _) => Err(ErrorCode::ActionCancelledOrDenied),
        }
    }
}
