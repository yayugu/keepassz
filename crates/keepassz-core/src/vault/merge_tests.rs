//! Merge tests: two copies of one vault (two devices, or KeePassZ and another app on the same
//! file) change independently and are then merged, the way `sync_vault` and
//! `Vault::save_file_merging` do.
//!
//! KDBX timestamps have one-second resolution and every operation stamps `Times::now()`, so
//! after each operation [`stamp`] rewrites what it wrote to a logical clock. That makes "which
//! side changed it last" deterministic without sleeping.

use std::collections::{BTreeMap, HashMap};

use chrono::DateTime;
use keepass::config::KdfConfig;
use keepass::db::EntryId;
use proptest::prelude::*;

use super::*;

const LOGICAL_EPOCH: i64 = 1_600_000_000; // 2020-09-13
/// Timestamps after this were written by the operation under test (wall clock).
const FRESH_AFTER: i64 = 1_700_000_000; // 2023-11-14

fn at(k: u32) -> NaiveDateTime {
    DateTime::from_timestamp(LOGICAL_EPOCH + i64::from(k) * 60, 0)
        .unwrap()
        .naive_utc()
}

fn is_fresh(t: &NaiveDateTime) -> bool {
    t.and_utc().timestamp() > FRESH_AFTER
}

fn restamp(t: &mut Option<NaiveDateTime>, to: NaiveDateTime) {
    if t.as_ref().is_some_and(is_fresh) {
        *t = Some(to);
    }
}

fn restamp_times(times: &mut Times, to: NaiveDateTime) {
    restamp(&mut times.creation, to);
    restamp(&mut times.last_modification, to);
    restamp(&mut times.last_access, to);
    restamp(&mut times.location_changed, to);
    if is_fresh(&times.expiry) {
        times.expiry = to;
    }
}

fn restamp_custom_data(items: &mut HashMap<String, CustomDataItem>, to: NaiveDateTime) {
    for item in items.values_mut() {
        restamp(&mut item.last_modification_time, to);
    }
}

/// Rewrite every timestamp the last operation wrote (wall clock) to logical time `k`.
fn stamp(v: &mut Vault, k: u32) {
    let to = at(k);
    let db = &mut v.db;
    let entry_ids: Vec<EntryId> = db.iter_all_entries().map(|e| e.id()).collect();
    for id in entry_ids {
        let mut e = db.entry_mut(id).unwrap();
        restamp_times(&mut e.times, to);
        restamp_custom_data(&mut e.custom_data, to);
        // Versions are filed before an edit, so they only ever carry logical times.
        for old in e.history.iter().flat_map(|h| h.get_entries()) {
            assert!(
                !old.times.last_modification.as_ref().is_some_and(is_fresh),
                "a history version carries a wall-clock timestamp"
            );
        }
    }
    let group_ids: Vec<GroupId> = db.iter_all_groups().map(|g| g.id()).collect();
    for id in group_ids {
        let mut g = db.group_mut(id).unwrap();
        restamp_times(&mut g.times, to);
        restamp_custom_data(&mut g.custom_data, to);
    }
    for t in db.deleted_objects.values_mut() {
        restamp(t, to);
    }
    let m = &mut db.meta;
    for t in [
        &mut m.database_name_changed,
        &mut m.database_description_changed,
        &mut m.default_username_changed,
        &mut m.master_key_changed,
        &mut m.recyclebin_changed,
        &mut m.entry_templates_group_changed,
        &mut m.settings_changed,
    ] {
        restamp(t, to);
    }
    restamp_custom_data(&mut m.custom_data, to);
}

/// The common starting point of both copies: two groups, four logins, no Recycle Bin or Archive
/// yet (they are created on first use).
fn base() -> Vault {
    let mut v = Vault::new("Base");
    v.db.config.kdf_config = KdfConfig::Aes { rounds: 1 };
    let work = v.add_group("Work");
    let home = v.add_group("Home");
    for (title, group) in [
        ("Mail", None),
        ("Bank", Some(work)),
        ("Router", Some(home)),
        ("Shop", None),
    ] {
        v.add_entry(EntryDraft {
            title: title.into(),
            username: "me".into(),
            password: format!("{title}-0"),
            group_id: group,
            ..Default::default()
        })
        .unwrap();
    }
    stamp(&mut v, 0);
    v
}

fn pw() -> SecretString {
    SecretString::from("merge-test".to_string())
}

fn entry_ids(v: &Vault) -> Vec<Uuid> {
    let mut ids = Vec::new();
    collect_entry_ids(v.db.root(), &mut ids);
    ids.sort();
    ids
}

/// Entries ordered by title (UUIDs are random per run, titles are not), so a generated
/// operation always picks the same entry.
fn entries_by_title(v: &Vault) -> Vec<Uuid> {
    let mut entries: Vec<(String, Uuid)> =
        v.db.iter_all_entries()
            .map(|e| (e.get_title().unwrap_or_default().to_string(), e.id().uuid()))
            .collect();
    entries.sort();
    entries.into_iter().map(|(_, id)| id).collect()
}

fn id_of(v: &Vault, title: &str) -> Uuid {
    v.db.iter_all_entries()
        .find(|e| e.get_title() == Some(title))
        .unwrap_or_else(|| panic!("no entry titled {title}"))
        .id()
        .uuid()
}

fn group_named(v: &Vault, name: &str) -> Uuid {
    v.db.iter_all_groups()
        .find(|g| g.name == name)
        .unwrap_or_else(|| panic!("no group named {name}"))
        .id()
        .uuid()
}

fn parent_of(v: &Vault, id: Uuid) -> Option<Uuid> {
    v.db.entry(id.into()).map(|e| e.parent().id().uuid())
}

fn has_entry(v: &Vault, id: Uuid) -> bool {
    v.db.entry(id.into()).is_some()
}

fn password_of(v: &Vault, id: Uuid) -> String {
    v.db.entry(id.into())
        .and_then(|e| e.get_password().map(str::to_string))
        .unwrap_or_default()
}

fn history_passwords(v: &Vault, id: Uuid) -> Vec<String> {
    let Some(e) = v.db.entry(id.into()) else {
        return Vec::new();
    };
    e.history
        .iter()
        .flat_map(|h| h.get_entries())
        .filter_map(|old| old.get_password().map(str::to_string))
        .collect()
}

fn draft_of(v: &Vault, id: Uuid) -> EntryDraft {
    let d = v.get_entry(id).unwrap();
    EntryDraft {
        title: d.title,
        username: d.username,
        password: d.password.expose_secret().to_string(),
        url: d.url,
        totp_uri: d.totp_uri,
        notes: d.notes,
        custom_fields: d.custom_fields,
        attachments: None,
        tags: d.tags,
        favorite: d.favorite,
        group_id: None,
        icon_choice: EntryIconChoice::Unchanged,
    }
}

fn set_password(v: &mut Vault, id: Uuid, password: &str) {
    let mut draft = draft_of(v, id);
    draft.password = password.into();
    v.update_entry(id, draft).unwrap();
}

/// `dest` with `source` merged in, as `sync_vault` does with (local, remote).
fn merged(dest: &Vault, source: &Vault, k: u32) -> Vault {
    let mut m = dest.clone();
    m.merge_from(source).unwrap();
    stamp(&mut m, k);
    m
}

/// Everything a user could see, keyed by UUID (no timestamps, usage counts, or history).
#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    name: String,
    custom_data: BTreeMap<String, String>,
    recycle_bin: Option<Uuid>,
    groups: BTreeMap<Uuid, (Option<Uuid>, String)>,
    entries: BTreeMap<Uuid, (Uuid, EntryContent)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct EntryContent {
    fields: BTreeMap<String, String>,
    tags: Vec<String>,
    attachments: BTreeMap<String, Vec<u8>>,
}

fn content(e: &keepass::db::Entry) -> EntryContent {
    let mut tags = e.tags.clone();
    tags.sort();
    EntryContent {
        fields: e
            .fields
            .iter()
            .map(|(k, v)| (k.clone(), v.get().clone()))
            .collect(),
        tags,
        attachments: BTreeMap::new(),
    }
}

fn entry_content(v: &Vault, id: Uuid) -> EntryContent {
    let e = v.db.entry(id.into()).unwrap();
    let mut c = content(&e);
    c.attachments = e
        .attachments_named()
        .map(|(name, att)| (name.to_string(), att.data.get().clone()))
        .collect();
    c
}

fn snapshot(v: &Vault) -> Snapshot {
    Snapshot {
        name: v.name().to_string(),
        custom_data: v
            .db
            .meta
            .custom_data
            .iter()
            .map(|(k, item)| (k.clone(), format!("{:?}", item.value)))
            .collect(),
        recycle_bin: v.db.meta.recyclebin_uuid,
        groups: v
            .db
            .iter_all_groups()
            .map(|g| {
                let parent = g.parent().map(|p| p.id().uuid());
                (g.id().uuid(), (parent, g.name.clone()))
            })
            .collect(),
        entries: entry_ids(v)
            .into_iter()
            .map(|id| (id, (parent_of(v, id).unwrap(), entry_content(v, id))))
            .collect(),
    }
}

// --- Scenarios -------------------------------------------------------------------------------

#[test]
fn concurrent_edits_keep_the_newer_version_and_file_the_older_in_history() {
    let base = base();
    let mail = id_of(&base, "Mail");
    let (mut a, mut b) = (base.clone(), base.clone());
    set_password(&mut a, mail, "from-a");
    stamp(&mut a, 1);
    set_password(&mut b, mail, "from-b");
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(password_of(&m, mail), "from-b");
        let history = history_passwords(&m, mail);
        assert!(history.contains(&"from-a".to_string()), "{history:?}");
        assert!(history.contains(&"Mail-0".to_string()), "{history:?}");
    }
}

#[test]
fn trash_on_one_side_survives_an_edit_on_the_other() {
    let base = base();
    let (mail, shop) = (id_of(&base, "Mail"), id_of(&base, "Shop"));
    let (mut a, mut b) = (base.clone(), base.clone());
    a.move_to_trash(mail).unwrap();
    stamp(&mut a, 1);
    set_password(&mut b, shop, "new-shop");
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert!(
            m.is_entry_in_trash(mail),
            "trashed entry left the Recycle Bin"
        );
        assert_eq!(m.trash_count(), 1);
        assert_eq!(password_of(&m, shop), "new-shop");
    }
}

#[test]
fn trash_on_one_side_and_edit_of_the_same_entry_on_the_other_keep_both() {
    let base = base();
    let mail = id_of(&base, "Mail");
    let (mut a, mut b) = (base.clone(), base.clone());
    a.move_to_trash(mail).unwrap();
    stamp(&mut a, 1);
    set_password(&mut b, mail, "edited-later");
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert!(m.is_entry_in_trash(mail));
        assert_eq!(password_of(&m, mail), "edited-later");
    }
}

#[test]
fn archive_unarchive_and_group_moves_propagate() {
    let base = base();
    let (mail, bank, router) = (
        id_of(&base, "Mail"),
        id_of(&base, "Bank"),
        id_of(&base, "Router"),
    );
    let home = group_named(&base, "Home");
    let (mut a, mut b) = (base.clone(), base.clone());
    a.archive_entry(mail).unwrap();
    stamp(&mut a, 1);
    a.move_entry_to_group(bank, home).unwrap();
    stamp(&mut a, 2);
    b.archive_entry(router).unwrap();
    stamp(&mut b, 3);
    b.unarchive_entry(router).unwrap();
    stamp(&mut b, 4);
    set_password(&mut b, mail, "edited");
    stamp(&mut b, 5);

    for m in [merged(&a, &b, 6), merged(&b, &a, 6)] {
        assert!(m.is_entry_in_archive(mail));
        assert_eq!(password_of(&m, mail), "edited");
        assert_eq!(parent_of(&m, bank), Some(home));
        assert_eq!(parent_of(&m, router), Some(home));
        assert_eq!(m.archive_count(), 1);
    }
}

#[test]
fn permanently_deleted_entries_stay_deleted() {
    let base = base();
    let (mail, shop) = (id_of(&base, "Mail"), id_of(&base, "Shop"));
    let (mut a, mut b) = (base.clone(), base.clone());
    a.move_to_trash(mail).unwrap();
    stamp(&mut a, 1);
    a.empty_trash();
    stamp(&mut a, 2);
    set_password(&mut b, shop, "new-shop");
    stamp(&mut b, 3);

    for m in [merged(&a, &b, 4), merged(&b, &a, 4)] {
        assert!(!has_entry(&m, mail), "deleted entry came back");
        assert_eq!(password_of(&m, shop), "new-shop");
    }
}

#[test]
fn an_entry_edited_after_it_was_deleted_elsewhere_is_kept() {
    let base = base();
    let mail = id_of(&base, "Mail");
    let (mut a, mut b) = (base.clone(), base.clone());
    a.move_to_trash(mail).unwrap();
    a.delete_permanently(mail).unwrap();
    stamp(&mut a, 1);
    set_password(&mut b, mail, "still-needed");
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(password_of(&m, mail), "still-needed");
    }
}

#[test]
fn deleted_groups_stay_deleted() {
    let base = base();
    let bank = id_of(&base, "Bank");
    let (work, home) = (group_named(&base, "Work"), group_named(&base, "Home"));
    let (mut a, mut b) = (base.clone(), base.clone());
    a.delete_group(work, true).unwrap();
    stamp(&mut a, 1);
    b.rename_group(home, "House").unwrap();
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert!(
            m.db.group(GroupId::from_uuid(work)).is_none(),
            "group came back"
        );
        assert_eq!(parent_of(&m, bank), Some(m.root_group_id()));
        assert_eq!(m.db.group(GroupId::from_uuid(home)).unwrap().name, "House");
    }
}

#[test]
fn an_entry_added_to_a_group_deleted_elsewhere_is_not_lost() {
    let base = base();
    let work = group_named(&base, "Work");
    let (mut a, mut b) = (base.clone(), base.clone());
    let added = a
        .add_entry(EntryDraft {
            title: "Added".into(),
            password: "added-pw".into(),
            group_id: Some(work),
            ..Default::default()
        })
        .unwrap();
    stamp(&mut a, 1);
    b.delete_group(work, false).unwrap();
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(password_of(&m, added), "added-pw", "added entry lost");
    }
}

#[test]
fn an_entry_moved_into_a_group_deleted_elsewhere_is_not_lost() {
    let base = base();
    let mail = id_of(&base, "Mail");
    let work = group_named(&base, "Work");
    let (mut a, mut b) = (base.clone(), base.clone());
    a.move_entry_to_group(mail, work).unwrap();
    stamp(&mut a, 1);
    b.delete_group(work, true).unwrap();
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(password_of(&m, mail), "Mail-0", "moved entry lost");
    }
}

#[test]
fn vault_rename_takes_the_newer_name() {
    let base = base();
    let (mut a, mut b) = (base.clone(), base.clone());
    a.set_name("Older");
    stamp(&mut a, 1);
    b.set_name("Newer");
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(m.name(), "Newer");
    }
}

#[test]
fn browser_connections_made_on_either_side_are_kept() {
    let base = base();
    let (mut a, mut b) = (base.clone(), base.clone());
    a.browser_store_association("Laptop Firefox", "key-a");
    stamp(&mut a, 1);
    b.browser_store_association("Desktop Chromium", "key-b");
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(m.browser_key("Laptop Firefox").as_deref(), Some("key-a"));
        assert_eq!(m.browser_key("Desktop Chromium").as_deref(), Some("key-b"));
    }
}

#[test]
fn first_trash_on_one_side_keeps_its_recycle_bin() {
    let base = base();
    let (mail, shop) = (id_of(&base, "Mail"), id_of(&base, "Shop"));
    let (mut a, mut b) = (base.clone(), base.clone());
    a.move_to_trash(mail).unwrap();
    stamp(&mut a, 1);
    set_password(&mut b, shop, "new-shop");
    stamp(&mut b, 2);

    let bin = a.recycle_bin_id().unwrap();
    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(m.recycle_bin_id(), Some(bin));
        assert!(m.is_entry_in_trash(mail));
        assert!(m.groups().iter().all(|g| g.id != bin.uuid()));
    }
}

#[test]
fn recycle_bins_created_on_both_sides_become_one() {
    let base = base();
    let (mail, shop) = (id_of(&base, "Mail"), id_of(&base, "Shop"));
    let (mut a, mut b) = (base.clone(), base.clone());
    a.move_to_trash(mail).unwrap();
    stamp(&mut a, 1);
    b.move_to_trash(shop).unwrap();
    stamp(&mut b, 2);

    let (ab, ba) = (merged(&a, &b, 3), merged(&b, &a, 3));
    assert_eq!(
        ab.recycle_bin_id(),
        a.recycle_bin_id(),
        "the older bin wins"
    );
    assert_eq!(snapshot(&ab), snapshot(&ba));
    for m in [&ab, &ba] {
        assert!(m.is_entry_in_trash(mail) && m.is_entry_in_trash(shop));
        assert_eq!(m.groups().len(), 2, "{:?}", m.groups());
    }
    // Merging either result back into an original copy converges too.
    assert_eq!(snapshot(&merged(&b, &ab, 4)), snapshot(&ab));
}

#[test]
fn archives_created_on_both_sides_become_one() {
    let base = base();
    let (mail, shop) = (id_of(&base, "Mail"), id_of(&base, "Shop"));
    let (mut a, mut b) = (base.clone(), base.clone());
    a.archive_entry(mail).unwrap();
    stamp(&mut a, 1);
    b.archive_entry(shop).unwrap();
    stamp(&mut b, 2);

    let (ab, ba) = (merged(&a, &b, 3), merged(&b, &a, 3));
    assert_eq!(snapshot(&ab), snapshot(&ba));
    for m in [&ab, &ba] {
        assert!(m.is_entry_in_archive(mail) && m.is_entry_in_archive(shop));
        assert_eq!(m.archive_count(), 2);
        assert_eq!(m.groups().len(), 2, "{:?}", m.groups());
    }
}

#[test]
fn attachments_and_protected_custom_fields_from_the_other_side_are_kept() {
    let base = base();
    let (mail, bank) = (id_of(&base, "Mail"), id_of(&base, "Bank"));
    let (mut a, mut b) = (base.clone(), base.clone());
    let mut draft = draft_of(&a, mail);
    draft.attachments = Some(vec![DraftAttachment::New {
        name: "id_ed25519".into(),
        data: b"ssh key bytes".to_vec(),
        protected: true,
    }]);
    a.update_entry(mail, draft).unwrap();
    stamp(&mut a, 1);
    let mut draft = draft_of(&b, bank);
    draft.custom_fields.push(CustomField {
        name: "PIN".into(),
        value: "4321".into(),
        protected: true,
    });
    b.update_entry(bank, draft).unwrap();
    stamp(&mut b, 2);

    for m in [merged(&a, &b, 3), merged(&b, &a, 3)] {
        assert_eq!(
            m.get_attachment_data(mail, "id_ed25519").unwrap(),
            b"ssh key bytes"
        );
        let pin = m.get_entry(bank).unwrap().custom_fields;
        assert!(
            pin.iter()
                .any(|f| f.name == "PIN" && f.value == "4321" && f.protected)
        );
    }
}

// --- Saving over a file another app changed --------------------------------------------------

#[test]
fn merging_save_keeps_what_another_app_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Vault.kdbx");
    let ours = base();
    let first = ours.save_file_with_report(&path, &pw(), None).unwrap();
    let (opened, sha) = Vault::open_file_with_sha256(&path, &pw(), None).unwrap();
    assert_eq!(sha, first.sha256);
    let mut ours = opened;

    // Another app adds an entry and saves while we hold the vault in memory.
    let mut theirs = Vault::open_file(&path, &pw(), None).unwrap();
    theirs
        .add_entry(EntryDraft {
            title: "From phone".into(),
            password: "phone-pw".into(),
            ..Default::default()
        })
        .unwrap();
    theirs.save_file(&path, &pw(), None).unwrap();

    let mail = id_of(&ours, "Mail");
    set_password(&mut ours, mail, "from-desktop");
    let report = ours
        .save_file_merging(&path, &pw(), None, Some(&sha))
        .unwrap();
    assert!(report.merged_external.is_some());
    let backup = report.backup_path.expect("backup of the other app's file");
    assert!(Vault::open_file(&backup, &pw(), None).is_ok());
    assert_eq!(report.sha256, sha256_hex(&fs::read(&path).unwrap()));

    // `ours` now holds the merged vault, and so does the file.
    for v in [&ours, &Vault::open_file(&path, &pw(), None).unwrap()] {
        assert_eq!(password_of(v, mail), "from-desktop");
        assert_eq!(password_of(v, id_of(v, "From phone")), "phone-pw");
    }

    // The next save sees the file it wrote itself: no merge, no backup.
    let report2 = ours
        .save_file_merging(&path, &pw(), None, Some(&report.sha256))
        .unwrap();
    assert_eq!(report2.merged_external, None);
    assert_eq!(report2.backup_path, None);
}

#[test]
fn merging_save_never_overwrites_a_file_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Vault.kdbx");
    let mut ours = base();
    let sha = ours
        .save_file_with_report(&path, &pw(), None)
        .unwrap()
        .sha256;

    // Another device changed the master password.
    let other_pw = SecretString::from("changed-elsewhere".to_string());
    Vault::open_file(&path, &pw(), None)
        .unwrap()
        .save_file(&path, &other_pw, None)
        .unwrap();
    let before = fs::read(&path).unwrap();

    let err = ours
        .save_file_merging(&path, &pw(), None, Some(&sha))
        .unwrap_err();
    assert!(
        matches!(err, VaultError::ExternalChangeUnreadable(_)),
        "{err}"
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn merging_save_recreates_a_file_that_was_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Vault.kdbx");
    let mut ours = base();
    let sha = ours
        .save_file_with_report(&path, &pw(), None)
        .unwrap()
        .sha256;
    fs::remove_file(&path).unwrap();

    let report = ours
        .save_file_merging(&path, &pw(), None, Some(&sha))
        .unwrap();
    assert_eq!(report.merged_external, None);
    assert_eq!(
        snapshot(&Vault::open_file(&path, &pw(), None).unwrap()),
        snapshot(&ours)
    );
}

#[test]
fn master_password_change_merges_what_another_app_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Vault.kdbx");
    let mut ours = base();
    let sha = ours
        .save_file_with_report(&path, &pw(), None)
        .unwrap()
        .sha256;

    let mut theirs = Vault::open_file(&path, &pw(), None).unwrap();
    theirs
        .add_entry(EntryDraft {
            title: "From KeePassXC".into(),
            ..Default::default()
        })
        .unwrap();
    theirs.save_file(&path, &pw(), None).unwrap();

    let new_pw = SecretString::from("brand-new".to_string());
    ours.mark_master_key_changed();
    let report = ours
        .save_file_merging_with_new_password(&path, &pw(), &new_pw, None, Some(&sha))
        .unwrap();
    assert!(report.merged_external.is_some());
    assert!(report.backup_path.is_some());
    assert!(Vault::open_file(&path, &pw(), None).is_err());
    let reopened = Vault::open_file(&path, &new_pw, None).unwrap();
    id_of(&reopened, "From KeePassXC");
    assert_eq!(reopened.len(), 5);
}

// --- Random concurrent histories -------------------------------------------------------------

#[derive(Debug, Clone)]
enum Op {
    Add { group: usize },
    EditPassword { entry: usize },
    EditNotes { entry: usize },
    AddCustomField { entry: usize },
    Tag { entry: usize },
    Favorite { entry: usize },
    Trash { entry: usize },
    Restore { entry: usize },
    DeleteForever { entry: usize },
    EmptyTrash,
    Archive { entry: usize },
    Unarchive { entry: usize },
    Move { entry: usize, group: usize },
    AddGroup,
    RenameGroup { group: usize },
    RenameVault,
    Associate,
    DeleteGroup { group: usize, to_root: bool },
}

/// Number of [`Op`] kinds; the last one ([`Op::DeleteGroup`]) can be left out.
const OP_KINDS: u8 = 18;

impl Op {
    fn from_parts(kind: u8, a: usize, b: usize, flag: bool) -> Self {
        match kind {
            0 => Op::Add { group: a },
            1 => Op::EditPassword { entry: a },
            2 => Op::EditNotes { entry: a },
            3 => Op::AddCustomField { entry: a },
            4 => Op::Tag { entry: a },
            5 => Op::Favorite { entry: a },
            6 => Op::Trash { entry: a },
            7 => Op::Restore { entry: a },
            8 => Op::DeleteForever { entry: a },
            9 => Op::EmptyTrash,
            10 => Op::Archive { entry: a },
            11 => Op::Unarchive { entry: a },
            12 => Op::Move { entry: a, group: b },
            13 => Op::AddGroup,
            14 => Op::RenameGroup { group: a },
            15 => Op::RenameVault,
            16 => Op::Associate,
            _ => Op::DeleteGroup {
                group: a,
                to_root: flag,
            },
        }
    }

    /// Apply as KeePassZ would at logical time `k` (operations that don't apply are no-ops).
    fn apply(&self, v: &mut Vault, k: u32) {
        fn pick<T: Copy>(items: &[T], i: usize) -> Option<T> {
            (!items.is_empty()).then(|| items[i % items.len()])
        }
        let entries = entries_by_title(v);
        let user_groups: Vec<Uuid> = v.groups().iter().map(|g| g.id).collect();
        let mut targets = vec![v.root_group_id()];
        targets.extend(&user_groups);
        let in_trash: Vec<Uuid> = entries
            .iter()
            .copied()
            .filter(|id| v.is_entry_in_trash(*id))
            .collect();
        let edit = |v: &mut Vault, i: usize, change: &dyn Fn(&mut EntryDraft)| {
            if let Some(id) = pick(&entries, i) {
                let mut draft = draft_of(v, id);
                change(&mut draft);
                v.update_entry(id, draft).unwrap();
            }
        };
        match *self {
            Op::Add { group } => {
                v.add_entry(EntryDraft {
                    title: format!("New {k}"),
                    password: format!("new-{k}"),
                    group_id: pick(&targets, group),
                    ..Default::default()
                })
                .unwrap();
            }
            Op::EditPassword { entry } => edit(v, entry, &|d| d.password = format!("pw-{k}")),
            Op::EditNotes { entry } => edit(v, entry, &|d| d.notes = format!("notes {k}")),
            Op::AddCustomField { entry } => edit(v, entry, &|d| {
                d.custom_fields.push(CustomField {
                    name: format!("Field {k}"),
                    value: format!("secret {k}"),
                    protected: true,
                })
            }),
            Op::Tag { entry } => {
                if let Some(id) = pick(&entries, entry) {
                    v.add_tag_to_entry(id, &format!("tag{k}")).unwrap();
                }
            }
            Op::Favorite { entry } => {
                if let Some(id) = pick(&entries, entry) {
                    v.toggle_favorite(id).unwrap();
                }
            }
            Op::Trash { entry } => {
                if let Some(id) = pick(&entries, entry) {
                    v.move_to_trash(id).unwrap();
                }
            }
            Op::Restore { entry } => {
                if let Some(id) = pick(&in_trash, entry) {
                    v.restore_from_trash(id).unwrap();
                }
            }
            Op::DeleteForever { entry } => {
                if let Some(id) = pick(&in_trash, entry) {
                    v.delete_permanently(id).unwrap();
                }
            }
            Op::EmptyTrash => v.empty_trash(),
            Op::Archive { entry } => {
                if let Some(id) = pick(&entries, entry) {
                    v.archive_entry(id).unwrap();
                }
            }
            Op::Unarchive { entry } => {
                if let Some(id) = pick(&entries, entry)
                    && v.is_entry_in_archive(id)
                {
                    v.unarchive_entry(id).unwrap();
                }
            }
            Op::Move { entry, group } => {
                if let (Some(id), Some(target)) = (pick(&entries, entry), pick(&targets, group)) {
                    v.move_entry_to_group(id, target).unwrap();
                }
            }
            Op::AddGroup => {
                v.add_group(format!("Group {k}"));
            }
            Op::RenameGroup { group } => {
                if let Some(id) = pick(&user_groups, group) {
                    v.rename_group(id, format!("Renamed {k}")).unwrap();
                }
            }
            Op::RenameVault => {
                v.set_name(format!("Vault {k}"));
            }
            Op::Associate => {
                v.browser_store_association(&format!("Browser {k}"), &format!("key-{k}"));
            }
            Op::DeleteGroup { group, to_root } => {
                if let Some(id) = pick(&user_groups, group) {
                    v.delete_group(id, to_root).unwrap();
                }
            }
        }
    }
}

fn steps(kinds: u8) -> impl Strategy<Value = Vec<(bool, Op)>> {
    let op = (0..kinds, 0..8usize, 0..8usize, any::<bool>())
        .prop_map(|(kind, a, b, flag)| Op::from_parts(kind, a, b, flag));
    prop::collection::vec((any::<bool>(), op), 1..16)
}

/// Replay `steps` on two copies of [`base`] (`true`: copy A), one logical tick per step.
fn diverge(steps: &[(bool, Op)]) -> (Vault, Vault, u32) {
    let base = base();
    let (mut a, mut b) = (base.clone(), base);
    let mut k = 0;
    for (on_a, op) in steps {
        k += 1;
        let v = if *on_a { &mut a } else { &mut b };
        op.apply(v, k);
        stamp(v, k);
    }
    (a, b, k + 1)
}

fn updated_at(e: &keepass::db::Entry) -> Option<NaiveDateTime> {
    e.times.last_modification.or(e.times.location_changed)
}

/// Properties every merge of two diverged copies must have, in both directions.
fn check_merges(
    a: &Vault,
    b: &Vault,
    k: u32,
) -> std::result::Result<(Vault, Vault), TestCaseError> {
    let (ab, ba) = (merged(a, b, k), merged(b, a, k));
    for (side, other) in [(a, b), (b, a)] {
        for e in side.db.iter_all_entries() {
            let id = e.id().uuid();
            let title = e.get_title().unwrap_or_default();
            // 1. Nothing is lost unless the other side deleted it after this side's last change.
            let deleted_later = other.db.deleted_objects.get(&id).is_some_and(|deleted| {
                match (deleted, updated_at(&e)) {
                    (Some(deleted), Some(updated)) => *deleted >= updated,
                    _ => true,
                }
            });
            if !deleted_later && other.db.entry(id.into()).is_none() {
                for m in [&ab, &ba] {
                    prop_assert!(has_entry(m, id), "{title} (only on one side) lost");
                }
            }
            // 2. The newer content wins, and the older one stays in history.
            if let Some(o) = other.db.entry(id.into())
                && content(&e) != content(&o)
            {
                let (newer, older) = if e.times.last_modification > o.times.last_modification {
                    (&e, &o)
                } else {
                    (&o, &e)
                };
                for m in [&ab, &ba] {
                    prop_assert!(has_entry(m, id), "{title} (changed on both sides) lost");
                    let merged_entry = m.db.entry(id.into()).unwrap();
                    prop_assert_eq!(content(&merged_entry), content(newer), "{} content", title);
                    let filed = merged_entry
                        .history
                        .iter()
                        .flat_map(|h| h.get_entries())
                        .any(|old| content(old).fields == content(older).fields);
                    prop_assert!(filed, "{title}: older version missing from history");
                }
            }
        }
    }
    for m in [&ab, &ba] {
        // 3. One Recycle Bin and one Archive at most, and the bin is a real group.
        let had_bin = a.recycle_bin_id().is_some() || b.recycle_bin_id().is_some();
        prop_assert_eq!(m.recycle_bin_id().is_some(), had_bin);
        let archives =
            m.db.root()
                .groups()
                .filter(|g| {
                    custom_data_str(&g.custom_data, ARCHIVE_ROLE_KEY).as_deref()
                        == Some(ARCHIVE_ROLE_VALUE)
                })
                .count();
        prop_assert!(archives <= 1, "{archives} archives");
        // 4. Merging again changes nothing (also what the next sync does).
        let mut again = m.clone();
        again.merge_from(a).unwrap();
        again.merge_from(b).unwrap();
        stamp(&mut again, k + 1);
        prop_assert_eq!(
            snapshot(&again),
            snapshot(m),
            "merging again changed the vault"
        );
        // 5. The merged vault round-trips through KDBX.
        let bytes = m.save_bytes(&pw(), None).unwrap();
        let reopened = Vault::open_bytes(&bytes, &pw(), None).unwrap();
        prop_assert_eq!(snapshot(&reopened), snapshot(m), "KDBX round trip");
    }
    Ok((ab, ba))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// Without group deletions, both merge directions end up identical.
    #[test]
    fn concurrent_changes_merge_to_the_same_vault(steps in steps(OP_KINDS - 1)) {
        let (a, b, k) = diverge(&steps);
        let (ab, ba) = check_merges(&a, &b, k)?;
        prop_assert_eq!(snapshot(&ab), snapshot(&ba));
    }

    /// With group deletions, a group can survive on one side (it still holds an entry the other
    /// side never deleted), so only the entries themselves have to agree.
    #[test]
    fn concurrent_changes_with_group_deletions_lose_nothing(steps in steps(OP_KINDS)) {
        let (a, b, k) = diverge(&steps);
        let (ab, ba) = check_merges(&a, &b, k)?;
        let contents = |m: &Vault| -> BTreeMap<Uuid, EntryContent> {
            entry_ids(m).into_iter().map(|id| (id, entry_content(m, id))).collect()
        };
        prop_assert_eq!(contents(&ab), contents(&ba));
    }
}
