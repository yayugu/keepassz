use std::{env, fs, sync::Mutex};

use keepassz_core::{
    EntryDraft, RemoteMeta, SyncBackend, SyncError, SyncOutcome, SyncState, Vault, WebDavBackend,
    sync::SyncResultVal, sync_vault,
};
use secrecy::SecretString;

fn url(name: &str) -> String {
    let base = env::var("DAV_URL").unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    format!("{base}/{name}.kdbx")
}

fn settle() {
    std::thread::sleep(std::time::Duration::from_millis(2100));
}

fn overwrite(name: &str, bytes: &[u8]) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let credentials = format!(
        "{}:{}",
        env::var("DAV_USER").unwrap(),
        env::var("DAV_PASSWORD").unwrap()
    );
    ureq::put(url(name))
        .header(
            "Authorization",
            format!("Basic {}", STANDARD.encode(credentials)),
        )
        .send(bytes)
        .unwrap();
}

fn backend(name: &str) -> WebDavBackend {
    WebDavBackend::new(
        &url(name),
        &env::var("DAV_USER").unwrap(),
        &env::var("DAV_PASSWORD").unwrap(),
    )
    .unwrap()
}

fn password() -> SecretString {
    SecretString::from(env::var("DAV_PASSWORD").unwrap())
}

fn add(v: &mut Vault, title: &str) -> uuid::Uuid {
    v.add_entry(EntryDraft {
        title: title.into(),
        ..Default::default()
    })
    .unwrap()
}

#[test]
#[ignore = "requires disposable WebDAV server"]
fn two_devices_encoded_filename() {
    let dav = backend("%E9%87%91%E5%BA%AB%20%23%25");
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.kdbx");
    let b = dir.path().join("b.kdbx");
    let pw = password();
    let mut va = Vault::new("Shared");
    add(&mut va, "initial");
    va.save_file(&a, &pw, None).unwrap();
    let first = sync_vault(&a, &pw, None, &dav, &SyncState::default()).unwrap();
    assert_eq!(first.outcome, SyncOutcome::Uploaded);
    settle();
    let baseline = sync_vault(&a, &pw, None, &dav, &first.state).unwrap();
    assert_eq!(baseline.outcome, SyncOutcome::UpToDate);
    fs::write(&b, dav.download().unwrap()).unwrap();
    let mut vb = Vault::open_file(&b, &pw, None).unwrap();
    add(&mut va, "desktop");
    add(&mut vb, "phone");
    va.save_file(&a, &pw, None).unwrap();
    vb.save_file(&b, &pw, None).unwrap();
    let push = sync_vault(&a, &pw, None, &dav, &baseline.state).unwrap();
    settle();
    let merge = sync_vault(&b, &pw, None, &dav, &baseline.state).unwrap();
    assert!(matches!(merge.outcome, SyncOutcome::Merged { .. }));
    assert!(merge.backup_path.unwrap().exists());
    let pull = sync_vault(&a, &pw, None, &dav, &push.state).unwrap();
    assert_eq!(pull.outcome, SyncOutcome::Pulled);
    assert_eq!(fs::read(&a).unwrap(), dav.download().unwrap());
    let titles: Vec<_> = Vault::open_file(&a, &pw, None)
        .unwrap()
        .search_entries("")
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert_eq!(titles, ["desktop", "initial", "phone"]);
    assert_eq!(
        push.outcome,
        SyncOutcome::Pushed,
        "entries survived, but local-only edit was not a clean push"
    );
}

#[test]
#[ignore = "requires disposable WebDAV server"]
fn invalid_remote_preserves_local_file() {
    let dav = backend("corrupt");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.kdbx");
    let pw = password();
    Vault::new("Local").save_file(&path, &pw, None).unwrap();
    let original = fs::read(&path).unwrap();
    let first = sync_vault(&path, &pw, None, &dav, &SyncState::default()).unwrap();
    settle();
    overwrite("corrupt", b"invalid");
    let result = sync_vault(&path, &pw, None, &dav, &first.state).map(|r| r.outcome);
    assert!(fs::read(path).unwrap() == original);
    assert!(
        matches!(result, Err(SyncError::Vault(_))),
        "unexpected {result:?}, initial {:?}, HEAD {:?}",
        first.state.last_remote_rev,
        dav.stat()
    );
}

#[test]
#[ignore = "requires disposable WebDAV server"]
fn wrong_password() {
    let dav = WebDavBackend::new(&url("auth"), &env::var("DAV_USER").unwrap(), "").unwrap();
    assert!(matches!(dav.stat(), Err(SyncError::AuthFailed(_))));
}

#[test]
#[ignore = "requires disposable WebDAV server"]
fn large_attachment() {
    let dav = backend("large");
    let pw = password();
    let mut v = Vault::new("Large");
    let id = add(&mut v, "attachment");
    let mut data = vec![0; 20 * 1024 * 1024];
    getrandom::fill(&mut data).unwrap();
    v.add_attachment(id, "file", data.clone()).unwrap();
    let bytes = v.save_bytes(&pw, None).unwrap();
    dav.upload(&bytes, None).unwrap();
    assert_eq!(dav.stat().unwrap().unwrap().size, Some(bytes.len() as u64));
    let copy = Vault::open_bytes(&dav.download().unwrap(), &pw, None).unwrap();
    assert!(copy.get_attachment_data(id, "file").unwrap() == data);
}

struct ConcurrentWriter {
    name: String,
    dav: WebDavBackend,
    competing: Mutex<Option<Vec<u8>>>,
}
impl SyncBackend for ConcurrentWriter {
    fn kind_label(&self) -> &'static str {
        "WebDAV"
    }
    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        self.dav.stat()
    }
    fn download(&self) -> SyncResultVal<Vec<u8>> {
        self.dav.download()
    }
    fn upload(&self, bytes: &[u8], rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        if let Some(other) = self.competing.lock().unwrap().take() {
            overwrite(&self.name, &other);
        }
        self.dav.upload(bytes, rev)
    }
}

fn check_race(name: &str, existing: bool) {
    let dav = backend(name);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local.kdbx");
    let pw = password();
    let mut v = Vault::new("Race");
    v.save_file(&path, &pw, None).unwrap();
    let mut local = Vault::open_file(&path, &pw, None).unwrap();
    add(&mut local, "local");
    local.save_file(&path, &pw, None).unwrap();
    if existing {
        add(&mut v, "remote");
        dav.upload(&v.save_bytes(&pw, None).unwrap(), None).unwrap();
        settle();
    }
    add(&mut v, "concurrent");
    let race = ConcurrentWriter {
        name: name.into(),
        dav,
        competing: Mutex::new(Some(v.save_bytes(&pw, None).unwrap())),
    };
    let result = sync_vault(&path, &pw, None, &race, &SyncState::default()).unwrap();
    assert!(matches!(result.outcome, SyncOutcome::Merged { .. }));
    let bytes = race.download().unwrap();
    assert!(fs::read(&path).unwrap() == bytes);
    let remote = Vault::open_bytes(&bytes, &pw, None).unwrap();
    assert_eq!(remote.search_entries("concurrent").len(), 1);
    assert_eq!(remote.search_entries("local").len(), 1);
    assert_eq!(remote.search_entries("remote").len(), usize::from(existing));
}

#[test]
#[ignore = "requires disposable WebDAV server"]
fn concurrent_creation() {
    check_race("create", false);
}

#[test]
#[ignore = "requires disposable WebDAV server"]
fn concurrent_edit_during_merge() {
    check_race("merge", true);
}
