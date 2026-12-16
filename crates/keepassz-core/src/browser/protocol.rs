//! KeePassXC-Browser protocol constants and plain (unencrypted) message builders.
//! Reference: keepassxc-browser `keepassxc-protocol.md` and KeePassXC `BrowserAction.cpp`.

use serde_json::{Map, Value, json};

/// KeePassXC version we report. The extension gates features on it (`2.6.1` new TOTP,
/// `2.7.0` password generator & favicon, `2.7.10` passkey default group). Passkeys stay
/// opt-in inside the extension and we answer them with a cancellation.
pub const COMPAT_VERSION: &str = "2.7.10";

/// Native messaging host name for KeePassXC-Browser compatibility.
pub const NATIVE_HOST_NAME: &str = "org.keepassxc.keepassxc_browser";

/// Dedicated native messaging host name for KeePassZ's own browser extension
/// (coexists cleanly with KeePassXC without replacing its manifest).
pub const KPZ_NATIVE_HOST_NAME: &str = "org.keepassz.keepassz_browser";

/// Protocol version for KeePassZ-specific (`kpz-*`) browser extension commands.
pub const KPZ_PROTOCOL_VERSION: u32 = 1;

/// `kpz-capabilities` feature flags the desktop app supports.
pub const KPZ_FEATURES: &[&str] = &[
    "search-entries",
    "get-entry",
    "save-entry",
    "get-icons",
    "request-unlock",
    "open-entry",
    "passkey-attach",
    "passkey-conditional",
    "add-url",
    "identity-suggestions",
    "cards",
    "http-auth",
];

/// Extension IDs allowed to talk to the KeePassXC-compatible native host.
pub const CHROME_EXTENSION_ORIGINS: [&str; 2] = [
    "chrome-extension://pdffhmdngciaglkoonimfcmckehcpafo/",
    "chrome-extension://oboonakemofpalcgghocfoadofidjkkk/",
];
pub const FIREFOX_EXTENSION_ID: &str = "keepassxc-browser@keepassxc.org";

/// Extension IDs allowed to talk to KeePassZ's dedicated native host (`org.keepassz.keepassz_browser`).
pub const KPZ_CHROME_EXTENSION_ORIGINS: [&str; 1] =
    ["chrome-extension://jmnmnjdnpnpckjmgepijpgffkobghkkc/"];
pub const KPZ_FIREFOX_EXTENSION_ID: &str = "keepassz-browser@keepassz.org";

/// Which extension a connection comes from, judged by the caller the browser passed to the
/// native host (Chromium: the `chrome-extension://<id>/` origin; Firefox: the add-on id).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExtensionKind {
    /// Old proxy, a direct socket client, or an extension id we don't know.
    #[default]
    Unknown,
    KeePassZ,
    KeePassXcBrowser,
}

impl ExtensionKind {
    pub fn from_caller(caller: &str) -> Self {
        let caller = caller.trim();
        if caller.is_empty() {
            return Self::Unknown;
        }
        if caller == KPZ_FIREFOX_EXTENSION_ID || KPZ_CHROME_EXTENSION_ORIGINS.contains(&caller) {
            Self::KeePassZ
        } else if caller == FIREFOX_EXTENSION_ID || CHROME_EXTENSION_ORIGINS.contains(&caller) {
            Self::KeePassXcBrowser
        } else {
            Self::Unknown
        }
    }

    /// Product name shown to the user (not localized).
    pub fn display_name(self) -> Option<&'static str> {
        match self {
            Self::KeePassZ => Some("KeePassZ Browser"),
            Self::KeePassXcBrowser => Some("KeePassXC-Browser"),
            Self::Unknown => None,
        }
    }
}

/// Unsolicited broadcast actions.
pub const ACTION_DATABASE_LOCKED: &str = "database-locked";
pub const ACTION_DATABASE_UNLOCKED: &str = "database-unlocked";

/// First frame `keepassz-proxy` sends after connecting; never forwarded from the browser.
pub const ACTION_PROXY_HELLO: &str = "keepassz-proxy-hello";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ErrorCode {
    UnknownError = 0,
    DatabaseNotOpened = 1,
    DatabaseHashNotReceived = 2,
    ClientPublicKeyNotReceived = 3,
    CannotDecryptMessage = 4,
    TimeoutOrNotConnected = 5,
    ActionCancelledOrDenied = 6,
    CannotEncryptMessage = 7,
    AssociationFailed = 8,
    KeyChangeFailed = 9,
    EncryptionKeyUnrecognized = 10,
    NoSavedDatabasesFound = 11,
    IncorrectAction = 12,
    EmptyMessageReceived = 13,
    NoUrlProvided = 14,
    NoLoginsFound = 15,
    NoGroupsFound = 16,
    CannotCreateNewGroup = 17,
    NoValidUuidProvided = 18,
    AccessToAllEntriesDenied = 19,
    PasskeysRequestCanceled = 22,
    CannotUseReferences = 34,
}

impl ErrorCode {
    pub fn message(self) -> &'static str {
        match self {
            ErrorCode::UnknownError => "Unknown error",
            ErrorCode::DatabaseNotOpened => "Database not opened",
            ErrorCode::DatabaseHashNotReceived => "Database hash not available",
            ErrorCode::ClientPublicKeyNotReceived => "Client public key not received",
            ErrorCode::CannotDecryptMessage => "Cannot decrypt message",
            ErrorCode::TimeoutOrNotConnected => "Timeout or not connected to KeePassZ",
            ErrorCode::ActionCancelledOrDenied => "Action cancelled or denied",
            ErrorCode::CannotEncryptMessage => "Message encryption failed.",
            ErrorCode::AssociationFailed => "KeePassZ association failed, try again",
            ErrorCode::KeyChangeFailed => "Key change was not successful",
            ErrorCode::EncryptionKeyUnrecognized => "Encryption key is not recognized",
            ErrorCode::NoSavedDatabasesFound => "No saved databases found",
            ErrorCode::IncorrectAction => "Incorrect action",
            ErrorCode::EmptyMessageReceived => "Empty message received",
            ErrorCode::NoUrlProvided => "No URL provided",
            ErrorCode::NoLoginsFound => "No logins found",
            ErrorCode::NoGroupsFound => "No groups found",
            ErrorCode::CannotCreateNewGroup => "Cannot create new group",
            ErrorCode::NoValidUuidProvided => "No valid UUID provided",
            ErrorCode::AccessToAllEntriesDenied => "Access to all entries is denied",
            ErrorCode::PasskeysRequestCanceled => "Passkeys request canceled",
            ErrorCode::CannotUseReferences => "Username or password cannot contain references",
        }
    }
}

/// `{"action", "errorCode": "<n>", "error": "<msg>"}` — sent unencrypted, like KeePassXC.
pub fn error_reply(action: &str, code: ErrorCode) -> Value {
    json!({
        "action": action,
        "errorCode": (code as u8).to_string(),
        "error": code.message(),
    })
}

/// Plain broadcast such as `{"action":"database-locked"}`.
pub fn broadcast(action: &str) -> Value {
    json!({ "action": action })
}

/// Inner (to-be-encrypted) success payload: `{version, success: "true", nonce, ...params}`.
pub fn success_payload(nonce: &str, params: Map<String, Value>) -> Value {
    let mut msg = Map::new();
    msg.insert("version".into(), Value::String(COMPAT_VERSION.into()));
    msg.insert("success".into(), Value::String("true".into()));
    msg.insert("nonce".into(), Value::String(nonce.into()));
    for (k, v) in params {
        msg.insert(k, v);
    }
    Value::Object(msg)
}

/// KeePassXC rejects field references / placeholders sent by the browser.
pub fn contains_placeholder(s: &str) -> bool {
    let upper = s.to_ascii_uppercase();
    upper.contains("{REF:") || (s.starts_with('{') && s.ends_with('}') && s.len() > 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_reply_shape() {
        let v = error_reply("get-logins", ErrorCode::NoLoginsFound);
        assert_eq!(v["action"], "get-logins");
        assert_eq!(v["errorCode"], "15");
        assert_eq!(v["error"], "No logins found");
    }

    #[test]
    fn extension_kind_from_caller() {
        use ExtensionKind::*;
        assert_eq!(
            ExtensionKind::from_caller("keepassz-browser@keepassz.org"),
            KeePassZ
        );
        assert_eq!(
            ExtensionKind::from_caller("chrome-extension://jmnmnjdnpnpckjmgepijpgffkobghkkc/"),
            KeePassZ
        );
        assert_eq!(
            ExtensionKind::from_caller("keepassxc-browser@keepassxc.org"),
            KeePassXcBrowser
        );
        assert_eq!(
            ExtensionKind::from_caller("chrome-extension://oboonakemofpalcgghocfoadofidjkkk/"),
            KeePassXcBrowser
        );
        assert_eq!(
            ExtensionKind::from_caller("chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/"),
            Unknown
        );
        assert_eq!(ExtensionKind::from_caller(""), Unknown);
    }

    #[test]
    fn placeholders() {
        assert!(contains_placeholder("{REF:P@I:1234}"));
        assert!(contains_placeholder("{USERNAME}"));
        assert!(!contains_placeholder("hunter2"));
        assert!(!contains_placeholder("{"));
    }
}
