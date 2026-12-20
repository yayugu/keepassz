//! Vault operations backing the KeePassXC-Browser protocol.
//!
//! Storage is byte-compatible with KeePassXC so one vault works with either app:
//! - Browser associations: `Meta/CustomData["KPXC_BROWSER_<name>"] = <base64 id public key>`
//!   (+ `"_CREATED_<name>"` timestamp).
//! - No per-site confirmation: associated browsers get every matching login. KeePassXC's
//!   per-entry `"KeePassXC-Browser Settings"` Allow/Deny custom data is preserved untouched.
//! - Additional URLs: `KP2A_URL*` string fields; per-entry/per-group `Browser*` options.

use std::collections::{HashMap, HashSet};

use chrono::Utc;
use keepass::db::{CustomDataItem, CustomDataValue, Database, EntryId, GroupId, GroupRef, fields};
use secrecy::ExposeSecret as _;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::card::card_fill;
use super::matching::{handle_url, sort_priority, url_host_with_port};
use crate::entry_icon::{EntryCategory, EntryIcon};
use crate::error::{Result, VaultError};
use crate::passkey::{self, PasskeyError, PasskeyTarget};
use crate::template::EntryTemplate;
use crate::vault::{EntryDraft, Vault, custom_data_item_text, custom_data_str};

pub const BROWSER_KEY_PREFIX: &str = "KPXC_BROWSER_";
const BROWSER_CREATED_PREFIX: &str = "_CREATED_";
const ADDITIONAL_URL_PREFIX: &str = "KP2A_URL";
const KPH_FIELD_PREFIX: &str = "KPH: ";

const OPTION_HIDE_ENTRY: &str = "BrowserHideEntry";
const OPTION_SKIP_AUTO_SUBMIT: &str = "BrowserSkipAutoSubmit";
const OPTION_ONLY_HTTP_AUTH: &str = "BrowserOnlyHttpAuth";
const OPTION_NOT_HTTP_AUTH: &str = "BrowserNotHttpAuth";
const OPTION_OMIT_WWW: &str = "BrowserOmitWww";
const OPTION_RESTRICT_KEY: &str = "BrowserRestrictKey";

/// A browser extension instance allowed to talk to this vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserAssociation {
    pub id: String,
    pub key: String,
    pub created: Option<String>,
}

/// `get-logins` request parameters.
#[derive(Debug, Clone, Default)]
pub struct LoginQuery {
    pub site_url: String,
    pub form_url: String,
    pub http_auth: bool,
    /// `(id, idKey)` pairs of every association the extension holds.
    pub keys: Vec<(String, String)>,
}

/// Entry offered to the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginCandidate {
    pub id: Uuid,
    pub title: String,
    pub username: String,
    pub url: String,
}

#[derive(Debug, Clone, Default)]
pub struct LoginSearch {
    /// Whether one of the extension's keys is associated with this vault.
    pub connected: bool,
    pub logins: Vec<LoginCandidate>,
}

/// What a `set-login` with a UUID would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginUpdateCheck {
    /// Unknown UUID → KeePassXC falls back to adding a new entry.
    NotFound,
    /// KeePassXC refuses to update entries without a username.
    NoUsername,
    Unchanged,
    Changed {
        title: String,
        username: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TriState {
    Inherit,
    Enable,
    Disable,
}

fn now_item(value: String) -> CustomDataItem {
    CustomDataItem {
        value: Some(CustomDataValue::String(value)),
        last_modification_time: Some(Utc::now().naive_utc()),
    }
}

fn group_tri_state(db: &Database, gid: GroupId, key: &str) -> TriState {
    let mut current = Some(gid);
    while let Some(id) = current {
        let Some(g) = db.group(id) else {
            break;
        };
        match custom_data_str(&g.custom_data, key) {
            Some(v) if v.eq_ignore_ascii_case("true") => return TriState::Enable,
            Some(v) if v.eq_ignore_ascii_case("false") => return TriState::Disable,
            _ => {}
        }
        current = g.parent().map(|p| p.id());
    }
    TriState::Inherit
}

fn group_resolve_string(db: &Database, gid: GroupId, key: &str) -> Option<String> {
    let mut current = Some(gid);
    while let Some(id) = current {
        let g = db.group(id)?;
        if let Some(v) = custom_data_str(&g.custom_data, key)
            && !v.is_empty()
        {
            return Some(v.to_string());
        }
        current = g.parent().map(|p| p.id());
    }
    None
}

fn custom_flag(map: &HashMap<String, CustomDataItem>, key: &str) -> Option<bool> {
    custom_data_str(map, key).map(|v| v.eq_ignore_ascii_case("true"))
}

fn entry_urls(entry: &keepass::db::Entry) -> (String, Vec<String>) {
    let main = entry
        .get(fields::URL)
        .unwrap_or_default()
        .trim()
        .to_string();
    let mut extra: Vec<(String, String)> = entry
        .fields
        .keys()
        .filter(|k| k.starts_with(ADDITIONAL_URL_PREFIX))
        .filter_map(|k| {
            let v = entry.get(k).unwrap_or_default().trim().to_string();
            (!v.is_empty()).then(|| (k.clone(), v))
        })
        .collect();
    extra.sort();
    (main, extra.into_iter().map(|(_, v)| v).collect())
}

fn is_expired(entry: &keepass::db::Entry) -> bool {
    entry.times.expires == Some(true) && entry.times.expiry <= Utc::now().naive_utc()
}

/// Category id the KeePassZ extension uses (same ids as `keepassz.template`, plus `server`).
fn category_id(category: EntryCategory) -> &'static str {
    match category {
        EntryCategory::Server => "server",
        other => other.to_template().id(),
    }
}

impl Vault {
    /// KeePassXC database hash: hex SHA-256 of the root group UUID (32 lowercase hex chars).
    pub fn browser_database_hash(&self) -> String {
        let root_hex = self.root_group_id().simple().to_string();
        hex::encode(Sha256::digest(root_hex.as_bytes()))
    }

    pub fn browser_associations(&self) -> Vec<BrowserAssociation> {
        let mut out: Vec<BrowserAssociation> = self
            .db
            .meta
            .custom_data
            .iter()
            .filter_map(|(k, item)| {
                let id = k.strip_prefix(BROWSER_KEY_PREFIX)?;
                let key = custom_data_item_text(item)?;
                let created = custom_data_str(
                    &self.db.meta.custom_data,
                    &format!("{BROWSER_CREATED_PREFIX}{id}"),
                );
                Some(BrowserAssociation {
                    id: id.to_string(),
                    key,
                    created,
                })
            })
            .collect();
        out.sort_by_key(|a| a.id.to_lowercase());
        out
    }

    pub fn browser_key(&self, id: &str) -> Option<String> {
        if id.is_empty() {
            return None;
        }
        custom_data_str(
            &self.db.meta.custom_data,
            &format!("{BROWSER_KEY_PREFIX}{id}"),
        )
        .filter(|k| !k.is_empty())
    }

    pub fn browser_store_association(&mut self, id: &str, key: &str) {
        let created = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        self.db.meta.custom_data.insert(
            format!("{BROWSER_KEY_PREFIX}{id}"),
            now_item(key.to_string()),
        );
        self.db
            .meta
            .custom_data
            .insert(format!("{BROWSER_CREATED_PREFIX}{id}"), now_item(created));
    }

    pub fn browser_remove_association(&mut self, id: &str) -> bool {
        let removed = self
            .db
            .meta
            .custom_data
            .remove(&format!("{BROWSER_KEY_PREFIX}{id}"))
            .is_some();
        self.db
            .meta
            .custom_data
            .remove(&format!("{BROWSER_CREATED_PREFIX}{id}"));
        removed
    }

    /// Ids of the provided associations that are actually stored in this vault.
    fn browser_connected_ids(&self, keys: &[(String, String)]) -> Vec<String> {
        keys.iter()
            .filter(|(id, key)| self.browser_key(id).is_some_and(|k| &k == key))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Unique default name for a new association (`Chromium`, `Chromium 2`, ...).
    pub fn browser_suggest_association_name(&self, base: &str) -> String {
        let base = if base.trim().is_empty() {
            "Browser"
        } else {
            base.trim()
        };
        if self.browser_key(base).is_none() {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|name| self.browser_key(name).is_none())
            .unwrap_or_else(|| base.to_string())
    }

    /// Find every login matching a page for an associated browser. There is no per-site
    /// confirmation; Archive, Trash, expired, and `BrowserHideEntry` entries are never offered.
    pub fn browser_find_logins(&self, q: &LoginQuery) -> LoginSearch {
        let connected_ids = self.browser_connected_ids(&q.keys);
        if connected_ids.is_empty() {
            return LoginSearch::default();
        }
        let bin_id = self.recycle_bin_id();
        let archive_id = self.archive_group_id();

        let mut matched: Vec<(GroupId, EntryId)> = Vec::new();
        let mut stack = vec![self.db.root().id()];
        while let Some(gid) = stack.pop() {
            if Some(gid) == bin_id || Some(gid) == archive_id {
                continue;
            }
            let Some(group) = self.db.group(gid) else {
                continue;
            };
            stack.extend(group.group_ids());
            let hide = group_tri_state(&self.db, gid, OPTION_HIDE_ENTRY);
            if hide == TriState::Enable {
                continue;
            }
            if let Some(restrict) = group_resolve_string(&self.db, gid, OPTION_RESTRICT_KEY)
                && !connected_ids.contains(&restrict)
            {
                continue;
            }
            let omit_www = group_tri_state(&self.db, gid, OPTION_OMIT_WWW) == TriState::Enable;
            for eid in group.entry_ids() {
                let Some(entry) = self.db.entry(eid) else {
                    continue;
                };
                if hide == TriState::Inherit
                    && custom_flag(&entry.custom_data, OPTION_HIDE_ENTRY) == Some(true)
                {
                    continue;
                }
                if self.browser_entry_matches(&entry, &q.site_url, &q.form_url, omit_www) {
                    matched.push((gid, eid));
                }
            }
        }

        let mut search = LoginSearch {
            connected: true,
            ..Default::default()
        };
        for (gid, eid) in matched {
            let Some(entry) = self.db.entry(eid) else {
                continue;
            };
            let only_http = custom_flag(&entry.custom_data, OPTION_ONLY_HTTP_AUTH) == Some(true)
                || group_tri_state(&self.db, gid, OPTION_ONLY_HTTP_AUTH) == TriState::Enable;
            let not_http = custom_flag(&entry.custom_data, OPTION_NOT_HTTP_AUTH) == Some(true)
                || group_tri_state(&self.db, gid, OPTION_NOT_HTTP_AUTH) == TriState::Enable;
            if (!q.http_auth && only_http) || (q.http_auth && not_http) {
                continue;
            }
            if is_expired(&entry) {
                continue;
            }
            search.logins.push(LoginCandidate {
                id: entry.id().uuid(),
                title: entry.get(fields::TITLE).unwrap_or_default().to_string(),
                username: entry.get(fields::USERNAME).unwrap_or_default().to_string(),
                url: entry.get(fields::URL).unwrap_or_default().to_string(),
            });
        }
        search.logins.sort_by_key(|c| c.title.to_lowercase());
        search
    }

    /// Whether a live entry's URLs match a page the way `get-logins` would offer it (group
    /// "omit www" option included). Used to allow fills into frames of other sites.
    pub fn browser_entry_matches_url(&self, id: Uuid, url: &str) -> bool {
        let Some(entry) = self.db.entry(id.into()) else {
            return false;
        };
        let omit_www =
            group_tri_state(&self.db, entry.parent().id(), OPTION_OMIT_WWW) == TriState::Enable;
        self.browser_entry_matches(&entry, url, "", omit_www)
    }

    fn browser_entry_matches(
        &self,
        entry: &keepass::db::Entry,
        site_url: &str,
        form_url: &str,
        omit_www: bool,
    ) -> bool {
        if let Some(hex_id) = site_url.strip_prefix("keepassxc://by-uuid/") {
            return Uuid::parse_str(hex_id).is_ok_and(|u| u == entry.id().uuid());
        }
        let (main, extra) = entry_urls(entry);
        handle_url(&main, site_url, form_url, omit_www, false)
            || extra
                .iter()
                .any(|u| handle_url(u, site_url, form_url, omit_www, true))
    }

    /// Order entry ids by KeePassXC match priority (best first), keeping input order on ties.
    pub fn browser_sort_logins(&self, ids: &[Uuid], site_url: &str, form_url: &str) -> Vec<Uuid> {
        let mut scored: Vec<(i32, usize, Uuid)> = ids
            .iter()
            .enumerate()
            .map(|(idx, id)| {
                let prio = self
                    .db
                    .entry((*id).into())
                    .map(|e| {
                        let (main, extra) = entry_urls(&e);
                        let mut all = Vec::with_capacity(extra.len() + 1);
                        if !main.is_empty() {
                            all.push(main);
                        }
                        all.extend(extra);
                        sort_priority(&all, site_url, form_url)
                    })
                    .unwrap_or(0);
                (prio, idx, *id)
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, _, id)| id).collect()
    }

    /// JSON object for one `get-logins` entry (login, password, name, uuid, group, totp, ...).
    pub fn browser_login_json(&self, id: Uuid) -> Option<Value> {
        let entry = self.db.entry(id.into())?;
        let group = entry.parent();
        let mut obj = Map::new();
        obj.insert(
            "login".into(),
            json!(entry.get(fields::USERNAME).unwrap_or_default()),
        );
        obj.insert(
            "password".into(),
            json!(entry.get(fields::PASSWORD).unwrap_or_default()),
        );
        obj.insert(
            "name".into(),
            json!(entry.get(fields::TITLE).unwrap_or_default()),
        );
        obj.insert("uuid".into(), json!(id.simple().to_string()));
        obj.insert("group".into(), json!(group.name.clone()));
        if let Ok(otp) = entry.get_otp()
            && let Ok(val) = otp.value_now()
        {
            obj.insert("totp".into(), json!(val.code));
        }
        if is_expired(&entry) {
            obj.insert("expired".into(), json!("true"));
        }
        match group_tri_state(&self.db, group.id(), OPTION_SKIP_AUTO_SUBMIT) {
            TriState::Inherit => {
                if let Some(v) = custom_data_str(&entry.custom_data, OPTION_SKIP_AUTO_SUBMIT) {
                    obj.insert("skipAutoSubmit".into(), json!(v));
                }
            }
            TriState::Enable => {
                obj.insert("skipAutoSubmit".into(), json!("true"));
            }
            TriState::Disable => {
                obj.insert("skipAutoSubmit".into(), json!("false"));
            }
        }
        let mut kph: Vec<&String> = entry
            .fields
            .keys()
            .filter(|k| k.starts_with(KPH_FIELD_PREFIX))
            .collect();
        kph.sort();
        let string_fields: Vec<Value> = kph
            .into_iter()
            .map(|k| {
                let mut f = Map::new();
                f.insert(k.clone(), json!(entry.get(k).unwrap_or_default()));
                Value::Object(f)
            })
            .collect();
        obj.insert("stringFields".into(), Value::Array(string_fields));
        Some(Value::Object(obj))
    }

    /// Group to file a new browser login under: the requested one if it is a live group.
    fn browser_target_group(&self, group_uuid: Option<Uuid>) -> Option<Uuid> {
        let gid = group_uuid?;
        let bin = self.recycle_bin_id();
        let archive = self.archive_group_id();
        let mut current = Some(GroupId::from_uuid(gid));
        self.db.group(GroupId::from_uuid(gid))?;
        while let Some(id) = current {
            if Some(id) == bin || Some(id) == archive {
                return None;
            }
            current = self.db.group(id).and_then(|g| g.parent().map(|p| p.id()));
        }
        Some(gid)
    }

    /// Add a login saved from the browser; title is the page host (plus explicit port).
    pub fn browser_add_login(
        &mut self,
        site_url: &str,
        login: &str,
        password: &str,
        group_uuid: Option<Uuid>,
    ) -> Result<Uuid> {
        let mut title = url_host_with_port(site_url);
        if title.is_empty() {
            title = site_url.to_string();
        }
        let group_id = self.browser_target_group(group_uuid);
        self.add_entry(EntryDraft {
            title,
            username: login.to_string(),
            password: password.to_string(),
            url: site_url.to_string(),
            group_id,
            ..Default::default()
        })
    }

    pub fn browser_check_update(&self, id: Uuid, login: &str, password: &str) -> LoginUpdateCheck {
        let Some(entry) = self.db.entry(id.into()) else {
            return LoginUpdateCheck::NotFound;
        };
        let username = entry.get(fields::USERNAME).unwrap_or_default().to_string();
        if username.is_empty() {
            return LoginUpdateCheck::NoUsername;
        }
        if username == login && entry.get(fields::PASSWORD).unwrap_or_default() == password {
            return LoginUpdateCheck::Unchanged;
        }
        LoginUpdateCheck::Changed {
            title: entry.get(fields::TITLE).unwrap_or_default().to_string(),
            username,
        }
    }

    /// Update username/password of an existing login, recording the old version in history.
    pub fn browser_update_login(&mut self, id: Uuid, login: &str, password: &str) -> Result<()> {
        let detail = self.get_entry(id)?;
        let draft = EntryDraft {
            title: detail.title,
            username: login.to_string(),
            password: password.to_string(),
            url: detail.url,
            additional_urls: detail.additional_urls,
            totp_uri: detail.totp_uri,
            notes: detail.notes,
            custom_fields: detail.custom_fields,
            tags: detail.tags,
            favorite: detail.favorite,
            group_id: None,
            ..Default::default()
        };
        self.update_entry(id, draft)
    }

    /// `get-database-groups` tree: `{"groups":[{name, uuid, children:[...]}]}` without
    /// Trash and Archive.
    pub fn browser_groups_json(&self) -> Value {
        let bin = self.recycle_bin_id();
        let archive = self.archive_group_id();
        fn walk(g: GroupRef<'_>, bin: Option<GroupId>, archive: Option<GroupId>) -> Value {
            let mut children: Vec<GroupRef<'_>> = g
                .groups()
                .filter(|c| Some(c.id()) != bin && Some(c.id()) != archive)
                .collect();
            children.sort_by_key(|c| c.name.to_lowercase());
            json!({
                "name": g.name.clone(),
                "uuid": g.id().uuid().simple().to_string(),
                "children": children.into_iter().map(|c| walk(c, bin, archive)).collect::<Vec<_>>(),
            })
        }
        json!({ "groups": [walk(self.db.root(), bin, archive)] })
    }

    /// Existing group at a `/`-separated path below the root (case-sensitive like KeePassXC).
    pub fn browser_find_group_path(&self, path: &str) -> Option<(String, Uuid)> {
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        if parts.is_empty() {
            return None;
        }
        let mut current = self.db.root().id();
        for part in parts {
            let group = self.db.group(current)?;
            current = group
                .group_ids()
                .find(|cid| self.db.group(*cid).is_some_and(|c| c.name == part))?;
        }
        let group = self.db.group(current)?;
        Some((group.name.clone(), current.uuid()))
    }

    /// Create every missing group along `path`; returns the deepest group.
    pub fn browser_create_group_path(&mut self, path: &str) -> Result<(String, Uuid)> {
        let parts: Vec<String> = path
            .split('/')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect();
        if parts.is_empty() {
            return Err(VaultError::Config("empty group path".into()));
        }
        let mut parent = self.db.root().id();
        let mut last = (String::new(), parent.uuid());
        for part in parts {
            let existing = self.db.group(parent).and_then(|g| {
                g.group_ids()
                    .find(|cid| self.db.group(*cid).is_some_and(|c| c.name == part))
            });
            let gid = match existing {
                Some(id) => id,
                None => {
                    let mut pg = self
                        .db
                        .group_mut(parent)
                        .ok_or(VaultError::GroupNotFound(parent.uuid()))?;
                    let mut ng = pg.add_group();
                    ng.name = part.clone();
                    ng.id()
                }
            };
            parent = gid;
            last = (part, gid.uuid());
        }
        Ok(last)
    }

    /// Current TOTP code for an entry, or an empty string.
    pub fn browser_totp(&self, id: Uuid) -> String {
        self.get_entry(id)
            .ok()
            .and_then(|d| d.totp)
            .map(|t| t.code)
            .unwrap_or_default()
    }

    /// KeePassZ extension (`kpz-search-entries`): search/list active entries without exposing
    /// passwords or TOTP secrets. Respects Archive, Trash, expiry, and `BrowserHideEntry`.
    pub fn browser_kpz_search_entries(
        &self,
        query: &str,
        filter: &str,
        url: &str,
        keys: &[(String, String)],
        limit: usize,
        offset: usize,
    ) -> Value {
        let filter_norm = filter.trim().to_lowercase();
        let http_auth = filter_norm == "http-auth";
        let matched_order: Vec<Uuid> = if !url.trim().is_empty() {
            let found = self.browser_find_logins(&LoginQuery {
                site_url: url.to_string(),
                form_url: String::new(),
                http_auth,
                keys: keys.to_vec(),
            });
            if found.connected {
                let ids: Vec<Uuid> = found.logins.iter().map(|c| c.id).collect();
                self.browser_sort_logins(&ids, url, "")
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let matched_set: HashSet<Uuid> = matched_order.iter().copied().collect();
        let matched_rank: HashMap<Uuid, usize> = matched_order
            .iter()
            .enumerate()
            .map(|(i, id)| (*id, i))
            .collect();

        let q = query.trim().to_lowercase();

        let mut rows: Vec<_> = self
            .search_entries("")
            .into_iter()
            .filter(|s| !s.in_trash && !s.in_archive)
            .filter(|s| {
                // Respect KeePassXC-compatible hide & expiry checks.
                let Some(e) = self.db.entry(s.id.into()) else {
                    return false;
                };
                if is_expired(&e) {
                    return false;
                }
                if custom_flag(&e.custom_data, OPTION_HIDE_ENTRY) == Some(true) {
                    return false;
                }
                true
            })
            .filter(|s| {
                if !q.is_empty() {
                    let hay = format!(
                        "{} {} {} {} {}",
                        s.title,
                        s.username,
                        s.url,
                        s.group_name,
                        s.tags.join(" ")
                    )
                    .to_lowercase();
                    if !q.split_whitespace().all(|tok| hay.contains(tok)) {
                        return false;
                    }
                }
                match filter_norm.as_str() {
                    "http-auth" => matched_set.contains(&s.id),
                    "favorites" => s.favorite,
                    "totp" => s.has_totp,
                    "cards" => s.category == EntryCategory::CreditCard,
                    _ => true,
                }
            })
            .collect();

        rows.sort_by(|a, b| {
            let am = matched_rank.get(&a.id).copied();
            let bm = matched_rank.get(&b.id).copied();
            match (am, bm) {
                (Some(ra), Some(rb)) => ra.cmp(&rb),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => {
                    if filter_norm == "suggested" && q.is_empty() {
                        b.favorite
                            .cmp(&a.favorite)
                            .then_with(|| b.last_access.cmp(&a.last_access))
                            .then_with(|| b.usage_count.cmp(&a.usage_count))
                            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                    } else {
                        b.favorite
                            .cmp(&a.favorite)
                            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                    }
                }
            }
        });

        let total = rows.len();
        let max_limit = limit.clamp(1, 200);
        let page: Vec<Value> = rows
            .into_iter()
            .skip(offset)
            .take(max_limit)
            .map(|s| {
                let (icon_id, custom_icon_uuid) = match &s.icon {
                    EntryIcon::BuiltIn(id) => (Some(id.as_str()), None),
                    EntryIcon::Custom(u) => (None, Some(u.simple().to_string())),
                    EntryIcon::Placeholder => (None, None),
                };
                let card = (s.category == EntryCategory::CreditCard)
                    .then(|| self.get_entry(s.id).ok())
                    .flatten()
                    .and_then(|d| card_fill(&d.custom_fields))
                    .map(|c| json!({ "last4": c.last4(), "brand": c.brand }));
                json!({
                    "uuid": s.id.simple().to_string(),
                    "title": s.title,
                    "username": s.username,
                    "subtitle": s.subtitle,
                    "url": s.url,
                    "groupName": s.group_name,
                    "groupUuid": s.group_id.simple().to_string(),
                    "favorite": s.favorite,
                    "hasTotp": s.has_totp,
                    "hasPasskey": s.has_passkey,
                    "attachmentCount": s.attachment_count,
                    "iconId": icon_id,
                    "customIconUuid": custom_icon_uuid,
                    "matchedForUrl": matched_set.contains(&s.id),
                    "category": category_id(s.category),
                    "card": card,
                })
            })
            .collect();

        json!({
            "entries": page,
            "total": total,
            "matchedCount": matched_set.len(),
            // Older hosts ignore unknown filters and return unrelated entries.
            "httpAuth": http_auth,
        })
    }

    /// KeePassZ extension (`kpz-get-entry`): full entry detail for the right pane.
    /// Passwords and protected custom fields are returned only when `include_secret` is true.
    /// With `match_url`, `matchesUrl` tells whether the entry belongs to that page.
    pub fn browser_kpz_get_entry(
        &self,
        id: Uuid,
        include_secret: bool,
        match_url: Option<&str>,
    ) -> Result<Value> {
        let d = self.get_entry(id)?;
        if d.in_trash || d.in_archive {
            return Err(VaultError::EntryNotFound(id));
        }
        let (icon_id, custom_icon_uuid) = match &d.icon {
            EntryIcon::BuiltIn(s) => (Some(s.as_str()), None),
            EntryIcon::Custom(u) => (None, Some(u.simple().to_string())),
            EntryIcon::Placeholder => (None, None),
        };
        let totp = d.totp.as_ref().map(|t| {
            json!({
                "code": t.code,
                "formatted": t.formatted,
                "remainingSecs": t.remaining_secs,
                "periodSecs": t.period_secs,
            })
        });
        let passkey = d.passkey.as_ref().map(|p| {
            json!({
                "rpId": p.rp_id,
                "username": p.username,
            })
        });
        let custom_fields: Vec<Value> = d
            .custom_fields
            .iter()
            .map(|cf| {
                json!({
                    "name": cf.name,
                    "value": if cf.protected && !include_secret { "" } else { cf.value.as_str() },
                    "protected": cf.protected,
                })
            })
            .collect();
        let password = if include_secret {
            Some(d.password.expose_secret())
        } else {
            None
        };
        let card = (d.template == EntryTemplate::CreditCard)
            .then(|| card_fill(&d.custom_fields))
            .flatten()
            .map(|c| c.to_json(include_secret));
        let matches_url = match_url.map(|u| self.browser_entry_matches_url(id, u));
        Ok(json!({
            "uuid": d.id.simple().to_string(),
            "category": d.template.id(),
            "card": card,
            "matchesUrl": matches_url,
            "title": d.title,
            "username": d.username,
            "hasPassword": !d.password.expose_secret().is_empty(),
            "passwordStrength": crate::estimate_strength(d.password.expose_secret()).label(),
            "password": password,
            "url": d.url,
            "additionalUrls": d.additional_urls,
            "notes": d.notes,
            "favorite": d.favorite,
            "groupName": d.group_name,
            "groupUuid": d.group_id.simple().to_string(),
            "totp": totp,
            "passkey": passkey,
            "customFields": custom_fields,
            "iconId": icon_id,
            "customIconUuid": custom_icon_uuid,
        }))
    }

    /// KeePassZ extension (`kpz-add-url`): remember a website on an entry the user filled
    /// there: its main URL when it has none, else an additional URL. Everything else stays.
    /// `Ok(false)` when the entry already matches the site.
    pub fn browser_add_entry_url(&mut self, id: Uuid, url: &str) -> Result<bool> {
        let url = url.trim();
        let d = self.get_entry(id)?;
        if d.in_trash || d.in_archive {
            return Err(VaultError::EntryNotFound(id));
        }
        if url.is_empty() || self.browser_entry_matches_url(id, url) {
            return Ok(false);
        }
        let mut draft = EntryDraft {
            title: d.title,
            username: d.username,
            password: d.password.expose_secret().to_string(),
            url: d.url,
            additional_urls: d.additional_urls,
            totp_uri: d.totp_uri,
            notes: d.notes,
            custom_fields: d.custom_fields,
            tags: d.tags,
            favorite: d.favorite,
            group_id: None,
            ..Default::default()
        };
        if draft.url.trim().is_empty() {
            draft.url = url.to_string();
        } else {
            draft.additional_urls.push(url.to_string());
        }
        self.update_entry(id, draft)?;
        Ok(true)
    }

    /// KeePassZ extension (`kpz-identity-suggestions`): usernames and email addresses used
    /// across the vault, most used first (offered in sign-up forms).
    pub fn browser_identity_suggestions(&self, limit: usize) -> Value {
        let items: Vec<Value> = self
            .identity_suggestions()
            .into_iter()
            .take(limit)
            .map(|s| {
                json!({
                    "value": s.value,
                    "isEmail": s.is_email(),
                    "count": s.count,
                })
            })
            .collect();
        json!({ "items": items })
    }

    /// KeePassZ extension (`kpz-save-entry`): create or update an entry while preserving KDBX4
    /// custom fields, TOTP, tags, attachments, and passkeys on update.
    #[allow(clippy::too_many_arguments)]
    pub fn browser_kpz_save_entry(
        &mut self,
        uuid: Option<Uuid>,
        title: &str,
        username: &str,
        password: &str,
        url: &str,
        additional_urls: Vec<String>,
        notes: Option<&str>,
        group_uuid: Option<Uuid>,
        favorite: Option<bool>,
    ) -> Result<Uuid> {
        if let Some(id) = uuid {
            let existing = self.get_entry(id)?;
            let draft = EntryDraft {
                title: if title.trim().is_empty() {
                    existing.title
                } else {
                    title.trim().to_string()
                },
                username: username.to_string(),
                password: if password.is_empty() {
                    existing.password.expose_secret().to_string()
                } else {
                    password.to_string()
                },
                url: if url.trim().is_empty() {
                    existing.url
                } else {
                    url.trim().to_string()
                },
                additional_urls: if additional_urls.is_empty() {
                    existing.additional_urls
                } else {
                    additional_urls
                },
                totp_uri: existing.totp_uri,
                notes: notes.map(str::to_owned).unwrap_or(existing.notes),
                custom_fields: existing.custom_fields,
                tags: existing.tags,
                favorite: favorite.unwrap_or(existing.favorite),
                group_id: group_uuid,
                ..Default::default()
            };
            self.update_entry(id, draft)?;
            Ok(id)
        } else {
            let effective_title = if title.trim().is_empty() {
                let h = url_host_with_port(url);
                if h.is_empty() { "Login".to_string() } else { h }
            } else {
                title.trim().to_string()
            };
            self.add_entry(EntryDraft {
                title: effective_title,
                username: username.to_string(),
                password: password.to_string(),
                url: url.trim().to_string(),
                additional_urls,
                notes: notes.unwrap_or_default().to_owned(),
                favorite: favorite.unwrap_or(false),
                group_id: group_uuid,
                ..Default::default()
            })
        }
    }
}

/// Result of a browser passkey operation.
#[derive(Debug, Clone)]
pub enum BrowserPasskeyOutcome {
    Registered {
        entry_id: Uuid,
        rp_id: String,
        response: Value,
    },
    Asserted {
        entry_id: Uuid,
        rp_id: String,
        response: Value,
    },
    Failed(PasskeyError),
}

impl BrowserPasskeyOutcome {
    /// The `response` object KeePassXC-Browser expects (`{"errorCode": n}` on failure).
    pub fn response(&self) -> Value {
        match self {
            Self::Registered { response, .. } | Self::Asserted { response, .. } => response.clone(),
            Self::Failed(e) => json!({ "errorCode": e.code() }),
        }
    }
}

fn same_credential_id(a: &str, b: &str) -> bool {
    match (passkey::b64url_decode(a), passkey::b64url_decode(b)) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// A passkey the user can pick in the account chooser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyAccount {
    pub entry_id: Uuid,
    pub title: String,
    pub username: String,
}

/// What a passkey request needs from the user before it can be answered.
#[derive(Debug, Clone)]
pub struct PasskeyPlan {
    pub rp_id: String,
    /// The RP sent `userVerification: "required"`: verify the user (OS authentication or
    /// master password) and pass `verified = true`.
    pub verification_required: bool,
    /// `passkeys-get`: usable passkeys, newest first (more than one → let the user choose).
    pub accounts: Vec<PasskeyAccount>,
}

impl Vault {
    /// Passkeys of the RP that an assertion request may use, newest first.
    fn passkey_candidates(&self, req: &passkey::AssertionRequest) -> Vec<passkey::PasskeyMatch> {
        self.find_passkeys(&req.rp_id)
            .into_iter()
            .filter(|m| {
                if req.allow_credentials.is_empty() {
                    !m.passkey.user_handle.is_empty()
                } else {
                    req.allow_credentials
                        .iter()
                        .any(|id| same_credential_id(id, &m.passkey.credential_id))
                }
            })
            .collect()
    }

    /// Validate a `passkeys-register` request without changing anything.
    pub fn browser_passkey_plan_register(
        &self,
        public_key: &Value,
        origin: &str,
        related_origins: &[String],
    ) -> std::result::Result<PasskeyPlan, PasskeyError> {
        let req = passkey::parse_creation_options(public_key, origin, related_origins)?;
        Ok(PasskeyPlan {
            rp_id: req.rp_id,
            verification_required: req.user_verification == passkey::UserVerification::Required,
            accounts: Vec::new(),
        })
    }

    /// Validate a `passkeys-get` request and list the passkeys it could use.
    pub fn browser_passkey_plan_get(
        &self,
        public_key: &Value,
        origin: &str,
        related_origins: &[String],
        keys: &[(String, String)],
    ) -> std::result::Result<PasskeyPlan, PasskeyError> {
        if self.browser_connected_ids(keys).is_empty() {
            return Err(PasskeyError::NoLoginsFound);
        }
        let req = passkey::parse_request_options(public_key, origin, related_origins)?;
        let accounts: Vec<PasskeyAccount> = self
            .passkey_candidates(&req)
            .into_iter()
            .map(|m| PasskeyAccount {
                entry_id: m.entry_id,
                title: m.title,
                username: m.passkey.username,
            })
            .collect();
        if accounts.is_empty() {
            return Err(PasskeyError::NoLoginsFound);
        }
        Ok(PasskeyPlan {
            rp_id: req.rp_id,
            verification_required: req.user_verification == passkey::UserVerification::Required,
            accounts,
        })
    }

    /// KeePassZ extension (`kpz-passkey-candidates`): the passkeys a `get()` request could use,
    /// for the in-field autofill UI (`mediation: "conditional"`). Nothing is signed; an
    /// invalid request or no passkey gives an empty list.
    pub fn browser_passkey_candidates(
        &self,
        public_key: &Value,
        origin: &str,
        related_origins: &[String],
        keys: &[(String, String)],
    ) -> Value {
        match self.browser_passkey_plan_get(public_key, origin, related_origins, keys) {
            Ok(plan) => json!({
                "rpId": plan.rp_id,
                "accounts": plan
                    .accounts
                    .iter()
                    .map(|a| json!({
                        "uuid": a.entry_id.simple().to_string(),
                        "title": a.title,
                        "username": a.username,
                    }))
                    .collect::<Vec<_>>(),
            }),
            Err(_) => json!({ "rpId": "", "accounts": [] }),
        }
    }

    /// `passkeys-register`: always allowed for an associated browser. Re-registering an account
    /// replaces its passkey; otherwise it is attached to `target_entry_uuid` (if explicitly
    /// chosen by the KeePassZ extension), the matching login, or a new entry (in `group_name`
    /// when the extension specifies one). `verified`: the app verified the user (required when
    /// the RP demands user verification).
    pub fn browser_passkey_register(
        &mut self,
        public_key: &Value,
        origin: &str,
        related_origins: &[String],
        group_name: &str,
        verified: bool,
    ) -> BrowserPasskeyOutcome {
        self.browser_passkey_register_with_target(
            public_key,
            origin,
            related_origins,
            group_name,
            None,
            verified,
        )
    }

    pub fn browser_passkey_register_with_target(
        &mut self,
        public_key: &Value,
        origin: &str,
        related_origins: &[String],
        group_name: &str,
        target_entry_uuid: Option<Uuid>,
        verified: bool,
    ) -> BrowserPasskeyOutcome {
        let mut req = match passkey::parse_creation_options(public_key, origin, related_origins) {
            Ok(r) => r,
            Err(e) => return BrowserPasskeyOutcome::Failed(e),
        };
        req.verified = verified;
        if !req.exclude_credentials.is_empty()
            && self.find_passkeys(&req.rp_id).iter().any(|m| {
                req.exclude_credentials
                    .iter()
                    .any(|id| same_credential_id(id, &m.passkey.credential_id))
            })
        {
            return BrowserPasskeyOutcome::Failed(PasskeyError::CredentialExcluded);
        }
        let (stored, response) = match passkey::create_credential(&req) {
            Ok(r) => r,
            Err(e) => return BrowserPasskeyOutcome::Failed(e),
        };
        let target = match target_entry_uuid {
            Some(uid)
                if self
                    .get_entry(uid)
                    .is_ok_and(|d| !d.in_trash && !d.in_archive) =>
            {
                PasskeyTarget::Existing(uid)
            }
            _ => self.passkey_target(&req),
        };
        let group = match (&target, group_name.trim()) {
            (PasskeyTarget::New, name) if !name.is_empty() => {
                self.browser_create_group_path(name).ok().map(|(_, id)| id)
            }
            _ => None,
        };
        match self.store_passkey(&target, &stored, &req.rp_name, &req.origin, group) {
            Ok(entry_id) => BrowserPasskeyOutcome::Registered {
                entry_id,
                rp_id: req.rp_id,
                response,
            },
            Err(_) => BrowserPasskeyOutcome::Failed(PasskeyError::UnknownError),
        }
    }

    /// `passkeys-get`: signs with `chosen` (from the account chooser) or, without a choice,
    /// the newest passkey of the RP that the request allows.
    pub fn browser_passkey_get(
        &self,
        public_key: &Value,
        origin: &str,
        related_origins: &[String],
        keys: &[(String, String)],
        chosen: Option<Uuid>,
        verified: bool,
    ) -> BrowserPasskeyOutcome {
        if self.browser_connected_ids(keys).is_empty() {
            return BrowserPasskeyOutcome::Failed(PasskeyError::NoLoginsFound);
        }
        let mut req = match passkey::parse_request_options(public_key, origin, related_origins) {
            Ok(r) => r,
            Err(e) => return BrowserPasskeyOutcome::Failed(e),
        };
        req.verified = verified;
        let candidates = self.passkey_candidates(&req);
        let m = match chosen {
            Some(id) => candidates.into_iter().find(|m| m.entry_id == id),
            None => candidates.into_iter().next(),
        };
        let Some(m) = m else {
            return BrowserPasskeyOutcome::Failed(PasskeyError::NoLoginsFound);
        };
        match passkey::get_assertion(&req, &m.passkey) {
            Ok(response) => BrowserPasskeyOutcome::Asserted {
                entry_id: m.entry_id,
                rp_id: req.rp_id,
                response,
            },
            Err(e) => BrowserPasskeyOutcome::Failed(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrecy::SecretString;

    fn vault_with(entries: &[(&str, &str, &str, &str)]) -> (Vault, Vec<Uuid>) {
        let mut v = Vault::new("Test");
        let ids = entries
            .iter()
            .map(|(title, user, pw, url)| {
                v.add_entry(EntryDraft {
                    title: title.to_string(),
                    username: user.to_string(),
                    password: pw.to_string(),
                    url: url.to_string(),
                    ..Default::default()
                })
                .unwrap()
            })
            .collect();
        (v, ids)
    }

    fn query(v: &mut Vault, site: &str) -> LoginQuery {
        v.browser_store_association("chromium", "IDKEY");
        LoginQuery {
            site_url: site.into(),
            form_url: site.into(),
            keys: vec![("chromium".into(), "IDKEY".into())],
            ..Default::default()
        }
    }

    #[test]
    fn base64_looking_custom_data_is_read_as_text() {
        // keepass-rs parses base64-valid values as Binary; "true" and browser keys are both.
        let (mut v, ids) = vault_with(&[("A", "a", "a", "https://example.com")]);
        v.browser_store_association("kpxc", "Vg+InnHOUb1Sbbjqjo1VYk2KiHFNmzvdxVpfJHxovnM=");
        v.db.entry_mut(ids[0].into())
            .unwrap()
            .custom_data
            .insert(OPTION_HIDE_ENTRY.into(), now_item("true".into()));
        let pw = SecretString::from("pw".to_string());
        let v = Vault::open_bytes(&v.save_bytes(&pw, None).unwrap(), &pw, None).unwrap();
        assert_eq!(
            v.browser_key("kpxc").as_deref(),
            Some("Vg+InnHOUb1Sbbjqjo1VYk2KiHFNmzvdxVpfJHxovnM=")
        );
        let e = v.db.entry(ids[0].into()).unwrap();
        assert_eq!(custom_flag(&e.custom_data, OPTION_HIDE_ENTRY), Some(true));
    }

    #[test]
    fn database_hash_matches_keepassxc_formula() {
        let v = Vault::new("x");
        let root_hex = v.root_group_id().simple().to_string();
        assert_eq!(root_hex.len(), 32);
        let expected = hex::encode(Sha256::digest(root_hex.as_bytes()));
        assert_eq!(v.browser_database_hash(), expected);
        assert_eq!(v.browser_database_hash().len(), 64);
    }

    #[test]
    fn associations_roundtrip_through_kdbx() {
        let mut v = Vault::new("x");
        v.browser_store_association("laptop-chrome", "AAAAkey=");
        assert_eq!(v.browser_key("laptop-chrome").as_deref(), Some("AAAAkey="));
        assert_eq!(
            v.browser_suggest_association_name("laptop-chrome"),
            "laptop-chrome 2"
        );
        let pw = SecretString::from("pw".to_string());
        let bytes = v.save_bytes(&pw, None).unwrap();
        let mut v2 = Vault::open_bytes(&bytes, &pw, None).unwrap();
        let assoc = v2.browser_associations();
        assert_eq!(assoc.len(), 1);
        assert_eq!(assoc[0].id, "laptop-chrome");
        assert!(assoc[0].created.is_some());
        assert!(v2.browser_remove_association("laptop-chrome"));
        assert!(v2.browser_associations().is_empty());
    }

    #[test]
    fn find_logins_requires_association_and_never_asks() {
        let (mut v, ids) = vault_with(&[
            ("GitHub alice", "alice", "a", "http://github.kpz.test"),
            (
                "GitHub bob",
                "bob",
                "b",
                "http://github.kpz.test/login.html",
            ),
            ("Mail", "carol", "c", "http://mail.other.test"),
        ]);
        // Unknown key → nothing
        let unassociated = LoginQuery {
            site_url: "http://github.kpz.test/login.html".into(),
            keys: vec![("x".into(), "y".into())],
            ..Default::default()
        };
        assert!(!v.browser_find_logins(&unassociated).connected);

        // KeePassXC "Deny" decisions do not hide logins from KeePassZ
        v.db.entry_mut(ids[1].into()).unwrap().custom_data.insert(
            "KeePassXC-Browser Settings".into(),
            now_item(r#"{"Allow":[],"Deny":["github.kpz.test"],"Realm":""}"#.into()),
        );
        let q = query(&mut v, "http://github.kpz.test/login.html");
        let r = v.browser_find_logins(&q);
        assert!(r.connected);
        assert_eq!(
            r.logins.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec![ids[0], ids[1]]
        );

        let other = query(&mut v, "http://mail.other.test/");
        let r = v.browser_find_logins(&other);
        assert_eq!(r.logins.len(), 1);
        assert_eq!(r.logins[0].id, ids[2]);
    }

    #[test]
    fn http_auth_search_only_returns_eligible_summaries() {
        let (mut v, ids) = vault_with(&[
            ("HTTP", "one", "pw", "https://example.com"),
            ("Form", "two", "pw", "https://example.com"),
            ("Other", "three", "pw", "https://other.test"),
        ]);
        for (id, flag) in [
            (ids[0], OPTION_ONLY_HTTP_AUTH),
            (ids[1], OPTION_NOT_HTTP_AUTH),
        ] {
            v.db.entry_mut(id.into())
                .unwrap()
                .custom_data
                .insert(flag.into(), now_item("true".into()));
        }
        let q = query(&mut v, "https://example.com/");
        let result = v.browser_kpz_search_entries("", "http-auth", &q.site_url, &q.keys, 50, 0);
        assert_eq!(result["httpAuth"], true);
        assert_eq!(result["total"], 1);
        let row = &result["entries"][0];
        assert_eq!(row["username"], "one");
        assert!(row.get("password").is_none());
    }

    #[test]
    fn sibling_subdomains_match_and_sort_exact_host_first() {
        let (mut v, ids) = vault_with(&[
            (
                "Aliexpress",
                "user@example.com",
                "pw",
                "https://www.aliexpress.com/item/123.html",
            ),
            (
                "Aliexpress JP",
                "jp@example.com",
                "pw2",
                "https://ja.aliexpress.com/",
            ),
        ]);
        let q = query(&mut v, "https://ja.aliexpress.com/item/999.html");
        let r = v.browser_find_logins(&q);
        let found: Vec<Uuid> = r.logins.iter().map(|c| c.id).collect();
        assert!(found.contains(&ids[0]) && found.contains(&ids[1]));
        let sorted = v.browser_sort_logins(&found, &q.site_url, &q.form_url);
        assert_eq!(sorted, vec![ids[1], ids[0]]);
    }
    #[test]
    fn trash_archive_and_hidden_entries_are_excluded() {
        let (mut v, ids) = vault_with(&[
            ("Live", "u", "p", "https://example.com"),
            ("Trashed", "u", "p", "https://example.com"),
            ("Archived", "u", "p", "https://example.com"),
            ("Hidden", "u", "p", "https://example.com"),
        ]);
        v.move_to_trash(ids[1]).unwrap();
        v.archive_entry(ids[2]).unwrap();
        v.db.entry_mut(ids[3].into())
            .unwrap()
            .custom_data
            .insert(OPTION_HIDE_ENTRY.into(), now_item("true".into()));
        let q = query(&mut v, "https://example.com/");
        let r = v.browser_find_logins(&q);
        assert_eq!(
            r.logins.iter().map(|c| c.id).collect::<Vec<_>>(),
            vec![ids[0]]
        );
    }

    #[test]
    fn additional_urls_and_sorting() {
        let (mut v, ids) = vault_with(&[
            ("Shop", "frank", "f", "http://shop.kpz.test"),
            ("Root", "r", "r", "http://kpz.test"),
        ]);
        v.db.entry_mut(ids[0].into())
            .unwrap()
            .set_unprotected("KP2A_URL", "http://store.kpz.test");
        let q = query(&mut v, "http://store.kpz.test/checkout");
        let r = v.browser_find_logins(&q);
        let found: Vec<Uuid> = r.logins.iter().map(|c| c.id).collect();
        assert!(found.contains(&ids[0]) && found.contains(&ids[1]));
        let sorted = v.browser_sort_logins(&[ids[1], ids[0]], &q.site_url, &q.form_url);
        assert_eq!(sorted, vec![ids[0], ids[1]]);
    }

    #[test]
    fn login_json_shape() {
        let (mut v, ids) = vault_with(&[("GitHub", "alice", "s3cret", "https://github.com")]);
        v.db.entry_mut(ids[0].into())
            .unwrap()
            .set_unprotected("KPH: pin", "1234");
        let j = v.browser_login_json(ids[0]).unwrap();
        assert_eq!(j["login"], "alice");
        assert_eq!(j["password"], "s3cret");
        assert_eq!(j["name"], "GitHub");
        assert_eq!(j["uuid"], ids[0].simple().to_string());
        assert_eq!(j["stringFields"], json!([{"KPH: pin": "1234"}]));
        assert!(j.get("totp").is_none());
    }

    #[test]
    fn add_update_and_groups() {
        let mut v = Vault::new("x");
        let (gname, gid) = v.browser_create_group_path("Web/Shopping").unwrap();
        assert_eq!(gname, "Shopping");
        assert_eq!(v.browser_find_group_path("Web/Shopping").unwrap().1, gid);
        // idempotent
        assert_eq!(v.browser_create_group_path("Web/Shopping").unwrap().1, gid);

        let id = v
            .browser_add_login("http://localhost:8765/login", "me", "pw1", Some(gid))
            .unwrap();
        let d = v.get_entry(id).unwrap();
        assert_eq!(d.title, "localhost:8765");
        assert_eq!(d.group_id, gid);

        assert_eq!(
            v.browser_check_update(id, "me", "pw1"),
            LoginUpdateCheck::Unchanged
        );
        assert!(matches!(
            v.browser_check_update(id, "me", "pw2"),
            LoginUpdateCheck::Changed { .. }
        ));
        v.browser_update_login(id, "me", "pw2").unwrap();
        use secrecy::ExposeSecret as _;
        assert_eq!(v.get_entry(id).unwrap().password.expose_secret(), "pw2");
        assert_eq!(
            v.browser_check_update(Uuid::new_v4(), "a", "b"),
            LoginUpdateCheck::NotFound
        );

        let groups = v.browser_groups_json();
        assert_eq!(groups["groups"][0]["children"][0]["name"], "Web");
        assert_eq!(
            groups["groups"][0]["children"][0]["children"][0]["name"],
            "Shopping"
        );
    }

    #[test]
    fn browser_passkey_flow() {
        let mut v = Vault::new("x");
        v.browser_store_association("chromium", "IDKEY");
        let keys = vec![("chromium".to_string(), "IDKEY".to_string())];
        let create = json!({
            "challenge": passkey::b64url(b"0123456789abcdef0123"),
            "rp": {"name": "Example", "id": "example.com"},
            "user": {"id": passkey::b64url(b"u1"), "name": "alice", "displayName": "Alice"},
            "pubKeyCredParams": [{"type":"public-key","alg":-7}],
            "excludeCredentials": [],
        });
        let out =
            v.browser_passkey_register(&create, "https://example.com", &[], "Passkeys", false);
        let BrowserPasskeyOutcome::Registered {
            entry_id, response, ..
        } = out
        else {
            panic!("{out:?}");
        };
        let d = v.get_entry(entry_id).unwrap();
        assert_eq!(d.title, "Example");
        assert_eq!(d.group_name, "Passkeys");
        assert_eq!(d.passkey.as_ref().unwrap().rp_id, "example.com");
        let cred_id = response["id"].as_str().unwrap().to_string();

        // excludeCredentials blocks a duplicate registration
        let mut again = create.clone();
        again["excludeCredentials"] = json!([{"type":"public-key","id": cred_id}]);
        assert_eq!(
            v.browser_passkey_register(&again, "https://example.com", &[], "", false)
                .response()["errorCode"],
            21
        );

        let get = json!({"challenge": passkey::b64url(b"fedcba9876543210fedc"), "rpId": "example.com",
                         "allowCredentials": []});
        // The autofill UI lists the passkey without signing anything.
        let cands = v.browser_passkey_candidates(&get, "https://example.com", &[], &keys);
        assert_eq!(cands["rpId"], "example.com");
        assert_eq!(cands["accounts"][0]["uuid"], entry_id.simple().to_string());
        assert_eq!(cands["accounts"][0]["username"], "alice");
        assert_eq!(
            v.browser_passkey_candidates(&get, "https://example.com", &[], &[])["accounts"],
            json!([])
        );
        let out = v.browser_passkey_get(&get, "https://example.com", &[], &keys, None, false);
        assert!(
            matches!(out, BrowserPasskeyOutcome::Asserted { entry_id: e, .. } if e == entry_id)
        );
        // Unassociated browsers and other RPs get nothing
        assert_eq!(
            v.browser_passkey_get(&get, "https://example.com", &[], &[], None, false)
                .response()["errorCode"],
            15
        );
        let other = json!({"challenge": passkey::b64url(b"fedcba9876543210fedc")});
        assert_eq!(
            v.browser_passkey_get(&other, "https://other.example.org", &[], &keys, None, false)
                .response()["errorCode"],
            15
        );
    }

    #[test]
    fn passkey_chooser_and_required_verification() {
        let mut v = Vault::new("x");
        v.browser_store_association("chromium", "IDKEY");
        let keys = vec![("chromium".to_string(), "IDKEY".to_string())];
        let create = |user: &[u8], name: &str, uv: &str| {
            json!({
                "challenge": passkey::b64url(b"0123456789abcdef0123"),
                "rp": {"name": "Example", "id": "example.com"},
                "user": {"id": passkey::b64url(user), "name": name, "displayName": name},
                "pubKeyCredParams": [{"type":"public-key","alg":-7}],
                "authenticatorSelection": {"userVerification": uv},
            })
        };
        let origin = "https://example.com";

        // UV "required": planned as such, refused unless the app verified the user.
        let strict = create(b"u1", "alice", "required");
        let plan = v
            .browser_passkey_plan_register(&strict, origin, &[])
            .unwrap();
        assert!(plan.verification_required);
        assert_eq!(plan.rp_id, "example.com");
        assert_eq!(
            v.browser_passkey_register(&strict, origin, &[], "", false)
                .response()["errorCode"],
            22
        );
        let BrowserPasskeyOutcome::Registered {
            entry_id: alice, ..
        } = v.browser_passkey_register(&strict, origin, &[], "", true)
        else {
            panic!("verified registration must succeed");
        };
        let BrowserPasskeyOutcome::Registered { entry_id: bob, .. } =
            v.browser_passkey_register(&create(b"u2", "bob", "preferred"), origin, &[], "", false)
        else {
            panic!("preferred UV needs no extra verification");
        };

        // Two discoverable passkeys → both offered (newest first), the choice is honored.
        let get =
            json!({"challenge": passkey::b64url(b"fedcba9876543210fedc"), "rpId": "example.com"});
        let plan = v
            .browser_passkey_plan_get(&get, origin, &[], &keys)
            .unwrap();
        assert!(!plan.verification_required);
        let ids: Vec<Uuid> = plan.accounts.iter().map(|a| a.entry_id).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&alice) && ids.contains(&bob));
        for pick in [alice, bob] {
            let out = v.browser_passkey_get(&get, origin, &[], &keys, Some(pick), false);
            assert!(
                matches!(out, BrowserPasskeyOutcome::Asserted { entry_id, .. } if entry_id == pick)
            );
        }
        // A choice outside the candidates is rejected.
        assert_eq!(
            v.browser_passkey_get(&get, origin, &[], &keys, Some(Uuid::new_v4()), false)
                .response()["errorCode"],
            15
        );
        // UV required on sign-in.
        let mut strict_get = get.clone();
        strict_get["userVerification"] = json!("required");
        assert!(
            v.browser_passkey_plan_get(&strict_get, origin, &[], &keys)
                .unwrap()
                .verification_required
        );
        assert_eq!(
            v.browser_passkey_get(&strict_get, origin, &[], &keys, Some(bob), false)
                .response()["errorCode"],
            22
        );
        assert!(matches!(
            v.browser_passkey_get(&strict_get, origin, &[], &keys, Some(bob), true),
            BrowserPasskeyOutcome::Asserted { .. }
        ));

        // Removing a passkey takes it out of the chooser and off the entry.
        assert!(v.remove_passkey(bob).unwrap());
        assert!(!v.remove_passkey(bob).unwrap());
        let d = v.get_entry(bob).unwrap();
        assert!(d.passkey.is_none());
        assert!(!d.tags.iter().any(|t| t == "Passkey"));
        let plan = v
            .browser_passkey_plan_get(&get, origin, &[], &keys)
            .unwrap();
        assert_eq!(plan.accounts.len(), 1);
        assert_eq!(plan.accounts[0].username, "alice");
    }

    #[test]
    fn kpz_search_get_and_save_apis_work_and_hide_secrets_by_default() {
        let (mut v, ids) = vault_with(&[
            ("GitHub", "alice", "gh-secret", "https://github.com/login"),
            (
                "Mail",
                "carol@example.com",
                "mail-secret",
                "https://mail.example.com",
            ),
        ]);
        v.browser_store_association("kpz-ext", "KEY1");
        let keys = vec![("kpz-ext".into(), "KEY1".into())];

        // Search returns URL matches first and omits passwords.
        let res =
            v.browser_kpz_search_entries("", "suggested", "https://github.com/login", &keys, 50, 0);
        let arr = res["entries"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["title"], "GitHub");
        assert_eq!(arr[0]["matchedForUrl"], true);
        assert!(arr[0].get("password").is_none());
        assert!(arr[0].get("passwordStrength").is_none());
        assert_eq!(arr[0]["attachmentCount"], 0);

        // Get entry hides password unless include_secret = true.
        let safe = v.browser_kpz_get_entry(ids[0], false, None).unwrap();
        assert!(safe["password"].is_null());
        assert_eq!(safe["hasPassword"], true);
        let full = v.browser_kpz_get_entry(ids[0], true, None).unwrap();
        assert_eq!(full["password"], "gh-secret");
        assert_eq!(
            safe["passwordStrength"],
            crate::estimate_strength(full["password"].as_str().unwrap()).label()
        );

        // Save creates and updates cleanly without dropping fields.
        let new_id = v
            .browser_kpz_save_entry(
                None,
                "Example",
                "neo",
                "pw-1",
                "https://example.org",
                vec![],
                Some("hello"),
                None,
                Some(true),
            )
            .unwrap();
        let created = v.browser_kpz_get_entry(new_id, true, None).unwrap();
        assert_eq!(created["title"], "Example");
        assert_eq!(created["favorite"], true);

        v.browser_kpz_save_entry(
            Some(new_id),
            "Example Updated",
            "neo",
            "",
            "https://example.org",
            vec![],
            Some("updated note"),
            None,
            None,
        )
        .unwrap();
        let updated = v.browser_kpz_get_entry(new_id, true, None).unwrap();
        assert_eq!(updated["title"], "Example Updated");
        assert_eq!(updated["password"], "pw-1"); // preserved when empty
        assert_eq!(updated["favorite"], true);

        // The save prompt edits only the visible fields, not notes or the original URL.
        v.browser_kpz_save_entry(
            Some(new_id),
            "Example Updated",
            "neo",
            "pw-2",
            "",
            vec![],
            None,
            None,
            None,
        )
        .unwrap();
        let detail = v.get_entry(new_id).unwrap();
        assert_eq!(detail.notes, "updated note");
        assert_eq!(detail.url, "https://example.org");
        assert_eq!(detail.password.expose_secret(), "pw-2");

        // Suggested search orders URL matches first, then favorites, then remaining items.
        let ordered =
            v.browser_kpz_search_entries("", "suggested", "https://github.com/login", &keys, 50, 0);
        let titles: Vec<&str> = ordered["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles, vec!["GitHub", "Example Updated", "Mail"]);
    }

    #[test]
    fn entry_url_match_and_add_url() {
        let (mut v, ids) = vault_with(&[
            ("GitHub", "octo", "gh", "https://github.com"),
            ("Bank", "dave", "bank", ""),
        ]);
        let gh = ids[0];
        assert!(v.browser_entry_matches_url(gh, "https://github.com/login"));
        assert!(v.browser_entry_matches_url(gh, "https://gist.github.com/"));
        assert!(!v.browser_entry_matches_url(gh, "https://evil.example/"));
        let got = v
            .browser_kpz_get_entry(gh, false, Some("https://evil.example/"))
            .unwrap();
        assert_eq!(got["matchesUrl"], false);
        assert_eq!(got["category"], "login");
        assert!(got["card"].is_null());

        // An entry without a URL takes it as its main URL; others get an additional URL.
        assert!(
            v.browser_add_entry_url(ids[1], "https://bank.example.jp")
                .unwrap()
        );
        assert_eq!(v.get_entry(ids[1]).unwrap().url, "https://bank.example.jp");
        assert!(
            v.browser_add_entry_url(gh, "https://github.example.net")
                .unwrap()
        );
        let d = v.get_entry(gh).unwrap();
        assert_eq!(d.url, "https://github.com");
        assert_eq!(
            d.additional_urls,
            vec!["https://github.example.net".to_string()]
        );
        assert_eq!(d.username, "octo");
        assert_eq!(d.password.expose_secret(), "gh");
        // Already matching: nothing to add.
        assert!(
            !v.browser_add_entry_url(gh, "https://github.com/settings")
                .unwrap()
        );
        assert_eq!(v.get_entry(gh).unwrap().additional_urls.len(), 1);
    }

    #[test]
    fn identity_suggestions_json() {
        let (v, _) = vault_with(&[
            ("A", "me@example.com", "1", ""),
            ("B", "me@example.com", "2", ""),
            ("C", "handle", "3", ""),
        ]);
        let s = v.browser_identity_suggestions(5);
        assert_eq!(s["items"][0]["value"], "me@example.com");
        assert_eq!(s["items"][0]["isEmail"], true);
        assert_eq!(s["items"][0]["count"], 2);
        assert_eq!(s["items"][1]["isEmail"], false);
        assert_eq!(
            v.browser_identity_suggestions(1)["items"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn credit_cards_in_search_and_detail() {
        use crate::vault::CustomField;
        let (mut v, _) = vault_with(&[("Mail", "carol", "pw", "https://mail.example")]);
        v.browser_store_association("kpz-ext", "KEY1");
        let keys = vec![("kpz-ext".into(), "KEY1".into())];
        let field = |name: &str, value: &str, protected: bool| CustomField {
            name: name.into(),
            value: value.into(),
            protected,
        };
        let card = v
            .add_entry(EntryDraft {
                title: "Visa".into(),
                custom_fields: vec![
                    field("Cardholder Name", "TARO YAMADA", false),
                    field("Card Number", "4111 1111 1111 1111", true),
                    field("Expiration", "08/30", false),
                    field("CVV", "321", true),
                ],
                template: Some(EntryTemplate::CreditCard),
                ..Default::default()
            })
            .unwrap();

        let res = v.browser_kpz_search_entries("", "cards", "https://shop.example/", &keys, 50, 0);
        let rows = res["entries"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["category"], "credit_card");
        assert_eq!(rows[0]["card"], json!({"last4": "1111", "brand": "visa"}));

        let public = v.browser_kpz_get_entry(card, false, None).unwrap();
        assert_eq!(public["category"], "credit_card");
        assert_eq!(public["card"]["number"], "");
        assert_eq!(public["card"]["cvv"], "");
        assert_eq!(public["card"]["expMonth"], "08");
        let secret = v.browser_kpz_get_entry(card, true, None).unwrap();
        assert_eq!(secret["card"]["number"], "4111111111111111");
        assert_eq!(secret["card"]["cvv"], "321");
        assert_eq!(secret["card"]["expYear"], "2030");
        assert_eq!(secret["card"]["holder"], "TARO YAMADA");
    }
}
