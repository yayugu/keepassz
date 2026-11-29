pub mod browser;
pub mod config;
pub mod error;
pub mod passkey;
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
    DROPBOX_REDIRECT_URI, DropboxBackend, GOOGLE_REDIRECT_URI, GoogleDriveBackend,
    LocalFolderBackend, OAuthTokens, PkcePair, RemoteMeta, RemoteVaultFile, SftpBackend,
    SyncBackend, SyncBackendConfig, SyncBackendKind, SyncError, SyncOutcome, SyncProfile,
    SyncResult, SyncState, WebDavBackend, build_backend, default_dropbox_app_key,
    default_google_client_id, default_google_client_secret, run_dropbox_oauth, run_google_oauth,
    sync_vault,
};
pub use vault::{
    CustomField, EntryDetail, EntryDraft, EntrySummary, FAVORITE_TAG, GroupSummary,
    PasskeySummary, SaveReport, SidebarFilter, SidebarSnapshot, SortDirection, SortField,
    SortSpec, TagSummary, TotpSnapshot, Vault, normalize_totp_uri,
};
