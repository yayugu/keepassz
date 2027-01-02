pub mod card;
pub mod crypto;
pub mod install;
pub mod matching;
pub mod protocol;
pub mod server;
mod vault_ext;

pub use install::SupportedBrowser;
pub use protocol::{ErrorCode, KPZ_FEATURES, KPZ_NATIVE_HOST_NAME, KPZ_PROTOCOL_VERSION};
#[cfg(any(unix, windows))]
pub use server::BrowserServer;
pub use server::{
    BrowserHost, CallContext, ClientInfo, HostReply, HostRequest, HostResult, socket_path,
};
pub use vault_ext::{
    BrowserAssociation, BrowserPasskeyOutcome, LoginCandidate, LoginQuery, LoginSearch,
    PasskeyAccount, PasskeyPlan,
};
