use std::sync::Mutex;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use crate::sync::engine::sha256_hex;
use crate::sync::oauth::RemoteVaultFile;
use crate::sync::{RemoteMeta, SyncBackend, SyncError, SyncResultVal};

const DEFAULT_API_BASE: &str = "https://www.googleapis.com";
const DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// Google Drive API v3 sync backend with transparent OAuth2 refresh on HTTP 401
/// and remote `.kdbx` file listing.
pub struct GoogleDriveBackend {
    file_name: String,
    cached_file_id: Mutex<Option<String>>,
    access_token: Mutex<SecretString>,
    token_was_refreshed: Mutex<bool>,
    refresh_token: SecretString,
    client_id: String,
    client_secret: SecretString,
    api_base: String,
    token_url: String,
    agent: ureq::Agent,
}

#[derive(Debug, Deserialize)]
struct DriveFileMeta {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "md5Checksum")]
    md5_checksum: Option<String>,
    #[serde(default, rename = "modifiedTime")]
    modified_time: Option<String>,
    #[serde(default)]
    size: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DriveListResp {
    #[serde(default)]
    files: Vec<DriveFileMeta>,
}

#[derive(Debug, Deserialize)]
struct DriveTokenResp {
    access_token: String,
}

impl GoogleDriveBackend {
    pub fn new(
        file_name: &str,
        file_id: &str,
        access_token: &str,
        refresh_token: &str,
        client_id: &str,
        client_secret: &str,
    ) -> SyncResultVal<Self> {
        Self::with_endpoints(
            file_name,
            file_id,
            access_token,
            refresh_token,
            client_id,
            client_secret,
            DEFAULT_API_BASE,
            DEFAULT_TOKEN_URL,
        )
    }

    pub fn with_endpoints(
        file_name: &str,
        file_id: &str,
        access_token: &str,
        refresh_token: &str,
        client_id: &str,
        client_secret: &str,
        api_base: &str,
        token_url: &str,
    ) -> SyncResultVal<Self> {
        let name = file_name.trim().to_string();
        let fid = file_id.trim().to_string();
        if name.is_empty() && fid.is_empty() {
            return Err(SyncError::InvalidConfig(
                "Google Drive file name or file ID is required".into(),
            ));
        }
        if access_token.trim().is_empty() && refresh_token.trim().is_empty() {
            return Err(SyncError::InvalidConfig(
                "Sign in with Google or provide an access token".into(),
            ));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Ok(Self {
            file_name: name,
            cached_file_id: Mutex::new(if fid.is_empty() { None } else { Some(fid) }),
            access_token: Mutex::new(SecretString::from(access_token.trim().to_string())),
            token_was_refreshed: Mutex::new(false),
            refresh_token: SecretString::from(refresh_token.trim().to_string()),
            client_id: client_id.trim().to_string(),
            client_secret: SecretString::from(client_secret.trim().to_string()),
            api_base: api_base.trim_end_matches('/').to_string(),
            token_url: token_url.to_string(),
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

    fn can_refresh(&self) -> bool {
        !self.refresh_token.expose_secret().is_empty() && !self.client_id.is_empty()
    }

    fn refresh_access_token(&self) -> SyncResultVal<String> {
        let rt = self.refresh_token.expose_secret();
        if rt.is_empty() || self.client_id.is_empty() {
            return Err(SyncError::AuthFailed(
                "Google Drive token expired; sign in with Google again".into(),
            ));
        }
        let mut form: Vec<(&str, &str)> = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", rt),
            ("client_id", self.client_id.as_str()),
        ];
        if !self.client_secret.expose_secret().is_empty() {
            form.push(("client_secret", self.client_secret.expose_secret()));
        }
        let mut resp = self
            .agent
            .post(&self.token_url)
            .send_form(form)
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            return Err(SyncError::AuthFailed(format!(
                "Google Drive token refresh failed (HTTP {status})"
            )));
        }
        let parsed: DriveTokenResp = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;
        *self.access_token.lock().unwrap() = SecretString::from(parsed.access_token.clone());
        *self.token_was_refreshed.lock().unwrap() = true;
        Ok(parsed.access_token)
    }

    fn with_auth_retry<T, F>(&self, op: F) -> SyncResultVal<T>
    where
        F: Fn(&str) -> SyncResultVal<T>,
    {
        let token = self.current_token()?;
        match op(&token) {
            Err(SyncError::AuthFailed(_)) if self.can_refresh() => {
                let fresh = self.refresh_access_token()?;
                op(&fresh)
            }
            other => other,
        }
    }

    /// List `.kdbx` files available in Google Drive.
    pub fn list_kdbx_files(&self) -> SyncResultVal<Vec<RemoteVaultFile>> {
        self.with_auth_retry(|token| {
            let url = format!("{}/drive/v3/files", self.api_base);
            let mut resp = self
                .agent
                .get(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .query("q", "name contains '.kdbx' and trashed=false")
                .query("fields", "files(id,name,size,modifiedTime)")
                .query("pageSize", "50")
                .call()
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let status = resp.status().as_u16();
            if status == 401 || status == 403 {
                return Err(SyncError::AuthFailed(format!("Google Drive HTTP {status}")));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "Google Drive list failed (HTTP {status})"
                )));
            }
            let list: DriveListResp = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;
            let mut out: Vec<RemoteVaultFile> = list
                .files
                .into_iter()
                .filter(|f| f.name.to_lowercase().ends_with(".kdbx"))
                .map(|f| RemoteVaultFile {
                    name: f.name,
                    path_or_id: f.id,
                    display_path: None,
                    size: f.size.as_deref().and_then(|s| s.parse::<u64>().ok()),
                    modified: f.modified_time,
                })
                .collect();
            out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            Ok(out)
        })
    }

    fn lookup_file(&self, token: &str) -> SyncResultVal<Option<DriveFileMeta>> {
        if let Some(id) = self.cached_file_id.lock().unwrap().clone() {
            let url = format!(
                "{}/drive/v3/files/{}?fields=id,name,md5Checksum,modifiedTime,size",
                self.api_base, id
            );
            let mut resp = self
                .agent
                .get(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .call()
                .map_err(|e| SyncError::Network(e.to_string()))?;
            let status = resp.status().as_u16();
            if status == 404 {
                return Ok(None);
            }
            if status == 401 || status == 403 {
                return Err(SyncError::AuthFailed(format!("Google Drive HTTP {status}")));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "Google Drive file stat failed (HTTP {status})"
                )));
            }
            let meta: DriveFileMeta = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;
            return Ok(Some(meta));
        }

        let escaped = self.file_name.replace('\'', "\\'");
        let query = format!("name='{escaped}' and trashed=false");
        let url = format!("{}/drive/v3/files", self.api_base);
        let mut resp = self
            .agent
            .get(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .query("q", &query)
            .query("fields", "files(id,name,md5Checksum,modifiedTime,size)")
            .query("pageSize", "1")
            .call()
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        if status == 401 || status == 403 {
            return Err(SyncError::AuthFailed(format!("Google Drive HTTP {status}")));
        }
        if !(200..=299).contains(&status) {
            return Err(SyncError::Protocol(format!(
                "Google Drive list failed (HTTP {status})"
            )));
        }
        let list: DriveListResp = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;
        let found = list.files.into_iter().next();
        if let Some(ref f) = found {
            *self.cached_file_id.lock().unwrap() = Some(f.id.clone());
        }
        Ok(found)
    }

    fn meta_to_remote(meta: &DriveFileMeta) -> RemoteMeta {
        let rev = meta
            .md5_checksum
            .clone()
            .or_else(|| meta.modified_time.clone())
            .unwrap_or_else(|| meta.id.clone());
        RemoteMeta {
            revision: rev,
            size: meta.size.as_deref().and_then(|s| s.parse::<u64>().ok()),
            modified: meta.modified_time.clone(),
        }
    }
}

impl SyncBackend for GoogleDriveBackend {
    fn kind_label(&self) -> &'static str {
        "Google Drive"
    }

    fn refreshed_access_token(&self) -> Option<String> {
        if *self.token_was_refreshed.lock().unwrap() {
            Some(
                self.access_token
                    .lock()
                    .unwrap()
                    .expose_secret()
                    .to_string(),
            )
        } else {
            None
        }
    }

    fn resolved_remote_id(&self) -> Option<String> {
        self.cached_file_id.lock().unwrap().clone()
    }

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        self.with_auth_retry(|token| {
            Ok(self.lookup_file(token)?.as_ref().map(Self::meta_to_remote))
        })
    }

    fn download(&self) -> SyncResultVal<Vec<u8>> {
        self.with_auth_retry(|token| {
            let meta = self.lookup_file(token)?.ok_or(SyncError::NotFound)?;
            let url = format!("{}/drive/v3/files/{}?alt=media", self.api_base, meta.id);
            let mut resp = self
                .agent
                .get(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .call()
                .map_err(|e| SyncError::Network(e.to_string()))?;
            let status = resp.status().as_u16();
            match status {
                401 | 403 => Err(SyncError::AuthFailed(format!("Google Drive HTTP {status}"))),
                404 => Err(SyncError::NotFound),
                200..=299 => resp
                    .body_mut()
                    .read_to_vec()
                    .map_err(|e| SyncError::Network(e.to_string())),
                other => Err(SyncError::Protocol(format!(
                    "Google Drive download failed (HTTP {other})"
                ))),
            }
        })
    }

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        self.with_auth_retry(|token| {
            if let Some(existing) = self.lookup_file(token)? {
                if let Some(expected) = expected_rev {
                    let current_rev = Self::meta_to_remote(&existing).revision;
                    if current_rev != expected {
                        return Err(SyncError::Conflict);
                    }
                }
                let url = format!(
                    "{}/upload/drive/v3/files/{}?uploadType=media&fields=id,name,md5Checksum,modifiedTime,size",
                    self.api_base, existing.id
                );
                let mut resp = self
                    .agent
                    .patch(&url)
                    .header("Authorization", &format!("Bearer {token}"))
                    .header("Content-Type", "application/octet-stream")
                    .send(bytes)
                    .map_err(|e| SyncError::Network(e.to_string()))?;
                let status = resp.status().as_u16();
                if status == 401 || status == 403 {
                    return Err(SyncError::AuthFailed(format!("Google Drive HTTP {status}")));
                }
                if !(200..=299).contains(&status) {
                    return Err(SyncError::Protocol(format!(
                        "Google Drive update failed (HTTP {status})"
                    )));
                }
                let updated: DriveFileMeta = resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| SyncError::Protocol(e.to_string()))?;
                return Ok(Self::meta_to_remote(&updated));
            }

            // Create new file via multipart upload.
            let boundary = "keepassz_drive_boundary_2026";
            let name = if self.file_name.is_empty() {
                "KeePassZ.kdbx"
            } else {
                &self.file_name
            };
            let meta_json = serde_json::json!({ "name": name }).to_string();
            let mut body = Vec::with_capacity(bytes.len() + 256);
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{meta_json}\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n"
                )
                .as_bytes(),
            );
            body.extend_from_slice(bytes);
            body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

            let url = format!(
                "{}/upload/drive/v3/files?uploadType=multipart&fields=id,name,md5Checksum,modifiedTime,size",
                self.api_base
            );
            let mut resp = self
                .agent
                .post(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .header(
                    "Content-Type",
                    &format!("multipart/related; boundary={boundary}"),
                )
                .send(body.as_slice())
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let status = resp.status().as_u16();
            if status == 401 || status == 403 {
                return Err(SyncError::AuthFailed(format!("Google Drive HTTP {status}")));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "Google Drive create failed (HTTP {status})"
                )));
            }
            let created: DriveFileMeta = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;
            *self.cached_file_id.lock().unwrap() = Some(created.id.clone());
            let mut remote = Self::meta_to_remote(&created);
            if remote.revision.is_empty() {
                remote.revision = sha256_hex(bytes);
            }
            Ok(remote)
        })
    }
}
