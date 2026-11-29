//! Vault-side handling of KeePassXC-Browser requests for the unlocked workspace.
//!
//! Policy: an associated browser is trusted. Filling, saving/updating logins (already confirmed
//! in the extension's own banner), creating groups, and passkeys never ask in the app. Only
//! connecting a new browser and the (extension-UI-less) delete request show a prompt — plus,
//! for passkeys, an account chooser when several match and user verification (OS
//! authentication or master password) when the site requires it.

use gpui_kit::Context;
use keepassz_core::browser::{
    BrowserAssociation, BrowserPasskeyOutcome, CallContext, ErrorCode, HostReply, HostRequest,
    HostResult, LoginQuery, LoginUpdateCheck, matching::url_host,
};
use keepassz_core::{PasswordOptions, generate_password};
use uuid::Uuid;

use super::{VaultWorkspace, WorkspaceEvent};
use crate::browser::{
    BrowserStep, PasskeyOp, PendingPasskey, PromptDecision, PromptKind, passkey_error,
};
use keepassz_core::passkey::PasskeyError;
use secrecy::{ExposeSecret as _, SecretString};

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
                self.note_activity();
                let plan = self.unlocked.vault.browser_passkey_plan_register(
                    &public_key,
                    &origin,
                    &related_origins,
                );
                let plan = match plan {
                    Ok(p) => p,
                    Err(e) => return BrowserStep::Done(passkey_error(e)),
                };
                return self.browser_passkey_continue(
                    PendingPasskey {
                        op: PasskeyOp::Register {
                            public_key,
                            origin,
                            related_origins,
                            group_name,
                        },
                        rp_id: plan.rp_id,
                        chosen: None,
                        verification_required: plan.verification_required,
                    },
                    false,
                    cx,
                );
            }
            HostRequest::PasskeyGet {
                public_key,
                origin,
                related_origins,
                keys,
            } => {
                self.note_activity();
                let plan = self.unlocked.vault.browser_passkey_plan_get(
                    &public_key,
                    &origin,
                    &related_origins,
                    &keys,
                );
                let mut plan = match plan {
                    Ok(p) => p,
                    Err(e) => return BrowserStep::Done(passkey_error(e)),
                };
                let pending = PendingPasskey {
                    op: PasskeyOp::Get {
                        public_key,
                        origin,
                        related_origins,
                        keys,
                    },
                    rp_id: plan.rp_id,
                    chosen: (plan.accounts.len() == 1).then(|| plan.accounts[0].entry_id),
                    verification_required: plan.verification_required,
                };
                if pending.chosen.is_none() {
                    return BrowserStep::Prompt(PromptKind::ChoosePasskey {
                        pending,
                        accounts: std::mem::take(&mut plan.accounts),
                    });
                }
                return self.browser_passkey_continue(pending, false, cx);
            }
        })
    }

    /// Next step for a passkey request whose account (if any) is settled: verify the user when
    /// the site requires it, else answer.
    pub fn browser_passkey_continue(
        &mut self,
        pending: PendingPasskey,
        verified: bool,
        cx: &mut Context<Self>,
    ) -> BrowserStep {
        if pending.verification_required && !verified {
            return BrowserStep::Verify(pending);
        }
        BrowserStep::Done(self.browser_passkey_finish(pending, verified, cx))
    }

    /// Perform the passkey operation and produce the browser reply.
    pub fn browser_passkey_finish(
        &mut self,
        pending: PendingPasskey,
        verified: bool,
        cx: &mut Context<Self>,
    ) -> HostResult {
        self.note_activity();
        let vault = &mut self.unlocked.vault;
        let outcome = match &pending.op {
            PasskeyOp::Register {
                public_key,
                origin,
                related_origins,
                group_name,
            } => vault.browser_passkey_register(
                public_key,
                origin,
                related_origins,
                group_name,
                verified,
            ),
            PasskeyOp::Get {
                public_key,
                origin,
                related_origins,
                keys,
            } => vault.browser_passkey_get(
                public_key,
                origin,
                related_origins,
                keys,
                pending.chosen,
                verified,
            ),
        };
        match &outcome {
            BrowserPasskeyOutcome::Registered {
                entry_id, rp_id, ..
            } => {
                self.selected_id = Some(*entry_id);
                self.persist_vault(Some(format!("Saved passkey for {rp_id}")), cx);
            }
            BrowserPasskeyOutcome::Asserted {
                entry_id, rp_id, ..
            } => {
                self.record_entry_usage(*entry_id, cx);
                self.show_toast(format!("Signed in to {rp_id} with a passkey"), cx);
            }
            BrowserPasskeyOutcome::Failed(_) => {}
        }
        Ok(HostReply::Passkey(outcome.response()))
    }

    /// Check a re-entered master password (passkey user verification without OS auth).
    pub fn verify_master_password(&self, candidate: &SecretString) -> bool {
        let expected = self.unlocked.master_password.expose_secret().as_bytes();
        let given = candidate.expose_secret().as_bytes();
        // Constant-time over the common length.
        expected.len() == given.len()
            && expected
                .iter()
                .zip(given)
                .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                == 0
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

    /// Apply the user's answer to a prompt and produce the next step for the browser request.
    pub fn browser_resolve(
        &mut self,
        kind: PromptKind,
        decision: PromptDecision,
        cx: &mut Context<Self>,
    ) -> BrowserStep {
        self.note_activity();
        BrowserStep::Done(match (kind, decision) {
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
            (
                PromptKind::ChoosePasskey {
                    mut pending,
                    accounts,
                },
                PromptDecision::ChoosePasskey(id),
            ) if accounts.iter().any(|a| a.entry_id == id) => {
                pending.chosen = Some(id);
                return self.browser_passkey_continue(pending, false, cx);
            }
            // The caller checked the password before resolving.
            (PromptKind::VerifyPassword { pending }, PromptDecision::Password(_)) => {
                self.browser_passkey_finish(pending, true, cx)
            }
            (PromptKind::ChoosePasskey { .. } | PromptKind::VerifyPassword { .. }, _) => {
                passkey_error(PasskeyError::RequestCanceled)
            }
        })
    }
}
