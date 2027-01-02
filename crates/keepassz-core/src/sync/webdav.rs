use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use secrecy::{ExposeSecret, SecretString};

use crate::sync::engine::sha256_hex;
use crate::sync::{
    MAX_VAULT_BYTES, MAX_VAULT_MIB, RemoteMeta, SyncBackend, SyncError, SyncResultVal, http_agent,
    read_vault_body,
};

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
        Ok(Self {
            url: trimmed.to_string(),
            username: username.trim().to_string(),
            password: SecretString::from(password.to_string()),
            agent: http_agent(),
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
        let resp = req.call().map_err(|e| SyncError::Network(e.to_string()))?;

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
        let mut resp = req.call().map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        match status {
            404 => Err(SyncError::NotFound),
            401 | 403 => Err(SyncError::AuthFailed(format!("WebDAV HTTP {status}"))),
            200..=299 => read_vault_body(resp.body_mut()),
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
        if bytes.len() as u64 > MAX_VAULT_BYTES {
            return Err(SyncError::VaultTooLarge(MAX_VAULT_MIB));
        }
        req = match expected_rev {
            None => req.header("If-None-Match", "*"),
            Some(rev) if is_strong_etag(rev) => req.header("If-Match", rev),
            Some(rev) => {
                let current = self.stat()?.ok_or(SyncError::Conflict)?;
                if current.revision != rev {
                    return Err(SyncError::Conflict);
                }
                match current.modified {
                    Some(date) => req.header("If-Unmodified-Since", date),
                    None => req,
                }
            }
        };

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
                Ok(RemoteMeta {
                    revision: etag.unwrap_or_else(|| sha256_hex(bytes)),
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

fn is_strong_etag(rev: &str) -> bool {
    rev.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .is_some_and(|tag| tag.bytes().all(|b| matches!(b, b'!' | b'#'..=b'~')))
}
