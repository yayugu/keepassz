use serde_json::{Map, Value, json};

pub const KPZ_NATIVE_HOST_NAME: &str = "org.keepassz.keepassz_browser";

pub const KPZ_PROTOCOL_VERSION: u32 = 1;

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

const CHROME_WEB_STORE_ORIGIN: &str = "chrome-extension://lmadjbefhiocnmhpcjaboejkcdjcfmmh/";
const CHROME_DEV_ORIGIN: &str = "chrome-extension://jmnmnjdnpnpckjmgepijpgffkobghkkc/";

pub const KPZ_CHROME_EXTENSION_ORIGINS: [&str; 2] = [CHROME_WEB_STORE_ORIGIN, CHROME_DEV_ORIGIN];
pub const KPZ_FIREFOX_EXTENSION_ID: &str = "keepassz-browser@keepassz.org";

pub const ACTION_DATABASE_LOCKED: &str = "database-locked";
pub const ACTION_DATABASE_UNLOCKED: &str = "database-unlocked";

// Initial frame sent by keepassz-proxy on connect; never forwarded from the browser.
pub const ACTION_PROXY_HELLO: &str = "keepassz-proxy-hello";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ErrorCode {
    UnknownError = 0,
    DatabaseNotOpened = 1,
    DatabaseHashNotReceived = 2,
    ClientPublicKeyNotReceived = 3,
    CannotDecryptMessage = 4,
    ActionCancelledOrDenied = 6,
    CannotEncryptMessage = 7,
    AssociationFailed = 8,
    IncorrectAction = 12,
    EmptyMessageReceived = 13,
    NoUrlProvided = 14,
    NoLoginsFound = 15,
    NoValidUuidProvided = 18,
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
            ErrorCode::ActionCancelledOrDenied => "Action cancelled or denied",
            ErrorCode::CannotEncryptMessage => "Message encryption failed.",
            ErrorCode::AssociationFailed => "KeePassZ association failed, try again",
            ErrorCode::IncorrectAction => "Incorrect action",
            ErrorCode::EmptyMessageReceived => "Empty message received",
            ErrorCode::NoUrlProvided => "No URL provided",
            ErrorCode::NoLoginsFound => "No logins found",
            ErrorCode::NoValidUuidProvided => "No valid UUID provided",
            ErrorCode::CannotUseReferences => "Username or password cannot contain references",
        }
    }
}

pub fn error_reply(action: &str, code: ErrorCode) -> Value {
    json!({
        "action": action,
        "errorCode": (code as u8).to_string(),
        "error": code.message(),
    })
}

pub fn broadcast(action: &str) -> Value {
    json!({ "action": action })
}

pub fn success_payload(nonce: &str, params: Map<String, Value>) -> Value {
    let mut msg = Map::new();
    msg.insert("success".into(), Value::String("true".into()));
    msg.insert("nonce".into(), Value::String(nonce.into()));
    for (k, v) in params {
        msg.insert(k, v);
    }
    Value::Object(msg)
}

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
    fn placeholders() {
        assert!(contains_placeholder("{REF:P@I:1234}"));
        assert!(contains_placeholder("{USERNAME}"));
        assert!(!contains_placeholder("hunter2"));
        assert!(!contains_placeholder("{"));
    }
}
