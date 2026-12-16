//! KeePassXC-Browser integration: the desktop side of the browser extension protocol.
//!
//! ```text
//! KeePassXC-Browser ⇄ (native messaging stdio) ⇄ keepassz-proxy ⇄ (Unix socket) ⇄ BrowserServer
//!                                                                             ⇣ BrowserHost
//!                                                                       KeePassZ GUI + Vault
//! ```
//!
//! - [`crypto`]: NaCl `crypto_box` session encryption and nonce handling.
//! - [`protocol`]: error codes and plain message shapes.
//! - [`server`]: socket listener, per-connection protocol [`server::Session`].
//! - [`matching`]: KeePassXC-compatible URL matching and ordering.
//! - [`install`]: native messaging manifest installation per browser.
//! - `vault_ext`: `Vault::browser_*` operations (associations, logins, access decisions).

pub mod card;
pub mod crypto;
pub mod install;
pub mod matching;
pub mod protocol;
pub mod server;
mod vault_ext;

pub use install::{
    BrowserSlot, BrowserSlotState, ManifestStatus, ManifestSyncPolicy, SupportedBrowser,
};
pub use protocol::{
    COMPAT_VERSION, ErrorCode, ExtensionKind, KPZ_FEATURES, KPZ_NATIVE_HOST_NAME,
    KPZ_PROTOCOL_VERSION,
};
#[cfg(any(unix, windows))]
pub use server::BrowserServer;
pub use server::{
    BrowserHost, CallContext, ClientInfo, HostReply, HostRequest, HostResult, socket_path,
};
pub use vault_ext::{
    BrowserAssociation, BrowserPasskeyOutcome, LoginCandidate, LoginQuery, LoginSearch,
    LoginUpdateCheck, PasskeyAccount, PasskeyPlan,
};
