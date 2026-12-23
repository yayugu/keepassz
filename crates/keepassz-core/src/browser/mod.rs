//! Browser integration: the desktop side of the KeePassZ browser extension protocol.
//!
//! ```text
//! KeePassZ Browser ⇄ (native messaging stdio) ⇄ keepassz-proxy ⇄ (IPC socket) ⇄ BrowserServer
//!                                                                          ⇣ BrowserHost
//!                                                                    KeePassZ GUI + Vault
//! ```
//!
//! - [`crypto`]: NaCl `crypto_box` session encryption and nonce handling.
//! - [`protocol`]: error codes and plain message shapes.
//! - [`server`]: socket listener, per-connection protocol [`server::Session`].
//! - [`matching`]: URL matching and result ordering.
//! - [`install`]: native messaging manifest installation (`org.keepassz.keepassz_browser`).
//! - `vault_ext`: `Vault::browser_*` operations (associations, logins, access decisions).

pub mod card;
pub mod crypto;
pub mod install;
pub mod matching;
pub mod protocol;
pub mod server;
mod vault_ext;

pub use install::{BrowserSlot, BrowserSlotState, EnsureOutcome, ManifestStatus, SupportedBrowser};
pub use protocol::{
    COMPAT_VERSION, ErrorCode, KPZ_FEATURES, KPZ_NATIVE_HOST_NAME, KPZ_PROTOCOL_VERSION,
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
