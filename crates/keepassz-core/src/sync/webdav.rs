use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use secrecy::{ExposeSecret, SecretString};

use crate::sync::engine::sha256_hex;
use crate::sync::{RemoteMeta, SyncBackend, SyncError, SyncResultVal};

/// WebDAV sync backend (Nextcloud, ownCloud, Koofr, pCloud, Box, Synology, InfiniCLOUD, etc.).
pub struct WebDavBackend {
    url: String,
    username: String,
    password: SecretString,
    agent: ureq::Agent,
}

impl WebDavBackend {
    pub fn new(url: &str, username: &str, password: &str) -> SyncResultVal<Self> {
        let trimmed = url.trim();
        if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
            return Err(SyncError::InvalidConfig(
                "WebDAV URL must start with https:// or http://".into(),
            ));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Ok(Self {
            url: trimmed.to_string(),
            username: username.trim().to_string(),
            password: SecretString::from(password.to_string()),
            agent: ureq::Agent::new_with_config(config),
        })
    }

    fn auth_header(&self) -> Option<String> {
        if self.username.is_empty() && self.password.expose_secret().is_empty() {
            return None;
        }
        let creds = format!("{}:{}", self.username, self.password.expose_secret());
        Some(format!("Basic {}", BASE64.encode(creds.as_bytes())))
    }
}

impl SyncBackend for WebDavBackend {
    fn kind_label(&self) -> &'static str {
        "WebDAV"
    }

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        let mut req = self.agent.head(&self.url);
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", &auth);
        }
        let resp = req
            .call()
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        match status {
            404 => Ok(None),
            401 | 403 => Err(SyncError::AuthFailed(format!("WebDAV HTTP {status}"))),
            200..=299 => {
                let etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.trim().to_string());
                let last_mod = resp
                    .headers()
                    .get("last-modified")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.trim().to_string());
                let size = resp
                    .headers()
                    .get("content-length")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.parse::<u64>().ok());

                let revision = etag.unwrap_or_else(|| {
                    format!(
                        "{}:{}",
                        last_mod.as_deref().unwrap_or("unknown"),
                        size.unwrap_or(0)
                    )
                });
                Ok(Some(RemoteMeta {
                    revision,
                    size,
                    modified: last_mod,
                }))
            }
            other => Err(SyncError::Protocol(format!(
                "WebDAV HEAD failed with HTTP {other}"
            ))),
        }
    }

    fn download(&self) -> SyncResultVal<Vec<u8>> {
        let mut req = self.agent.get(&self.url);
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", &auth);
        }
        let mut resp = req
            .call()
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        match status {
            404 => Err(SyncError::NotFound),
            401 | 403 => Err(SyncError::AuthFailed(format!("WebDAV HTTP {status}"))),
            200..=299 => resp
                .body_mut()
                .read_to_vec()
                .map_err(|e| SyncError::Network(e.to_string())),
            other => Err(SyncError::Protocol(format!(
                "WebDAV GET failed with HTTP {other}"
            ))),
        }
    }

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        let mut req = self
            .agent
            .put(&self.url)
            .header("Content-Type", "application/octet-stream");
        if let Some(auth) = self.auth_header() {
            req = req.header("Authorization", &auth);
        }
        if let Some(rev) = expected_rev
            && (rev.starts_with('"') || rev.starts_with("W/\""))
        {
            req = req.header("If-Match", rev);
        }

        let resp = req
            .send(bytes)
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        match status {
            412 => Err(SyncError::Conflict),
            401 | 403 => Err(SyncError::AuthFailed(format!("WebDAV HTTP {status}"))),
            200..=299 => {
                let etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(|s| s.trim().to_string());
                if let Some(rev) = etag {
                    return Ok(RemoteMeta {
                        revision: rev,
                        size: Some(bytes.len() as u64),
                        modified: None,
                    });
                }
                // Re-stat if server did not echo ETag on PUT.
                if let Ok(Some(meta)) = self.stat() {
                    return Ok(meta);
                }
                Ok(RemoteMeta {
                    revision: sha256_hex(bytes),
                    size: Some(bytes.len() as u64),
                    modified: None,
                })
            }
            other => Err(SyncError::Protocol(format!(
                "WebDAV PUT failed with HTTP {other}"
            ))),
        }
    }
}
