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

pub const SYNC_GUIDE_URL: &str = "https://keepassz.yayugu.net/sync";

#[derive(Debug, Error)]
pub enum SyncError {
    #[error("remote file changed concurrently (conflict)")]
    Conflict,

    #[error("Vault exceeds {0} MiB")]
    VaultTooLarge(u64),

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

pub trait SyncBackend: Send + Sync {
    fn kind_label(&self) -> &'static str;

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>>;

    fn download(&self) -> SyncResultVal<Vec<u8>>;

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta>;

    fn refreshed_access_token(&self) -> Option<String> {
        None
    }

    fn refreshed_refresh_token(&self) -> Option<String> {
        None
    }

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

const MAX_VAULT_MIB: u64 = 256;
const MAX_VAULT_BYTES: u64 = MAX_VAULT_MIB * 1024 * 1024;
const HTTP_IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

fn read_vault_body(body: &mut ureq::Body) -> SyncResultVal<Vec<u8>> {
    body.with_config()
        .limit(MAX_VAULT_BYTES)
        .read_to_vec()
        .map_err(|err| match err {
            ureq::Error::BodyExceedsLimit(_) => SyncError::VaultTooLarge(MAX_VAULT_MIB),
            _ => SyncError::Network(err.to_string()),
        })
}

pub(crate) fn http_agent() -> ureq::Agent {
    static INIT_CRYPTO: std::sync::Once = std::sync::Once::new();
    INIT_CRYPTO.call_once(|| {
        // Reuse gpui-kit's ring crypto provider to avoid pulling in aws-lc-rs alongside it.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let tls_config = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_resolve(Some(HTTP_IO_TIMEOUT))
        .timeout_connect(Some(HTTP_IO_TIMEOUT))
        .timeout_per_read(Some(HTTP_IO_TIMEOUT))
        .timeout_per_write(Some(HTTP_IO_TIMEOUT))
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
