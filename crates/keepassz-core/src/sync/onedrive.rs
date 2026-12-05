use std::sync::Mutex;
use std::time::Duration;

use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;

use crate::sync::engine::sha256_hex;
use crate::sync::oauth::{ONEDRIVE_SCOPES, RemoteBrowserItem, RemoteVaultFile};
use crate::sync::{RemoteMeta, SyncBackend, SyncError, SyncResultVal};

const DEFAULT_API_BASE: &str = "https://graph.microsoft.com/v1.0";
const DEFAULT_TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";

/// Simple PUT upload limit for Microsoft Graph is 4 MiB; larger vaults use an upload session.
const SIMPLE_UPLOAD_LIMIT: usize = 4 * 1024 * 1024;

/// Personal OneDrive backend using Microsoft Graph v1.0, `eTag` / `If-Match` optimistic locking,
/// transparent OAuth2 refresh (including refresh-token rotation), and remote `.kdbx` search.
pub struct OneDriveBackend {
    remote_path: String,
    cached_item_id: Mutex<Option<String>>,
    access_token: Mutex<SecretString>,
    refresh_token: Mutex<SecretString>,
    token_was_refreshed: Mutex<bool>,
    refresh_token_rotated: Mutex<bool>,
    client_id: String,
    api_base: String,
    token_url: String,
    agent: ureq::Agent,
}

#[derive(Debug, Deserialize)]
struct OneDriveItem {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: Option<u64>,
    #[serde(default, rename = "eTag")]
    etag: Option<String>,
    #[serde(default, rename = "cTag")]
    ctag: Option<String>,
    #[serde(default, rename = "lastModifiedDateTime")]
    last_modified: Option<String>,
    #[serde(default, rename = "parentReference")]
    parent_reference: Option<OneDriveParentRef>,
    #[serde(default)]
    file: Option<serde_json::Value>,
    #[serde(default)]
    folder: Option<serde_json::Value>,
    #[serde(default)]
    deleted: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct OneDriveParentRef {
    #[serde(default)]
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OneDriveListResp {
    #[serde(default)]
    value: Vec<OneDriveItem>,
}

#[derive(Debug, Deserialize)]
struct OneDriveTokenResp {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UploadSessionResp {
    #[serde(rename = "uploadUrl")]
    upload_url: String,
}

impl OneDriveBackend {
    pub fn new(
        remote_path: &str,
        item_id: &str,
        access_token: &str,
        refresh_token: &str,
        client_id: &str,
    ) -> SyncResultVal<Self> {
        Self::with_endpoints(
            remote_path,
            item_id,
            access_token,
            refresh_token,
            client_id,
            DEFAULT_API_BASE,
            DEFAULT_TOKEN_URL,
        )
    }

    pub fn with_endpoints(
        remote_path: &str,
        item_id: &str,
        access_token: &str,
        refresh_token: &str,
        client_id: &str,
        api_base: &str,
        token_url: &str,
    ) -> SyncResultVal<Self> {
        let mut path = remote_path.trim().to_string();
        let id = item_id.trim().to_string();
        if path.is_empty() && id.is_empty() {
            return Err(SyncError::InvalidConfig(
                "OneDrive remote path or item ID is required".into(),
            ));
        }
        if !path.is_empty() && !path.starts_with('/') {
            path.insert(0, '/');
        }
        if access_token.trim().is_empty() && refresh_token.trim().is_empty() {
            return Err(SyncError::InvalidConfig(
                "Sign in with Microsoft first".into(),
            ));
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        Ok(Self {
            remote_path: path,
            cached_item_id: Mutex::new(if id.is_empty() { None } else { Some(id) }),
            access_token: Mutex::new(SecretString::from(access_token.trim().to_string())),
            refresh_token: Mutex::new(SecretString::from(refresh_token.trim().to_string())),
            token_was_refreshed: Mutex::new(false),
            refresh_token_rotated: Mutex::new(false),
            client_id: client_id.trim().to_string(),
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
        !self
            .refresh_token
            .lock()
            .unwrap()
            .expose_secret()
            .is_empty()
            && !self.client_id.is_empty()
    }

    fn refresh_access_token(&self) -> SyncResultVal<String> {
        let rt = self
            .refresh_token
            .lock()
            .unwrap()
            .expose_secret()
            .to_string();
        if rt.is_empty() || self.client_id.is_empty() {
            return Err(SyncError::AuthFailed(
                "OneDrive session expired; sign in with Microsoft again".into(),
            ));
        }
        let mut resp = self
            .agent
            .post(&self.token_url)
            .send_form([
                ("grant_type", "refresh_token"),
                ("refresh_token", rt.as_str()),
                ("client_id", self.client_id.as_str()),
                ("scope", ONEDRIVE_SCOPES),
            ])
            .map_err(|e| SyncError::Network(e.to_string()))?;

        let status = resp.status().as_u16();
        if !(200..=299).contains(&status) {
            return Err(SyncError::AuthFailed(format!(
                "OneDrive token refresh failed (HTTP {status})"
            )));
        }
        let parsed: OneDriveTokenResp = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;
        *self.access_token.lock().unwrap() = SecretString::from(parsed.access_token.clone());
        *self.token_was_refreshed.lock().unwrap() = true;
        if let Some(new_rt) = parsed.refresh_token.filter(|s| !s.trim().is_empty()) {
            *self.refresh_token.lock().unwrap() = SecretString::from(new_rt);
            *self.refresh_token_rotated.lock().unwrap() = true;
        }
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

    fn encoded_root_path(&self) -> String {
        let trimmed = self.remote_path.trim_matches('/');
        trimmed
            .split('/')
            .filter(|s| !s.is_empty())
            .map(percent_encode_segment)
            .collect::<Vec<_>>()
            .join("/")
    }

    fn lookup_item(&self, token: &str) -> SyncResultVal<Option<OneDriveItem>> {
        let url = if let Some(id) = self.cached_item_id.lock().unwrap().clone() {
            format!(
                "{}/me/drive/items/{}?$select=id,name,size,eTag,cTag,lastModifiedDateTime,folder,deleted",
                self.api_base, id
            )
        } else {
            let encoded = self.encoded_root_path();
            format!(
                "{}/me/drive/root:/{}:?$select=id,name,size,eTag,cTag,lastModifiedDateTime,folder,deleted",
                self.api_base, encoded
            )
        };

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
            return Err(SyncError::AuthFailed(format!("OneDrive HTTP {status}")));
        }
        if !(200..=299).contains(&status) {
            return Err(SyncError::Protocol(format!(
                "OneDrive stat failed (HTTP {status})"
            )));
        }
        let item: OneDriveItem = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;
        if item.deleted.is_some() {
            return Ok(None);
        }
        if item.folder.is_some() {
            return Err(SyncError::InvalidConfig(
                "That path is a folder — include a .kdbx filename.".into(),
            ));
        }
        *self.cached_item_id.lock().unwrap() = Some(item.id.clone());
        Ok(Some(item))
    }

    /// List `.kdbx` files in the user's OneDrive using Microsoft Graph search.
    pub fn list_kdbx_files(&self) -> SyncResultVal<Vec<RemoteVaultFile>> {
        self.with_auth_retry(|token| {
            let url = format!(
                "{}/me/drive/root/search(q='.kdbx')?$select=id,name,size,lastModifiedDateTime,parentReference,file,deleted&$top=100",
                self.api_base
            );
            let mut resp = self
                .agent
                .get(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .call()
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let status = resp.status().as_u16();
            if status == 401 || status == 403 {
                return Err(SyncError::AuthFailed(format!("OneDrive HTTP {status}")));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "OneDrive search failed (HTTP {status})"
                )));
            }
            let list: OneDriveListResp = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;

            let mut out: Vec<RemoteVaultFile> = list
                .value
                .into_iter()
                .filter(|item| {
                    item.deleted.is_none()
                        && item.file.is_some()
                        && item.name.to_ascii_lowercase().ends_with(".kdbx")
                })
                .map(|item| {
                    let display_path = format_display_path(
                        item.parent_reference.as_ref().and_then(|p| p.path.as_deref()),
                        &item.name,
                    );
                    RemoteVaultFile {
                        name: item.name,
                        path_or_id: item.id,
                        display_path: Some(display_path),
                        size: item.size,
                        modified: item.last_modified,
                    }
                })
                .collect();

            out.sort_by(|a, b| {
                a.display_path
                    .as_deref()
                    .unwrap_or(&a.name)
                    .to_ascii_lowercase()
                    .cmp(
                        &b.display_path
                            .as_deref()
                            .unwrap_or(&b.name)
                            .to_ascii_lowercase(),
                    )
            });
            Ok(out)
        })
    }

    /// List immediate subfolders and `.kdbx` files in a OneDrive folder (`""` or `"/"` for root).
    pub fn list_folder(&self, folder_path: &str) -> SyncResultVal<Vec<RemoteBrowserItem>> {
        let trimmed = folder_path.trim().trim_matches('/');
        let encoded = trimmed
            .split('/')
            .filter(|s| !s.is_empty())
            .map(percent_encode_segment)
            .collect::<Vec<_>>()
            .join("/");
        self.with_auth_retry(|token| {
            let url = if encoded.is_empty() {
                format!(
                    "{}/me/drive/root/children?$select=id,name,size,lastModifiedDateTime,parentReference,file,folder,deleted&$top=200",
                    self.api_base
                )
            } else {
                format!(
                    "{}/me/drive/root:/{}:/children?$select=id,name,size,lastModifiedDateTime,parentReference,file,folder,deleted&$top=200",
                    self.api_base, encoded
                )
            };
            let mut resp = self
                .agent
                .get(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .call()
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let status = resp.status().as_u16();
            if status == 404 {
                return Err(SyncError::NotFound);
            }
            if status == 401 || status == 403 {
                return Err(SyncError::AuthFailed(format!("OneDrive HTTP {status}")));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "OneDrive folder listing failed (HTTP {status})"
                )));
            }
            let list: OneDriveListResp = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;

            let mut items = Vec::new();
            for item in list.value {
                if item.deleted.is_some() {
                    continue;
                }
                let display_path = format_display_path(
                    item.parent_reference.as_ref().and_then(|p| p.path.as_deref()),
                    &item.name,
                );
                if item.folder.is_some() {
                    items.push(RemoteBrowserItem {
                        name: item.name,
                        is_folder: true,
                        path_or_id: item.id,
                        display_path,
                        size: None,
                        modified: None,
                    });
                } else if item.file.is_some() && item.name.to_ascii_lowercase().ends_with(".kdbx") {
                    items.push(RemoteBrowserItem {
                        name: item.name,
                        is_folder: false,
                        path_or_id: item.id,
                        display_path,
                        size: item.size,
                        modified: item.last_modified,
                    });
                }
            }
            items.sort_by(|a, b| {
                b.is_folder
                    .cmp(&a.is_folder)
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            Ok(items)
        })
    }

    fn item_to_meta(item: &OneDriveItem, fallback_bytes: Option<&[u8]>) -> RemoteMeta {
        let rev = item
            .etag
            .clone()
            .or_else(|| item.ctag.clone())
            .or_else(|| item.last_modified.clone())
            .unwrap_or_else(|| {
                fallback_bytes
                    .map(sha256_hex)
                    .unwrap_or_else(|| item.id.clone())
            });
        RemoteMeta {
            revision: rev,
            size: item.size.or_else(|| fallback_bytes.map(|b| b.len() as u64)),
            modified: item.last_modified.clone(),
        }
    }

    fn upload_large(
        &self,
        token: &str,
        session_url: &str,
        bytes: &[u8],
        expected_rev: Option<&str>,
    ) -> SyncResultVal<RemoteMeta> {
        let mut req = self
            .agent
            .post(session_url)
            .header("Authorization", &format!("Bearer {token}"))
            .header("Content-Type", "application/json");
        if let Some(rev) = expected_rev {
            req = req.header("If-Match", rev);
        }
        let body = serde_json::json!({
            "item": {
                "@microsoft.graph.conflictBehavior": "replace"
            }
        })
        .to_string();
        let mut resp = req
            .send(body)
            .map_err(|e| SyncError::Network(e.to_string()))?;
        let status = resp.status().as_u16();
        if status == 412 || status == 409 {
            return Err(SyncError::Conflict);
        }
        if status == 401 || status == 403 {
            return Err(SyncError::AuthFailed(format!("OneDrive HTTP {status}")));
        }
        if !(200..=299).contains(&status) {
            return Err(SyncError::Protocol(format!(
                "OneDrive createUploadSession failed (HTTP {status})"
            )));
        }
        let session: UploadSessionResp = resp
            .body_mut()
            .read_json()
            .map_err(|e| SyncError::Protocol(e.to_string()))?;

        // Upload in 3.2 MiB chunks (multiple of 320 KiB as required by Microsoft Graph).
        let chunk_size = 320 * 1024 * 10;
        let total = bytes.len();
        let mut offset = 0;
        let mut final_item: Option<OneDriveItem> = None;

        while offset < total {
            let end = (offset + chunk_size).min(total);
            let slice = &bytes[offset..end];
            let content_range = format!("bytes {}-{}/{}", offset, end - 1, total);
            let mut put_resp = self
                .agent
                .put(&session.upload_url)
                .header("Content-Range", &content_range)
                .header("Content-Type", "application/octet-stream")
                .send(slice)
                .map_err(|e| SyncError::Network(e.to_string()))?;
            let put_status = put_resp.status().as_u16();
            if put_status == 412 || put_status == 409 {
                return Err(SyncError::Conflict);
            }
            if !(200..=299).contains(&put_status) {
                return Err(SyncError::Protocol(format!(
                    "OneDrive chunk upload failed (HTTP {put_status})"
                )));
            }
            if end == total
                && let Ok(item) = put_resp.body_mut().read_json::<OneDriveItem>()
            {
                *self.cached_item_id.lock().unwrap() = Some(item.id.clone());
                final_item = Some(item);
            }
            offset = end;
        }

        if let Some(item) = final_item {
            Ok(Self::item_to_meta(&item, Some(bytes)))
        } else {
            Ok(RemoteMeta {
                revision: sha256_hex(bytes),
                size: Some(total as u64),
                modified: None,
            })
        }
    }
}

impl SyncBackend for OneDriveBackend {
    fn kind_label(&self) -> &'static str {
        "OneDrive"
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

    fn refreshed_refresh_token(&self) -> Option<String> {
        if *self.refresh_token_rotated.lock().unwrap() {
            Some(
                self.refresh_token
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
        self.cached_item_id.lock().unwrap().clone()
    }

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        self.with_auth_retry(|token| {
            Ok(self
                .lookup_item(token)?
                .as_ref()
                .map(|i| Self::item_to_meta(i, None)))
        })
    }

    fn download(&self) -> SyncResultVal<Vec<u8>> {
        self.with_auth_retry(|token| {
            let item = self.lookup_item(token)?.ok_or(SyncError::NotFound)?;
            let url = format!("{}/me/drive/items/{}/content", self.api_base, item.id);
            let mut resp = self
                .agent
                .get(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .call()
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let status = resp.status().as_u16();
            match status {
                401 | 403 => Err(SyncError::AuthFailed(format!("OneDrive HTTP {status}"))),
                404 => Err(SyncError::NotFound),
                200..=299 => resp
                    .body_mut()
                    .read_to_vec()
                    .map_err(|e| SyncError::Network(e.to_string())),
                other => Err(SyncError::Protocol(format!(
                    "OneDrive download failed (HTTP {other})"
                ))),
            }
        })
    }

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        self.with_auth_retry(|token| {
            let existing_id = if let Some(id) = self.cached_item_id.lock().unwrap().clone() {
                Some(id)
            } else {
                self.lookup_item(token)?.map(|i| i.id)
            };

            if bytes.len() > SIMPLE_UPLOAD_LIMIT {
                let session_url = match &existing_id {
                    Some(id) => format!(
                        "{}/me/drive/items/{}/createUploadSession",
                        self.api_base, id
                    ),
                    None => format!(
                        "{}/me/drive/root:/{}:/createUploadSession",
                        self.api_base,
                        self.encoded_root_path()
                    ),
                };
                return self.upload_large(token, &session_url, bytes, expected_rev);
            }

            let url = match &existing_id {
                Some(id) => format!("{}/me/drive/items/{}/content", self.api_base, id),
                None => format!(
                    "{}/me/drive/root:/{}:/content",
                    self.api_base,
                    self.encoded_root_path()
                ),
            };

            let mut req = self
                .agent
                .put(&url)
                .header("Authorization", &format!("Bearer {token}"))
                .header("Content-Type", "application/octet-stream");
            if let Some(rev) = expected_rev
                && existing_id.is_some()
            {
                req = req.header("If-Match", rev);
            }

            let mut resp = req
                .send(bytes)
                .map_err(|e| SyncError::Network(e.to_string()))?;

            let status = resp.status().as_u16();
            if status == 412 || status == 409 {
                return Err(SyncError::Conflict);
            }
            if status == 401 || status == 403 {
                return Err(SyncError::AuthFailed(format!("OneDrive HTTP {status}")));
            }
            if !(200..=299).contains(&status) {
                return Err(SyncError::Protocol(format!(
                    "OneDrive upload failed (HTTP {status})"
                )));
            }

            let uploaded: OneDriveItem = resp
                .body_mut()
                .read_json()
                .map_err(|e| SyncError::Protocol(e.to_string()))?;
            *self.cached_item_id.lock().unwrap() = Some(uploaded.id.clone());
            Ok(Self::item_to_meta(&uploaded, Some(bytes)))
        })
    }
}

fn format_display_path(parent_path: Option<&str>, name: &str) -> String {
    let dir = parent_path
        .unwrap_or("")
        .split_once("root:")
        .map(|(_, rest)| rest)
        .unwrap_or("")
        .trim_matches('/');
    if dir.is_empty() {
        format!("/{name}")
    } else {
        format!("/{dir}/{name}")
    }
}

fn percent_encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
