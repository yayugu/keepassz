use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use keepassz_core::{
    DropboxBackend, EntryDraft, GOOGLE_DRIVE_SCOPE, GoogleDriveBackend, OneDriveBackend,
    RemoteMeta, SyncBackend, SyncError, SyncOutcome, SyncState, Vault, WebDavBackend, sync_vault,
};
use secrecy::SecretString;

fn master_pw() -> SecretString {
    SecretString::from("sync-test-master-password".to_string())
}

#[derive(Default)]
struct MemoryRemote {
    inner: Arc<Mutex<(Option<Vec<u8>>, u64)>>,
}

impl Clone for MemoryRemote {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl SyncBackend for MemoryRemote {
    fn kind_label(&self) -> &'static str {
        "MemoryMock"
    }

    fn stat(&self) -> keepassz_core::sync::SyncResultVal<Option<RemoteMeta>> {
        let st = self.inner.lock().unwrap();
        Ok(st.0.as_ref().map(|bytes| RemoteMeta {
            revision: format!("r{}", st.1),
            size: Some(bytes.len() as u64),
            modified: None,
        }))
    }

    fn download(&self) -> keepassz_core::sync::SyncResultVal<Vec<u8>> {
        let st = self.inner.lock().unwrap();
        st.0.clone().ok_or(SyncError::NotFound)
    }

    fn upload(
        &self,
        bytes: &[u8],
        expected_rev: Option<&str>,
    ) -> keepassz_core::sync::SyncResultVal<RemoteMeta> {
        let mut st = self.inner.lock().unwrap();
        if let Some(expected) = expected_rev {
            let current = format!("r{}", st.1);
            if current != expected {
                return Err(SyncError::Conflict);
            }
        }
        st.1 += 1;
        st.0 = Some(bytes.to_vec());
        Ok(RemoteMeta {
            revision: format!("r{}", st.1),
            size: Some(bytes.len() as u64),
            modified: None,
        })
    }
}

#[test]
fn two_device_sync_with_conflict_merge_and_backup() {
    let dir = tempfile::tempdir().unwrap();
    let dev_a_path = dir.path().join("dev_a").join("Vault.kdbx");
    let dev_b_path = dir.path().join("dev_b").join("Vault.kdbx");
    let pw = master_pw();

    let mut vault_a = Vault::new("Shared");
    vault_a
        .add_entry(EntryDraft {
            title: "Initial".into(),
            username: "alice".into(),
            password: "pw1".into(),
            ..Default::default()
        })
        .unwrap();
    vault_a.save_file(&dev_a_path, &pw, None).unwrap();

    let backend_a = MemoryRemote::default();
    let res_a1 = sync_vault(&dev_a_path, &pw, None, &backend_a, &SyncState::default()).unwrap();
    assert_eq!(res_a1.outcome, SyncOutcome::Uploaded);
    let state_a = res_a1.state;

    let res_a2 = sync_vault(&dev_a_path, &pw, None, &backend_a, &state_a).unwrap();
    assert_eq!(res_a2.outcome, SyncOutcome::UpToDate);

    std::fs::create_dir_all(dev_b_path.parent().unwrap()).unwrap();
    std::fs::write(&dev_b_path, backend_a.download().unwrap()).unwrap();
    let backend_b = backend_a.clone();
    let res_b1 = sync_vault(&dev_b_path, &pw, None, &backend_b, &SyncState::default()).unwrap();
    assert_eq!(res_b1.outcome, SyncOutcome::UpToDate);
    let state_b = res_b1.state;

    vault_a
        .add_entry(EntryDraft {
            title: "From Desktop A".into(),
            username: "desk".into(),
            password: "pwA".into(),
            ..Default::default()
        })
        .unwrap();
    vault_a.save_file(&dev_a_path, &pw, None).unwrap();

    let mut vault_b = Vault::open_file(&dev_b_path, &pw, None).unwrap();
    vault_b
        .add_entry(EntryDraft {
            title: "From Phone B".into(),
            username: "phone".into(),
            password: "pwB".into(),
            ..Default::default()
        })
        .unwrap();
    vault_b.save_file(&dev_b_path, &pw, None).unwrap();

    let res_a3 = sync_vault(&dev_a_path, &pw, None, &backend_a, &state_a).unwrap();
    assert_eq!(res_a3.outcome, SyncOutcome::Pushed);
    let state_a = res_a3.state;

    let res_b2 = sync_vault(&dev_b_path, &pw, None, &backend_b, &state_b).unwrap();
    assert!(matches!(res_b2.outcome, SyncOutcome::Merged { .. }));
    assert!(
        res_b2.backup_path.as_ref().is_some_and(|p| p.exists()),
        "expected rotating backup before merge"
    );
    let merged_b = res_b2.updated_vault.expect("merged vault returned");
    let titles_b: Vec<String> = merged_b
        .search_entries("")
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert_eq!(titles_b, vec!["From Desktop A", "From Phone B", "Initial"]);

    let res_a4 = sync_vault(&dev_a_path, &pw, None, &backend_a, &state_a).unwrap();
    assert_eq!(res_a4.outcome, SyncOutcome::Pulled);
    let pulled_a = res_a4.updated_vault.expect("pulled vault returned");
    let titles_a: Vec<String> = pulled_a
        .search_entries("")
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert_eq!(titles_a, vec!["From Desktop A", "From Phone B", "Initial"]);
}

struct HttpReq {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn spawn_test_server<F>(handler: F) -> String
where
    F: Fn(HttpReq) -> (u16, Vec<(String, String)>, Vec<u8>) + Send + Sync + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handler = Arc::new(handler);

    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let handler = Arc::clone(&handler);
            thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    return;
                }
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("/").to_string();

                let mut headers = HashMap::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }

                let content_len: usize = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut body);
                }

                let (status, resp_headers, resp_body) = handler(HttpReq {
                    method,
                    path,
                    headers,
                    body,
                });

                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    401 => "Unauthorized",
                    404 => "Not Found",
                    409 => "Conflict",
                    412 => "Precondition Failed",
                    _ => "Status",
                };
                let mut stream = reader.into_inner();
                let has_cl = resp_headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("content-length"));
                let mut head = format!("HTTP/1.1 {status} {reason}\r\nConnection: close\r\n");
                if !has_cl {
                    head.push_str(&format!("Content-Length: {}\r\n", resp_body.len()));
                }
                for (k, v) in resp_headers {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&resp_body);
                let _ = stream.flush();
            });
        }
    });

    format!("http://{addr}")
}

#[test]
fn webdav_backend_sync_and_412_conflict_merge() {
    #[derive(Default)]
    struct DavStore {
        data: Option<Vec<u8>>,
        version: u64,
        conflicts_remaining: usize,
    }
    let store = Arc::new(Mutex::new(DavStore::default()));
    let store_srv = Arc::clone(&store);

    let base = spawn_test_server(move |req| {
        if req.headers.get("authorization").map(String::as_str) != Some("Basic dXNlcjpzZWNyZXQ=") {
            return (401, vec![], b"unauthorized".to_vec());
        }
        let mut st = store_srv.lock().unwrap();
        match req.method.as_str() {
            "HEAD" => match &st.data {
                None => (404, vec![], vec![]),
                Some(d) => (
                    200,
                    vec![
                        ("ETag".into(), format!("\"v{}\"", st.version)),
                        ("Content-Length".into(), d.len().to_string()),
                    ],
                    vec![],
                ),
            },
            "GET" => match &st.data {
                None => (404, vec![], vec![]),
                Some(d) => (
                    200,
                    vec![("ETag".into(), format!("\"v{}\"", st.version))],
                    d.clone(),
                ),
            },
            "PUT" => {
                if req.headers.get("if-none-match").map(String::as_str) == Some("*") {
                    if st.data.is_some() {
                        return (412, vec![], vec![]);
                    }
                } else if let Some(rev) = req.headers.get("if-match") {
                    if st.data.is_none() || rev != &format!("\"v{}\"", st.version) {
                        return (412, vec![], vec![]);
                    }
                } else {
                    return (400, vec![], b"missing precondition".to_vec());
                }
                if st.conflicts_remaining > 0 {
                    st.conflicts_remaining -= 1;
                    st.version += 1;
                    return (412, vec![], b"precondition failed".to_vec());
                }
                st.version += 1;
                st.data = Some(req.body);
                (
                    201,
                    vec![("ETag".into(), format!("\"v{}\"", st.version))],
                    vec![],
                )
            }
            _ => (404, vec![], vec![]),
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let local_path = dir.path().join("webdav.kdbx");
    let pw = master_pw();

    let mut vault = Vault::new("WebDAV Vault");
    vault
        .add_entry(EntryDraft {
            title: "Alpha".into(),
            username: "u1".into(),
            password: "p1".into(),
            ..Default::default()
        })
        .unwrap();
    vault.save_file(&local_path, &pw, None).unwrap();

    let backend = WebDavBackend::new(&format!("{base}/vault.kdbx"), "user", "secret").unwrap();
    let r1 = sync_vault(&local_path, &pw, None, &backend, &SyncState::default()).unwrap();
    assert_eq!(r1.outcome, SyncOutcome::Uploaded);
    assert_eq!(r1.state.last_remote_rev.as_deref(), Some("\"v1\""));
    assert!(matches!(
        backend.upload(b"other", None),
        Err(SyncError::Conflict)
    ));

    let mut remote_v = Vault::open_file(&local_path, &pw, None).unwrap();
    remote_v
        .add_entry(EntryDraft {
            title: "Remote Entry".into(),
            username: "mob".into(),
            password: "mpw".into(),
            ..Default::default()
        })
        .unwrap();
    {
        let mut st = store.lock().unwrap();
        st.version += 1;
        st.data = Some(remote_v.save_bytes(&pw, None).unwrap());
        st.conflicts_remaining = 2;
    }

    vault
        .add_entry(EntryDraft {
            title: "Local Entry".into(),
            username: "desk".into(),
            password: "dpw".into(),
            ..Default::default()
        })
        .unwrap();
    vault.save_file(&local_path, &pw, None).unwrap();
    let before = std::fs::read(&local_path).unwrap();
    assert!(matches!(
        sync_vault(&local_path, &pw, None, &backend, &r1.state),
        Err(SyncError::Conflict)
    ));
    assert!(std::fs::read(&local_path).unwrap() == before);
    assert_eq!(store.lock().unwrap().conflicts_remaining, 0);

    let r2 = sync_vault(&local_path, &pw, None, &backend, &r1.state).unwrap();
    assert!(matches!(r2.outcome, SyncOutcome::Merged { .. }));
    let merged = r2.updated_vault.unwrap();
    let titles: Vec<String> = merged
        .search_entries("")
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert_eq!(titles, vec!["Alpha", "Local Entry", "Remote Entry"]);

    let mut edited = merged;
    edited
        .add_entry(EntryDraft {
            title: "Another edit".into(),
            ..Default::default()
        })
        .unwrap();
    edited.save_file(&local_path, &pw, None).unwrap();
    store.lock().unwrap().conflicts_remaining = 1;
    let pushed = sync_vault(&local_path, &pw, None, &backend, &r2.state).unwrap();
    assert_eq!(pushed.outcome, SyncOutcome::Pushed);
    assert!(backend.download().unwrap() == std::fs::read(&local_path).unwrap());
}

#[test]
fn webdav_updates_with_weak_or_missing_etags() {
    const DATE: &str = "Wed, 21 Oct 2015 07:28:00 GMT";
    let base = spawn_test_server(|req| {
        let mut headers = Vec::new();
        if req.path.starts_with("/weak") {
            headers.push(("ETag".into(), "W/\"v1\"".into()));
        }
        let modified = req.path.ends_with("-dated").then_some(DATE);
        if let Some(date) = modified {
            headers.push(("Last-Modified".into(), date.into()));
        }
        let status = match req.method.as_str() {
            "HEAD" => 200,
            "PUT"
                if !req.headers.contains_key("if-match")
                    && !req.headers.contains_key("if-none-match")
                    && req.headers.get("if-unmodified-since").map(String::as_str) == modified =>
            {
                204
            }
            _ => 400,
        };
        (status, headers, vec![])
    });
    for path in ["weak", "weak-dated", "missing", "missing-dated"] {
        let dav = WebDavBackend::new(&format!("{base}/{path}"), "", "").unwrap();
        let current = dav.stat().unwrap().unwrap();
        dav.upload(b"data", Some(&current.revision)).unwrap();
        assert!(matches!(
            dav.upload(b"stale", Some("W/\"v0\"")),
            Err(SyncError::Conflict)
        ));
    }
}

#[test]
fn vault_downloads_exceed_http_default_limit() {
    const SIZE: usize = 10 * 1024 * 1024 + 1;
    let base = spawn_test_server(|req| {
        let body = match req.path.as_str() {
            "/2/files/download"
            | "/drive/v3/files/id?alt=media"
            | "/me/drive/items/id/content"
            | "/vault.kdbx" => vec![42; SIZE],
            _ => br#"{"id":"id","name":"vault.kdbx","file":{}}"#.to_vec(),
        };
        (200, vec![], body)
    });
    let dropbox =
        DropboxBackend::with_endpoints("/vault.kdbx", "token", "", "", &base, &base).unwrap();
    let google =
        GoogleDriveBackend::with_endpoints("vault.kdbx", "id", "token", "", "", "", &base, &base)
            .unwrap();
    let onedrive =
        OneDriveBackend::with_endpoints("/vault.kdbx", "id", "token", "", "", &base, &base)
            .unwrap();
    let webdav = WebDavBackend::new(&format!("{base}/vault.kdbx"), "", "").unwrap();
    for backend in [&dropbox as &dyn SyncBackend, &google, &onedrive, &webdav] {
        let bytes = backend.download().unwrap();
        assert_eq!(bytes.len(), SIZE, "{}", backend.kind_label());
        assert_eq!(bytes.last(), Some(&42));
    }
}

#[test]
fn dropbox_backend_sync_lifecycle() {
    #[derive(Default)]
    struct DbxStore {
        data: Option<Vec<u8>>,
        rev: u64,
    }
    let store = Arc::new(Mutex::new(DbxStore::default()));
    let store_srv = Arc::clone(&store);

    let base = spawn_test_server(move |req| {
        if req.headers.get("authorization").map(String::as_str) != Some("Bearer dbx_tok") {
            return (401, vec![], b"unauthorized".to_vec());
        }
        let mut st = store_srv.lock().unwrap();
        match req.path.as_str() {
            "/2/files/get_metadata" => match &st.data {
                None => (
                    409,
                    vec![],
                    br#"{"error_summary": "path/not_found/."}"#.to_vec(),
                ),
                Some(d) => {
                    let json = serde_json::json!({
                        "rev": format!("rev{}", st.rev),
                        "size": d.len(),
                        "server_modified": "2026-11-25T00:00:00Z"
                    });
                    (200, vec![], json.to_string().into_bytes())
                }
            },
            "/2/files/upload" => {
                st.rev += 1;
                let len = req.body.len();
                st.data = Some(req.body);
                let json = serde_json::json!({
                    "rev": format!("rev{}", st.rev),
                    "size": len,
                    "server_modified": "2026-11-25T00:00:00Z"
                });
                (200, vec![], json.to_string().into_bytes())
            }
            "/2/files/download" => match &st.data {
                None => (409, vec![], b"not_found".to_vec()),
                Some(d) => (200, vec![], d.clone()),
            },
            _ => (404, vec![], vec![]),
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let local_path = dir.path().join("dbx.kdbx");
    let pw = master_pw();
    let vault = Vault::new("Dropbox Vault");
    vault.save_file(&local_path, &pw, None).unwrap();

    let backend =
        DropboxBackend::with_endpoints("/Apps/KeePassZ/dbx.kdbx", "dbx_tok", "", "", &base, &base)
            .unwrap();

    let r1 = sync_vault(&local_path, &pw, None, &backend, &SyncState::default()).unwrap();
    assert_eq!(r1.outcome, SyncOutcome::Uploaded);
    assert_eq!(r1.state.last_remote_rev.as_deref(), Some("rev1"));

    let r2 = sync_vault(&local_path, &pw, None, &backend, &r1.state).unwrap();
    assert_eq!(r2.outcome, SyncOutcome::UpToDate);
}

#[test]
fn google_drive_backend_sync_lifecycle() {
    #[derive(Default)]
    struct GdStore {
        data: Option<Vec<u8>>,
        ver: u64,
    }
    let store = Arc::new(Mutex::new(GdStore::default()));
    let store_srv = Arc::clone(&store);

    let base = spawn_test_server(move |req| {
        if req.headers.get("authorization").map(String::as_str) != Some("Bearer gd_tok") {
            return (401, vec![], b"unauthorized".to_vec());
        }
        let mut st = store_srv.lock().unwrap();
        if req.method == "GET" && req.path.starts_with("/drive/v3/files?") {
            let files = match &st.data {
                None => serde_json::json!([]),
                Some(d) => serde_json::json!([{
                    "id": "file123",
                    "md5Checksum": format!("md5_{}", st.ver),
                    "size": d.len().to_string(),
                }]),
            };
            return (
                200,
                vec![],
                serde_json::json!({ "files": files })
                    .to_string()
                    .into_bytes(),
            );
        }
        if req.method == "GET" && req.path.starts_with("/drive/v3/files/file123") {
            if req.path.contains("alt=media") {
                return match &st.data {
                    None => (404, vec![], vec![]),
                    Some(d) => (200, vec![], d.clone()),
                };
            }
            return match &st.data {
                None => (404, vec![], vec![]),
                Some(d) => (
                    200,
                    vec![],
                    serde_json::json!({
                        "id": "file123",
                        "md5Checksum": format!("md5_{}", st.ver),
                        "size": d.len().to_string(),
                    })
                    .to_string()
                    .into_bytes(),
                ),
            };
        }
        if req.method == "POST" && req.path.starts_with("/upload/drive/v3/files") {
            st.ver += 1;
            st.data = Some(req.body);
            return (
                200,
                vec![],
                serde_json::json!({
                    "id": "file123",
                    "md5Checksum": format!("md5_{}", st.ver),
                })
                .to_string()
                .into_bytes(),
            );
        }
        if req.method == "PATCH" && req.path.starts_with("/upload/drive/v3/files/file123") {
            st.ver += 1;
            st.data = Some(req.body);
            return (
                200,
                vec![],
                serde_json::json!({
                    "id": "file123",
                    "md5Checksum": format!("md5_{}", st.ver),
                })
                .to_string()
                .into_bytes(),
            );
        }
        (404, vec![], vec![])
    });

    let dir = tempfile::tempdir().unwrap();
    let local_path = dir.path().join("gd.kdbx");
    let pw = master_pw();
    let mut vault = Vault::new("Drive Vault");
    vault.save_file(&local_path, &pw, None).unwrap();

    let backend = GoogleDriveBackend::with_endpoints(
        "gd.kdbx",
        "",
        "gd_tok",
        "",
        "",
        "",
        &base,
        &format!("{base}/token"),
    )
    .unwrap();

    let r1 = sync_vault(&local_path, &pw, None, &backend, &SyncState::default()).unwrap();
    assert_eq!(r1.outcome, SyncOutcome::Uploaded);
    assert_eq!(r1.state.last_remote_rev.as_deref(), Some("md5_1"));
    assert_eq!(r1.resolved_remote_id.as_deref(), Some("file123"));

    vault
        .add_entry(EntryDraft {
            title: "Drive Item".into(),
            username: "u".into(),
            password: "p".into(),
            ..Default::default()
        })
        .unwrap();
    vault.save_file(&local_path, &pw, None).unwrap();

    let r2 = sync_vault(&local_path, &pw, None, &backend, &r1.state).unwrap();
    assert_eq!(r2.outcome, SyncOutcome::Pushed);
    assert_eq!(r2.state.last_remote_rev.as_deref(), Some("md5_2"));
}

#[test]
fn dropbox_auto_refreshes_expired_token_and_lists_kdbx_files() {
    #[derive(Default)]
    struct State {
        data: Option<Vec<u8>>,
        rev: u64,
    }
    let state = Arc::new(Mutex::new(State::default()));
    let state_srv = Arc::clone(&state);

    let base = spawn_test_server(move |req| {
        if req.path == "/oauth2/token" {
            let body = String::from_utf8_lossy(&req.body);
            if body.contains("refresh_token=rt_valid") {
                return (
                    200,
                    vec![],
                    serde_json::json!({ "access_token": "fresh_tok_999" })
                        .to_string()
                        .into_bytes(),
                );
            }
            return (401, vec![], b"bad refresh".to_vec());
        }
        if req.headers.get("authorization").map(String::as_str) != Some("Bearer fresh_tok_999") {
            return (401, vec![], b"expired_access_token".to_vec());
        }
        let mut st = state_srv.lock().unwrap();
        match req.path.as_str() {
            "/2/files/get_metadata" => match &st.data {
                None => (
                    409,
                    vec![],
                    br#"{"error_summary":"path/not_found/."}"#.to_vec(),
                ),
                Some(d) => (
                    200,
                    vec![],
                    serde_json::json!({ "rev": format!("r{}", st.rev), "size": d.len() })
                        .to_string()
                        .into_bytes(),
                ),
            },
            "/2/files/upload" => {
                st.rev += 1;
                let len = req.body.len();
                st.data = Some(req.body);
                (
                    200,
                    vec![],
                    serde_json::json!({ "rev": format!("r{}", st.rev), "size": len })
                        .to_string()
                        .into_bytes(),
                )
            }
            "/2/files/search_v2" => (
                200,
                vec![],
                serde_json::json!({
                    "matches": [
                        {
                            "metadata": {
                                ".tag": "metadata",
                                "metadata": {
                                    ".tag": "file",
                                    "name": "Personal.kdbx",
                                    "path_display": "/CustomDir/Sub/Personal.kdbx",
                                    "size": 2048
                                }
                            }
                        }
                    ],
                    "cursor": "",
                    "has_more": false
                })
                .to_string()
                .into_bytes(),
            ),
            "/2/files/list_folder" => (
                200,
                vec![],
                serde_json::json!({
                    "entries": [
                        { ".tag": "file", "name": "Root.kdbx", "path_display": "/Root.kdbx", "size": 1024 },
                        { ".tag": "file", "name": "notes.txt", "path_display": "/notes.txt", "size": 12 },
                        { ".tag": "folder", "name": "CustomDir", "path_display": "/CustomDir" }
                    ],
                    "cursor": "",
                    "has_more": false
                })
                .to_string()
                .into_bytes(),
            ),
            _ => (404, vec![], vec![]),
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let local_path = dir.path().join("Personal.kdbx");
    let pw = master_pw();
    Vault::new("Personal")
        .save_file(&local_path, &pw, None)
        .unwrap();

    let backend = DropboxBackend::with_endpoints(
        "/Apps/KeePassZ/Personal.kdbx",
        "expired_old_tok",
        "rt_valid",
        "my_app_key",
        &base,
        &base,
    )
    .unwrap();

    let res = sync_vault(&local_path, &pw, None, &backend, &SyncState::default()).unwrap();
    assert_eq!(res.outcome, SyncOutcome::Uploaded);
    assert_eq!(res.refreshed_access_token.as_deref(), Some("fresh_tok_999"));

    let files = backend.list_kdbx_files().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "Personal.kdbx");
    assert_eq!(files[0].path_or_id, "/CustomDir/Sub/Personal.kdbx");

    let entries = backend.list_folder("/").unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries[0].is_folder);
    assert_eq!(entries[0].name, "CustomDir");
    assert!(!entries[1].is_folder);
    assert_eq!(entries[1].name, "Root.kdbx");
}

#[test]
fn oauth_pkce_loopback_callback_and_dropbox_code_exchange() {
    use keepassz_core::sync::oauth::{
        exchange_dropbox_code, generate_pkce, generate_state, wait_for_oauth_callback,
    };

    let token_srv = spawn_test_server(|req| match req.path.as_str() {
        "/oauth2/token" => {
            let body = String::from_utf8_lossy(&req.body);
            assert!(body.contains("code=auth_code_42"));
            assert!(body.contains("code_verifier="));
            (
                200,
                vec![],
                serde_json::json!({
                    "access_token": "acc_123",
                    "refresh_token": "ref_456"
                })
                .to_string()
                .into_bytes(),
            )
        }
        "/2/users/get_current_account" => (
            200,
            vec![],
            serde_json::json!({
                "email": "yayugu@example.com",
                "name": { "display_name": "Yayugu" }
            })
            .to_string()
            .into_bytes(),
        ),
        _ => (404, vec![], vec![]),
    });

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let cb_port = listener.local_addr().unwrap().port();
    let pkce = generate_pkce();
    let state = generate_state();
    let state_for_browser = state.clone();

    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(80));
        let cb_url = format!(
            "http://127.0.0.1:{cb_port}/oauth/dropbox/callback?code=auth_code_42&state={state_for_browser}"
        );
        let resp = ureq::get(&cb_url).call().unwrap();
        assert_eq!(resp.status().as_u16(), 200);
    });

    let code = wait_for_oauth_callback(
        listener,
        "/oauth/dropbox/callback",
        &state,
        std::time::Duration::from_secs(5),
    )
    .unwrap();
    assert_eq!(code, "auth_code_42");

    let tokens = exchange_dropbox_code(
        &format!("{token_srv}/oauth2/token"),
        &format!("{token_srv}/2/users/get_current_account"),
        "app_key_demo",
        &code,
        &pkce.verifier,
        &format!("http://127.0.0.1:{cb_port}/oauth/dropbox/callback"),
    )
    .unwrap();
    assert_eq!(tokens.access_token, "acc_123");
    assert_eq!(tokens.refresh_token, "ref_456");
    assert_eq!(tokens.account_label, "yayugu@example.com");

    let cancel_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let cancel_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cancel_trigger = Arc::clone(&cancel_flag);
    thread::spawn(move || {
        thread::sleep(std::time::Duration::from_millis(60));
        cancel_trigger.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let err = keepassz_core::sync::oauth::wait_for_oauth_callback_cancellable(
        cancel_listener,
        "/oauth/dropbox/callback",
        "st_cancel",
        std::time::Duration::from_secs(30),
        &cancel_flag,
    )
    .unwrap_err();
    assert!(matches!(err, keepassz_core::SyncError::Cancelled));
}

#[test]
fn google_oauth_uses_drive_file_scope_and_optional_picker() {
    use keepassz_core::sync::oauth::{build_google_auth_url, generate_pkce};

    let pkce = generate_pkce();
    let picker_url = build_google_auth_url(
        "cid_123",
        &pkce,
        "st_1",
        "http://127.0.0.1:53682/oauth/google/callback",
        true,
    )
    .unwrap();
    assert!(picker_url.contains("drive.file"));
    assert!(!picker_url.contains("userinfo.email"));
    assert!(picker_url.contains("trigger_onepick=true"));
    assert!(GOOGLE_DRIVE_SCOPE.ends_with("/drive.file"));

    let upload_url = build_google_auth_url(
        "cid_123",
        &pkce,
        "st_2",
        "http://127.0.0.1:53682/oauth/google/callback",
        false,
    )
    .unwrap();
    assert!(upload_url.contains("drive.file"));
    assert!(!upload_url.contains("trigger_onepick"));
}

#[test]
fn onedrive_backend_sync_refresh_rotation_and_conflict_merge() {
    #[derive(Default)]
    struct OdStore {
        data: Option<Vec<u8>>,
        ver: u64,
    }
    let store = Arc::new(Mutex::new(OdStore::default()));
    let store_srv = Arc::clone(&store);

    let base = spawn_test_server(move |req| {
        if req.path == "/token" {
            let body = String::from_utf8_lossy(&req.body);
            if body.contains("refresh_token=rt_old") {
                return (
                    200,
                    vec![],
                    serde_json::json!({
                        "access_token": "od_fresh_tok",
                        "refresh_token": "rt_rotated"
                    })
                    .to_string()
                    .into_bytes(),
                );
            }
            return (401, vec![], b"bad refresh".to_vec());
        }
        if req.headers.get("authorization").map(String::as_str) != Some("Bearer od_fresh_tok") {
            return (401, vec![], b"expired".to_vec());
        }

        let mut st = store_srv.lock().unwrap();
        if req.method == "GET" && req.path.starts_with("/me/drive/root/children") {
            return (
                200,
                vec![],
                serde_json::json!({
                    "value": [
                        {
                            "id": "folder_1",
                            "name": "KeePassZ",
                            "parentReference": { "path": "/drive/root:" },
                            "folder": { "childCount": 1 }
                        },
                        {
                            "id": "file_ignore",
                            "name": "readme.txt",
                            "parentReference": { "path": "/drive/root:" },
                            "file": {}
                        }
                    ]
                })
                .to_string()
                .into_bytes(),
            );
        }
        if req.method == "GET" && req.path.starts_with("/me/drive/root/search") {
            let items = match &st.data {
                None => serde_json::json!([]),
                Some(d) => serde_json::json!([{
                    "id": "od_item_1",
                    "name": "Personal.kdbx",
                    "size": d.len(),
                    "eTag": format!("\"od_v{}\"", st.ver),
                    "parentReference": { "path": "/drive/root:/KeePassZ" },
                    "file": {}
                }]),
            };
            return (
                200,
                vec![],
                serde_json::json!({ "value": items })
                    .to_string()
                    .into_bytes(),
            );
        }
        if req.method == "GET" && req.path.starts_with("/me/drive/items/od_item_1/content") {
            return match &st.data {
                None => (404, vec![], vec![]),
                Some(d) => (200, vec![], d.clone()),
            };
        }
        if req.method == "GET"
            && (req
                .path
                .starts_with("/me/drive/root:/KeePassZ/Personal.kdbx")
                || req.path.starts_with("/me/drive/items/od_item_1"))
        {
            return match &st.data {
                None => (404, vec![], vec![]),
                Some(d) => (
                    200,
                    vec![],
                    serde_json::json!({
                        "id": "od_item_1",
                        "name": "Personal.kdbx",
                        "size": d.len(),
                        "eTag": format!("\"od_v{}\"", st.ver)
                    })
                    .to_string()
                    .into_bytes(),
                ),
            };
        }
        if req.method == "PUT"
            && (req
                .path
                .starts_with("/me/drive/root:/KeePassZ/Personal.kdbx:/content")
                || req.path.starts_with("/me/drive/items/od_item_1/content"))
        {
            if let Some(if_match) = req.headers.get("if-match") {
                let current = format!("\"od_v{}\"", st.ver);
                if if_match != &current {
                    return (412, vec![], b"etag mismatch".to_vec());
                }
            }
            st.ver += 1;
            let len = req.body.len();
            st.data = Some(req.body);
            return (
                200,
                vec![],
                serde_json::json!({
                    "id": "od_item_1",
                    "name": "Personal.kdbx",
                    "size": len,
                    "eTag": format!("\"od_v{}\"", st.ver)
                })
                .to_string()
                .into_bytes(),
            );
        }
        (404, vec![], vec![])
    });

    let dir = tempfile::tempdir().unwrap();
    let local_path = dir.path().join("Personal.kdbx");
    let pw = master_pw();
    let mut vault = Vault::new("OneDrive Vault");
    vault
        .add_entry(EntryDraft {
            title: "Initial".into(),
            username: "u".into(),
            password: "p".into(),
            ..Default::default()
        })
        .unwrap();
    vault.save_file(&local_path, &pw, None).unwrap();

    let backend = OneDriveBackend::with_endpoints(
        "/KeePassZ/Personal.kdbx",
        "",
        "expired_tok",
        "rt_old",
        "od_cid",
        &base,
        &format!("{base}/token"),
    )
    .unwrap();

    let r1 = sync_vault(&local_path, &pw, None, &backend, &SyncState::default()).unwrap();
    assert_eq!(r1.outcome, SyncOutcome::Uploaded);
    assert_eq!(r1.refreshed_access_token.as_deref(), Some("od_fresh_tok"));
    assert_eq!(r1.refreshed_refresh_token.as_deref(), Some("rt_rotated"));
    assert_eq!(r1.resolved_remote_id.as_deref(), Some("od_item_1"));

    let files = backend.list_kdbx_files().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "Personal.kdbx");
    assert_eq!(files[0].path_or_id, "od_item_1");
    assert_eq!(
        files[0].display_path.as_deref(),
        Some("/KeePassZ/Personal.kdbx")
    );

    let root_entries = backend.list_folder("/").unwrap();
    assert_eq!(root_entries.len(), 1);
    assert!(root_entries[0].is_folder);
    assert_eq!(root_entries[0].display_path, "/KeePassZ");

    let mut remote_v = Vault::open_file(&local_path, &pw, None).unwrap();
    remote_v
        .add_entry(EntryDraft {
            title: "Phone Edit".into(),
            username: "p".into(),
            password: "pw".into(),
            ..Default::default()
        })
        .unwrap();
    {
        let mut st = store.lock().unwrap();
        st.ver += 1;
        st.data = Some(remote_v.save_bytes(&pw, None).unwrap());
    }
    vault
        .add_entry(EntryDraft {
            title: "Desktop Edit".into(),
            username: "d".into(),
            password: "pw".into(),
            ..Default::default()
        })
        .unwrap();
    vault.save_file(&local_path, &pw, None).unwrap();

    let r2 = sync_vault(&local_path, &pw, None, &backend, &r1.state).unwrap();
    assert!(matches!(r2.outcome, SyncOutcome::Merged { .. }));
    let merged = r2.updated_vault.unwrap();
    let titles: Vec<String> = merged
        .search_entries("")
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert_eq!(titles, vec!["Desktop Edit", "Initial", "Phone Edit"]);
}
