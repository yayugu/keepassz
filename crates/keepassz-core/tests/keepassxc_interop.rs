use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use keepassz_core::{EntryDraft, SidebarFilter, SortField, Vault};
use secrecy::{ExposeSecret, SecretString};

const PASSWORD: &str = "interop-test-pw";

fn pw() -> SecretString {
    SecretString::from(PASSWORD.to_string())
}

fn have_cli() -> bool {
    let found = Command::new("keepassxc-cli")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !found {
        eprintln!("skipped: keepassxc-cli is not installed");
    }
    found
}

fn cli(args: &[&str]) -> String {
    let mut child = Command::new("keepassxc-cli")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn keepassxc-cli");
    writeln!(child.stdin.take().unwrap(), "{PASSWORD}").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "keepassxc-cli {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn path_str(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn keepassz_vault(path: &Path) {
    let mut v = Vault::new("Shared");
    for title in ["Mail", "Shop", "Bank"] {
        v.add_entry(EntryDraft {
            title: title.into(),
            username: "me".into(),
            password: format!("{title}-0"),
            ..Default::default()
        })
        .unwrap();
    }
    v.save_file(path, &pw(), None).unwrap();
    // KDBX timestamps have 1s resolution; wait so subsequent edits sort strictly newer.
    std::thread::sleep(Duration::from_millis(1100));
}

fn id_of(v: &Vault, title: &str) -> uuid::Uuid {
    v.search_entries("")
        .into_iter()
        .find(|e| e.title == title)
        .unwrap_or_else(|| panic!("no entry {title}"))
        .id
}

fn titles(v: &Vault, filter: SidebarFilter) -> Vec<String> {
    v.list_entries(&filter, "", SortField::Title)
        .into_iter()
        .map(|e| e.title)
        .collect()
}

#[test]
fn keepassz_save_keeps_what_keepassxc_changed_meanwhile() {
    if !have_cli() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Vault.kdbx");
    keepassz_vault(&path);
    let (mut ours, sha) = Vault::open_file_with_sha256(&path, &pw(), None).unwrap();

    let p = path_str(&path);
    cli(&["add", "-q", "-u", "xc", p, "From KeePassXC"]);
    cli(&["rm", "-q", p, "Shop"]);

    let mail = id_of(&ours, "Mail");
    let detail = ours.get_entry(mail).unwrap();
    ours.update_entry(
        mail,
        EntryDraft {
            title: detail.title,
            username: detail.username,
            password: "changed-in-keepassz".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let report = ours
        .save_file_merging(&path, &pw(), None, Some(&sha))
        .unwrap();
    assert!(report.merged_external.is_some());

    let reopened = Vault::open_file(&path, &pw(), None).unwrap();
    assert_eq!(
        titles(&reopened, SidebarFilter::All),
        ["Bank", "From KeePassXC", "Mail"]
    );
    assert_eq!(titles(&reopened, SidebarFilter::Trash), ["Shop"]);
    let listing = cli(&["ls", "-q", "-R", "-f", p]);
    assert!(listing.contains("Recycle Bin/Shop"), "{listing}");
    let shown = cli(&["show", "-q", "-s", "-a", "Password", p, "Mail"]);
    assert_eq!(shown.trim(), "changed-in-keepassz");
}

#[test]
fn keepassxc_merge_applies_keepassz_trash_and_archive_moves() {
    if !have_cli() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let ours_path = dir.path().join("KeePassZ.kdbx");
    let theirs_path = dir.path().join("KeePassXC.kdbx");
    keepassz_vault(&ours_path);
    std::fs::copy(&ours_path, &theirs_path).unwrap();

    let mut ours = Vault::open_file(&ours_path, &pw(), None).unwrap();
    ours.move_to_trash(id_of(&ours, "Shop")).unwrap();
    ours.archive_entry(id_of(&ours, "Bank")).unwrap();
    ours.save_file(&ours_path, &pw(), None).unwrap();
    cli(&["add", "-q", path_str(&theirs_path), "From KeePassXC"]);

    cli(&[
        "merge",
        "-q",
        "-s",
        path_str(&theirs_path),
        path_str(&ours_path),
    ]);

    let listing = cli(&["ls", "-q", "-R", "-f", path_str(&theirs_path)]);
    for expected in ["Recycle Bin/Shop", "Archive/Bank", "From KeePassXC", "Mail"] {
        assert!(
            listing.lines().any(|l| l == expected),
            "{expected} missing:\n{listing}"
        );
    }
    let merged = Vault::open_file(&theirs_path, &pw(), None).unwrap();
    assert_eq!(titles(&merged, SidebarFilter::Archive), ["Bank"]);
    // KeePassXC's Merger does not propagate Meta/RecycleBinUUID, so the merged bin becomes a regular group.
    assert_eq!(merged.trash_count(), 0);
    let bin = merged
        .groups()
        .into_iter()
        .find(|g| g.name == "Recycle Bin")
        .unwrap();
    assert_eq!(titles(&merged, SidebarFilter::Group(bin.id)), ["Shop"]);
    assert_eq!(
        merged
            .get_entry(id_of(&merged, "Mail"))
            .unwrap()
            .password
            .expose_secret(),
        "Mail-0"
    );
}
