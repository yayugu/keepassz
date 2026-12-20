//! Local IPC server speaking the KeePassXC-Browser protocol with `keepassz-proxy`.
//!
//! Transport: a Unix domain socket carrying the same 4-byte little-endian length-prefixed
//! JSON frames Chrome/Firefox native messaging uses, so the proxy is a dumb byte pump.
//! Each connection is one browser extension instance with its own ephemeral NaCl session.
//! Vault access and user prompts are delegated to a [`BrowserHost`] (the GUI).

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::crypto::{KeyPair, SessionBox, increment_nonce};
use super::protocol::{
    ACTION_PROXY_HELLO, COMPAT_VERSION, ErrorCode, KPZ_CHROME_EXTENSION_ORIGINS,
    KPZ_FIREFOX_EXTENSION_ID, contains_placeholder, error_reply, success_payload,
};

/// Socket file name (deliberately different from KeePassXC's so both apps can coexist).
pub const SOCKET_NAME: &str = "org.keepassz.KeePassZ.BrowserServer";
#[cfg(not(windows))]
const APP_DIR: &str = "org.keepassz.KeePassZ";
/// Frames above this size are rejected (Chrome caps host→browser messages at 1 MiB).
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

/// Where the desktop app listens and `keepassz-proxy` connects.
/// `$KEEPASSZ_BROWSER_SOCKET` overrides; otherwise `$XDG_RUNTIME_DIR/app/<id>/<name>` (Linux),
/// `\\.\pipe\<name>.<user>` (Windows), `$TMPDIR/<name>` (macOS, where `$TMPDIR` is already a
/// `0700` per-user directory and adding a subdirectory risks exceeding macOS's 104-byte
/// `sun_path` limit), or `<temp_dir>/keepassz-<user>/<name>` as a fallback.
pub fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("KEEPASSZ_BROWSER_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let raw_user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
        let user: String = raw_user
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let user = if user.is_empty() { "user" } else { &user };
        return PathBuf::from(format!(r"\\.\pipe\{SOCKET_NAME}.{user}"));
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(tmpdir) = std::env::var_os("TMPDIR").filter(|p| !p.is_empty()) {
            return PathBuf::from(tmpdir).join(SOCKET_NAME);
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        std::env::temp_dir()
            .join(format!("keepassz-{user}"))
            .join(SOCKET_NAME)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()) {
            return PathBuf::from(rt)
                .join("app")
                .join(APP_DIR)
                .join(SOCKET_NAME);
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        std::env::temp_dir()
            .join(format!("keepassz-{user}"))
            .join(SOCKET_NAME)
    }
}

pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    Ok(Some(body))
}

pub fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    if body.len() > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut buf = Vec::with_capacity(body.len() + 4);
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(body);
    w.write_all(&buf)?;
    w.flush()
}

/// Who is on the other end of a connection (reported by `keepassz-proxy`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientInfo {
    /// Human-readable browser name, e.g. `Chromium`, `Firefox` (empty if unknown).
    pub browser: String,
    /// Caller the browser passed to the native host: `chrome-extension://<id>/` or the Firefox
    /// add-on id.
    pub extension: String,
}

impl ClientInfo {
    /// The KeePassZ extension; every other client speaks plain KeePassXC-Browser.
    pub fn is_keepassz_extension(&self) -> bool {
        self.extension == KPZ_FIREFOX_EXTENSION_ID
            || KPZ_CHROME_EXTENSION_ORIGINS.contains(&self.extension.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct CallContext {
    pub trigger_unlock: bool,
    pub client: ClientInfo,
    /// Stable per-connection id (lets the host coalesce duplicate prompts).
    pub connection_id: u64,
}

/// Validated, decrypted requests the host must answer.
#[derive(Debug, Clone, PartialEq)]
pub enum HostRequest {
    /// Also used as the "is a database unlocked?" probe before every encrypted action.
    DatabaseHash,
    /// Ask the user to approve a new extension association (stores `id_key`).
    Associate {
        id_key: String,
    },
    TestAssociate {
        id: String,
        key: String,
    },
    GetLogins {
        url: String,
        submit_url: String,
        http_auth: bool,
        keys: Vec<(String, String)>,
    },
    SetLogin {
        url: String,
        submit_url: String,
        login: String,
        password: String,
        uuid: Option<Uuid>,
        group: String,
        group_uuid: Option<Uuid>,
    },
    GeneratePassword,
    GetTotp {
        uuid: Uuid,
    },
    LockDatabase,
    GetGroups,
    CreateGroup {
        path: String,
    },
    DeleteEntry {
        uuid: Uuid,
    },
    /// `navigator.credentials.create()` (options with base64url binary fields).
    PasskeyRegister {
        public_key: Value,
        origin: String,
        related_origins: Vec<String>,
        /// Extension's default passkey group (may be empty).
        group_name: String,
        /// Optional existing entry UUID to attach the new passkey to (KeePassZ extension).
        target_entry_uuid: Option<Uuid>,
        keys: Vec<(String, String)>,
    },
    /// `navigator.credentials.get()`.
    PasskeyGet {
        public_key: Value,
        origin: String,
        related_origins: Vec<String>,
        keys: Vec<(String, String)>,
        /// Passkey entry the user already picked in the extension (KeePassZ extension's
        /// autofill UI), so the app does not ask again.
        chosen: Option<Uuid>,
    },
    /// KeePassZ extension (`kpz-passkey-candidates`): passkeys a `get()` request could use,
    /// without signing anything (for the in-field autofill UI).
    KpzPasskeyCandidates {
        public_key: Value,
        origin: String,
        related_origins: Vec<String>,
        keys: Vec<(String, String)>,
    },
    /// KeePassZ extension (`kpz-capabilities`): server capabilities and unlock status.
    KpzCapabilities,
    /// KeePassZ extension (`kpz-search-entries`): search/filter active entries without secrets.
    KpzSearchEntries {
        query: String,
        filter: String,
        url: String,
        keys: Vec<(String, String)>,
        limit: usize,
        offset: usize,
    },
    /// KeePassZ extension (`kpz-get-entry`): single entry detail for right pane.
    KpzGetEntry {
        uuid: Uuid,
        include_secret: bool,
        /// Page URL to report `matchesUrl` for (fill permission checks, "add this site").
        match_url: Option<String>,
    },
    /// KeePassZ extension (`kpz-add-url`): remember a website on an existing entry.
    KpzAddUrl {
        uuid: Uuid,
        url: String,
    },
    /// KeePassZ extension (`kpz-identity-suggestions`): the user's usual emails / usernames.
    KpzIdentitySuggestions {
        limit: usize,
    },
    /// KeePassZ extension (`kpz-open-entry`): select and show an entry in the desktop app.
    KpzOpenEntry {
        uuid: Uuid,
    },
    /// KeePassZ extension (`kpz-save-entry`): create or update an entry.
    KpzSaveEntry {
        uuid: Option<Uuid>,
        title: String,
        username: String,
        password: String,
        url: String,
        additional_urls: Vec<String>,
        notes: Option<String>,
        group_uuid: Option<Uuid>,
        favorite: Option<bool>,
    },
    /// KeePassZ extension (`kpz-get-icons`): local built-in brand SVGs and KDBX4 custom PNGs.
    KpzGetIcons {
        icon_ids: Vec<String>,
        custom_icon_uuids: Vec<Uuid>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum HostReply {
    Hash(String),
    Associated {
        id: String,
    },
    Ok,
    /// Prepared entry objects, best match first.
    Logins(Vec<Value>),
    Saved(bool),
    Password(String),
    Totp(String),
    Groups(Value),
    Group {
        name: String,
        uuid: Uuid,
    },
    Deleted(bool),
    /// `PublicKeyCredential` JSON, or `{"errorCode": n}` on a passkey error.
    Passkey(Value),
    /// Arbitrary JSON object merged into the encrypted success payload (`kpz-*` actions).
    Json(Value),
}

pub type HostResult = Result<HostReply, ErrorCode>;

/// Implemented by the desktop app. Calls arrive on connection worker threads and may block
/// (e.g. while the user answers a prompt).
pub trait BrowserHost: Send + Sync + 'static {
    fn call(&self, request: HostRequest, ctx: &CallContext) -> HostResult;
}

#[derive(Default)]
struct SessionState {
    keys: Option<KeyPair>,
    sbox: Option<SessionBox>,
    client_public_key: String,
    associated: bool,
}

/// Protocol state of one extension connection (transport independent, unit-testable).
pub struct Session {
    id: u64,
    state: Mutex<SessionState>,
    client: Mutex<ClientInfo>,
    hello_seen: AtomicBool,
}

static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

fn str_field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn uuid_field(v: &Value, key: &str) -> Result<Option<Uuid>, ErrorCode> {
    let s = str_field(v, key).trim();
    if s.is_empty() {
        return Ok(None);
    }
    Uuid::parse_str(s)
        .map(Some)
        .map_err(|_| ErrorCode::NoValidUuidProvided)
}

/// `keys: [{id, key}, ...]` — every association the extension holds.
fn connection_keys(inner: &Value) -> Vec<(String, String)> {
    inner
        .get("keys")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|k| {
                    (
                        str_field(k, "id").to_string(),
                        str_field(k, "key").to_string(),
                    )
                })
                .filter(|(id, key)| !id.is_empty() && !key.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Requests are answered concurrently, so errors carry the incremented request nonce like
/// successes do: it is the only way to tell two in-flight requests of one action apart.
fn with_reply_nonce(mut reply: Value, request: &Value) -> Value {
    if let Some(obj) = reply.as_object_mut()
        && !obj.contains_key("nonce")
        && let Some(inc) = increment_nonce(str_field(request, "nonce"))
    {
        obj.insert("nonce".into(), Value::String(inc));
    }
    reply
}

fn params(pairs: Vec<(&str, Value)>) -> Map<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

impl Session {
    pub fn new() -> Self {
        Self {
            id: NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed),
            state: Mutex::new(SessionState::default()),
            client: Mutex::new(ClientInfo::default()),
            hello_seen: AtomicBool::new(false),
        }
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn client(&self) -> ClientInfo {
        self.client.lock().unwrap().clone()
    }

    /// Messages that must be processed in order on the reader thread (key exchange, hello).
    pub fn is_inline(msg: &Value) -> bool {
        matches!(
            str_field(msg, "action"),
            "change-public-keys" | ACTION_PROXY_HELLO
        )
    }

    /// Handle one incoming message; `None` means "no reply".
    pub fn handle(&self, msg: &Value, host: &dyn BrowserHost) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(error_reply("", ErrorCode::EmptyMessageReceived));
        };
        if obj.is_empty() {
            return Some(error_reply("", ErrorCode::EmptyMessageReceived));
        }
        let action = str_field(msg, "action").to_string();
        if action.is_empty() {
            return Some(error_reply("", ErrorCode::IncorrectAction));
        }
        match action.as_str() {
            ACTION_PROXY_HELLO => {
                // The proxy writes its hello before forwarding anything from the extension, so
                // only the first one is trusted: a later "hello" is the extension speaking.
                if !self.hello_seen.swap(true, Ordering::SeqCst) {
                    *self.client.lock().unwrap() = ClientInfo {
                        browser: str_field(msg, "browser").trim().to_string(),
                        extension: str_field(msg, "extension").trim().to_string(),
                    };
                }
                None
            }
            "change-public-keys" => Some(with_reply_nonce(self.change_public_keys(msg), msg)),
            _ => Some(with_reply_nonce(
                self.handle_encrypted(&action, msg, host),
                msg,
            )),
        }
    }

    fn change_public_keys(&self, msg: &Value) -> Value {
        let action = "change-public-keys";
        let nonce = str_field(msg, "nonce");
        let client_pk = str_field(msg, "publicKey");
        if nonce.is_empty() || client_pk.is_empty() {
            return error_reply(action, ErrorCode::ClientPublicKeyNotReceived);
        }
        let Some(inc) = increment_nonce(nonce) else {
            return error_reply(action, ErrorCode::ClientPublicKeyNotReceived);
        };
        let keys = KeyPair::generate();
        let Some(sbox) = keys.session_with(client_pk) else {
            return error_reply(action, ErrorCode::ClientPublicKeyNotReceived);
        };
        let public = keys.public_b64();
        *self.state.lock().unwrap() = SessionState {
            keys: Some(keys),
            sbox: Some(sbox),
            client_public_key: client_pk.to_string(),
            associated: false,
        };
        json!({
            "action": action,
            "version": COMPAT_VERSION,
            "success": "true",
            "nonce": inc,
            "publicKey": public,
        })
    }

    fn handle_encrypted(&self, action: &str, msg: &Value, host: &dyn BrowserHost) -> Value {
        let (sbox, client_pk) = {
            let st = self.state.lock().unwrap();
            match (&st.sbox, st.keys.is_some()) {
                (Some(b), true) => (b.clone(), st.client_public_key.clone()),
                _ => return error_reply(action, ErrorCode::ClientPublicKeyNotReceived),
            }
        };
        let explicit_unlock_action = matches!(
            action,
            "passkeys-get"
                | "passkeys-register"
                | "kpz-passkey-register"
                | "kpz-request-unlock"
                | "associate"
        );
        let ctx = CallContext {
            trigger_unlock: str_field(msg, "triggerUnlock") == "true" || explicit_unlock_action,
            client: self.client(),
            connection_id: self.id,
        };

        // `kpz-capabilities` is allowed even while the database is locked so the extension can
        // inspect connection state and lock status without popping up unlock.
        let hash = if action == "kpz-capabilities" {
            match host.call(HostRequest::DatabaseHash, &ctx) {
                Ok(HostReply::Hash(h)) => h,
                _ => String::new(),
            }
        } else {
            // Every action below needs an unlocked database (KeePassXC `isDatabaseOpened`).
            match host.call(HostRequest::DatabaseHash, &ctx) {
                Ok(HostReply::Hash(h)) if !h.is_empty() => h,
                Ok(_) => return error_reply(action, ErrorCode::DatabaseHashNotReceived),
                Err(code) => return error_reply(action, code),
            }
        };

        let nonce = str_field(msg, "nonce");
        let Some(plain) = sbox.decrypt(str_field(msg, "message"), nonce) else {
            return error_reply(action, ErrorCode::CannotDecryptMessage);
        };
        let inner: Value = match serde_json::from_slice(&plain) {
            Ok(v @ Value::Object(_)) => v,
            _ => return error_reply(action, ErrorCode::CannotDecryptMessage),
        };
        let Some(inc) = increment_nonce(nonce) else {
            return error_reply(action, ErrorCode::CannotDecryptMessage);
        };

        match self.dispatch(action, &inner, &hash, &client_pk, host, &ctx) {
            Ok(p) => build_response(action, &inc, p, &sbox),
            Err(code) => error_reply(action, code),
        }
    }

    fn require_associated(&self) -> Result<(), ErrorCode> {
        if self.state.lock().unwrap().associated {
            Ok(())
        } else {
            Err(ErrorCode::AssociationFailed)
        }
    }

    fn set_associated(&self) {
        self.state.lock().unwrap().associated = true;
    }

    fn dispatch(
        &self,
        action: &str,
        inner: &Value,
        hash: &str,
        client_pk: &str,
        host: &dyn BrowserHost,
        ctx: &CallContext,
    ) -> Result<Map<String, Value>, ErrorCode> {
        let call = |req: HostRequest| host.call(req, ctx);
        let unexpected = |_| ErrorCode::UnknownError;
        match action {
            "get-databasehash" => {
                if str_field(inner, "action") != action {
                    return Err(ErrorCode::CannotDecryptMessage);
                }
                Ok(params(vec![("hash", json!(hash))]))
            }
            "associate" => {
                let key = str_field(inner, "key");
                if key.is_empty() || key != client_pk {
                    return Err(ErrorCode::AssociationFailed);
                }
                let id_key = match str_field(inner, "idKey") {
                    "" => key.to_string(),
                    k => k.to_string(),
                };
                match call(HostRequest::Associate { id_key })? {
                    HostReply::Associated { id } => {
                        self.set_associated();
                        Ok(params(vec![("hash", json!(hash)), ("id", json!(id))]))
                    }
                    other => Err(unexpected(other)),
                }
            }
            "test-associate" => {
                let id = str_field(inner, "id");
                let key = str_field(inner, "key");
                if id.is_empty() || key.is_empty() {
                    return Err(ErrorCode::DatabaseNotOpened);
                }
                match call(HostRequest::TestAssociate {
                    id: id.to_string(),
                    key: key.to_string(),
                }) {
                    Ok(_) => {
                        self.set_associated();
                        Ok(params(vec![("hash", json!(hash)), ("id", json!(id))]))
                    }
                    Err(ErrorCode::DatabaseNotOpened) => Err(ErrorCode::DatabaseNotOpened),
                    Err(_) => Err(ErrorCode::AssociationFailed),
                }
            }
            "get-logins" => {
                self.require_associated()?;
                let url = str_field(inner, "url");
                if url.is_empty() {
                    return Err(ErrorCode::NoUrlProvided);
                }
                let keys = connection_keys(inner);
                match call(HostRequest::GetLogins {
                    url: url.to_string(),
                    submit_url: str_field(inner, "submitUrl").to_string(),
                    http_auth: str_field(inner, "httpAuth") == "true",
                    keys,
                })? {
                    HostReply::Logins(entries) => Ok(params(vec![
                        ("count", json!(entries.len())),
                        ("entries", Value::Array(entries)),
                        ("hash", json!(hash)),
                        ("id", json!(str_field(inner, "id"))),
                    ])),
                    other => Err(unexpected(other)),
                }
            }
            "generate-password" => match call(HostRequest::GeneratePassword)? {
                HostReply::Password(pw) => Ok(params(vec![("password", json!(pw))])),
                other => Err(unexpected(other)),
            },
            "set-login" => {
                self.require_associated()?;
                let url = str_field(inner, "url");
                if url.is_empty() {
                    return Err(ErrorCode::NoUrlProvided);
                }
                let login = str_field(inner, "login");
                let password = str_field(inner, "password");
                if contains_placeholder(login) || contains_placeholder(password) {
                    return Err(ErrorCode::CannotUseReferences);
                }
                let uuid = uuid_field(inner, "uuid")?;
                let group_uuid = uuid_field(inner, "groupUuid").unwrap_or(None);
                match call(HostRequest::SetLogin {
                    url: url.to_string(),
                    submit_url: str_field(inner, "submitUrl").to_string(),
                    login: login.to_string(),
                    password: password.to_string(),
                    uuid,
                    group: str_field(inner, "group").to_string(),
                    group_uuid,
                })? {
                    HostReply::Saved(ok) => Ok(params(vec![
                        ("count", Value::Null),
                        ("entries", Value::Null),
                        ("error", json!(if ok { "success" } else { "error" })),
                        ("hash", json!(hash)),
                    ])),
                    other => Err(unexpected(other)),
                }
            }
            "lock-database" => {
                call(HostRequest::LockDatabase)?;
                Ok(Map::new())
            }
            "get-database-groups" => {
                self.require_associated()?;
                match call(HostRequest::GetGroups)? {
                    HostReply::Groups(g) => Ok(params(vec![("groups", g)])),
                    other => Err(unexpected(other)),
                }
            }
            "create-new-group" => {
                self.require_associated()?;
                let path = str_field(inner, "groupName").trim();
                if path.is_empty() {
                    return Err(ErrorCode::CannotCreateNewGroup);
                }
                match call(HostRequest::CreateGroup {
                    path: path.to_string(),
                }) {
                    Ok(HostReply::Group { name, uuid }) => Ok(params(vec![
                        ("name", json!(name)),
                        ("uuid", json!(uuid.simple().to_string())),
                    ])),
                    _ => Err(ErrorCode::CannotCreateNewGroup),
                }
            }
            "get-totp" => {
                self.require_associated()?;
                let uuid = uuid_field(inner, "uuid")?.ok_or(ErrorCode::NoValidUuidProvided)?;
                match call(HostRequest::GetTotp { uuid })? {
                    HostReply::Totp(code) => Ok(params(vec![("totp", json!(code))])),
                    other => Err(unexpected(other)),
                }
            }
            "delete-entry" => {
                self.require_associated()?;
                let uuid = uuid_field(inner, "uuid")?.ok_or(ErrorCode::NoValidUuidProvided)?;
                match call(HostRequest::DeleteEntry { uuid })? {
                    HostReply::Deleted(ok) => Ok(params(vec![(
                        "success",
                        json!(if ok { "true" } else { "false" }),
                    )])),
                    other => Err(unexpected(other)),
                }
            }
            "get-database-entries" => Err(ErrorCode::AccessToAllEntriesDenied),
            "passkeys-get"
            | "passkeys-register"
            | "kpz-passkey-register"
            | "kpz-passkey-candidates" => {
                self.require_associated()?;
                let public_key = inner.get("publicKey").cloned().unwrap_or(Value::Null);
                let origin = str_field(inner, "origin").to_string();
                let related_origins = inner
                    .get("relatedOrigins")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|o| o.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let keys = connection_keys(inner);
                if action == "kpz-passkey-candidates" {
                    return match call(HostRequest::KpzPasskeyCandidates {
                        public_key,
                        origin,
                        related_origins,
                        keys,
                    })? {
                        HostReply::Json(Value::Object(map)) => Ok(map),
                        other => Err(unexpected(other)),
                    };
                }
                let request = if action == "passkeys-get" {
                    HostRequest::PasskeyGet {
                        public_key,
                        origin,
                        related_origins,
                        keys,
                        chosen: uuid_field(inner, "entryUuid").unwrap_or(None),
                    }
                } else {
                    let target_entry_uuid = uuid_field(inner, "targetEntryUuid").unwrap_or(None);
                    HostRequest::PasskeyRegister {
                        public_key,
                        origin,
                        related_origins,
                        group_name: str_field(inner, "groupName").to_string(),
                        target_entry_uuid,
                        keys,
                    }
                };
                match call(request)? {
                    HostReply::Passkey(response) => Ok(params(vec![("response", response)])),
                    other => Err(unexpected(other)),
                }
            }
            "kpz-capabilities" => match call(HostRequest::KpzCapabilities)? {
                HostReply::Json(Value::Object(mut map)) => {
                    if !hash.is_empty() {
                        map.entry("hash".to_string()).or_insert_with(|| json!(hash));
                    }
                    Ok(map)
                }
                HostReply::Json(v) => Ok(params(vec![("data", v)])),
                other => Err(unexpected(other)),
            },
            "kpz-request-unlock" => {
                // DatabaseHash already waited for unlock because trigger_unlock=true.
                Ok(params(vec![
                    ("hash", json!(hash)),
                    ("unlocked", json!(true)),
                ]))
            }
            "kpz-search-entries" => {
                self.require_associated()?;
                let query = str_field(inner, "query").to_string();
                let filter = str_field(inner, "filter").to_string();
                let url = str_field(inner, "url").to_string();
                let keys = connection_keys(inner);
                let limit = inner.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
                let offset = inner.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                match call(HostRequest::KpzSearchEntries {
                    query,
                    filter,
                    url,
                    keys,
                    limit,
                    offset,
                })? {
                    HostReply::Json(Value::Object(mut map)) => {
                        map.insert("hash".into(), json!(hash));
                        Ok(map)
                    }
                    other => Err(unexpected(other)),
                }
            }
            "kpz-get-entry" => {
                self.require_associated()?;
                let uuid = uuid_field(inner, "uuid")?.ok_or(ErrorCode::NoValidUuidProvided)?;
                let include_secret = inner
                    .get("includeSecret")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let match_url = Some(str_field(inner, "matchUrl").trim())
                    .filter(|u| !u.is_empty())
                    .map(str::to_string);
                match call(HostRequest::KpzGetEntry {
                    uuid,
                    include_secret,
                    match_url,
                })? {
                    HostReply::Json(entry) => {
                        Ok(params(vec![("entry", entry), ("hash", json!(hash))]))
                    }
                    other => Err(unexpected(other)),
                }
            }
            "kpz-add-url" => {
                self.require_associated()?;
                let uuid = uuid_field(inner, "uuid")?.ok_or(ErrorCode::NoValidUuidProvided)?;
                let url = str_field(inner, "url").trim().to_string();
                if url.is_empty() {
                    return Err(ErrorCode::NoUrlProvided);
                }
                match call(HostRequest::KpzAddUrl { uuid, url })? {
                    HostReply::Json(Value::Object(mut map)) => {
                        map.insert("hash".into(), json!(hash));
                        Ok(map)
                    }
                    other => Err(unexpected(other)),
                }
            }
            "kpz-identity-suggestions" => {
                self.require_associated()?;
                let limit = inner.get("limit").and_then(Value::as_u64).unwrap_or(5) as usize;
                match call(HostRequest::KpzIdentitySuggestions {
                    limit: limit.clamp(1, 20),
                })? {
                    HostReply::Json(Value::Object(map)) => Ok(map),
                    other => Err(unexpected(other)),
                }
            }
            "kpz-open-entry" => {
                self.require_associated()?;
                let uuid = uuid_field(inner, "uuid")?.ok_or(ErrorCode::NoValidUuidProvided)?;
                match call(HostRequest::KpzOpenEntry { uuid })? {
                    HostReply::Ok => {
                        Ok(params(vec![("opened", json!(true)), ("hash", json!(hash))]))
                    }
                    other => Err(unexpected(other)),
                }
            }
            "kpz-save-entry" => {
                self.require_associated()?;
                let title = str_field(inner, "title").to_string();
                let username = str_field(inner, "username").to_string();
                let password = str_field(inner, "password").to_string();
                if contains_placeholder(&username) || contains_placeholder(&password) {
                    return Err(ErrorCode::CannotUseReferences);
                }
                let url = str_field(inner, "url").to_string();
                let additional_urls = inner
                    .get("additionalUrls")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                let notes = inner
                    .get("notes")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let uuid = uuid_field(inner, "uuid")?;
                let group_uuid = uuid_field(inner, "groupUuid").unwrap_or(None);
                let favorite = inner.get("favorite").and_then(Value::as_bool);
                match call(HostRequest::KpzSaveEntry {
                    uuid,
                    title,
                    username,
                    password,
                    url,
                    additional_urls,
                    notes,
                    group_uuid,
                    favorite,
                })? {
                    HostReply::Json(Value::Object(mut map)) => {
                        map.insert("hash".into(), json!(hash));
                        Ok(map)
                    }
                    other => Err(unexpected(other)),
                }
            }
            "kpz-get-icons" => {
                self.require_associated()?;
                let mut icon_ids: Vec<String> = inner
                    .get("iconIds")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .take(64)
                            .collect()
                    })
                    .unwrap_or_default();
                let site_icon = crate::resolve_service_icon_id(str_field(inner, "siteUrl"));
                if let Some(id) = site_icon {
                    icon_ids.insert(0, id.to_owned());
                    icon_ids.truncate(64);
                }
                let custom_icon_uuids = inner
                    .get("customIconUuids")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().and_then(|s| Uuid::parse_str(s).ok()))
                            .take(32)
                            .collect()
                    })
                    .unwrap_or_default();
                match call(HostRequest::KpzGetIcons {
                    icon_ids,
                    custom_icon_uuids,
                })? {
                    HostReply::Json(Value::Object(mut map)) => {
                        if let Some(id) = site_icon {
                            map.insert("siteIconId".into(), json!(id));
                        }
                        Ok(map)
                    }
                    other => Err(unexpected(other)),
                }
            }
            "request-autotype" => Err(ErrorCode::ActionCancelledOrDenied),
            _ => Err(ErrorCode::IncorrectAction),
        }
    }
}

fn build_response(action: &str, nonce: &str, p: Map<String, Value>, sbox: &SessionBox) -> Value {
    let payload = success_payload(nonce, p);
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return error_reply(action, ErrorCode::CannotEncryptMessage);
    };
    match sbox.encrypt(&bytes, nonce) {
        Some(message) => json!({ "action": action, "message": message, "nonce": nonce }),
        None => error_reply(action, ErrorCode::CannotEncryptMessage),
    }
}

#[cfg(unix)]
mod unix_server {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::net::{UnixListener, UnixStream};

    struct Connection {
        session: Session,
        writer: Mutex<UnixStream>,
        alive: AtomicBool,
    }

    impl Connection {
        fn send(&self, v: &Value) -> bool {
            let Ok(body) = serde_json::to_vec(v) else {
                return false;
            };
            let mut w = self.writer.lock().unwrap();
            if write_frame(&mut *w, &body).is_err() {
                self.alive.store(false, Ordering::Relaxed);
                return false;
            }
            true
        }
    }

    /// Running listener. Dropping it (or calling [`BrowserServer::stop`]) closes the socket and
    /// every browser connection.
    pub struct BrowserServer {
        path: PathBuf,
        stopped: Arc<AtomicBool>,
        connections: Arc<Mutex<Vec<Arc<Connection>>>>,
    }

    impl BrowserServer {
        /// Bind `path` and start serving. Fails with `AddrInUse` if another live KeePassZ
        /// instance already owns the socket.
        pub fn start(path: impl AsRef<Path>, host: Arc<dyn BrowserHost>) -> io::Result<Self> {
            let path = path.as_ref().to_path_buf();
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
                if dir
                    .file_name()
                    .is_some_and(|n| n == APP_DIR || n.to_string_lossy().starts_with("keepassz-"))
                {
                    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
                }
            }
            if path.exists() {
                if UnixStream::connect(&path).is_ok() {
                    return Err(io::Error::new(
                        io::ErrorKind::AddrInUse,
                        "another KeePassZ instance is serving browser integration",
                    ));
                }
                std::fs::remove_file(&path)?;
            }
            let listener = UnixListener::bind(&path)?;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

            let stopped = Arc::new(AtomicBool::new(false));
            let connections: Arc<Mutex<Vec<Arc<Connection>>>> = Arc::default();
            {
                let stopped = stopped.clone();
                let connections = connections.clone();
                thread::Builder::new()
                    .name("kpz-browser-accept".into())
                    .spawn(move || {
                        for stream in listener.incoming() {
                            if stopped.load(Ordering::Relaxed) {
                                break;
                            }
                            let Ok(stream) = stream else {
                                continue;
                            };
                            let Ok(writer) = stream.try_clone() else {
                                continue;
                            };
                            let conn = Arc::new(Connection {
                                session: Session::new(),
                                writer: Mutex::new(writer),
                                alive: AtomicBool::new(true),
                            });
                            connections.lock().unwrap().push(conn.clone());
                            let host = host.clone();
                            let connections = connections.clone();
                            let _ = thread::Builder::new()
                                .name("kpz-browser-conn".into())
                                .spawn(move || {
                                    serve_connection(stream, conn.clone(), host);
                                    conn.alive.store(false, Ordering::Relaxed);
                                    connections
                                        .lock()
                                        .unwrap()
                                        .retain(|c| !Arc::ptr_eq(c, &conn));
                                });
                        }
                    })?;
            }
            Ok(Self {
                path,
                stopped,
                connections,
            })
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        pub fn connection_count(&self) -> usize {
            self.connections
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.alive.load(Ordering::Relaxed))
                .count()
        }

        /// Send an unsolicited plain message (e.g. `database-locked`) to every connection.
        pub fn broadcast(&self, msg: &Value) {
            let conns: Vec<Arc<Connection>> = self.connections.lock().unwrap().clone();
            for c in conns {
                c.send(msg);
            }
        }

        pub fn stop(&self) {
            if self.stopped.swap(true, Ordering::SeqCst) {
                return;
            }
            // Wake the blocking accept() so the thread observes `stopped`.
            let _ = UnixStream::connect(&self.path);
            let _ = std::fs::remove_file(&self.path);
            for c in self.connections.lock().unwrap().drain(..) {
                if let Ok(w) = c.writer.lock() {
                    let _ = w.shutdown(std::net::Shutdown::Both);
                }
            }
        }
    }

    impl Drop for BrowserServer {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn serve_connection(mut stream: UnixStream, conn: Arc<Connection>, host: Arc<dyn BrowserHost>) {
        while let Ok(Some(body)) = read_frame(&mut stream) {
            let msg: Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => {
                    conn.send(&error_reply("", ErrorCode::EmptyMessageReceived));
                    continue;
                }
            };
            if Session::is_inline(&msg) {
                if let Some(reply) = conn.session.handle(&msg, host.as_ref()) {
                    conn.send(&reply);
                }
                continue;
            }
            // Other actions may block on user prompts: answer them concurrently so the
            // extension's status polling keeps working meanwhile.
            let conn = conn.clone();
            let host = host.clone();
            let _ = thread::Builder::new()
                .name("kpz-browser-req".into())
                .spawn(move || {
                    if let Some(reply) = conn.session.handle(&msg, host.as_ref())
                        && conn.alive.load(Ordering::Relaxed)
                    {
                        conn.send(&reply);
                    }
                });
        }
    }
}

#[cfg(unix)]
pub use unix_server::BrowserServer;

#[cfg(windows)]
mod windows_server {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt as _;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_IO_PENDING,
        ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED,
        GetLastError, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1,
    };
    use windows::Win32::Security::{
        GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    };
    use windows::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX, ReadFile,
        WriteFile,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, GetCurrentProcess, OpenProcessToken, ResetEvent, SetEvent,
        WaitForMultipleObjects,
    };
    use windows::core::{PCWSTR, PWSTR};

    const INFINITE: u32 = 0xFFFF_FFFF;

    struct OwnedHandle(HANDLE);
    unsafe impl Send for OwnedHandle {}
    unsafe impl Sync for OwnedHandle {}

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide_null(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn create_manual_event() -> io::Result<OwnedHandle> {
        let h = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
        Ok(OwnedHandle(h))
    }

    fn current_user_sid_string() -> io::Result<String> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
                .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
            let _token = OwnedHandle(token);

            let mut needed = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut needed);
            if needed == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0u8; needed as usize];
            GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr() as *mut c_void),
                needed,
                &mut needed,
            )
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;

            let token_user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid_ptr = PWSTR::null();
            ConvertSidToStringSidW(token_user.User.Sid, &mut sid_ptr)
                .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
            let mut len = 0usize;
            while *sid_ptr.0.add(len) != 0 {
                len += 1;
            }
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_ptr.0, len));
            let _ = LocalFree(Some(HLOCAL(sid_ptr.0 as *mut c_void)));
            Ok(sid)
        }
    }

    fn create_pipe_instance(wide_name: &[u16], first_instance: bool) -> io::Result<OwnedHandle> {
        let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
        if first_instance {
            open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        let pipe_mode =
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;

        // Restrict access to the current user SID (equivalent to Unix 0600).
        let sddl_wide: Option<Vec<u16>> = current_user_sid_string().ok().map(|sid| {
            format!("D:(A;;GA;;;{sid})")
                .encode_utf16()
                .chain(Some(0))
                .collect()
        });

        let mut sd = PSECURITY_DESCRIPTOR::default();
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: false.into(),
        };
        let sa_ptr = if let Some(ref sddl) = sddl_wide {
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(sddl.as_ptr()),
                    SDDL_REVISION_1,
                    &mut sd,
                    None,
                )
            };
            if ok.is_ok() {
                sa.lpSecurityDescriptor = sd.0;
                Some(&sa as *const SECURITY_ATTRIBUTES)
            } else {
                None
            }
        } else {
            None
        };

        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_name.as_ptr()),
                open_mode,
                pipe_mode,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                sa_ptr,
            )
        };
        if !sd.0.is_null() {
            unsafe {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
            }
        }

        if handle.is_invalid() {
            let err = unsafe { GetLastError() };
            if first_instance && (err == ERROR_ACCESS_DENIED || err == ERROR_PIPE_BUSY) {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "another KeePassZ instance is serving browser integration",
                ));
            }
            return Err(io::Error::from_raw_os_error(err.0 as i32));
        }
        Ok(OwnedHandle(handle))
    }

    fn is_eof_error(code: windows::core::HRESULT) -> bool {
        code == ERROR_BROKEN_PIPE.to_hresult()
            || code == ERROR_PIPE_NOT_CONNECTED.to_hresult()
            || code == ERROR_OPERATION_ABORTED.to_hresult()
    }

    fn pipe_read_exact(handle: HANDLE, event: HANDLE, mut buf: &mut [u8]) -> io::Result<bool> {
        let mut read_any = false;
        while !buf.is_empty() {
            unsafe {
                let _ = ResetEvent(event);
            }
            let mut ov = OVERLAPPED {
                hEvent: event,
                ..Default::default()
            };
            let res = unsafe { ReadFile(handle, Some(buf), None, Some(&mut ov)) };
            let got = match res {
                Ok(()) => {
                    let mut transferred = 0u32;
                    match unsafe { GetOverlappedResult(handle, &ov, &mut transferred, true) } {
                        Ok(()) => transferred as usize,
                        Err(e) if is_eof_error(e.code()) => {
                            return if read_any {
                                Err(io::Error::new(
                                    io::ErrorKind::UnexpectedEof,
                                    "truncated frame",
                                ))
                            } else {
                                Ok(false)
                            };
                        }
                        Err(e) => return Err(io::Error::from_raw_os_error(e.code().0)),
                    }
                }
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                    let mut transferred = 0u32;
                    match unsafe { GetOverlappedResult(handle, &ov, &mut transferred, true) } {
                        Ok(()) => transferred as usize,
                        Err(e) if is_eof_error(e.code()) => {
                            return if read_any {
                                Err(io::Error::new(
                                    io::ErrorKind::UnexpectedEof,
                                    "truncated frame",
                                ))
                            } else {
                                Ok(false)
                            };
                        }
                        Err(e) => return Err(io::Error::from_raw_os_error(e.code().0)),
                    }
                }
                Err(e) if is_eof_error(e.code()) => {
                    return if read_any {
                        Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "truncated frame",
                        ))
                    } else {
                        Ok(false)
                    };
                }
                Err(e) => return Err(io::Error::from_raw_os_error(e.code().0)),
            };
            if got == 0 {
                return if read_any {
                    Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "truncated frame",
                    ))
                } else {
                    Ok(false)
                };
            }
            read_any = true;
            buf = &mut buf[got..];
        }
        Ok(true)
    }

    fn pipe_read_frame(handle: HANDLE, event: HANDLE) -> io::Result<Option<Vec<u8>>> {
        let mut len_bytes = [0u8; 4];
        if !pipe_read_exact(handle, event, &mut len_bytes)? {
            return Ok(None);
        }
        let len = u32::from_le_bytes(len_bytes) as usize;
        if len > MAX_FRAME_LEN {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "frame too large",
            ));
        }
        let mut body = vec![0u8; len];
        if !pipe_read_exact(handle, event, &mut body)? {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated frame",
            ));
        }
        Ok(Some(body))
    }

    fn pipe_write_all(handle: HANDLE, event: HANDLE, mut buf: &[u8]) -> io::Result<()> {
        while !buf.is_empty() {
            unsafe {
                let _ = ResetEvent(event);
            }
            let mut ov = OVERLAPPED {
                hEvent: event,
                ..Default::default()
            };
            let res = unsafe { WriteFile(handle, Some(buf), None, Some(&mut ov)) };
            let written = match res {
                Ok(()) => {
                    let mut transferred = 0u32;
                    unsafe { GetOverlappedResult(handle, &ov, &mut transferred, true) }
                        .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
                    transferred as usize
                }
                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                    let mut transferred = 0u32;
                    unsafe { GetOverlappedResult(handle, &ov, &mut transferred, true) }
                        .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
                    transferred as usize
                }
                Err(e) => return Err(io::Error::from_raw_os_error(e.code().0)),
            };
            if written == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "pipe write zero"));
            }
            buf = &buf[written..];
        }
        Ok(())
    }

    struct Connection {
        session: Session,
        pipe: Arc<OwnedHandle>,
        write_event: Mutex<OwnedHandle>,
        alive: AtomicBool,
    }

    impl Connection {
        fn send(&self, v: &Value) -> bool {
            let Ok(body) = serde_json::to_vec(v) else {
                return false;
            };
            if body.len() > MAX_FRAME_LEN {
                return false;
            }
            let mut frame = Vec::with_capacity(body.len() + 4);
            frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
            frame.extend_from_slice(&body);
            let event = self.write_event.lock().unwrap();
            if pipe_write_all(self.pipe.0, event.0, &frame).is_err() {
                self.alive.store(false, Ordering::Relaxed);
                return false;
            }
            true
        }

        fn close(&self) {
            self.alive.store(false, Ordering::Relaxed);
            unsafe {
                let _ = CancelIoEx(self.pipe.0, None);
                let _ = DisconnectNamedPipe(self.pipe.0);
            }
        }
    }

    /// Running Named Pipe listener. Dropping it (or calling [`BrowserServer::stop`]) closes the
    /// pipe and every browser connection.
    pub struct BrowserServer {
        path: PathBuf,
        stopped: Arc<AtomicBool>,
        stop_event: Arc<OwnedHandle>,
        connections: Arc<Mutex<Vec<Arc<Connection>>>>,
    }

    impl BrowserServer {
        /// Create the Named Pipe and start serving. Fails with `AddrInUse` if another live
        /// KeePassZ instance already owns the pipe.
        pub fn start(path: impl AsRef<Path>, host: Arc<dyn BrowserHost>) -> io::Result<Self> {
            let path = path.as_ref().to_path_buf();
            let wide_name = to_wide_null(&path);
            let first_pipe = create_pipe_instance(&wide_name, true)?;
            let stop_event = Arc::new(create_manual_event()?);
            let stopped = Arc::new(AtomicBool::new(false));
            let connections: Arc<Mutex<Vec<Arc<Connection>>>> = Arc::default();

            {
                let stopped = stopped.clone();
                let stop_event = stop_event.clone();
                let connections = connections.clone();
                thread::Builder::new()
                    .name("kpz-browser-accept".into())
                    .spawn(move || {
                        let Ok(connect_event) = create_manual_event() else {
                            return;
                        };
                        let mut current_pipe = Some(first_pipe);
                        while !stopped.load(Ordering::Relaxed) {
                            let pipe = match current_pipe.take() {
                                Some(p) => p,
                                None => match create_pipe_instance(&wide_name, false) {
                                    Ok(p) => p,
                                    Err(_) => {
                                        thread::sleep(std::time::Duration::from_millis(50));
                                        continue;
                                    }
                                },
                            };
                            unsafe {
                                let _ = ResetEvent(connect_event.0);
                            }
                            let mut ov = OVERLAPPED {
                                hEvent: connect_event.0,
                                ..Default::default()
                            };
                            let connected = match unsafe { ConnectNamedPipe(pipe.0, Some(&mut ov)) }
                            {
                                Ok(()) => true,
                                Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
                                Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
                                    let handles = [connect_event.0, stop_event.0];
                                    let wait = unsafe {
                                        WaitForMultipleObjects(&handles, false, INFINITE)
                                    };
                                    if wait == WAIT_OBJECT_0 {
                                        let mut dummy = 0u32;
                                        unsafe {
                                            GetOverlappedResult(pipe.0, &ov, &mut dummy, false)
                                        }
                                        .is_ok()
                                    } else {
                                        unsafe {
                                            let _ = CancelIoEx(pipe.0, Some(&ov));
                                        }
                                        false
                                    }
                                }
                                Err(_) => false,
                            };

                            if stopped.load(Ordering::Relaxed) || !connected {
                                continue;
                            }

                            let Ok(write_event) = create_manual_event() else {
                                continue;
                            };
                            let pipe = Arc::new(pipe);
                            let conn = Arc::new(Connection {
                                session: Session::new(),
                                pipe: pipe.clone(),
                                write_event: Mutex::new(write_event),
                                alive: AtomicBool::new(true),
                            });
                            connections.lock().unwrap().push(conn.clone());
                            let host = host.clone();
                            let connections = connections.clone();
                            let _ = thread::Builder::new()
                                .name("kpz-browser-conn".into())
                                .spawn(move || {
                                    serve_connection(pipe, conn.clone(), host);
                                    conn.close();
                                    connections
                                        .lock()
                                        .unwrap()
                                        .retain(|c| !Arc::ptr_eq(c, &conn));
                                });
                        }
                    })?;
            }

            Ok(Self {
                path,
                stopped,
                stop_event,
                connections,
            })
        }

        pub fn path(&self) -> &Path {
            &self.path
        }

        pub fn connection_count(&self) -> usize {
            self.connections
                .lock()
                .unwrap()
                .iter()
                .filter(|c| c.alive.load(Ordering::Relaxed))
                .count()
        }

        /// Send an unsolicited plain message (e.g. `database-locked`) to every connection.
        pub fn broadcast(&self, msg: &Value) {
            let conns: Vec<Arc<Connection>> = self.connections.lock().unwrap().clone();
            for c in conns {
                c.send(msg);
            }
        }

        pub fn stop(&self) {
            if self.stopped.swap(true, Ordering::SeqCst) {
                return;
            }
            unsafe {
                let _ = SetEvent(self.stop_event.0);
            }
            for c in self.connections.lock().unwrap().drain(..) {
                c.close();
            }
        }
    }

    impl Drop for BrowserServer {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn serve_connection(pipe: Arc<OwnedHandle>, conn: Arc<Connection>, host: Arc<dyn BrowserHost>) {
        let Ok(read_event) = create_manual_event() else {
            return;
        };
        while let Ok(Some(body)) = pipe_read_frame(pipe.0, read_event.0) {
            let msg: Value = match serde_json::from_slice(&body) {
                Ok(v) => v,
                Err(_) => {
                    conn.send(&error_reply("", ErrorCode::EmptyMessageReceived));
                    continue;
                }
            };
            if Session::is_inline(&msg) {
                if let Some(reply) = conn.session.handle(&msg, host.as_ref()) {
                    conn.send(&reply);
                }
                continue;
            }
            let conn = conn.clone();
            let host = host.clone();
            let _ = thread::Builder::new()
                .name("kpz-browser-req".into())
                .spawn(move || {
                    if let Some(reply) = conn.session.handle(&msg, host.as_ref())
                        && conn.alive.load(Ordering::Relaxed)
                    {
                        conn.send(&reply);
                    }
                });
        }
    }
}

#[cfg(windows)]
pub use windows_server::BrowserServer;

#[cfg(test)]
mod tests {
    use super::super::crypto::{KeyPair, random_nonce};
    use super::*;

    /// Minimal stand-in for the KeePassXC-Browser extension's crypto side.
    struct FakeExtension {
        keys: KeyPair,
        sbox: Option<SessionBox>,
        client_id: String,
    }

    impl FakeExtension {
        fn new() -> Self {
            Self {
                keys: KeyPair::generate(),
                sbox: None,
                client_id: random_nonce(),
            }
        }

        fn handshake(&mut self, s: &Session, host: &dyn BrowserHost) {
            let nonce = random_nonce();
            let reply = s
                .handle(
                    &json!({"action":"change-public-keys","publicKey":self.keys.public_b64(),
                            "nonce":nonce,"clientID":self.client_id}),
                    host,
                )
                .unwrap();
            assert_eq!(reply["success"], "true");
            assert_eq!(reply["nonce"], increment_nonce(&nonce).unwrap());
            self.sbox = self.keys.session_with(reply["publicKey"].as_str().unwrap());
        }

        fn request(&self, s: &Session, host: &dyn BrowserHost, inner: Value) -> Value {
            let action = inner["action"].as_str().unwrap().to_string();
            let nonce = random_nonce();
            let sbox = self.sbox.as_ref().unwrap();
            let message = sbox
                .encrypt(serde_json::to_vec(&inner).unwrap().as_slice(), &nonce)
                .unwrap();
            let reply = s
                .handle(
                    &json!({"action":action,"message":message,"nonce":nonce,"clientID":self.client_id}),
                    host,
                )
                .unwrap();
            // Errors too: the extension matches every reply to its request by nonce.
            let inc = increment_nonce(&nonce).unwrap();
            assert_eq!(reply["nonce"], inc);
            if reply.get("errorCode").is_some() {
                return reply;
            }
            let plain = sbox
                .decrypt(reply["message"].as_str().unwrap(), &inc)
                .unwrap();
            let parsed: Value = serde_json::from_slice(&plain).unwrap();
            assert_eq!(parsed["nonce"], inc);
            assert_eq!(parsed["success"], "true");
            parsed
        }
    }

    struct MockHost {
        unlocked: bool,
        stored: Mutex<Vec<(String, String)>>,
        calls: Mutex<Vec<HostRequest>>,
    }

    impl BrowserHost for MockHost {
        fn call(&self, request: HostRequest, _ctx: &CallContext) -> HostResult {
            if !matches!(request, HostRequest::DatabaseHash) {
                self.calls.lock().unwrap().push(request.clone());
            }
            if !self.unlocked {
                return Err(ErrorCode::DatabaseNotOpened);
            }
            match request {
                HostRequest::DatabaseHash => Ok(HostReply::Hash("abc123".into())),
                HostRequest::Associate { id_key } => {
                    self.stored.lock().unwrap().push(("ext".into(), id_key));
                    Ok(HostReply::Associated { id: "ext".into() })
                }
                HostRequest::TestAssociate { id, key } => {
                    if self.stored.lock().unwrap().contains(&(id, key)) {
                        Ok(HostReply::Ok)
                    } else {
                        Err(ErrorCode::AssociationFailed)
                    }
                }
                HostRequest::GetLogins { .. } => Ok(HostReply::Logins(vec![
                    json!({"login":"alice","password":"pw","name":"GitHub","uuid":"00"}),
                ])),
                HostRequest::KpzGetIcons { icon_ids, .. } => {
                    Ok(HostReply::Json(json!({"requested": icon_ids})))
                }
                HostRequest::GeneratePassword => Ok(HostReply::Password("gen-pw".into())),
                HostRequest::PasskeyGet { origin, keys, .. } => {
                    assert_eq!(origin, "https://x.test");
                    assert_eq!(keys.len(), 1);
                    Ok(HostReply::Passkey(json!({"errorCode": 15})))
                }
                _ => Ok(HostReply::Ok),
            }
        }
    }

    fn host(unlocked: bool) -> MockHost {
        MockHost {
            unlocked,
            stored: Mutex::default(),
            calls: Mutex::default(),
        }
    }

    #[test]
    fn full_protocol_flow() {
        let h = host(true);
        let s = Session::new();
        let mut ext = FakeExtension::new();

        // Encrypted action before key exchange
        let early = s
            .handle(
                &json!({"action":"get-databasehash","message":"x","nonce":"y"}),
                &h,
            )
            .unwrap();
        assert_eq!(early["errorCode"], "3");

        ext.handshake(&s, &h);
        let r = ext.request(&s, &h, json!({"action":"get-databasehash"}));
        assert_eq!(r["hash"], "abc123");
        assert_eq!(r["version"], COMPAT_VERSION);

        // get-logins before association is refused
        let r = ext.request(
            &s,
            &h,
            json!({"action":"get-logins","url":"https://x.test/"}),
        );
        assert_eq!(r["errorCode"], "8");

        // associate must carry the session public key
        let r = ext.request(
            &s,
            &h,
            json!({"action":"associate","key":"wrong","idKey":"ID"}),
        );
        assert_eq!(r["errorCode"], "8");
        let r = ext.request(
            &s,
            &h,
            json!({"action":"associate","key":ext.keys.public_b64(),"idKey":"IDKEY"}),
        );
        assert_eq!(r["id"], "ext");
        assert_eq!(r["hash"], "abc123");

        let r = ext.request(
            &s,
            &h,
            json!({"action":"test-associate","id":"ext","key":"IDKEY"}),
        );
        assert_eq!(r["id"], "ext");
        let r = ext.request(
            &s,
            &h,
            json!({"action":"test-associate","id":"ext","key":"BAD"}),
        );
        assert_eq!(r["errorCode"], "8");

        let r = ext.request(
            &s,
            &h,
            json!({"action":"get-logins","url":"https://x.test/","id":"ext",
                   "keys":[{"id":"ext","key":"IDKEY"}]}),
        );
        assert_eq!(r["count"], 1);
        assert_eq!(r["entries"][0]["login"], "alice");
        assert_eq!(r["id"], "ext");

        let r = ext.request(
            &s,
            &h,
            json!({"action":"kpz-get-icons","siteUrl":"https://github.com/login"}),
        );
        assert_eq!(r["siteIconId"], "github");
        assert_eq!(r["requested"], json!(["github"]));

        let r = ext.request(&s, &h, json!({"action":"generate-password"}));
        assert_eq!(r["password"], "gen-pw");

        let r = ext.request(
            &s,
            &h,
            json!({"action":"set-login","url":"https://x.test/",
                                            "login":"{REF:U@I:1}","password":"p"}),
        );
        assert_eq!(r["errorCode"], "34");
        let r = ext.request(
            &s,
            &h,
            json!({"action":"set-login","url":"https://x.test/",
                                            "login":"a","password":"p","uuid":"nope"}),
        );
        assert_eq!(r["errorCode"], "18");

        let r = ext.request(
            &s,
            &h,
            json!({"action":"passkeys-get","publicKey":{"challenge":"x"},"origin":"https://x.test",
                   "keys":[{"id":"ext","key":"IDKEY"}]}),
        );
        assert_eq!(r["response"]["errorCode"], 15);
        let r = ext.request(&s, &h, json!({"action":"bogus"}));
        assert_eq!(r["errorCode"], "12");

        let calls = h.calls.lock().unwrap();
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, HostRequest::GetLogins { keys, .. }
            if keys == &vec![("ext".to_string(), "IDKEY".to_string())]))
        );
    }

    #[test]
    fn locked_database_and_bad_ciphertext() {
        let h = host(false);
        let s = Session::new();
        let mut ext = FakeExtension::new();
        ext.handshake(&s, &h);
        let r = ext.request(&s, &h, json!({"action":"get-databasehash"}));
        assert_eq!(r["errorCode"], "1");
        assert_eq!(r["action"], "get-databasehash");

        let h = host(true);
        let nonce = random_nonce();
        let r = s
            .handle(
                &json!({"action":"get-databasehash","message":"AAAA","nonce":nonce}),
                &h,
            )
            .unwrap();
        assert_eq!(r["errorCode"], "4");
        assert_eq!(r["nonce"], increment_nonce(&nonce).unwrap());
    }

    #[test]
    fn hello_sets_client_name() {
        let s = Session::new();
        assert!(
            s.handle(
                &json!({"action":ACTION_PROXY_HELLO,"browser":"Chromium"}),
                &host(true)
            )
            .is_none()
        );
        assert_eq!(s.client().browser, "Chromium");
    }

    #[test]
    fn hello_identifies_extension_once() {
        let s = Session::new();
        s.handle(
            &json!({
                "action": ACTION_PROXY_HELLO,
                "browser": "Firefox",
                "extension": "keepassz-browser@keepassz.org",
            }),
            &host(true),
        );
        assert!(s.client().is_keepassz_extension());
        // A second hello can only come from the extension itself: ignored.
        s.handle(
            &json!({
                "action": ACTION_PROXY_HELLO,
                "browser": "Spoofed",
                "extension": "keepassxc-browser@keepassxc.org",
            }),
            &host(true),
        );
        assert_eq!(s.client().browser, "Firefox");
        assert!(s.client().is_keepassz_extension());
    }

    #[cfg(unix)]
    #[test]
    fn socket_roundtrip_and_broadcast() {
        use std::os::unix::net::UnixStream;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kpz.sock");
        let server = BrowserServer::start(&path, Arc::new(host(true))).unwrap();
        // A second instance must not steal the socket
        assert!(BrowserServer::start(&path, Arc::new(host(true))).is_err());

        let mut c = UnixStream::connect(&path).unwrap();
        let ext = KeyPair::generate();
        let nonce = random_nonce();
        let req = json!({"action":"change-public-keys","publicKey":ext.public_b64(),"nonce":nonce,"clientID":"c"});
        write_frame(&mut c, &serde_json::to_vec(&req).unwrap()).unwrap();
        let reply: Value = serde_json::from_slice(&read_frame(&mut c).unwrap().unwrap()).unwrap();
        assert_eq!(reply["action"], "change-public-keys");

        // Wait until the connection is registered, then broadcast
        for _ in 0..50 {
            if server.connection_count() == 1 {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        server.broadcast(&json!({"action":"database-locked"}));
        let b: Value = serde_json::from_slice(&read_frame(&mut c).unwrap().unwrap()).unwrap();
        assert_eq!(b["action"], "database-locked");

        server.stop();
        assert!(!path.exists());
        assert!(read_frame(&mut c).unwrap().is_none());
    }

    #[test]
    fn explicit_actions_and_passkeys_set_trigger_unlock() {
        struct RecordingHost {
            triggers: Mutex<Vec<bool>>,
        }
        impl BrowserHost for RecordingHost {
            fn call(&self, _request: HostRequest, ctx: &CallContext) -> HostResult {
                self.triggers.lock().unwrap().push(ctx.trigger_unlock);
                Err(ErrorCode::DatabaseNotOpened)
            }
        }

        let host = RecordingHost {
            triggers: Mutex::new(Vec::new()),
        };
        let session = Session::new();
        let mut client = FakeExtension::new();
        client.handshake(&session, &host);

        let send = |action: &str, trigger_flag: Option<&str>| {
            let nonce = random_nonce();
            let sbox = client.sbox.as_ref().unwrap();
            let message = sbox
                .encrypt(
                    serde_json::to_vec(&json!({"action": action}))
                        .unwrap()
                        .as_slice(),
                    &nonce,
                )
                .unwrap();
            let mut req = json!({
                "action": action,
                "message": message,
                "nonce": nonce,
                "clientID": client.client_id,
            });
            if let Some(flag) = trigger_flag {
                req["triggerUnlock"] = json!(flag);
            }
            let reply = session.handle(&req, &host).unwrap();
            assert_eq!(reply["errorCode"], "1");
        };

        // Background poll without triggerUnlock must stay silent.
        send("get-databasehash", None);
        send("get-logins", Some("false"));
        // Explicit triggerUnlock flag, associate, and passkey actions all trigger unlock.
        send("get-databasehash", Some("true"));
        send("associate", None);
        send("passkeys-get", None);
        send("passkeys-register", None);

        assert_eq!(
            *host.triggers.lock().unwrap(),
            vec![false, false, true, true, true, true]
        );
    }

    #[cfg(windows)]
    #[test]
    fn named_pipe_roundtrip_and_broadcast() {
        use std::fs::OpenOptions;
        let pipe = PathBuf::from(format!(r"\\.\pipe\keepassz-test-{}", Uuid::new_v4()));
        let server = BrowserServer::start(&pipe, Arc::new(host(true))).unwrap();
        // A second instance must not steal the pipe
        let second = BrowserServer::start(&pipe, Arc::new(host(true)));
        assert!(second.is_err());
        assert_eq!(second.err().unwrap().kind(), io::ErrorKind::AddrInUse);

        let mut c = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&pipe)
            .unwrap();
        let ext = KeyPair::generate();
        let nonce = random_nonce();
        let req = json!({"action":"change-public-keys","publicKey":ext.public_b64(),"nonce":nonce,"clientID":"c"});
        write_frame(&mut c, &serde_json::to_vec(&req).unwrap()).unwrap();
        let reply: Value = serde_json::from_slice(&read_frame(&mut c).unwrap().unwrap()).unwrap();
        assert_eq!(reply["action"], "change-public-keys");

        for _ in 0..50 {
            if server.connection_count() == 1 {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(server.connection_count(), 1);
        server.broadcast(&json!({"action":"database-locked"}));
        let b: Value = serde_json::from_slice(&read_frame(&mut c).unwrap().unwrap()).unwrap();
        assert_eq!(b["action"], "database-locked");

        server.stop();
        // After server stops, reading returns EOF (or broken pipe mapped to error/None)
        let after = read_frame(&mut c);
        assert!(matches!(after, Ok(None) | Err(_)));
    }
}
