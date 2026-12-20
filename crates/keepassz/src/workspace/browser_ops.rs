//! Vault-side handling of KeePassXC-Browser requests for the unlocked workspace.
//!
//! Policy: an associated browser is trusted. Filling, saving/updating logins (already confirmed
//! in the extension's own banner), creating groups, and passkeys never ask in the app. Only
//! connecting a new browser and the (extension-UI-less) delete request show a prompt — plus,
//! for passkeys, an account chooser when several match and user verification (OS
//! authentication or master password) when the site requires it.

use base64::Engine as _;
use gpui_kit::Context;
use keepassz_core::browser::{
    BrowserAssociation, BrowserPasskeyOutcome, CallContext, ErrorCode, HostReply, HostRequest,
    HostResult, KPZ_FEATURES, KPZ_PROTOCOL_VERSION, LoginQuery, LoginUpdateCheck,
    matching::url_host,
};
use keepassz_core::{PasswordOptions, generate_password};
use serde_json::{Map, json};
use uuid::Uuid;

use super::{VaultWorkspace, WorkspaceEvent};
use crate::browser::{
    BrowserStep, PasskeyOp, PendingPasskey, PromptDecision, PromptKind, passkey_error,
};
use keepassz_core::passkey::PasskeyError;
use secrecy::{ExposeSecret as _, SecretString};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Minimum gap between two browser-originated usage counts for the same entry.
const BROWSER_USAGE_INTERVAL: Duration = Duration::from_secs(30 * 60);

/// Rate limit for usage counted from browser requests.
///
/// The KeePassXC-Browser protocol has no "filled" message: the extension sends `get-logins` on
/// every page load with login fields and fills from its per-tab cache. Counting each request
/// would measure page loads, so an entry counts at most once per [`BROWSER_USAGE_INTERVAL`]
/// (one login visit, including a following `get-totp`).
#[derive(Default)]
pub(super) struct BrowserUsageThrottle {
    last_counted: HashMap<Uuid, Instant>,
}

impl BrowserUsageThrottle {
    /// The entries among `ids` that should be counted now (and marks them as counted).
    fn take(&mut self, ids: impl IntoIterator<Item = Uuid>, now: Instant) -> Vec<Uuid> {
        self.last_counted
            .retain(|_, t| now.saturating_duration_since(*t) < BROWSER_USAGE_INTERVAL);
        ids.into_iter()
            .filter(|id| {
                let fresh = !self.last_counted.contains_key(id);
                if fresh {
                    self.last_counted.insert(*id, now);
                }
                fresh
            })
            .collect()
    }
}

impl VaultWorkspace {
    pub fn vault_name(&self) -> String {
        self.unlocked.vault.name().to_string()
    }

    pub fn browser_associations(&self) -> Vec<BrowserAssociation> {
        self.unlocked.vault.browser_associations()
    }

    pub fn remove_browser_association(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.unlocked.vault.browser_remove_association(id) {
            self.persist_vault(
                Some(rust_i18n::t!("workspace.toast.disconnected_browser", id = id).into_owned()),
                cx,
            );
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
                    let logins = vault
                        .browser_sort_logins(&ids, &url, &submit_url)
                        .into_iter()
                        .filter_map(|id| vault.browser_login_json(id))
                        .collect();
                    self.record_browser_usage(ids, cx);
                    Ok(HostReply::Logins(logins))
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
                // Sent only when the user actually fills a TOTP field.
                let totp = self.unlocked.vault.browser_totp(uuid);
                if !totp.is_empty() {
                    self.record_browser_usage([uuid], cx);
                }
                Ok(HostReply::Totp(totp))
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
                            self.persist_vault(
                                Some(
                                    rust_i18n::t!(
                                        "workspace.toast.created_group_named",
                                        name = name
                                    )
                                    .into_owned(),
                                ),
                                cx,
                            );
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
                target_entry_uuid,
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
                            target_entry_uuid,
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
                chosen,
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
                    // Picked in the extension's autofill UI, or the only one.
                    chosen: chosen
                        .filter(|id| plan.accounts.iter().any(|a| a.entry_id == *id))
                        .or_else(|| (plan.accounts.len() == 1).then(|| plan.accounts[0].entry_id)),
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
            HostRequest::KpzCapabilities => Ok(HostReply::Json(json!({
                "kpzProtocolVersion": KPZ_PROTOCOL_VERSION,
                "appVersion": env!("CARGO_PKG_VERSION"),
                "vaultUnlocked": true,
                "vaultName": self.unlocked.vault.name(),
                "features": KPZ_FEATURES,
            }))),
            HostRequest::KpzPasskeyCandidates {
                public_key,
                origin,
                related_origins,
                keys,
            } => Ok(HostReply::Json(
                self.unlocked.vault.browser_passkey_candidates(
                    &public_key,
                    &origin,
                    &related_origins,
                    &keys,
                ),
            )),
            HostRequest::KpzAddUrl { uuid, url } => {
                match self.unlocked.vault.browser_add_entry_url(uuid, &url) {
                    Ok(added) => {
                        if added {
                            let title = self
                                .unlocked
                                .vault
                                .get_entry(uuid)
                                .map(|d| d.title)
                                .unwrap_or_default();
                            self.persist_vault(
                                Some(
                                    rust_i18n::t!(
                                        "workspace.toast.added_website",
                                        host = url_host(&url),
                                        title = title
                                    )
                                    .into_owned(),
                                ),
                                cx,
                            );
                        }
                        Ok(HostReply::Json(json!({ "added": added })))
                    }
                    Err(_) => Err(ErrorCode::NoValidUuidProvided),
                }
            }
            HostRequest::KpzIdentitySuggestions { limit } => Ok(HostReply::Json(
                self.unlocked.vault.browser_identity_suggestions(limit),
            )),
            HostRequest::KpzSearchEntries {
                query,
                filter,
                url,
                keys,
                limit,
                offset,
            } => Ok(HostReply::Json(
                self.unlocked
                    .vault
                    .browser_kpz_search_entries(&query, &filter, &url, &keys, limit, offset),
            )),
            HostRequest::KpzGetEntry {
                uuid,
                include_secret,
                match_url,
            } => match self.unlocked.vault.browser_kpz_get_entry(
                uuid,
                include_secret,
                match_url.as_deref(),
            ) {
                Ok(entry) => {
                    if include_secret {
                        self.record_browser_usage([uuid], cx);
                    }
                    Ok(HostReply::Json(entry))
                }
                Err(_) => Err(ErrorCode::NoValidUuidProvided),
            },
            HostRequest::KpzOpenEntry { uuid } => match self.unlocked.vault.get_entry(uuid) {
                Ok(_) => {
                    self.focus_entry_in_list(uuid, None, cx);
                    cx.emit(WorkspaceEvent::OpenEntry(uuid));
                    Ok(HostReply::Ok)
                }
                Err(_) => Err(ErrorCode::NoValidUuidProvided),
            },
            HostRequest::KpzSaveEntry {
                uuid,
                title,
                username,
                password,
                url,
                additional_urls,
                notes,
                group_uuid,
                favorite,
            } => {
                let is_update = uuid.is_some();
                match self.unlocked.vault.browser_kpz_save_entry(
                    uuid,
                    &title,
                    &username,
                    &password,
                    &url,
                    additional_urls,
                    notes.as_deref(),
                    group_uuid,
                    favorite,
                ) {
                    Ok(id) => {
                        self.selected_id = Some(id);
                        let toast = if is_update {
                            rust_i18n::t!("workspace.toast.updated_item", title = title)
                                .into_owned()
                        } else {
                            rust_i18n::t!("workspace.toast.saved_login", host = url_host(&url))
                                .into_owned()
                        };
                        self.persist_vault(Some(toast), cx);
                        Ok(HostReply::Json(json!({
                            "uuid": id.simple().to_string(),
                            "saved": true,
                        })))
                    }
                    Err(_) => Err(ErrorCode::UnknownError),
                }
            }
            HostRequest::KpzGetIcons {
                icon_ids,
                custom_icon_uuids,
            } => {
                use crate::entry_icon::{custom_border_rgba, custom_tile_bg_hex};

                let mut builtin = Map::new();
                for id in icon_ids {
                    if let Some(spec) = crate::entry_icon::find_entry_icon(&id) {
                        let (light_bg, light_border) = spec.tile_hex_and_border_rgba(false, false);
                        let (dark_bg, dark_border) = spec.tile_hex_and_border_rgba(true, false);
                        let (_, selected_border) = spec.tile_hex_and_border_rgba(false, true);
                        let svg = String::from_utf8_lossy(spec.svg_bytes).into_owned();
                        let dark_svg = spec
                            .dark_svg_bytes
                            .map(|b| String::from_utf8_lossy(b).into_owned());
                        builtin.insert(
                            id,
                            json!({
                                "lightBg": format!("#{light_bg:06x}"),
                                "darkBg": format!("#{dark_bg:06x}"),
                                "lightBorder": light_border,
                                "darkBorder": dark_border,
                                "selectedBorder": selected_border,
                                "svg": svg,
                                "darkSvg": dark_svg,
                            }),
                        );
                    }
                }
                let mut custom = Map::new();
                for uuid in custom_icon_uuids {
                    if let Some(bytes) = self.unlocked.vault.custom_icon_bytes(uuid) {
                        let mime = if crate::entry_icon::is_svg_bytes(&bytes) {
                            "image/svg+xml"
                        } else {
                            "image/png"
                        };
                        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                        custom.insert(
                            uuid.simple().to_string(),
                            json!(format!("data:{mime};base64,{b64}")),
                        );
                    }
                }
                Ok(HostReply::Json(json!({
                    "builtin": builtin,
                    "custom": custom,
                    "customTile": {
                        "lightBg": format!("#{:06x}", custom_tile_bg_hex(false)),
                        "darkBg": format!("#{:06x}", custom_tile_bg_hex(true)),
                        "lightBorder": custom_border_rgba(false, false),
                        "darkBorder": custom_border_rgba(true, false),
                        "selectedBorder": custom_border_rgba(false, true),
                    },
                })))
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
                target_entry_uuid,
            } => vault.browser_passkey_register_with_target(
                public_key,
                origin,
                related_origins,
                group_name,
                *target_entry_uuid,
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
                self.persist_vault(
                    Some(
                        rust_i18n::t!("workspace.toast.saved_passkey", rp_id = rp_id).into_owned(),
                    ),
                    cx,
                );
            }
            BrowserPasskeyOutcome::Asserted {
                entry_id, rp_id, ..
            } => {
                self.record_entry_usage(*entry_id, cx);
                self.show_toast(
                    rust_i18n::t!("workspace.toast.signed_in_passkey", rp_id = rp_id).into_owned(),
                    cx,
                );
            }
            BrowserPasskeyOutcome::Failed(_) => {}
        }
        Ok(HostReply::Passkey(outcome.response()))
    }

    /// Count usage for entries served to the browser, rate-limited per entry.
    fn record_browser_usage(
        &mut self,
        ids: impl IntoIterator<Item = Uuid>,
        cx: &mut Context<Self>,
    ) {
        let ids = self.browser_usage.take(ids, Instant::now());
        self.record_entries_usage(ids, cx);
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
                    self.persist_vault(
                        Some(
                            rust_i18n::t!("workspace.toast.updated_item", title = title)
                                .into_owned(),
                        ),
                        cx,
                    );
                    return true;
                }
            }
        }
        match vault.browser_add_login(url, login, password, group_uuid) {
            Ok(id) => {
                self.selected_id = Some(id);
                self.persist_vault(
                    Some(
                        rust_i18n::t!("workspace.toast.saved_login", host = url_host(url))
                            .into_owned(),
                    ),
                    cx,
                );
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
                self.persist_vault(
                    Some(
                        rust_i18n::t!("workspace.toast.connected_browser", name = &name)
                            .into_owned(),
                    ),
                    cx,
                );
                cx.emit(WorkspaceEvent::BrowserAssociationsChanged);
                Ok(HostReply::Associated { id: name })
            }
            (PromptKind::DeleteEntry { id, title }, PromptDecision::Confirm) => {
                let ok = self.unlocked.vault.move_to_trash(id).is_ok();
                if ok {
                    if self.selected_id == Some(id) {
                        self.selected_id = None;
                    }
                    self.persist_vault(
                        Some(
                            rust_i18n::t!("workspace.toast.moved_named_to_trash", title = title)
                                .into_owned(),
                        ),
                        cx,
                    );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_usage_counts_each_entry_once_per_interval() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let t0 = Instant::now();
        let mut throttle = BrowserUsageThrottle::default();
        assert_eq!(throttle.take([a, b], t0), vec![a, b]);
        // Page reloads / a following get-totp within the window do not count again.
        assert!(throttle.take([a], t0 + Duration::from_secs(5)).is_empty());
        assert!(
            throttle
                .take([a, b], t0 + BROWSER_USAGE_INTERVAL / 2)
                .is_empty()
        );
        // The window is measured from the last count, not the last request.
        let later = t0 + BROWSER_USAGE_INTERVAL;
        assert_eq!(throttle.take([b, a], later), vec![b, a]);
        assert!(
            throttle
                .take([a], later + Duration::from_secs(1))
                .is_empty()
        );
    }
}
