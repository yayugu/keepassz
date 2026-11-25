pub mod config;
pub mod error;
pub mod password;
pub mod sync;
pub mod vault;

pub use config::AppConfig;
pub use error::{Result, VaultError};
pub use password::{
    PassphraseOptions, PasswordOptions, PasswordStrength, estimate_strength, generate_passphrase,
    generate_password,
};
pub use sync::{
    DropboxBackend, GoogleDriveBackend, LocalFolderBackend, RemoteMeta, SftpBackend, SyncBackend,
    SyncBackendConfig, SyncBackendKind, SyncError, SyncOutcome, SyncProfile, SyncResult, SyncState,
    WebDavBackend, build_backend, sync_vault,
};
pub use vault::{
    EntryDetail, EntryDraft, EntrySummary, FAVORITE_TAG, GroupSummary, SidebarFilter, SortOrder,
    TagSummary, TotpSnapshot, Vault, normalize_totp_uri,
};
