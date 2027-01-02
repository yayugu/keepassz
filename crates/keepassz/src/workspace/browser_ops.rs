use base64::Engine as _;
use gpui_kit::Context;
use keepassz_core::browser::{
    BrowserAssociation, BrowserPasskeyOutcome, CallContext, ErrorCode, HostReply, HostRequest,
    HostResult, KPZ_FEATURES, KPZ_PROTOCOL_VERSION, LoginQuery, matching::url_host,
};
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

const BROWSER_USAGE_COOLDOWN: Duration = Duration::from_secs(30 * 60);

// Extensions send `get-logins` on every page load; count each entry at most once per cooldown.
#[derive(Default)]
pub(super) struct BrowserUsageThrottle {
    last_counted: HashMap<Uuid, Instant>,
}

impl BrowserUsageThrottle {
    fn take_due(&mut self, ids: impl IntoIterator<Item = Uuid>, now: Instant) -> Vec<Uuid> {
        self.last_counted
            .retain(|_, t| now.saturating_duration_since(*t) < BROWSER_USAGE_COOLDOWN);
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

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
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
                Some(rust_i18n::t!("workspace.toast.unpaired_browser", id = id).into_owned()),
                cx,
            );
        }
    }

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
            HostRequest::GetTotp { uuid } => {
                let totp = self.unlocked.vault.browser_totp(uuid);
                if !totp.is_empty() {
                    self.record_browser_usage([uuid], cx);
                }
                Ok(HostReply::Totp(totp))
            }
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
                let chosen_account = chosen
                    .filter(|id| plan.accounts.iter().any(|a| a.entry_id == *id))
                    .or_else(|| (plan.accounts.len() == 1).then(|| plan.accounts[0].entry_id));
                let pending = PendingPasskey {
                    op: PasskeyOp::Get {
                        public_key,
                        origin,
                        related_origins,
                        keys,
                    },
                    rp_id: plan.rp_id,
                    chosen: chosen_account,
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
            } => Ok(HostReply::Json(
                self.browser_icons_json(icon_ids, custom_icon_uuids),
            )),
        })
    }

    fn browser_icons_json(
        &self,
        icon_ids: Vec<String>,
        custom_icon_uuids: Vec<Uuid>,
    ) -> serde_json::Value {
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
        json!({
            "builtin": builtin,
            "custom": custom,
            "customTile": {
                "lightBg": format!("#{:06x}", custom_tile_bg_hex(false)),
                "darkBg": format!("#{:06x}", custom_tile_bg_hex(true)),
                "lightBorder": custom_border_rgba(false, false),
                "darkBorder": custom_border_rgba(true, false),
                "selectedBorder": custom_border_rgba(false, true),
            },
        })
    }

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

    fn record_browser_usage(
        &mut self,
        ids: impl IntoIterator<Item = Uuid>,
        cx: &mut Context<Self>,
    ) {
        let ids = self.browser_usage.take_due(ids, Instant::now());
        self.record_entries_usage(ids, cx);
    }

    pub fn verify_master_password(&self, candidate: &SecretString) -> bool {
        constant_time_eq(
            self.unlocked.master_password.expose_secret().as_bytes(),
            candidate.expose_secret().as_bytes(),
        )
    }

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
                        rust_i18n::t!("workspace.toast.paired_browser", name = &name).into_owned(),
                    ),
                    cx,
                );
                cx.emit(WorkspaceEvent::BrowserAssociationsChanged);
                Ok(HostReply::Associated { id: name })
            }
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
            // Caller verified the password before resolving.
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
    fn browser_usage_counts_each_entry_once_per_cooldown() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let t0 = Instant::now();
        let mut throttle = BrowserUsageThrottle::default();
        assert_eq!(throttle.take_due([a, b], t0), vec![a, b]);
        assert!(
            throttle
                .take_due([a], t0 + Duration::from_secs(5))
                .is_empty()
        );
        assert!(
            throttle
                .take_due([a, b], t0 + BROWSER_USAGE_COOLDOWN / 2)
                .is_empty()
        );
        let at_cooldown_end = t0 + BROWSER_USAGE_COOLDOWN;
        assert_eq!(throttle.take_due([b, a], at_cooldown_end), vec![b, a]);
        assert!(
            throttle
                .take_due([a], at_cooldown_end + Duration::from_secs(1))
                .is_empty()
        );
    }
}
