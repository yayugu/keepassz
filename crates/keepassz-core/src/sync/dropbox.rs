use std::sync::Mutex;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use crate::sync::{RemoteMeta, SyncBackend, SyncError, SyncResultVal};

const DEFAULT_API_BASE: &str = "https://api.dropboxapi.com";
const DEFAULT_CONTENT_BASE: &str = "https://content.dropboxapi.com";

/// Dropbox API v2 sync backend with revision-checked optimistic locking (`mode: update`)
/// and optional OAuth2 refresh token support.
pub struct DropboxBackend {
    remote_path: String,
    access_token: Mutex<SecretString>,
    refresh_token: SecretString,
    app_key: String,
    api_base: String,
    content_base: String,
    agent: ureq::Agent,
}

#[derive(Debug, Deserialize)]
struct DropboxMetadata {
    rev: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    server_modified: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DropboxTokenResp {
    access_token: String,
}

impl DropboxBackend {
    pub fn new(
        remote_path: &str,
        access_token: &str,
        refresh_token: &str,
        app_key: &str,
    ) -> SyncResultVal<Self> {
        Self::with_endpoints(
            remote_path,
            access_token,
            refresh_token,
            app_key,
            DEFAULT_API_BASE,
            DEFAULT_CONTENT_BASE,
        )
    }

    pub fn with_endpoints(
        remote_path: &str,
        access_token: &str,
        refresh_token: &str,
        app_key: &str,
        api_base: &str,
        content_base: &str,
    ) -> SyncResultVal<Self> {
        let mut path = remote_path.trim().to_string();
        if path.is_empty() {
            return Err(SyncError::InvalidConfig(
                "Dropbox remote path is required (e.g. /Apps/KeePassZ/Personal.kdbx)".into(),
            ));
        }
        if !path.starts_with('/') {
            path.insert(0, '/');
        }
        if access_token.trim().is_empty() && refresh_token.trim().is_empty() {
            return Err(SyncError::InvalidConfig(
                "Dropbox access token (or refresh token + app key) is required".into(),
            ));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Ok(Self {
            remote_path: path,
            access_token: Mutex::new(SecretString::from(access_token.trim().to_string())),
            refresh_token: SecretString::from(refresh_token.trim().to_string()),
            app_key: app_key.trim().to_string(),
            api_base: api_base.trim_end_matches('/').to_string(),
            content_base: content_base.trim_end_matches('/').to_string(),
            agent: ureq::Agent::new_with_config(config),
        })
    }

    fn current_token(&self) -> SyncResultVal<String> {
        let token = self
            .access_token
            .lock()
            .unwrap()
            .expose_secret()
            .to_string();
        if !token.is_empty() {
            return Ok(token);
        }
        self.refresh_access_token()
    }

    fn refresh_access_token(&self) -> SyncResultVal<String> {
        let rt = self.refresh_token.expose_secret();
        if rt.is_empty() || self.app_key.is_empty() {
            return Err(SyncError::AuthFailed(
                "Dropbox token expired; provide a fresh access token or refresh_token + app_key"
                    .into(),
            ));
        }
        let url = format!("{}/oauth2/token", self.api_base);
        let mut resp = self
            .agent
            .post(&url)
            .send_form([
                ("grant_type", "refresh_token"),
                ("refresh_token", rt),
                ("client_id", self.app_key.as_str()),
            ])
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            return Err(SyncError::AuthFailed(format!(
                "Dropbox token refresh failed (HTTP {status})"
            )));
        }
        let parsed: DropboxTokenResp = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;
        *self.access_token.lock().unwrap() = SecretString::from(parsed.access_token.clone());
        Ok(parsed.access_token)
    }
}

impl SyncBackend for DropboxBackend {
    fn kind_label(&self) -> &'static str {
        "Dropbox"
    }

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        let token = self.current_token()?;
        let url = format!("{}/2/files/get_metadata", self.api_base);
        let body = serde_json::json!({ "path": self.remote_path });
        let mut resp = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json")
            .send(body.to_string())
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        if status == 401 {
            return Err(SyncError::AuthFailed("Dropbox HTTP 401".into()));
        }
        if status == 409 {
            let text = resp.body_mut().read_to_string().unwrap_or_default();
            if text.contains("not_found") {
                return Ok(None);
            }
            return Err(SyncError::Protocol(format!("Dropbox metadata error: {text}")));
        }
        if !(200..=299).contains(&status) {
            return Err(SyncError::Protocol(format!(
                "Dropbox get_metadata failed (HTTP {status})"
            )));
        }
        let meta: DropboxMetadata = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;
        Ok(Some(RemoteMeta {
            revision: meta.rev,
            size: meta.size,
            modified: meta.server_modified,
        }))
    }

    fn download(&self) -> SyncResultVal<Vec<u8>> {
        let token = self.current_token()?;
        let url = format!("{}/2/files/download", self.content_base);
        let arg = serde_json::json!({ "path": self.remote_path }).to_string();
        let mut resp = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Dropbox-API-Arg", &arg)
            .send_empty()
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        match status {
            401 => Err(SyncError::AuthFailed("Dropbox HTTP 401".into())),
            409 => Err(SyncError::NotFound),
            200..=299 => resp
                .body_mut()
                .read_to_vec()
                .map_err(|e| SyncError::Network(e.to_string())),
            other => Err(SyncError::Protocol(format!(
                "Dropbox download failed (HTTP {other})"
            ))),
        }
    }

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        let token = self.current_token()?;
        let url = format!("{}/2/files/upload", self.content_base);
        let mode = match expected_rev {
            Some(rev) => serde_json::json!({ ".tag": "update", "update": rev }),
            None => serde_json::json!("overwrite"),
        };
        let arg = serde_json::json!({
            "path": self.remote_path,
            "mode": mode,
            "autorename": false,
            "mute": true,
        })
        .to_string();

        let mut resp = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Dropbox-API-Arg", &arg)
            .header("Content-Type", "application/octet-stream")
            .send(bytes)
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        if status == 401 {
            return Err(SyncError::AuthFailed("Dropbox HTTP 401".into()));
        }
        if status == 409 {
            let text = resp.body_mut().read_to_string().unwrap_or_default();
            if text.contains("conflict") {
                return Err(SyncError::Conflict);
            }
            return Err(SyncError::Protocol(format!("Dropbox upload error: {text}")));
        }
        if !(200..=299).contains(&status) {
            return Err(SyncError::Protocol(format!(
                "Dropbox upload failed (HTTP {status})"
            )));
        }
        let meta: DropboxMetadata = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;
        Ok(RemoteMeta {
            revision: meta.rev,
            size: meta.size,
            modified: meta.server_modified,
        })
    }
}
