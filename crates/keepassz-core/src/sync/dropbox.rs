use std::sync::Mutex;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use crate::sync::oauth::{RemoteBrowserItem, RemoteVaultFile};
use crate::sync::{RemoteMeta, SyncBackend, SyncError, SyncResultVal};

const DEFAULT_API_BASE: &str = "https://api.dropboxapi.com";
const DEFAULT_CONTENT_BASE: &str = "https://content.dropboxapi.com";

/// Dropbox API v2 sync backend with revision-checked optimistic locking (`mode: update`),
/// transparent OAuth2 token refresh on HTTP 401, and remote `.kdbx` file listing.
pub struct DropboxBackend {
    remote_path: String,
    access_token: Mutex<SecretString>,
    token_was_refreshed: Mutex<bool>,
    refresh_token: SecretString,
    app_key: String,
    api_base: String,
    content_base: String,
    agent: ureq::Agent,
}

#[derive(Debug, Deserialize)]
struct DropboxMetadata {
    #[serde(rename = ".tag", default)]
    tag: String,
    #[serde(default)]
    rev: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    server_modified: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DropboxSearchResp {
    #[serde(default)]
    matches: Vec<DropboxSearchMatch>,
    #[serde(default)]
    cursor: String,
    #[serde(default)]
    has_more: bool,
}

#[derive(Debug, Deserialize)]
struct DropboxSearchMatch {
    #[serde(default)]
    metadata: Option<DropboxSearchMetadataWrapper>,
}

#[derive(Debug, Deserialize)]
struct DropboxSearchMetadataWrapper {
    #[serde(default)]
    metadata: Option<DropboxListEntry>,
}

#[derive(Debug, Deserialize)]
struct DropboxTokenResp {
    access_token: String,
}

#[derive(Debug, Deserialize)]
struct DropboxListResp {
    #[serde(default)]
    entries: Vec<DropboxListEntry>,
    #[serde(default)]
    cursor: String,
    #[serde(default)]
    has_more: bool,
}

#[derive(Debug, Deserialize)]
struct DropboxListEntry {
    #[serde(rename = ".tag", default)]
    tag: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    path_display: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default)]
    server_modified: Option<String>,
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
                "Sign in with Dropbox or provide an access token".into(),
            ));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Ok(Self {
            remote_path: path,
            access_token: Mutex::new(SecretString::from(access_token.trim().to_string())),
            token_was_refreshed: Mutex::new(false),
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

    fn can_refresh(&self) -> bool {
        !self.refresh_token.expose_secret().is_empty() && !self.app_key.is_empty()
    }

    fn refresh_access_token(&self) -> SyncResultVal<String> {
        let rt = self.refresh_token.expose_secret();
        if rt.is_empty() || self.app_key.is_empty() {
            return Err(SyncError::AuthFailed(
                "Dropbox token expired; sign in with Dropbox again".into(),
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
        *self.token_was_refreshed.lock().unwrap() = true;
        Ok(parsed.access_token)
    }

    /// Search for `.kdbx` files anywhere in Dropbox using `/2/files/search_v2`.
    pub fn list_kdbx_files(&self) -> SyncResultVal<Vec<RemoteVaultFile>> {
        self.with_auth_retry(|token| {
            let mut found = Vec::new();
            let search_url = format!("{}/2/files/search_v2", self.api_base);
            let cont_url = format!("{}/2/files/search_v2/continue", self.api_base);

            let mut resp = self
                .agent
                .post(&search_url)
                .header("Authorization", &format!("Bearer {token}"))
                .header("Content-Type", "application/json")
                .send(
                    serde_json::json!({
                        "query": "kdbx",
                        "options": {
                            "file_extensions": ["kdbx"],
                            "file_status": "active",
                            "filename_only": true,
                            "max_results": 100
                        }
                    })
                    .to_string(),
                )
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let mut status = resp.status().as_u16();
            if status == 401 {
                return Err(SyncError::AuthFailed("Dropbox HTTP 401".into()));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "Dropbox search_v2 failed (HTTP {status})"
                )));
            }

            let mut page: DropboxSearchResp = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;

            for _ in 0..5 {
                for m in page.matches {
                    let Some(entry) = m.metadata.and_then(|w| w.metadata) else {
                        continue;
                    };
                    if entry.tag == "file" && entry.name.to_lowercase().ends_with(".kdbx") {
                        found.push(RemoteVaultFile {
                            name: entry.name,
                            display_path: Some(entry.path_display.clone()),
                            path_or_id: entry.path_display,
                            size: entry.size,
                            modified: entry.server_modified,
                        });
                    }
                }
                if !page.has_more || page.cursor.is_empty() {
                    break;
                }
                let mut next_resp = self
                    .agent
                    .post(&cont_url)
                    .header("Authorization", &format!("Bearer {token}"))
                    .header("Content-Type", "application/json")
                    .send(serde_json::json!({ "cursor": page.cursor }).to_string())
                    .map_err(|e| SyncError::Network(e.to_string()))?;
                status = next_resp.status().as_u16();
                if !(200..=299).contains(&status) {
                    break;
                }
                page = next_resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| SyncError::Protocol(e.to_string()))?;
            }

            found.sort_by(|a, b| {
                a.path_or_id
                    .to_lowercase()
                    .cmp(&b.path_or_id.to_lowercase())
            });
            found.dedup_by(|a, b| a.path_or_id.eq_ignore_ascii_case(&b.path_or_id));
            Ok(found)
        })
    }

    /// List immediate subfolders and `.kdbx` files in a Dropbox folder (`""` or `"/"` for root).
    pub fn list_folder(&self, folder_path: &str) -> SyncResultVal<Vec<RemoteBrowserItem>> {
        let trimmed = folder_path.trim().trim_end_matches('/');
        let api_path = if trimmed.is_empty() {
            String::new()
        } else if trimmed.starts_with('/') {
            trimmed.to_string()
        } else {
            format!("/{trimmed}")
        };
        self.with_auth_retry(|token| {
            let mut items = Vec::new();
            let list_url = format!("{}/2/files/list_folder", self.api_base);
            let cont_url = format!("{}/2/files/list_folder/continue", self.api_base);

            let mut resp = self
                .agent
                .post(&list_url)
                .header("Authorization", &format!("Bearer {token}"))
                .header("Content-Type", "application/json")
                .send(
                    serde_json::json!({
                        "path": api_path,
                        "recursive": false,
                        "include_deleted": false,
                        "limit": 200
                    })
                    .to_string(),
                )
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let mut status = resp.status().as_u16();
            if status == 401 {
                return Err(SyncError::AuthFailed("Dropbox HTTP 401".into()));
            }
            if status == 409 {
                let text = resp.body_mut().read_to_string().unwrap_or_default();
                if text.contains("not_found") {
                    return Err(SyncError::NotFound);
                }
                return Err(SyncError::Protocol(format!(
                    "Dropbox list_folder error: {text}"
                )));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "Dropbox list_folder failed (HTTP {status})"
                )));
            }

            let mut page: DropboxListResp = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;

            for _ in 0..5 {
                for entry in page.entries {
                    if entry.tag == "folder" {
                        items.push(RemoteBrowserItem {
                            name: entry.name,
                            is_folder: true,
                            path_or_id: entry.path_display.clone(),
                            display_path: entry.path_display,
                            size: None,
                            modified: None,
                        });
                    } else if entry.tag == "file" && entry.name.to_lowercase().ends_with(".kdbx") {
                        items.push(RemoteBrowserItem {
                            name: entry.name,
                            is_folder: false,
                            path_or_id: entry.path_display.clone(),
                            display_path: entry.path_display,
                            size: entry.size,
                            modified: entry.server_modified,
                        });
                    }
                }
                if !page.has_more || page.cursor.is_empty() {
                    break;
                }
                let mut next_resp = self
                    .agent
                    .post(&cont_url)
                    .header("Authorization", &format!("Bearer {token}"))
                    .header("Content-Type", "application/json")
                    .send(serde_json::json!({ "cursor": page.cursor }).to_string())
                    .map_err(|e| SyncError::Network(e.to_string()))?;
                status = next_resp.status().as_u16();
                if !(200..=299).contains(&status) {
                    break;
                }
                page = next_resp
                    .body_mut()
                    .read_json()
                    .map_err(|e| SyncError::Protocol(e.to_string()))?;
            }

            items.sort_by(|a, b| {
                b.is_folder
                    .cmp(&a.is_folder)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            Ok(items)
        })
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
}

impl SyncBackend for DropboxBackend {
    fn kind_label(&self) -> &'static str {
        "Dropbox"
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

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        self.with_auth_retry(|token| {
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
                return Err(SyncError::Protocol(format!(
                    "Dropbox metadata error: {text}"
                )));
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
            if meta.tag == "folder" {
                return Err(SyncError::InvalidConfig(
                    "That path is a folder — include a .kdbx filename.".into(),
                ));
            }
            Ok(Some(RemoteMeta {
                revision: meta.rev,
                size: meta.size,
                modified: meta.server_modified,
            }))
        })
    }

    fn download(&self) -> SyncResultVal<Vec<u8>> {
        self.with_auth_retry(|token| {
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
        })
    }

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        self.with_auth_retry(|token| {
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
        })
    }
}
