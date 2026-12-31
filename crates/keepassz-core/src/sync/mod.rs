pub mod detected;
pub mod dropbox;
pub mod engine;
pub mod gdrive;
pub mod oauth;
pub mod onedrive;
pub mod webdav;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::VaultError;

pub use detected::{DetectedSyncFolder, SyncedFolderProvider, detect_synced_folder};
pub use dropbox::DropboxBackend;
pub use engine::{SyncOutcome, SyncResult, create_rotating_backup, sha256_hex, sync_vault};
pub use gdrive::GoogleDriveBackend;
pub use oauth::{
    DROPBOX_REDIRECT_URI, GOOGLE_DRIVE_SCOPE, GOOGLE_REDIRECT_URI, OAuthTokens,
    ONEDRIVE_REDIRECT_URI, ONEDRIVE_SCOPES, PendingOAuth, PkcePair, RemoteBrowserItem,
    RemoteVaultFile, begin_dropbox_oauth, begin_google_oauth, begin_onedrive_oauth,
    default_dropbox_app_key, default_google_client_id, default_google_client_secret,
    default_onedrive_client_id, open_in_browser, run_dropbox_oauth, run_dropbox_oauth_cancellable,
    run_google_oauth, run_google_oauth_cancellable, run_onedrive_oauth,
    run_onedrive_oauth_cancellable,
};
pub use onedrive::OneDriveBackend;
pub use webdav::WebDavBackend;

/// Public sync guide URL opened from in-app help links.
pub const SYNC_GUIDE_URL: &str = "https://keepassz.yayugu.net/sync";

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("remote file changed concurrently (conflict)")]
    Conflict,

    #[error("authentication failed: {0}")]
    AuthFailed(String),

    #[error("cancelled")]
    Cancelled,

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

    /// If an OAuth refresh token was rotated during this sync session (e.g. OneDrive),
    /// return the new refresh token so callers can persist it in configuration.
    fn refreshed_refresh_token(&self) -> Option<String> {
        None
    }

    /// If the backend created or resolved a stable remote item ID (Google Drive / OneDrive),
    /// return it so callers can persist it in configuration.
    fn resolved_remote_id(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncBackendKind {
    Dropbox,
    GoogleDrive,
    OneDrive,
    WebDav,
}

impl SyncBackendKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dropbox => "Dropbox",
            Self::GoogleDrive => "Google Drive",
            Self::OneDrive => "OneDrive",
            Self::WebDav => "WebDAV",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SyncBackendConfig {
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
    OneDrive {
        remote_path: String,
        #[serde(default)]
        item_id: String,
        access_token: String,
        #[serde(default)]
        refresh_token: String,
        #[serde(default)]
        client_id: String,
        #[serde(default)]
        account_label: String,
    },
    WebDav {
        url: String,
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
    },
}

impl SyncBackendConfig {
    pub fn kind(&self) -> SyncBackendKind {
        match self {
            Self::Dropbox { .. } => SyncBackendKind::Dropbox,
            Self::GoogleDrive { .. } => SyncBackendKind::GoogleDrive,
            Self::OneDrive { .. } => SyncBackendKind::OneDrive,
            Self::WebDav { .. } => SyncBackendKind::WebDav,
        }
    }

    /// Human-readable remote target description (path, file name, or URL) for status displays.
    pub fn target_display(&self) -> String {
        match self {
            Self::Dropbox { remote_path, .. } => remote_path.clone(),
            Self::GoogleDrive {
                file_name, file_id, ..
            } => {
                if !file_name.is_empty() {
                    file_name.clone()
                } else {
                    file_id.clone()
                }
            }
            Self::OneDrive {
                remote_path,
                item_id,
                ..
            } => {
                if !remote_path.is_empty() {
                    remote_path.clone()
                } else {
                    item_id.clone()
                }
            }
            Self::WebDav { url, .. } => url.clone(),
        }
    }

    /// Connected account or username label when available.
    pub fn account_display(&self) -> Option<&str> {
        let s = match self {
            Self::Dropbox { account_label, .. }
            | Self::GoogleDrive { account_label, .. }
            | Self::OneDrive { account_label, .. } => account_label.as_str(),
            Self::WebDav { username, .. } => username.as_str(),
        };
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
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

/// Build a `ureq::Agent` configured with `rustls-platform-verifier` (OS trust store) and the
/// `ring` crypto provider (matching `gpui-kit`'s TLS stack so neither `webpki-roots` nor
/// `aws-lc-rs` is needed).
pub(crate) fn http_agent() -> ureq::Agent {
    static INIT_CRYPTO: std::sync::Once = std::sync::Once::new();
    INIT_CRYPTO.call_once(|| {
        // `rustls::crypto::ring::default_provider` is marked deprecated in rustls 0.23.48+ because
        // `ring` lacks post-quantum key exchange, but `gpui-kit` already pulls in `ring` and we
        // intentionally reuse it to avoid building `aws-lc-rs` alongside it.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let tls_config = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .tls_config(tls_config)
        .build();
    ureq::Agent::new_with_config(config)
}

pub fn build_backend(config: &SyncBackendConfig) -> SyncResultVal<Box<dyn SyncBackend>> {
    match config {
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
        SyncBackendConfig::OneDrive {
            remote_path,
            item_id,
            access_token,
            refresh_token,
            client_id,
            ..
        } => Ok(Box::new(OneDriveBackend::new(
            remote_path,
            item_id,
            access_token,
            refresh_token,
            client_id,
        )?)),
        SyncBackendConfig::WebDav {
            url,
            username,
            password,
        } => Ok(Box::new(WebDavBackend::new(url, username, password)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_agent_installs_default_crypto_provider() {
        let _a = http_agent();
        let _b = http_agent();
        assert!(rustls::crypto::CryptoProvider::get_default().is_some());
    }

    #[test]
    #[ignore = "requires network"]
    fn http_agent_verifies_live_https_with_platform_verifier() {
        let agent = http_agent();
        let resp = agent
            .head("https://example.com")
            .call()
            .expect("HTTPS request to example.com should succeed via platform-verifier");
        assert!(resp.status().is_success());

        // Also confirm invalid certificates are rejected.
        let err = agent
            .head("https://expired.badssl.com/")
            .call()
            .expect_err("expired certificate must be rejected by platform-verifier");
        let is_tls_error = matches!(err, ureq::Error::Tls(_))
            || matches!(
                &err,
                ureq::Error::Io(io)
                    if io.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()).is_some()
            );
        assert!(
            is_tls_error,
            "expected TLS error for expired cert, got: {err:?}"
        );
    }
}
