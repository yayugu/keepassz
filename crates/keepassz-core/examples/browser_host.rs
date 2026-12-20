//! Headless KeePassXC-Browser host for protocol testing without the GUI.
//!
//! ```bash
//! cargo run -p keepassz-core --example browser_host -- Vault.kdbx demo1234 [--socket PATH] [--list]
//! ```
//! Serves the vault in memory (never writes it back). Association requests are approved as
//! `headless`. `--list` prints associations and stored passkeys, then exits.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use keepassz_core::browser::{
    BrowserHost, BrowserServer, CallContext, ErrorCode, HostReply, HostRequest, HostResult,
    KPZ_FEATURES, KPZ_PROTOCOL_VERSION, LoginQuery, LoginUpdateCheck, socket_path,
};
use keepassz_core::{PasswordOptions, Vault, generate_password};
use secrecy::SecretString;
use serde_json::json;

struct Headless {
    vault: Mutex<Vault>,
}

impl BrowserHost for Headless {
    fn call(&self, request: HostRequest, ctx: &CallContext) -> HostResult {
        let mut v = self.vault.lock().unwrap();
        if !matches!(request, HostRequest::DatabaseHash) {
            eprintln!("[{}#{}] {request:?}", ctx.client.browser, ctx.connection_id);
        }
        match request {
            HostRequest::DatabaseHash => Ok(HostReply::Hash(v.browser_database_hash())),
            HostRequest::Associate { id_key } => {
                let id = v.browser_suggest_association_name("headless");
                v.browser_store_association(&id, &id_key);
                Ok(HostReply::Associated { id })
            }
            HostRequest::TestAssociate { id, key } => match v.browser_key(&id) {
                Some(k) if k == key => Ok(HostReply::Ok),
                _ => Err(ErrorCode::AssociationFailed),
            },
            HostRequest::GetLogins {
                url,
                submit_url,
                http_auth,
                keys,
            } => {
                let q = LoginQuery {
                    site_url: url.clone(),
                    form_url: submit_url.clone(),
                    http_auth,
                    keys,
                };
                let found = v.browser_find_logins(&q);
                if found.logins.is_empty() {
                    return Err(ErrorCode::NoLoginsFound);
                }
                let ids: Vec<_> = found.logins.iter().map(|c| c.id).collect();
                let ids = v.browser_sort_logins(&ids, &url, &submit_url);
                Ok(HostReply::Logins(
                    ids.into_iter()
                        .filter_map(|id| v.browser_login_json(id))
                        .collect(),
                ))
            }
            HostRequest::SetLogin {
                url,
                login,
                password,
                uuid,
                group_uuid,
                ..
            } => {
                let ok = match uuid.map(|id| (id, v.browser_check_update(id, &login, &password))) {
                    Some((id, LoginUpdateCheck::Changed { .. })) => {
                        v.browser_update_login(id, &login, &password).is_ok()
                    }
                    Some((_, LoginUpdateCheck::NoUsername | LoginUpdateCheck::Unchanged)) => false,
                    _ => v
                        .browser_add_login(&url, &login, &password, group_uuid)
                        .is_ok(),
                };
                Ok(HostReply::Saved(ok))
            }
            HostRequest::GeneratePassword => Ok(HostReply::Password(generate_password(
                &PasswordOptions::default(),
            ))),
            HostRequest::GetTotp { uuid } => Ok(HostReply::Totp(v.browser_totp(uuid))),
            HostRequest::LockDatabase => Ok(HostReply::Ok),
            HostRequest::GetGroups => Ok(HostReply::Groups(v.browser_groups_json())),
            HostRequest::CreateGroup { path } => v
                .browser_create_group_path(&path)
                .map(|(name, uuid)| HostReply::Group { name, uuid })
                .map_err(|_| ErrorCode::CannotCreateNewGroup),
            HostRequest::DeleteEntry { uuid } => {
                Ok(HostReply::Deleted(v.move_to_trash(uuid).is_ok()))
            }
            HostRequest::PasskeyRegister {
                public_key,
                origin,
                related_origins,
                group_name,
                target_entry_uuid,
                ..
            } => Ok(HostReply::Passkey(
                // No UI here: treat the operator as verified (`userVerification: "required"`).
                v.browser_passkey_register_with_target(
                    &public_key,
                    &origin,
                    &related_origins,
                    &group_name,
                    target_entry_uuid,
                    true,
                )
                .response(),
            )),
            HostRequest::PasskeyGet {
                public_key,
                origin,
                related_origins,
                keys,
                chosen,
            } => Ok(HostReply::Passkey(
                v.browser_passkey_get(&public_key, &origin, &related_origins, &keys, chosen, true)
                    .response(),
            )),
            HostRequest::KpzPasskeyCandidates {
                public_key,
                origin,
                related_origins,
                keys,
            } => Ok(HostReply::Json(v.browser_passkey_candidates(
                &public_key,
                &origin,
                &related_origins,
                &keys,
            ))),
            HostRequest::KpzAddUrl { uuid, url } => v
                .browser_add_entry_url(uuid, &url)
                .map(|added| HostReply::Json(json!({ "added": added })))
                .map_err(|_| ErrorCode::NoValidUuidProvided),
            HostRequest::KpzIdentitySuggestions { limit } => {
                Ok(HostReply::Json(v.browser_identity_suggestions(limit)))
            }
            HostRequest::KpzCapabilities => Ok(HostReply::Json(json!({
                "kpzProtocolVersion": KPZ_PROTOCOL_VERSION,
                "appVersion": env!("CARGO_PKG_VERSION"),
                "vaultUnlocked": true,
                "vaultName": v.name(),
                "features": KPZ_FEATURES,
            }))),
            HostRequest::KpzSearchEntries {
                query,
                filter,
                url,
                keys,
                limit,
                offset,
            } => Ok(HostReply::Json(v.browser_kpz_search_entries(
                &query, &filter, &url, &keys, limit, offset,
            ))),
            HostRequest::KpzGetEntry {
                uuid,
                include_secret,
                match_url,
            } => v
                .browser_kpz_get_entry(uuid, include_secret, match_url.as_deref())
                .map(HostReply::Json)
                .map_err(|_| ErrorCode::NoValidUuidProvided),
            HostRequest::KpzOpenEntry { uuid } => v
                .get_entry(uuid)
                .map(|_| HostReply::Ok)
                .map_err(|_| ErrorCode::NoValidUuidProvided),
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
            } => v
                .browser_kpz_save_entry(
                    uuid,
                    &title,
                    &username,
                    &password,
                    &url,
                    additional_urls,
                    notes.as_deref(),
                    group_uuid,
                    favorite,
                )
                .map(|id| {
                    HostReply::Json(json!({ "uuid": id.simple().to_string(), "saved": true }))
                })
                .map_err(|_| ErrorCode::UnknownError),
            HostRequest::KpzGetIcons { .. } => Ok(HostReply::Json(json!({
                "builtin": {},
                "custom": {},
            }))),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(path), Some(pw)) = (args.first(), args.get(1)) else {
        eprintln!("usage: browser_host <vault.kdbx> <password> [--socket PATH] [--list]");
        std::process::exit(2);
    };
    let socket = args
        .iter()
        .position(|a| a == "--socket")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(socket_path);
    let vault = Vault::open_file(path, &SecretString::from(pw.clone()), None).expect("open vault");
    eprintln!("hash {}", vault.browser_database_hash());
    for a in vault.browser_associations() {
        eprintln!(
            "association {:?} key={} created={:?}",
            a.id, a.key, a.created
        );
    }
    if args.iter().any(|a| a == "--list") {
        for e in vault.search_entries("") {
            if let Some(pk) = vault.entry_passkey(e.id) {
                eprintln!(
                    "passkey {:?} rp={} user={:?} credential={} key={}",
                    e.title,
                    pk.rp_id,
                    pk.username,
                    pk.credential_id,
                    pk.private_key_pem
                        .lines()
                        .nth(1)
                        .unwrap_or_default()
                        .get(..12)
                        .unwrap_or_default()
                );
            }
        }
        return;
    }
    if let Some(out) = args
        .iter()
        .position(|a| a == "--roundtrip")
        .and_then(|i| args.get(i + 1))
    {
        let mut v = vault.clone();
        v.browser_store_association("roundtrip", "KEY");
        v.save_file(out, &SecretString::from(pw.clone()), None)
            .expect("save");
        eprintln!("saved {out}");
        return;
    }
    let host = Arc::new(Headless {
        vault: Mutex::new(vault),
    });
    let _server = BrowserServer::start(&socket, host).expect("start server");
    eprintln!("listening on {}", socket.display());
    loop {
        std::thread::park();
    }
}
