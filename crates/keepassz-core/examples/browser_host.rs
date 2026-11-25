//! Headless KeePassXC-Browser host for protocol testing without the GUI.
//!
//! ```bash
//! cargo run -p keepassz-core --example browser_host -- Vault.kdbx demo1234 [--socket PATH] [--deny] [--list]
//! ```
//! Serves the vault in memory (never writes it back). Association requests are approved as
//! `headless`, and site access prompts are auto-approved unless `--deny` is given.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use keepassz_core::browser::{
    BrowserHost, BrowserServer, CallContext, ErrorCode, HostReply, HostRequest, HostResult,
    LoginQuery, LoginUpdateCheck, socket_path,
};
use keepassz_core::{PasswordOptions, Vault, generate_password};
use secrecy::SecretString;

struct Headless {
    vault: Mutex<Vault>,
    approve: bool,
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
                    always_allow_access: false,
                };
                let found = v.browser_find_logins(&q);
                if found.allowed.is_empty() && found.to_confirm.is_empty() {
                    return Err(ErrorCode::NoLoginsFound);
                }
                let mut ids: Vec<_> = found.allowed.iter().map(|c| c.id).collect();
                if self.approve {
                    ids.extend(found.to_confirm.iter().map(|c| c.id));
                }
                let ids = v.browser_sort_logins(&ids, &url, &submit_url);
                Ok(HostReply::Logins(
                    ids.into_iter()
                        .filter_map(|id| v.browser_login_json(id))
                        .collect(),
                ))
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
                let ok = match uuid.map(|id| (id, v.browser_check_update(id, &login, &password))) {
                    Some((id, LoginUpdateCheck::Changed { .. })) => {
                        v.browser_update_login(id, &login, &password).is_ok()
                    }
                    Some((_, LoginUpdateCheck::NoUsername | LoginUpdateCheck::Unchanged)) => false,
                    _ => v
                        .browser_add_login(&url, &submit_url, &login, &password, group_uuid)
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
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(path), Some(pw)) = (args.first(), args.get(1)) else {
        eprintln!("usage: browser_host <vault.kdbx> <password> [--socket PATH] [--deny]");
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
            let (allow, deny) = vault.browser_entry_sites(e.id);
            if !allow.is_empty() || !deny.is_empty() {
                eprintln!("entry {:?} allow={allow:?} deny={deny:?}", e.title);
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
        approve: !args.iter().any(|a| a == "--deny"),
    });
    let _server = BrowserServer::start(&socket, host).expect("start server");
    eprintln!("listening on {}", socket.display());
    loop {
        std::thread::park();
    }
}
