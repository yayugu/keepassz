pub mod dropbox;
pub mod engine;
pub mod gdrive;
pub mod local;
pub mod oauth;
pub mod sftp;
pub mod webdav;

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::VaultError;

pub use dropbox::DropboxBackend;
pub use engine::{SyncOutcome, SyncResult, create_rotating_backup, sha256_hex, sync_vault};
pub use gdrive::GoogleDriveBackend;
pub use local::LocalFolderBackend;
pub use oauth::{
    DROPBOX_REDIRECT_URI, GOOGLE_REDIRECT_URI, OAuthTokens, PkcePair, RemoteVaultFile,
    default_dropbox_app_key, default_google_client_id, default_google_client_secret,
    run_dropbox_oauth, run_google_oauth,
};
pub use sftp::SftpBackend;
pub use webdav::WebDavBackend;

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("remote file changed concurrently (conflict)")]
    Conflict,

    #[error("authentication failed: {0}")]
    AuthFailed(String),

    #[error("remote file not found")]
    NotFound,

    #[error("network error: {0}")]
    Network(String),

    #[error("protocol error: {0}")]
    Protocol(String),

    #[error("invalid sync configuration: {0}")]
    InvalidConfig(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("vault error: {0}")]
    Vault(#[from] VaultError),
}

pub type SyncResultVal<T> = std::result::Result<T, SyncError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMeta {
    pub revision: String,
    pub size: Option<u64>,
    pub modified: Option<String>,
}

/// Uniform synchronous remote storage backend (executed on background threads).
pub trait SyncBackend: Send + Sync {
    fn kind_label(&self) -> &'static str;

    /// Fetch remote file metadata (`Ok(None)` when the remote file does not exist yet).
    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>>;

    /// Download raw encrypted `.kdbx` bytes from the remote location.
    fn download(&self) -> SyncResultVal<Vec<u8>>;

    /// Upload encrypted `.kdbx` bytes. When `expected_rev` is `Some`, backends that support
    /// conditional writes return `SyncError::Conflict` if the remote revision no longer matches.
    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta>;

    /// If an OAuth access token was refreshed during this sync session, return the fresh token
    /// so callers can persist it in configuration.
    fn refreshed_access_token(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncBackendKind {
    LocalFolder,
    WebDav,
    Sftp,
    Dropbox,
    GoogleDrive,
}

impl SyncBackendKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::LocalFolder => "Local Folder",
            Self::WebDav => "WebDAV",
            Self::Sftp => "SFTP",
            Self::Dropbox => "Dropbox",
            Self::GoogleDrive => "Google Drive",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncBackendConfig {
    LocalFolder {
        remote_path: PathBuf,
    },
    WebDav {
        url: String,
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
    },
    Sftp {
        host: String,
        #[serde(default = "default_sftp_port")]
        port: u16,
        username: String,
        remote_path: String,
        #[serde(default)]
        password: String,
        #[serde(default)]
        private_key_path: String,
        #[serde(default)]
        passphrase: String,
    },
    Dropbox {
        remote_path: String,
        access_token: String,
        #[serde(default)]
        refresh_token: String,
        #[serde(default)]
        app_key: String,
        #[serde(default)]
        account_label: String,
    },
    GoogleDrive {
        file_name: String,
        #[serde(default)]
        file_id: String,
        access_token: String,
        #[serde(default)]
        refresh_token: String,
        #[serde(default)]
        client_id: String,
        #[serde(default)]
        client_secret: String,
        #[serde(default)]
        account_label: String,
    },
}

fn default_sftp_port() -> u16 {
    22
}

impl SyncBackendConfig {
    pub fn kind(&self) -> SyncBackendKind {
        match self {
            Self::LocalFolder { .. } => SyncBackendKind::LocalFolder,
            Self::WebDav { .. } => SyncBackendKind::WebDav,
            Self::Sftp { .. } => SyncBackendKind::Sftp,
            Self::Dropbox { .. } => SyncBackendKind::Dropbox,
            Self::GoogleDrive { .. } => SyncBackendKind::GoogleDrive,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncState {
    #[serde(default)]
    pub last_local_sha256: Option<String>,
    #[serde(default)]
    pub last_remote_rev: Option<String>,
    #[serde(default)]
    pub last_synced_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub last_summary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncProfile {
    pub backend: SyncBackendConfig,
    #[serde(default = "default_auto_sync")]
    pub auto_sync: bool,
    #[serde(default)]
    pub state: SyncState,
}

fn default_auto_sync() -> bool {
    true
}

pub fn build_backend(config: &SyncBackendConfig) -> SyncResultVal<Box<dyn SyncBackend>> {
    match config {
        SyncBackendConfig::LocalFolder { remote_path } => {
            if remote_path.as_os_str().is_empty() {
                return Err(SyncError::InvalidConfig(
                    "Remote file path is required".into(),
                ));
            }
            Ok(Box::new(LocalFolderBackend::new(remote_path.clone())))
        }
        SyncBackendConfig::WebDav {
            url,
            username,
            password,
        } => Ok(Box::new(WebDavBackend::new(url, username, password)?)),
        SyncBackendConfig::Sftp {
            host,
            port,
            username,
            remote_path,
            password,
            private_key_path,
            passphrase,
        } => Ok(Box::new(SftpBackend::new(
            host,
            *port,
            username,
            remote_path,
            password,
            private_key_path,
            passphrase,
        )?)),
        SyncBackendConfig::Dropbox {
            remote_path,
            access_token,
            refresh_token,
            app_key,
            ..
        } => Ok(Box::new(DropboxBackend::new(
            remote_path,
            access_token,
            refresh_token,
            app_key,
        )?)),
        SyncBackendConfig::GoogleDrive {
            file_name,
            file_id,
            access_token,
            refresh_token,
            client_id,
            client_secret,
            ..
        } => Ok(Box::new(GoogleDriveBackend::new(
            file_name,
            file_id,
            access_token,
            refresh_token,
            client_id,
            client_secret,
        )?)),
    }
}
