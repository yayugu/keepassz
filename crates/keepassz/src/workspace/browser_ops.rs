//! Vault-side handling of KeePassXC-Browser requests for the unlocked workspace.

use gpui_kit::Context;
use keepassz_core::browser::{
    BrowserAssociation, CallContext, ErrorCode, HostReply, HostRequest, HostResult, LoginQuery,
    LoginUpdateCheck, matching::url_host,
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

    pub fn set_browser_always_allow(&mut self, always_allow: bool) {
        self.browser_always_allow = always_allow;
    }

    pub fn remove_browser_association(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.unlocked.vault.browser_remove_association(id) {
            self.persist_vault(Some(format!("Disconnected “{id}”")), cx);
        }
    }

    fn browser_logins_reply(&self, ids: &[Uuid], site_url: &str, form_url: &str) -> HostResult {
        let vault = &self.unlocked.vault;
        let sorted = vault.browser_sort_logins(ids, site_url, form_url);
        Ok(HostReply::Logins(
            sorted
                .into_iter()
                .filter_map(|id| vault.browser_login_json(id))
                .collect(),
        ))
    }

    fn browser_add_login(
        &mut self,
        url: &str,
        submit_url: &str,
        login: &str,
        password: &str,
        group_uuid: Option<Uuid>,
        cx: &mut Context<Self>,
    ) -> HostResult {
        match self
            .unlocked
            .vault
            .browser_add_login(url, submit_url, login, password, group_uuid)
        {
            Ok(id) => {
                self.selected_id = Some(id);
                self.persist_vault(Some(format!("Saved login for {}", url_host(url))), cx);
                Ok(HostReply::Saved(true))
            }
            Err(_) => Ok(HostReply::Saved(false)),
        }
    }

    /// Answer a browser request immediately, or describe the prompt the user must answer.
    pub fn browser_request(
        &mut self,
        request: HostRequest,
        ctx: &CallContext,
        cx: &mut Context<Self>,
    ) -> BrowserStep {
        let vault = &mut self.unlocked.vault;
        match request {
            HostRequest::DatabaseHash => {
                BrowserStep::Done(Ok(HostReply::Hash(vault.browser_database_hash())))
            }
            HostRequest::Associate { id_key } => {
                let base = if ctx.client.browser.is_empty() {
                    "Browser"
                } else {
                    ctx.client.browser.as_str()
                };
                BrowserStep::Prompt(PromptKind::Associate {
                    browser: ctx.client.browser.clone(),
                    suggested_name: vault.browser_suggest_association_name(base),
                    id_key,
                })
            }
            HostRequest::TestAssociate { id, key } => {
                BrowserStep::Done(match vault.browser_key(&id) {
                    Some(k) if k == key => Ok(HostReply::Ok),
                    _ => Err(ErrorCode::AssociationFailed),
                })
            }
            HostRequest::GetLogins {
                url,
                submit_url,
                http_auth,
                keys,
            } => {
                let query = LoginQuery {
                    site_url: url.clone(),
                    form_url: submit_url.clone(),
                    http_auth,
                    keys,
                    always_allow_access: self.browser_always_allow,
                };
                let found = vault.browser_find_logins(&query);
                if !found.connected || (found.allowed.is_empty() && found.to_confirm.is_empty()) {
                    return BrowserStep::Done(Err(ErrorCode::NoLoginsFound));
                }
                let allowed: Vec<Uuid> = found.allowed.iter().map(|c| c.id).collect();
                if found.to_confirm.is_empty() {
                    return BrowserStep::Done(self.browser_logins_reply(
                        &allowed,
                        &url,
                        &submit_url,
                    ));
                }
                let host = match url_host(&url) {
                    h if h.is_empty() => url.clone(),
                    h => h,
                };
                BrowserStep::Prompt(PromptKind::Access {
                    browser: ctx.client.browser.clone(),
                    site_url: url,
                    form_url: submit_url,
                    host,
                    http_auth,
                    candidates: found.to_confirm,
                    preallowed: allowed,
                })
            }
            HostRequest::SetLogin {
                url,
                submit_url,
                login,
                password,
                uuid,
                group_uuid,
                ..
            } => {
                if let Some(id) = uuid {
                    match vault.browser_check_update(id, &login, &password) {
                        LoginUpdateCheck::NotFound => {}
                        LoginUpdateCheck::NoUsername | LoginUpdateCheck::Unchanged => {
                            return BrowserStep::Done(Ok(HostReply::Saved(false)));
                        }
                        LoginUpdateCheck::Changed { title, username } => {
                            return BrowserStep::Prompt(PromptKind::UpdateLogin {
                                id,
                                title,
                                username,
                                new_login: login,
                                password,
                                host: url_host(&url),
                            });
                        }
                    }
                }
                BrowserStep::Done(self.browser_add_login(
                    &url,
                    &submit_url,
                    &login,
                    &password,
                    group_uuid,
                    cx,
                ))
            }
            HostRequest::GeneratePassword => BrowserStep::Done(Ok(HostReply::Password(
                generate_password(&PasswordOptions::default()),
            ))),
            HostRequest::GetTotp { uuid } => {
                BrowserStep::Done(Ok(HostReply::Totp(vault.browser_totp(uuid))))
            }
            HostRequest::LockDatabase => {
                cx.emit(WorkspaceEvent::Lock);
                BrowserStep::Done(Ok(HostReply::Ok))
            }
            HostRequest::GetGroups => {
                BrowserStep::Done(Ok(HostReply::Groups(vault.browser_groups_json())))
            }
            HostRequest::CreateGroup { path } => match vault.browser_find_group_path(&path) {
                Some((name, uuid)) => BrowserStep::Done(Ok(HostReply::Group { name, uuid })),
                None => BrowserStep::Prompt(PromptKind::CreateGroup { path }),
            },
            HostRequest::DeleteEntry { uuid } => match vault.get_entry(uuid) {
                Ok(detail) if !detail.in_trash => BrowserStep::Prompt(PromptKind::DeleteEntry {
                    id: uuid,
                    title: detail.title,
                }),
                _ => BrowserStep::Done(Ok(HostReply::Deleted(false))),
            },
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
            (
                PromptKind::Access {
                    site_url,
                    form_url,
                    candidates,
                    preallowed,
                    ..
                },
                decision,
            ) => {
                let (selected, remember) = match decision {
                    PromptDecision::Access { selected, remember } => (selected, remember),
                    PromptDecision::Deny { remember } => (Vec::new(), remember),
                    _ => (Vec::new(), false),
                };
                if remember {
                    let denied: Vec<Uuid> = candidates
                        .iter()
                        .map(|c| c.id)
                        .filter(|id| !selected.contains(id))
                        .collect();
                    let vault = &mut self.unlocked.vault;
                    vault.browser_set_access(&selected, &site_url, &form_url, true);
                    vault.browser_set_access(&denied, &site_url, &form_url, false);
                    self.persist_vault(None, cx);
                }
                let mut ids = preallowed;
                ids.extend(selected);
                self.browser_logins_reply(&ids, &site_url, &form_url)
            }
            (
                PromptKind::UpdateLogin {
                    id,
                    new_login,
                    password,
                    title,
                    ..
                },
                PromptDecision::Confirm,
            ) => {
                let ok = self
                    .unlocked
                    .vault
                    .browser_update_login(id, &new_login, &password)
                    .is_ok();
                if ok {
                    self.selected_id = Some(id);
                    self.persist_vault(Some(format!("Updated “{title}”")), cx);
                }
                Ok(HostReply::Saved(ok))
            }
            (PromptKind::UpdateLogin { .. }, _) => Ok(HostReply::Saved(false)),
            (PromptKind::CreateGroup { path }, PromptDecision::Confirm) => {
                match self.unlocked.vault.browser_create_group_path(&path) {
                    Ok((name, uuid)) => {
                        self.persist_vault(Some(format!("Created group “{name}”")), cx);
                        Ok(HostReply::Group { name, uuid })
                    }
                    Err(_) => Err(ErrorCode::CannotCreateNewGroup),
                }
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
            (PromptKind::Associate { .. } | PromptKind::CreateGroup { .. }, _) => {
                Err(ErrorCode::ActionCancelledOrDenied)
            }
        }
    }
}
