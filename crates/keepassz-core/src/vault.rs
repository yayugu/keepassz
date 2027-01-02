use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use chrono::NaiveDateTime;
use keepass::DatabaseKey;
use keepass::config::{DatabaseVersion, KdfConfig};
use keepass::db::{
    CustomDataItem, CustomDataValue, CustomIconId, Database, EntryRef, GroupId, GroupRef, Icon,
    Times, Value, fields,
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use crate::entry_icon::{
    ENTRY_ICON_CUSTOM_DATA_KEY, EntryCategory, EntryIcon, EntryIconChoice,
    classify_entry_category_with_template, is_card_number_field, resolve_entry_icon_with_template,
};
use crate::error::{Result, VaultError};
use crate::passkey::{
    ATTR_RELYING_PARTY, ATTR_USERNAME, PASSKEY_TAG, entry_has_passkey, is_passkey_field,
};
use crate::sync::engine::sha256_hex;
use crate::template::{ENTRY_TEMPLATE_CUSTOM_DATA_KEY, EntryTemplate};

mod suggest;
pub use suggest::{IdentitySuggestion, is_email_field_name, rank_identity_suggestions};

pub const FAVORITE_TAG: &str = "Favorite";
pub const ARCHIVE_GROUP_NAME: &str = "Archive";
const ARCHIVE_ROLE_KEY: &str = "keepassz.role";
const ARCHIVE_ROLE_VALUE: &str = "archive";
const ARCHIVED_FROM_KEY: &str = "keepassz.archived_from";
pub const FIELD_ORDER_CUSTOM_DATA_KEY: &str = "keepassz.field_order";

// KeePassXC / KeePass2Android / KeePassium / KeePassDX additional URL field prefix.
pub const ADDITIONAL_URL_PREFIX: &str = "KP2A_URL";

const DEFAULT_KDF_ITERATIONS: u64 = 3;
const DEFAULT_KDF_MEMORY_BYTES: u64 = 32 * 1024 * 1024;
const DEFAULT_KDF_PARALLELISM: u32 = 2;

pub fn is_additional_url_field(key: &str) -> bool {
    key.starts_with(ADDITIONAL_URL_PREFIX)
}

// 32 MiB stays within iOS AutoFill's ~120 MB budget (KeePassium/Strongbox) alongside the XML DOM;
// 3 passes / 2 lanes keep unlock under 1s on low-end phones.
pub fn default_kdf_config() -> KdfConfig {
    KdfConfig::Argon2id {
        iterations: DEFAULT_KDF_ITERATIONS,
        memory: DEFAULT_KDF_MEMORY_BYTES,
        parallelism: DEFAULT_KDF_PARALLELISM,
        version: argon2::Version::Version13,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarFilter {
    All,
    Favorites,
    Category(EntryCategory),
    Group(Uuid),
    Tag(String),
    Passkeys,
    Totp,
    Attachments,
    Archive,
    Trash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
    #[default]
    Title,
    Created,
    Modified,
    FrequentlyUsed,
    RecentlyUsed,
}

impl SortField {
    pub const ALL: [SortField; 5] = [
        SortField::Title,
        SortField::Created,
        SortField::Modified,
        SortField::FrequentlyUsed,
        SortField::RecentlyUsed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SortField::Title => "Title",
            SortField::Created => "Date Created",
            SortField::Modified => "Date Modified",
            SortField::FrequentlyUsed => "Frequently Used",
            SortField::RecentlyUsed => "Recently Used",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategorySummary {
    pub category: EntryCategory,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSummary {
    pub id: Uuid,
    pub name: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagSummary {
    pub name: String,
    pub count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct SidebarSnapshot {
    pub active_count: usize,
    pub favorites_count: usize,
    pub passkeys_count: usize,
    pub totp_count: usize,
    pub attachments_count: usize,
    pub archive_count: usize,
    pub trash_count: usize,
    pub categories: Vec<CategorySummary>,
    pub groups: Vec<GroupSummary>,
    pub tags: Vec<TagSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomField {
    pub name: String,
    pub value: String,
    pub protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentInfo {
    pub name: String,
    pub size: usize,
    pub protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftAttachment {
    Existing {
        original_name: String,
        name: String,
    },
    New {
        name: String,
        data: Vec<u8>,
        protected: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySummary {
    pub id: Uuid,
    pub title: String,
    pub username: String,
    pub url: String,
    pub subtitle: String,
    pub group_id: Uuid,
    pub group_name: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub in_archive: bool,
    pub in_trash: bool,
    pub category: EntryCategory,
    pub has_passkey: bool,
    pub has_totp: bool,
    pub attachment_count: usize,
    pub icon: EntryIcon,
    pub created: Option<NaiveDateTime>,
    pub last_modified: Option<NaiveDateTime>,
    pub last_access: Option<NaiveDateTime>,
    pub usage_count: usize,
}

#[derive(Debug, Clone, Default)]
pub struct EntryDraft {
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: String,
    pub additional_urls: Vec<String>,
    pub totp_uri: String,
    pub notes: String,
    pub custom_fields: Vec<CustomField>,
    pub attachments: Option<Vec<DraftAttachment>>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub group_id: Option<Uuid>,
    pub icon_choice: EntryIconChoice,
    pub template: Option<EntryTemplate>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotpSnapshot {
    pub code: String,
    pub formatted: String,
    pub remaining_secs: u64,
    pub period_secs: u64,
}

#[derive(Debug, Clone)]
pub struct EntryDetail {
    pub id: Uuid,
    pub title: String,
    pub username: String,
    pub password: SecretString,
    pub url: String,
    pub additional_urls: Vec<String>,
    pub totp_uri: String,
    pub totp: Option<TotpSnapshot>,
    pub notes: String,
    pub custom_fields: Vec<CustomField>,
    pub attachments: Vec<AttachmentInfo>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub in_archive: bool,
    pub in_trash: bool,
    pub group_id: Uuid,
    pub group_name: String,
    pub icon: EntryIcon,
    pub explicit_builtin_icon: Option<String>,
    pub custom_icon_id: Option<Uuid>,
    pub template: EntryTemplate,
    pub explicit_template: Option<EntryTemplate>,
    pub created: Option<NaiveDateTime>,
    pub last_modified: Option<NaiveDateTime>,
    pub history_timestamps: Vec<NaiveDateTime>,
    pub passkey: Option<PasskeySummary>,
}

impl EntryDetail {
    pub fn has_manual_icon(&self) -> bool {
        self.explicit_builtin_icon.is_some() || self.custom_icon_id.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeySummary {
    pub rp_id: String,
    pub username: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveReport {
    pub upgraded_from: Option<String>,
    pub backup_path: Option<PathBuf>,
    pub sha256: String,
    pub merged_external: Option<usize>,
}

const MAX_MERGING_SAVE_ATTEMPTS: usize = 3;

#[derive(Clone)]
pub struct Vault {
    pub(crate) db: Database,
}

impl Vault {
    pub fn new(name: impl Into<String>) -> Self {
        let mut db = Database::new();
        db.config.kdf_config = default_kdf_config();
        db.meta.database_name = Some(name.into());
        db.meta.recyclebin_enabled = Some(true);
        Self { db }
    }

    pub fn open_file(
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<Self> {
        let mut file = File::open(path)?;
        let key = build_database_key(password, keyfile)?;
        let db = Database::open(&mut file, key)?;
        Ok(Self::from_opened(db))
    }

    pub fn open_file_with_sha256(
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<(Self, String)> {
        let bytes = fs::read(path)?;
        let vault = Self::open_bytes(&bytes, password, keyfile)?;
        Ok((vault, sha256_hex(&bytes)))
    }

    pub fn open_bytes(
        bytes: &[u8],
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<Self> {
        let mut cursor = Cursor::new(bytes);
        let key = build_database_key(password, keyfile)?;
        let db = Database::open(&mut cursor, key)?;
        Ok(Self::from_opened(db))
    }

    // keepass-rs only writes KDBX 4.1; upgrade KDBX 3.x/4.0 (and legacy KDFs) on open,
    // leaving KDB 1 and KDBX 4.2+ untouched so they stay read-only.
    fn from_opened(mut db: Database) -> Self {
        if matches!(
            db.config.version,
            DatabaseVersion::KDB3(_) | DatabaseVersion::KDB4(0)
        ) {
            db.config.version = DatabaseVersion::KDB4(1);
            db.config.kdf_config = default_kdf_config();
        }
        Self { db }
    }

    fn ensure_writable_version(&self) -> Result<()> {
        match self.db.config.version {
            DatabaseVersion::KDB4(1) => Ok(()),
            DatabaseVersion::KDB(_) => Err(VaultError::UnsupportedVersion(
                "KeePass 1 (.kdb) databases are read-only and cannot be saved as KDBX 4.1".into(),
            )),
            DatabaseVersion::KDB4(minor) if minor > 1 => {
                Err(VaultError::UnsupportedVersion(format!(
                    "KDBX 4.{minor} is newer than KDBX 4.1 and cannot be saved without data loss"
                )))
            }
            ref other => Err(VaultError::UnsupportedVersion(format!(
                "unsupported database version for saving: {}",
                format_db_version(other)
            ))),
        }
    }

    pub fn save_bytes(&self, password: &SecretString, keyfile: Option<&Path>) -> Result<Vec<u8>> {
        self.ensure_writable_version()?;
        let key = build_database_key(password, keyfile)?;
        let mut buf = Vec::new();
        self.db.save(&mut buf, key)?;
        Ok(buf)
    }

    pub fn merge_from(&mut self, other: &Vault) -> Result<usize> {
        // Snapshot before merge because db.merge may overwrite Meta/RecycleBinUUID.
        let our_bin = RecycleBin::of(&self.db.meta);

        let log = self
            .db
            .merge(&other.db)
            .map_err(|e| VaultError::Merge(e.to_string()))?;

        merge_usage_stats(&mut self.db, &other.db);
        let group_changes =
            reconcile_special_groups(&mut self.db, our_bin, RecycleBin::of(&other.db.meta))?;
        Ok(log.events.len() + group_changes)
    }

    // Intentionally leaves last_modification untouched so usage tracking never causes merge conflicts.
    pub fn record_entry_usage(&mut self, id: Uuid) -> bool {
        let Some(mut entry) = self.db.entry_mut(id.into()) else {
            return false;
        };
        let next = entry.times.usage_count.unwrap_or(0).saturating_add(1);
        entry.times.usage_count = Some(next);
        entry.times.last_access = Some(Times::now());
        true
    }

    pub fn save_file(
        &self,
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<()> {
        self.save_file_with_report(path, password, keyfile)
            .map(|_| ())
    }

    pub fn save_file_with_report(
        &self,
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<SaveReport> {
        self.save_file_inner(path.as_ref(), password, keyfile, false, None)
    }

    pub fn save_file_merging(
        &mut self,
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
        known_sha256: Option<&str>,
    ) -> Result<SaveReport> {
        self.save_merging_inner(
            path.as_ref(),
            password,
            password,
            keyfile,
            known_sha256,
            false,
        )
    }

    pub fn save_file_merging_with_new_password(
        &mut self,
        path: impl AsRef<Path>,
        current_password: &SecretString,
        new_password: &SecretString,
        keyfile: Option<&Path>,
        known_sha256: Option<&str>,
    ) -> Result<SaveReport> {
        self.save_merging_inner(
            path.as_ref(),
            current_password,
            new_password,
            keyfile,
            known_sha256,
            true,
        )
    }

    fn merge_external_disk_change(
        &mut self,
        path: &Path,
        disk_password: &SecretString,
        keyfile: Option<&Path>,
        known_sha: &str,
        merge_backup: &mut Option<PathBuf>,
        merged_external: &mut Option<usize>,
    ) -> Result<Option<String>> {
        match fs::read(path) {
            Ok(disk) => {
                let disk_sha = sha256_hex(&disk);
                if disk_sha != known_sha {
                    let theirs = Vault::open_bytes(&disk, disk_password, keyfile)
                        .map_err(|e| VaultError::ExternalChangeUnreadable(e.to_string()))?;
                    if merge_backup.is_none() {
                        *merge_backup = crate::sync::engine::backup_file_io(path)?;
                    }
                    *merged_external.get_or_insert(0) += self.merge_from(&theirs)?;
                }
                Ok(Some(disk_sha))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save_merging_inner(
        &mut self,
        path: &Path,
        disk_password: &SecretString,
        password: &SecretString,
        keyfile: Option<&Path>,
        known_sha256: Option<&str>,
        always_backup: bool,
    ) -> Result<SaveReport> {
        let mut known = known_sha256.map(str::to_owned);
        let mut merged_external: Option<usize> = None;
        let mut merge_backup: Option<PathBuf> = None;
        for _ in 0..MAX_MERGING_SAVE_ATTEMPTS {
            let on_disk = match &known {
                Some(known_sha) => self.merge_external_disk_change(
                    path,
                    disk_password,
                    keyfile,
                    known_sha,
                    &mut merge_backup,
                    &mut merged_external,
                )?,
                None => None,
            };
            let backup = always_backup && merge_backup.is_none();
            match self.save_file_inner(path, password, keyfile, backup, on_disk.as_deref()) {
                Err(VaultError::ExternalChangeRace) => known = on_disk,
                Ok(mut report) => {
                    report.merged_external = merged_external;
                    if report.backup_path.is_none() {
                        report.backup_path = merge_backup;
                    }
                    return Ok(report);
                }
                Err(err) => return Err(err),
            }
        }
        Err(VaultError::ExternalChangeRace)
    }

    fn save_file_inner(
        &self,
        path: &Path,
        password: &SecretString,
        keyfile: Option<&Path>,
        always_backup: bool,
        expect_on_disk: Option<&str>,
    ) -> Result<SaveReport> {
        self.ensure_writable_version()?;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("vault.kdbx");
        let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

        let bytes = self.save_bytes(password, keyfile)?;
        let written = (|| -> Result<SaveReport> {
            write_synced_temp_file(&tmp_path, path, &bytes)?;
            if let Some(expected) = expect_on_disk {
                verify_expected_disk_hash(path, expected)?;
            }
            let (upgraded_from, backup_path) = backup_before_overwrite(path, always_backup)?;
            let report = SaveReport {
                upgraded_from,
                backup_path,
                sha256: sha256_hex(&bytes),
                merged_external: None,
            };
            fs::rename(&tmp_path, path)?;
            Ok(report)
        })();
        if written.is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
        written
    }

    pub fn name(&self) -> &str {
        self.db
            .meta
            .database_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Vault")
    }

    pub fn set_name(&mut self, name: impl Into<String>) -> bool {
        let trimmed = name.into().trim().to_string();
        if trimmed.is_empty() || self.db.meta.database_name.as_deref() == Some(trimmed.as_str()) {
            return false;
        }
        self.db.meta.database_name = Some(trimmed);
        self.db.meta.database_name_changed = Some(Times::now());
        true
    }

    pub fn mark_master_key_changed(&mut self) {
        self.db.meta.master_key_changed = Some(Times::now());
    }

    pub fn root_group_id(&self) -> Uuid {
        self.db.root().id().uuid()
    }

    pub(crate) fn recycle_bin_id(&self) -> Option<GroupId> {
        self.db.recycle_bin().map(|g| g.id())
    }

    pub(crate) fn archive_group_id(&self) -> Option<GroupId> {
        let bin_id = self.recycle_bin_id();
        let mut fallback: Option<GroupId> = None;
        for sub in self.db.root().groups() {
            if Some(sub.id()) == bin_id {
                continue;
            }
            if custom_data_str(&sub.custom_data, ARCHIVE_ROLE_KEY).as_deref()
                == Some(ARCHIVE_ROLE_VALUE)
            {
                return Some(sub.id());
            }
            if fallback.is_none()
                && sub.name.eq_ignore_ascii_case(ARCHIVE_GROUP_NAME)
                && sub.enable_searching == Some(false)
            {
                fallback = Some(sub.id());
            }
        }
        fallback
    }

    fn is_builtin_group(&self, target: GroupId) -> bool {
        target == self.db.root().id()
            || Some(target) == self.archive_group_id()
            || Some(target) == self.recycle_bin_id()
    }

    fn ensure_archive_group(&mut self) -> GroupId {
        if let Some(id) = self.archive_group_id() {
            return id;
        }
        let now = Times::now();
        let mut root = self.db.root_mut();
        let mut grp = root.add_group();
        grp.name = ARCHIVE_GROUP_NAME.to_string();
        grp.enable_searching = Some(false);
        grp.enable_autotype = Some(false);
        grp.custom_data.insert(
            ARCHIVE_ROLE_KEY.to_string(),
            CustomDataItem {
                value: Some(CustomDataValue::String(ARCHIVE_ROLE_VALUE.to_string())),
                last_modification_time: Some(now),
            },
        );
        grp.id()
    }

    fn ensure_recycle_bin(&mut self) -> GroupId {
        if let Some(id) = self.recycle_bin_id() {
            return id;
        }
        let mut root = self.db.root_mut();
        let mut bin = root.add_group();
        bin.name = "Recycle Bin".to_string();
        let bin_id = bin.id();
        self.db.meta.recyclebin_enabled = Some(true);
        self.db.meta.recyclebin_uuid = Some(bin_id.uuid());
        self.db.meta.recyclebin_changed = Some(Times::now());
        bin_id
    }

    pub fn add_group(&mut self, name: impl Into<String>) -> Uuid {
        let mut root = self.db.root_mut();
        let mut group = root.add_group();
        group.name = name.into();
        group.id().uuid()
    }

    pub fn rename_group(&mut self, id: Uuid, new_name: impl Into<String>) -> Result<()> {
        let trimmed = new_name.into().trim().to_string();
        if trimmed.is_empty() {
            return Err(VaultError::InvalidInput(
                "Group name cannot be empty".to_string(),
            ));
        }
        let target = GroupId::from_uuid(id);
        if self.is_builtin_group(target) {
            return Err(VaultError::InvalidInput(
                "Cannot rename this built-in group".to_string(),
            ));
        }
        let now = Times::now();
        let mut group = self
            .db
            .group_mut(target)
            .ok_or(VaultError::GroupNotFound(id))?;
        group.name = trimmed;
        group.times.last_modification = Some(now);
        Ok(())
    }

    pub fn delete_group(&mut self, id: Uuid, move_entries_to_root: bool) -> Result<usize> {
        let target = GroupId::from_uuid(id);
        if self.is_builtin_group(target) {
            return Err(VaultError::InvalidInput(
                "Cannot delete this built-in group".to_string(),
            ));
        }
        let entry_ids: Vec<Uuid> = {
            let group = self.db.group(target).ok_or(VaultError::GroupNotFound(id))?;
            let mut ids = Vec::new();
            collect_entry_ids(group, &mut ids);
            ids
        };
        let moved = entry_ids.len();
        if moved > 0 {
            let dest = if move_entries_to_root {
                self.db.root().id()
            } else {
                self.ensure_recycle_bin()
            };
            let now = Times::now();
            for eid in entry_ids {
                move_entry_stamped(&mut self.db, eid, dest)?;
                if let Some(mut entry) = self.db.entry_mut(eid.into()) {
                    entry.times.last_modification = Some(now);
                }
            }
        }
        // Tracked removal records DeletedObjects so merges propagate the deletion.
        if let Some(mut group) = self.db.group_mut(target) {
            group
                .track_changes()
                .remove()
                .map_err(|e| VaultError::InvalidInput(e.to_string()))?;
        }
        Ok(moved)
    }

    pub fn rename_tag(&mut self, old_tag: &str, new_tag: impl Into<String>) -> Result<usize> {
        let old_trimmed = old_tag.trim();
        let new_trimmed = new_tag.into().trim().to_string();
        if old_trimmed.is_empty() || new_trimmed.is_empty() {
            return Err(VaultError::InvalidInput(
                "Tag name cannot be empty".to_string(),
            ));
        }
        if is_internal_tag(old_trimmed) || is_internal_tag(&new_trimmed) {
            return Err(VaultError::InvalidInput(
                "Cannot rename a reserved tag".to_string(),
            ));
        }
        if old_trimmed == new_trimmed {
            return Ok(0);
        }
        let mut entry_ids = Vec::new();
        collect_entry_ids(self.db.root(), &mut entry_ids);
        let now = Times::now();
        let mut updated = 0usize;
        for eid in entry_ids {
            let needs_update = self
                .db
                .entry(eid.into())
                .map(|e| e.tags.iter().any(|t| t.eq_ignore_ascii_case(old_trimmed)))
                .unwrap_or(false);
            if !needs_update {
                continue;
            }
            if let Some(mut entry) = self.db.entry_mut(eid.into()) {
                let mut next_tags: Vec<String> = Vec::with_capacity(entry.tags.len());
                let mut inserted_new = false;
                for t in &entry.tags {
                    if t.eq_ignore_ascii_case(old_trimmed) {
                        if !inserted_new
                            && !next_tags
                                .iter()
                                .any(|existing| existing.eq_ignore_ascii_case(&new_trimmed))
                        {
                            next_tags.push(new_trimmed.clone());
                            inserted_new = true;
                        }
                    } else if !next_tags
                        .iter()
                        .any(|existing| existing.eq_ignore_ascii_case(t))
                    {
                        next_tags.push(t.clone());
                    }
                }
                if next_tags != entry.tags {
                    entry.tags = next_tags;
                    entry.times.last_modification = Some(now);
                    updated += 1;
                }
            }
        }
        Ok(updated)
    }

    pub fn delete_tag(&mut self, tag: &str) -> Result<usize> {
        let trimmed = tag.trim();
        if trimmed.is_empty() || is_internal_tag(trimmed) {
            return Err(VaultError::InvalidInput(
                "Cannot delete this tag".to_string(),
            ));
        }
        let mut entry_ids = Vec::new();
        collect_entry_ids(self.db.root(), &mut entry_ids);
        let now = Times::now();
        let mut updated = 0usize;
        for eid in entry_ids {
            let has_tag = self
                .db
                .entry(eid.into())
                .map(|e| e.tags.iter().any(|t| t.eq_ignore_ascii_case(trimmed)))
                .unwrap_or(false);
            if !has_tag {
                continue;
            }
            if let Some(mut entry) = self.db.entry_mut(eid.into()) {
                entry.tags.retain(|t| !t.eq_ignore_ascii_case(trimmed));
                entry.times.last_modification = Some(now);
                updated += 1;
            }
        }
        Ok(updated)
    }

    pub fn add_entry(&mut self, draft: EntryDraft) -> Result<Uuid> {
        let target_group_id = draft
            .group_id
            .map(GroupId::from_uuid)
            .unwrap_or_else(|| self.db.root().id());
        let now = Times::now();
        let entry_uuid = {
            let mut group = self
                .db
                .group_mut(target_group_id)
                .ok_or_else(|| VaultError::GroupNotFound(target_group_id.uuid()))?;
            let mut entry = group.add_entry();
            apply_draft_fields(&mut entry, &draft, now);
            entry.times.creation = Some(now);
            entry.times.last_modification = Some(now);
            entry.times.last_access = Some(now);
            entry.id().uuid()
        };
        if let Some(attachments) = &draft.attachments {
            apply_draft_attachments(&mut self.db, entry_uuid, attachments)?;
        }
        apply_kdbx_custom_icon(&mut self.db, entry_uuid, &draft.icon_choice)?;
        Ok(entry_uuid)
    }

    pub fn update_entry(&mut self, id: Uuid, draft: EntryDraft) -> Result<()> {
        let now = Times::now();
        {
            let mut entry = self
                .db
                .entry_mut(id.into())
                .ok_or(VaultError::EntryNotFound(id))?;
            entry.track_changes().edit(|e| {
                apply_draft_fields(e, &draft, now);
                e.times.last_modification = Some(now);
            });
        }
        if let Some(attachments) = &draft.attachments {
            apply_draft_attachments(&mut self.db, id, attachments)?;
        }
        apply_kdbx_custom_icon(&mut self.db, id, &draft.icon_choice)?;
        if let Some(target_gid) = draft.group_id {
            let current_parent = self.db.entry(id.into()).map(|e| e.parent().id().uuid());
            if current_parent != Some(target_gid) {
                self.db
                    .entry_mut(id.into())
                    .ok_or(VaultError::EntryNotFound(id))?
                    .custom_data
                    .remove(ARCHIVED_FROM_KEY);
                move_entry_stamped(&mut self.db, id, GroupId::from_uuid(target_gid))?;
            }
        }
        Ok(())
    }

    pub fn get_attachment_data(&self, entry_id: Uuid, name: &str) -> Result<Vec<u8>> {
        let entry = self
            .db
            .entry(entry_id.into())
            .ok_or(VaultError::EntryNotFound(entry_id))?;
        let att = entry
            .attachment_by_name(name)
            .ok_or_else(|| VaultError::AttachmentNotFound(name.to_string()))?;
        Ok(att.get().to_vec())
    }

    pub fn add_attachment(
        &mut self,
        entry_id: Uuid,
        name: impl Into<String>,
        data: Vec<u8>,
    ) -> Result<String> {
        let now = Times::now();
        let existing_names: Vec<String> = self
            .db
            .entry(entry_id.into())
            .ok_or(VaultError::EntryNotFound(entry_id))?
            .attachments_named()
            .map(|(n, _)| n.to_string())
            .collect();
        let unique = unique_attachment_name(&name.into(), &existing_names);
        let mut entry = self
            .db
            .entry_mut(entry_id.into())
            .ok_or(VaultError::EntryNotFound(entry_id))?;
        entry.add_attachment(unique.clone(), Value::protected(data));
        entry.times.last_modification = Some(now);
        Ok(unique)
    }

    pub fn remove_attachment(&mut self, entry_id: Uuid, name: &str) -> Result<()> {
        let exists = self
            .db
            .entry(entry_id.into())
            .ok_or(VaultError::EntryNotFound(entry_id))?
            .attachment_by_name(name)
            .is_some();
        if !exists {
            return Err(VaultError::AttachmentNotFound(name.to_string()));
        }
        remove_entry_attachment_cleanly(&mut self.db, entry_id, name);
        if let Some(mut entry) = self.db.entry_mut(entry_id.into()) {
            entry.times.last_modification = Some(Times::now());
        }
        Ok(())
    }

    pub fn attachment_pool_count(&self) -> usize {
        self.db.num_attachments()
    }

    pub fn custom_icon_bytes(&self, icon_uuid: Uuid) -> Option<Vec<u8>> {
        self.db
            .iter_all_custom_icons()
            .find(|ci| ci.id().uuid() == icon_uuid)
            .map(|ci| ci.data.clone())
    }

    pub fn custom_icon_count(&self) -> usize {
        self.db.num_custom_icons()
    }

    pub fn toggle_favorite(&mut self, id: Uuid) -> Result<bool> {
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        let is_fav = has_favorite_tag(&entry.tags);
        if is_fav {
            entry.tags.retain(|t| !t.eq_ignore_ascii_case(FAVORITE_TAG));
        } else {
            entry.tags.push(FAVORITE_TAG.to_string());
        }
        entry.times.last_modification = Some(now);
        Ok(!is_fav)
    }

    pub fn set_entry_favorite(&mut self, id: Uuid, favorite: bool) -> Result<bool> {
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        let is_fav = has_favorite_tag(&entry.tags);
        if is_fav == favorite {
            return Ok(false);
        }
        if favorite {
            entry.tags.push(FAVORITE_TAG.to_string());
        } else {
            entry.tags.retain(|t| !t.eq_ignore_ascii_case(FAVORITE_TAG));
        }
        entry.times.last_modification = Some(now);
        Ok(true)
    }

    pub fn move_entry_to_group(&mut self, id: Uuid, target_group_id: Uuid) -> Result<bool> {
        let target = GroupId::from_uuid(target_group_id);
        if self.db.group(target).is_none() {
            return Err(VaultError::GroupNotFound(target_group_id));
        }
        let current_parent = self
            .db
            .entry(id.into())
            .ok_or(VaultError::EntryNotFound(id))?
            .parent()
            .id();
        if current_parent == target {
            return Ok(false);
        }
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry.custom_data.remove(ARCHIVED_FROM_KEY);
        entry.times.last_modification = Some(now);
        entry
            .move_to(target)
            .map_err(|e| VaultError::MoveEntry(e.to_string()))?;
        entry.times.location_changed = Some(now);
        Ok(true)
    }

    pub fn add_tag_to_entry(&mut self, id: Uuid, tag: &str) -> Result<bool> {
        let trimmed = tag.trim();
        if trimmed.is_empty() || is_internal_tag(trimmed) {
            return Err(VaultError::InvalidInput("Invalid tag name".to_string()));
        }
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        if entry.tags.iter().any(|t| t.eq_ignore_ascii_case(trimmed)) {
            return Ok(false);
        }
        entry.tags.push(trimmed.to_string());
        entry.times.last_modification = Some(now);
        Ok(true)
    }

    pub fn remove_tag_from_entry(&mut self, id: Uuid, tag: &str) -> Result<bool> {
        let trimmed = tag.trim();
        if trimmed.is_empty() || is_internal_tag(trimmed) {
            return Err(VaultError::InvalidInput("Invalid tag name".to_string()));
        }
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        let before = entry.tags.len();
        entry.tags.retain(|t| !t.eq_ignore_ascii_case(trimmed));
        if entry.tags.len() == before {
            return Ok(false);
        }
        entry.times.last_modification = Some(now);
        Ok(true)
    }

    pub fn archive_entry(&mut self, id: Uuid) -> Result<()> {
        if self.is_entry_in_archive(id) {
            return Ok(());
        }
        let orig_parent_uuid = {
            let entry = self
                .db
                .entry(id.into())
                .ok_or(VaultError::EntryNotFound(id))?;
            let pid = entry.parent().id();
            if Some(pid) == self.recycle_bin_id() || Some(pid) == self.archive_group_id() {
                None
            } else {
                Some(pid.uuid())
            }
        };
        let archive_id = self.ensure_archive_group();
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        if let Some(orig) = orig_parent_uuid {
            entry.custom_data.insert(
                ARCHIVED_FROM_KEY.to_string(),
                CustomDataItem {
                    value: Some(CustomDataValue::String(orig.to_string())),
                    last_modification_time: Some(now),
                },
            );
        }
        entry.times.last_modification = Some(now);
        entry
            .move_to(archive_id)
            .map_err(|e| VaultError::MoveEntry(e.to_string()))?;
        entry.times.location_changed = Some(now);
        Ok(())
    }

    pub fn unarchive_entry(&mut self, id: Uuid) -> Result<()> {
        let bin_id = self.recycle_bin_id();
        let archive_id = self.archive_group_id();
        let restored_target = {
            let entry = self
                .db
                .entry(id.into())
                .ok_or(VaultError::EntryNotFound(id))?;
            custom_data_str(&entry.custom_data, ARCHIVED_FROM_KEY)
                .and_then(|s| Uuid::parse_str(&s).ok())
                .map(GroupId::from_uuid)
                .filter(|gid| {
                    Some(*gid) != bin_id
                        && Some(*gid) != archive_id
                        && self.db.group(*gid).is_some()
                })
        };
        let target_id = restored_target.unwrap_or_else(|| self.db.root().id());
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry.custom_data.remove(ARCHIVED_FROM_KEY);
        entry.times.last_modification = Some(now);
        entry
            .move_to(target_id)
            .map_err(|e| VaultError::MoveEntry(e.to_string()))?;
        entry.times.location_changed = Some(now);
        Ok(())
    }

    pub fn move_to_trash(&mut self, id: Uuid) -> Result<()> {
        if self.is_entry_in_trash(id) {
            return self.delete_permanently(id);
        }
        let bin_id = self.ensure_recycle_bin();
        move_entry_stamped(&mut self.db, id, bin_id)
    }

    pub fn restore_from_trash(&mut self, id: Uuid) -> Result<()> {
        let root_id = self.db.root().id();
        move_entry_stamped(&mut self.db, id, root_id)
    }

    pub fn delete_permanently(&mut self, id: Uuid) -> Result<()> {
        let entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry.remove();
        // Record in DeletedObjects so merges propagate the deletion.
        self.db.deleted_objects.insert(id, Some(Times::now()));
        Ok(())
    }

    pub fn empty_trash(&mut self) {
        let Some(bin_id) = self.recycle_bin_id() else {
            return;
        };
        let ids: Vec<Uuid> = self
            .db
            .group(bin_id)
            .map(|bin| {
                let mut v = Vec::new();
                collect_entry_ids(bin, &mut v);
                v
            })
            .unwrap_or_default();
        for id in ids {
            let _ = self.delete_permanently(id);
        }
    }

    fn is_entry_in_group_subtree(&self, id: Uuid, target_group: Option<GroupId>) -> bool {
        let Some(target) = target_group else {
            return false;
        };
        let Some(entry) = self.db.entry(id.into()) else {
            return false;
        };
        let mut current = Some(entry.parent().id());
        while let Some(gid) = current {
            if gid == target {
                return true;
            }
            current = self.db.group(gid).and_then(|g| g.parent().map(|p| p.id()));
        }
        false
    }

    fn is_entry_in_trash(&self, id: Uuid) -> bool {
        self.is_entry_in_group_subtree(id, self.recycle_bin_id())
    }

    fn is_entry_in_archive(&self, id: Uuid) -> bool {
        self.is_entry_in_group_subtree(id, self.archive_group_id())
    }

    pub fn groups(&self) -> Vec<GroupSummary> {
        let bin_id = self.recycle_bin_id();
        let archive_id = self.archive_group_id();
        let mut out = Vec::new();
        for sub in self.db.root().groups() {
            if Some(sub.id()) == bin_id || Some(sub.id()) == archive_id {
                continue;
            }
            out.push(GroupSummary {
                id: sub.id().uuid(),
                name: sub.name.clone(),
                count: count_entries_recursive(sub, bin_id, archive_id),
            });
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        out
    }

    pub fn tags(&self) -> Vec<TagSummary> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for item in self.list_entries(&SidebarFilter::All, "", SortField::Title) {
            for tag in item.tags {
                if !is_internal_tag(&tag) {
                    *counts.entry(tag).or_insert(0) += 1;
                }
            }
        }
        counts
            .into_iter()
            .map(|(name, count)| TagSummary { name, count })
            .collect()
    }

    pub fn active_count(&self) -> usize {
        self.list_entries(&SidebarFilter::All, "", SortField::Title)
            .len()
    }

    pub fn favorites_count(&self) -> usize {
        self.list_entries(&SidebarFilter::Favorites, "", SortField::Title)
            .len()
    }

    pub fn archive_count(&self) -> usize {
        self.list_entries(&SidebarFilter::Archive, "", SortField::Title)
            .len()
    }

    pub fn trash_count(&self) -> usize {
        self.list_entries(&SidebarFilter::Trash, "", SortField::Title)
            .len()
    }

    pub fn sidebar_snapshot(&self) -> SidebarSnapshot {
        let bin_id = self.recycle_bin_id();
        let archive_id = self.archive_group_id();
        let mut stats = ActiveSidebarStats::default();
        stats.visit_group(self.db.root(), bin_id, archive_id);

        let archive_count = archive_id
            .and_then(|aid| self.db.group(aid))
            .map(|grp| count_entries_recursive(grp, bin_id, None))
            .unwrap_or(0);
        let trash_count = self
            .db
            .recycle_bin()
            .map(|bin| count_entries_recursive(bin, None, None))
            .unwrap_or(0);
        let categories = EntryCategory::ALL
            .into_iter()
            .filter_map(|cat| {
                let count = stats.category_counts.get(&cat).copied().unwrap_or(0);
                (count > 0).then_some(CategorySummary {
                    category: cat,
                    count,
                })
            })
            .collect();
        let groups = self.groups();
        let tags = stats
            .tag_counts
            .into_iter()
            .map(|(name, count)| TagSummary { name, count })
            .collect();

        SidebarSnapshot {
            active_count: stats.active_count,
            favorites_count: stats.favorites_count,
            passkeys_count: stats.passkeys_count,
            totp_count: stats.totp_count,
            attachments_count: stats.attachments_count,
            archive_count,
            trash_count,
            categories,
            groups,
            tags,
        }
    }

    pub fn list_entries(
        &self,
        filter: &SidebarFilter,
        query: &str,
        sort: SortField,
    ) -> Vec<EntrySummary> {
        let q = query.trim().to_lowercase();
        let bin_id = self.recycle_bin_id();
        let archive_id = self.archive_group_id();
        let mut out = Vec::new();

        match filter {
            SidebarFilter::Trash => {
                if let Some(bin) = self.db.recycle_bin() {
                    collect_entries(bin, false, true, None, None, &q, &mut out);
                }
            }
            SidebarFilter::Archive => {
                if let Some(aid) = archive_id
                    && let Some(grp) = self.db.group(aid)
                {
                    collect_entries(grp, true, false, bin_id, None, &q, &mut out);
                }
            }
            SidebarFilter::Group(gid) => {
                if let Some(group) = self.db.group(GroupId::from_uuid(*gid)) {
                    collect_entries(group, false, false, bin_id, archive_id, &q, &mut out);
                }
            }
            SidebarFilter::All
            | SidebarFilter::Favorites
            | SidebarFilter::Category(_)
            | SidebarFilter::Tag(_)
            | SidebarFilter::Passkeys
            | SidebarFilter::Totp
            | SidebarFilter::Attachments => {
                collect_entries(
                    self.db.root(),
                    false,
                    false,
                    bin_id,
                    archive_id,
                    &q,
                    &mut out,
                );
                match filter {
                    SidebarFilter::Favorites => out.retain(|e| e.favorite),
                    SidebarFilter::Category(cat) => out.retain(|e| e.category == *cat),
                    SidebarFilter::Tag(tag) => {
                        out.retain(|e| e.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)));
                    }
                    SidebarFilter::Passkeys => out.retain(|e| e.has_passkey),
                    SidebarFilter::Totp => out.retain(|e| e.has_totp),
                    SidebarFilter::Attachments => out.retain(|e| e.attachment_count > 0),
                    _ => {}
                }
            }
        }

        let cmp_title = |a: &EntrySummary, b: &EntrySummary| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        };

        out.sort_by(|a, b| match sort {
            SortField::Title => cmp_title(a, b),
            SortField::Created => b.created.cmp(&a.created).then_with(|| cmp_title(a, b)),
            SortField::Modified => b
                .last_modified
                .cmp(&a.last_modified)
                .then_with(|| cmp_title(a, b)),
            SortField::FrequentlyUsed => b
                .usage_count
                .cmp(&a.usage_count)
                .then_with(|| b.last_access.cmp(&a.last_access))
                .then_with(|| cmp_title(a, b)),
            SortField::RecentlyUsed => b
                .last_access
                .cmp(&a.last_access)
                .then_with(|| b.usage_count.cmp(&a.usage_count))
                .then_with(|| cmp_title(a, b)),
        });
        out
    }

    pub fn search_entries(&self, query: &str) -> Vec<EntrySummary> {
        self.list_entries(&SidebarFilter::All, query, SortField::Title)
    }

    pub fn get_entry(&self, id: Uuid) -> Result<EntryDetail> {
        let entry = self
            .db
            .entry(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        let totp_uri = entry.get(fields::OTP).unwrap_or_default().to_string();
        let totp = entry.get_otp().ok().and_then(|otp| {
            otp.value_now().ok().map(|val| TotpSnapshot {
                formatted: format_otp_code(&val.code),
                code: val.code,
                remaining_secs: val.valid_for.as_secs(),
                period_secs: val.period.as_secs(),
            })
        });
        let parent = entry.parent();
        let tags: Vec<String> = entry
            .tags
            .iter()
            .filter(|t| !is_internal_tag(t))
            .cloned()
            .collect();

        let explicit_order = parse_field_order(&entry.custom_data);
        let additional_urls = extract_additional_urls(&entry);
        let mut custom_fields: Vec<CustomField> = entry
            .fields
            .iter()
            .filter(|(k, _)| {
                !is_standard_field(k) && !is_passkey_field(k) && !is_additional_url_field(k)
            })
            .map(|(k, v)| match v {
                Value::Unprotected(s) => CustomField {
                    name: k.clone(),
                    value: s.clone(),
                    protected: false,
                },
                Value::Protected(sec) => CustomField {
                    name: k.clone(),
                    value: sec.expose_secret().clone(),
                    protected: true,
                },
            })
            .collect();
        sort_custom_fields(&mut custom_fields, explicit_order.as_deref());

        let mut attachments: Vec<AttachmentInfo> = entry
            .attachments_named()
            .map(|(name, att)| AttachmentInfo {
                name: name.to_string(),
                size: att.get().len(),
                protected: att.is_protected(),
            })
            .collect();
        attachments.sort_by(|a, b| natural_cmp(&a.name, &b.name));

        let created = entry.times.creation;
        let last_modified = entry.times.last_modification;
        let mut history_timestamps: Vec<NaiveDateTime> = entry
            .history
            .as_ref()
            .map(|h| {
                h.get_entries()
                    .iter()
                    .filter_map(|old| old.times.last_modification)
                    .filter(|ts| Some(*ts) != last_modified && Some(*ts) != created)
                    .collect()
            })
            .unwrap_or_default();
        history_timestamps.sort_unstable_by(|a, b| b.cmp(a));
        history_timestamps.dedup();

        let title = entry.get(fields::TITLE).unwrap_or_default().to_string();
        let username = entry.get(fields::USERNAME).unwrap_or_default().to_string();
        let password_str = entry.get(fields::PASSWORD).unwrap_or_default().to_string();
        let url = entry.get(fields::URL).unwrap_or_default().to_string();
        let explicit_builtin_icon = custom_data_str(&entry.custom_data, ENTRY_ICON_CUSTOM_DATA_KEY)
            .filter(|s| !s.trim().is_empty());
        let custom_icon_id = entry.custom_icon().map(|ci| ci.id().uuid());
        let explicit_template = parse_entry_template(&entry.custom_data);
        let has_passkey = entry_has_passkey(&entry);
        let category = classify_entry_category_with_template(
            explicit_template,
            &title,
            &url,
            &username,
            !password_str.is_empty(),
            !totp_uri.is_empty(),
            has_passkey,
            &custom_fields,
        );
        let template = explicit_template.unwrap_or_else(|| category.to_template());
        let icon = resolve_entry_icon_with_template(
            explicit_builtin_icon.as_deref(),
            custom_icon_id,
            explicit_template,
            &title,
            &url,
            &username,
            !password_str.is_empty(),
            &custom_fields,
        );

        Ok(EntryDetail {
            id: entry.id().uuid(),
            title,
            username,
            password: SecretString::from(password_str),
            url,
            additional_urls,
            totp_uri,
            totp,
            notes: entry.get(fields::NOTES).unwrap_or_default().to_string(),
            custom_fields,
            attachments,
            tags,
            favorite: has_favorite_tag(&entry.tags),
            in_archive: self.is_entry_in_archive(id),
            in_trash: self.is_entry_in_trash(id),
            group_id: parent.id().uuid(),
            group_name: parent.name.clone(),
            icon,
            explicit_builtin_icon,
            custom_icon_id,
            template,
            explicit_template,
            created,
            last_modified,
            history_timestamps,
            passkey: self.entry_passkey(id).map(|pk| PasskeySummary {
                rp_id: pk.rp_id,
                username: pk.username,
            }),
        })
    }

    pub fn len(&self) -> usize {
        self.db.num_entries()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Default)]
struct ActiveSidebarStats {
    active_count: usize,
    favorites_count: usize,
    passkeys_count: usize,
    totp_count: usize,
    attachments_count: usize,
    category_counts: BTreeMap<EntryCategory, usize>,
    tag_counts: BTreeMap<String, usize>,
}

impl ActiveSidebarStats {
    fn visit_group(
        &mut self,
        group: GroupRef<'_>,
        bin_id: Option<GroupId>,
        archive_id: Option<GroupId>,
    ) {
        if Some(group.id()) == bin_id || Some(group.id()) == archive_id {
            return;
        }
        for entry in group.entries() {
            self.record_entry(&entry);
        }
        for sub in group.groups() {
            self.visit_group(sub, bin_id, archive_id);
        }
    }

    fn record_entry(&mut self, entry: &EntryRef<'_>) {
        self.active_count += 1;
        if has_favorite_tag(&entry.tags) {
            self.favorites_count += 1;
        }
        let has_passkey = entry_has_passkey(entry);
        if has_passkey {
            self.passkeys_count += 1;
        }
        let has_totp = entry.get(fields::OTP).is_some();
        if has_totp {
            self.totp_count += 1;
        }
        if entry.attachments_named().next().is_some() {
            self.attachments_count += 1;
        }
        let title = entry.get(fields::TITLE).unwrap_or_default();
        let url = entry.get(fields::URL).unwrap_or_default();
        let username = entry.get(fields::USERNAME).unwrap_or_default();
        let has_password = !entry.get(fields::PASSWORD).unwrap_or_default().is_empty();
        let custom_fields = extract_custom_fields(entry);
        let explicit_template = parse_entry_template(&entry.custom_data);
        let category = classify_entry_category_with_template(
            explicit_template,
            title,
            url,
            username,
            has_password,
            has_totp,
            has_passkey,
            &custom_fields,
        );
        *self.category_counts.entry(category).or_insert(0) += 1;

        for tag in &entry.tags {
            if !is_internal_tag(tag) {
                *self.tag_counts.entry(tag.clone()).or_insert(0) += 1;
            }
        }
    }
}

// keepass-rs ignores usage_count and last_access during merges.
fn merge_usage_stats(dest: &mut Database, other: &Database) {
    for other_entry in other.iter_all_entries() {
        if let Some(mut dest_entry) = dest.entry_mut(other_entry.id()) {
            let other_times = &other_entry.times;
            dest_entry.times.usage_count =
                dest_entry.times.usage_count.max(other_times.usage_count);
            dest_entry.times.last_access =
                dest_entry.times.last_access.max(other_times.last_access);
        }
    }
}

fn write_synced_temp_file(tmp_path: &Path, target_path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp_file = File::create(tmp_path)?;
    // Preserve existing permissions (owner-only 0600 for new vaults) rather than the umask default.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(target_path)
            .map(|m| m.permissions().mode() & 0o7777)
            .unwrap_or(0o600);
        tmp_file.set_permissions(fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    if let Ok(meta) = fs::metadata(target_path) {
        tmp_file.set_permissions(meta.permissions())?;
    }
    tmp_file.write_all(bytes)?;
    tmp_file.flush()?;
    tmp_file.sync_all()?;
    Ok(())
}

fn verify_expected_disk_hash(path: &Path, expected: &str) -> Result<()> {
    match fs::read(path) {
        Ok(disk) if sha256_hex(&disk) == expected => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(VaultError::ExternalChangeRace),
        Err(e) => Err(e.into()),
    }
}

fn backup_before_overwrite(
    path: &Path,
    always_backup: bool,
) -> Result<(Option<String>, Option<PathBuf>)> {
    let upgraded_from = on_disk_kdb3_version(path).map(|prev| format_db_version(&prev));
    let backup_path = if always_backup || upgraded_from.is_some() {
        crate::sync::engine::backup_file_io(path)?
    } else {
        None
    };
    Ok((upgraded_from, backup_path))
}

pub fn normalize_totp_uri(input: &str, title: &str, username: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.starts_with("otpauth://") {
        return trimmed.to_string();
    }
    let clean_secret: String = trimmed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let issuer = pct_encode(if title.trim().is_empty() {
        "KeePassZ"
    } else {
        title.trim()
    });
    let account = pct_encode(if username.trim().is_empty() {
        "account"
    } else {
        username.trim()
    });
    format!(
        "otpauth://totp/{issuer}:{account}?secret={clean_secret}&period=30&digits=6&issuer={issuer}"
    )
}

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

fn format_otp_code(code: &str) -> String {
    if code.len() == 6 {
        format!("{} {}", &code[..3], &code[3..])
    } else if code.len() == 8 {
        format!("{} {}", &code[..4], &code[4..])
    } else {
        code.to_string()
    }
}

fn has_favorite_tag(tags: &[String]) -> bool {
    tags.iter().any(|t| t.eq_ignore_ascii_case(FAVORITE_TAG))
}

pub fn is_internal_tag(tag: &str) -> bool {
    tag.eq_ignore_ascii_case(FAVORITE_TAG) || tag.eq_ignore_ascii_case(PASSKEY_TAG)
}

fn is_standard_field(key: &str) -> bool {
    matches!(
        key,
        fields::TITLE
            | fields::USERNAME
            | fields::PASSWORD
            | fields::URL
            | fields::NOTES
            | fields::OTP
    )
}

fn apply_draft_standard_fields<'a>(
    entry: &mut keepass::db::Entry,
    draft: &'a EntryDraft,
) -> Vec<&'a str> {
    entry.set_unprotected(fields::TITLE, draft.title.trim());
    if draft.username.trim().is_empty() {
        entry.fields.remove(fields::USERNAME);
    } else {
        entry.set_unprotected(fields::USERNAME, draft.username.trim());
    }
    if draft.password.is_empty() {
        entry.fields.remove(fields::PASSWORD);
    } else {
        entry.set_protected(fields::PASSWORD, draft.password.clone());
    }

    let mut all_urls: Vec<&'a str> = Vec::with_capacity(1 + draft.additional_urls.len());
    let primary_url = draft.url.trim();
    if !primary_url.is_empty() {
        all_urls.push(primary_url);
    }
    for extra in &draft.additional_urls {
        let trimmed = extra.trim();
        if !trimmed.is_empty() {
            all_urls.push(trimmed);
        }
    }
    if let Some((&first, _)) = all_urls.split_first() {
        entry.set_unprotected(fields::URL, first);
    } else {
        entry.fields.remove(fields::URL);
    }

    if draft.notes.is_empty() {
        entry.fields.remove(fields::NOTES);
    } else {
        entry.set_unprotected(fields::NOTES, draft.notes.clone());
    }

    let otp_uri = normalize_totp_uri(&draft.totp_uri, &draft.title, &draft.username);
    if otp_uri.is_empty() {
        entry.fields.remove(fields::OTP);
    } else {
        entry.set_protected(fields::OTP, otp_uri);
    }

    all_urls.into_iter().skip(1).collect()
}

fn apply_draft_custom_fields(
    entry: &mut keepass::db::Entry,
    extra_urls: &[&str],
    custom_fields: &[CustomField],
    now: NaiveDateTime,
) {
    // Preserve passkey fields across normal entry edits.
    entry
        .fields
        .retain(|k, _| is_standard_field(k) || is_passkey_field(k));
    for (idx, extra_url) in extra_urls.iter().enumerate() {
        entry.set_unprotected(format!("{ADDITIONAL_URL_PREFIX}_{}", idx + 1), *extra_url);
    }
    let mut ordered_custom_names: Vec<String> = Vec::with_capacity(custom_fields.len());
    for cf in custom_fields {
        let name = cf.name.trim();
        if name.is_empty()
            || is_standard_field(name)
            || is_passkey_field(name)
            || is_additional_url_field(name)
        {
            continue;
        }
        if cf.protected {
            entry.set_protected(name, cf.value.clone());
        } else {
            entry.set_unprotected(name, cf.value.clone());
        }
        if !ordered_custom_names.iter().any(|n| n == name) {
            ordered_custom_names.push(name.to_string());
        }
    }
    if ordered_custom_names.is_empty() {
        entry.custom_data.remove(FIELD_ORDER_CUSTOM_DATA_KEY);
    } else if let Ok(json) = serde_json::to_string(&ordered_custom_names) {
        entry.custom_data.insert(
            FIELD_ORDER_CUSTOM_DATA_KEY.to_string(),
            CustomDataItem {
                value: Some(CustomDataValue::String(json)),
                last_modification_time: Some(now),
            },
        );
    }
}

fn apply_draft_tags(entry: &mut keepass::db::Entry, tags: &[String], favorite: bool) {
    let keep_passkey_tag = entry_has_passkey(entry)
        || entry
            .tags
            .iter()
            .any(|t| t.eq_ignore_ascii_case(PASSKEY_TAG));
    let mut clean_tags: Vec<String> = Vec::new();
    for raw in tags {
        let t = raw.trim();
        if t.is_empty() || is_internal_tag(t) {
            continue;
        }
        if !clean_tags.iter().any(|e| e.eq_ignore_ascii_case(t)) {
            clean_tags.push(t.to_string());
        }
    }
    clean_tags.sort();
    if favorite {
        clean_tags.push(FAVORITE_TAG.to_string());
    }
    if keep_passkey_tag {
        clean_tags.push(PASSKEY_TAG.to_string());
    }
    entry.tags = clean_tags;
}

fn apply_draft_metadata(entry: &mut keepass::db::Entry, draft: &EntryDraft, now: NaiveDateTime) {
    if let Some(tpl) = draft.template {
        entry.custom_data.insert(
            ENTRY_TEMPLATE_CUSTOM_DATA_KEY.to_string(),
            CustomDataItem {
                value: Some(CustomDataValue::String(tpl.id().to_string())),
                last_modification_time: Some(now),
            },
        );
    }

    match &draft.icon_choice {
        EntryIconChoice::Unchanged => {}
        EntryIconChoice::Automatic | EntryIconChoice::CustomPng(_) => {
            entry.custom_data.remove(ENTRY_ICON_CUSTOM_DATA_KEY);
        }
        EntryIconChoice::BuiltIn { id, .. } => {
            entry.custom_data.insert(
                ENTRY_ICON_CUSTOM_DATA_KEY.to_string(),
                CustomDataItem {
                    value: Some(CustomDataValue::String(id.clone())),
                    last_modification_time: Some(now),
                },
            );
        }
    }
}

fn apply_draft_fields(entry: &mut keepass::db::Entry, draft: &EntryDraft, now: NaiveDateTime) {
    let extra_urls = apply_draft_standard_fields(entry, draft);
    apply_draft_custom_fields(entry, &extra_urls, &draft.custom_fields, now);
    apply_draft_tags(entry, &draft.tags, draft.favorite);
    apply_draft_metadata(entry, draft, now);
}

fn find_matching_custom_icon(db: &Database, png_bytes: &[u8]) -> Option<CustomIconId> {
    let target_hash = Sha256::digest(png_bytes);
    db.iter_all_custom_icons()
        .find(|ci| Sha256::digest(&ci.data) == target_hash)
        .map(|ci| ci.id())
}

fn prune_unused_custom_icons(db: &mut Database) {
    let unused: Vec<CustomIconId> = db
        .iter_all_custom_icons()
        .filter(|ci| ci.entries(true).next().is_none() && ci.groups().next().is_none())
        .map(|ci| ci.id())
        .collect();
    for cid in unused {
        if let Some(ci) = db.custom_icon_mut(cid) {
            ci.remove();
        }
    }
}

fn apply_kdbx_custom_icon(db: &mut Database, id: Uuid, choice: &EntryIconChoice) -> Result<()> {
    match choice {
        EntryIconChoice::Unchanged => return Ok(()),
        EntryIconChoice::Automatic => {
            let mut entry = db
                .entry_mut(id.into())
                .ok_or(VaultError::EntryNotFound(id))?;
            if matches!(entry.icon(), Some(Icon::Custom(_))) {
                entry.set_icon_none();
            }
        }
        EntryIconChoice::BuiltIn { kdbx_png: None, .. } => {
            let mut entry = db
                .entry_mut(id.into())
                .ok_or(VaultError::EntryNotFound(id))?;
            if matches!(entry.icon(), Some(Icon::Custom(_))) {
                entry.set_icon_none();
            }
        }
        EntryIconChoice::BuiltIn {
            id: icon_name,
            kdbx_png: Some(png_bytes),
        } => {
            let existing = find_matching_custom_icon(db, png_bytes);
            let mut entry = db
                .entry_mut(id.into())
                .ok_or(VaultError::EntryNotFound(id))?;
            if let Some(cid) = existing {
                let _ = entry.set_icon_custom(cid);
            } else {
                let mut ci = entry.set_icon_custom_new(png_bytes.clone());
                ci.name = Some(format!("{icon_name}.png"));
            }
        }
        EntryIconChoice::CustomPng(png_bytes) => {
            let existing = find_matching_custom_icon(db, png_bytes);
            let mut entry = db
                .entry_mut(id.into())
                .ok_or(VaultError::EntryNotFound(id))?;
            if let Some(cid) = existing {
                let _ = entry.set_icon_custom(cid);
            } else {
                entry.set_icon_custom_new(png_bytes.clone());
            }
        }
    }
    prune_unused_custom_icons(db);
    Ok(())
}

pub fn unique_attachment_name(raw_name: &str, existing: &[String]) -> String {
    let trimmed = raw_name.trim();
    let base_name = if trimmed.is_empty() {
        "attachment"
    } else {
        trimmed
    };
    if !existing.iter().any(|e| e == base_name) {
        return base_name.to_string();
    }
    let (stem, ext) = match base_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (base_name, None),
    };
    let mut n = 2usize;
    loop {
        let candidate = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        if !existing.iter().any(|e| e == &candidate) {
            return candidate;
        }
        n += 1;
    }
}

// Delete from pool only when unreferenced elsewhere to avoid dangling KDBX history references.
fn remove_entry_attachment_cleanly(db: &mut Database, entry_id: Uuid, name: &str) {
    db.remove_unused_attachments();
    let Some(att_id) = db
        .entry(entry_id.into())
        .and_then(|e| e.attachment_by_name(name).map(|a| a.id()))
    else {
        return;
    };
    let used_by_other_entry = db
        .attachment(att_id)
        .is_some_and(|a| a.entries(true).any(|e| e.id().uuid() != entry_id));
    let used_under_other_name = db.entry(entry_id.into()).is_some_and(|e| {
        e.attachments_named()
            .any(|(other_name, other_att)| other_name != name && other_att.id() == att_id)
    });

    if !used_by_other_entry && !used_under_other_name {
        if let Some(att_mut) = db.attachment_mut(att_id) {
            att_mut.remove();
        }
    } else if let Some(mut entry) = db.entry_mut(entry_id.into()) {
        entry.remove_attachment_by_name(name);
    }
}

fn apply_draft_attachments(
    db: &mut Database,
    entry_id: Uuid,
    draft_attachments: &[DraftAttachment],
) -> Result<()> {
    use std::collections::HashSet;

    if db.entry(entry_id.into()).is_none() {
        return Err(VaultError::EntryNotFound(entry_id));
    }

    let mut kept_unchanged: HashSet<String> = HashSet::new();
    let mut to_add: Vec<(String, Vec<u8>, bool)> = Vec::new();

    for item in draft_attachments {
        match item {
            DraftAttachment::Existing {
                original_name,
                name,
            } => {
                let target_name = name.trim();
                let final_name = if target_name.is_empty() {
                    original_name.as_str()
                } else {
                    target_name
                };
                if final_name == original_name {
                    let exists = db
                        .entry(entry_id.into())
                        .is_some_and(|e| e.attachment_by_name(original_name).is_some());
                    if exists {
                        kept_unchanged.insert(original_name.clone());
                    }
                } else if let Some((bytes, protected)) = db.entry(entry_id.into()).and_then(|e| {
                    e.attachment_by_name(original_name)
                        .map(|att| (att.get().to_vec(), att.is_protected()))
                }) {
                    to_add.push((final_name.to_string(), bytes, protected));
                }
            }
            DraftAttachment::New {
                name,
                data,
                protected,
            } => {
                to_add.push((name.clone(), data.clone(), *protected));
            }
        }
    }

    let existing_names: Vec<String> = db
        .entry(entry_id.into())
        .map(|e| e.attachments_named().map(|(n, _)| n.to_string()).collect())
        .unwrap_or_default();

    for old_name in existing_names {
        if !kept_unchanged.contains(&old_name) {
            remove_entry_attachment_cleanly(db, entry_id, &old_name);
        }
    }

    let mut used_names: Vec<String> = kept_unchanged.into_iter().collect();
    if !to_add.is_empty() {
        let mut entry = db
            .entry_mut(entry_id.into())
            .ok_or(VaultError::EntryNotFound(entry_id))?;
        for (raw_name, data, protected) in to_add {
            let unique = unique_attachment_name(&raw_name, &used_names);
            used_names.push(unique.clone());
            let val = if protected {
                Value::protected(data)
            } else {
                Value::unprotected(data)
            };
            entry.add_attachment(unique, val);
        }
    }
    db.remove_unused_attachments();
    Ok(())
}

fn parse_entry_template(
    custom_data: &std::collections::HashMap<String, CustomDataItem>,
) -> Option<EntryTemplate> {
    let raw = custom_data_str(custom_data, ENTRY_TEMPLATE_CUSTOM_DATA_KEY)?;
    EntryTemplate::from_id(&raw)
}

fn parse_field_order(
    custom_data: &std::collections::HashMap<String, CustomDataItem>,
) -> Option<Vec<String>> {
    let raw = custom_data_str(custom_data, FIELD_ORDER_CUSTOM_DATA_KEY)?;
    let parsed: Vec<String> = serde_json::from_str(&raw).ok()?;
    if parsed.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

pub fn sort_custom_fields(fields: &mut [CustomField], explicit_order: Option<&[String]>) {
    fields.sort_by(|a, b| compare_custom_field_names(&a.name, &b.name, explicit_order));
}

fn compare_custom_field_names(
    a: &str,
    b: &str,
    explicit_order: Option<&[String]>,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if let Some(order) = explicit_order {
        let pos_a = order.iter().position(|n| n == a);
        let pos_b = order.iter().position(|n| n == b);
        match (pos_a, pos_b) {
            (Some(ia), Some(ib)) => return ia.cmp(&ib),
            (Some(_), None) => return Ordering::Less,
            (None, Some(_)) => return Ordering::Greater,
            (None, None) => {}
        }
    }
    semantic_field_rank(a)
        .cmp(&semantic_field_rank(b))
        .then_with(|| natural_cmp(a, b))
}

pub(crate) fn normalize_field_name(raw_name: &str) -> String {
    raw_name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            '_' | '-' | '　' => ' ',
            other => other,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_explicit_card_number_field_name(norm: &str) -> bool {
    matches!(
        norm,
        "card number" | "cc" | "cc number" | "credit card number" | "カード番号"
    ) || norm.contains("card number")
        || norm.contains("カード番号")
}

fn is_bank_account_field_name(norm: &str) -> bool {
    matches!(
        norm,
        "account number"
            | "口座番号"
            | "iban"
            | "bank code"
            | "routing number"
            | "sort code"
            | "bsb"
            | "transit number"
            | "金融機関コード"
            | "銀行コード"
            | "swift"
            | "bic"
            | "swift/bic"
            | "swift code"
            | "bic code"
            | "branch code"
            | "branch number"
            | "支店番号"
            | "支店コード"
            | "店番"
    ) || norm.contains("account number")
        || norm.contains("口座番号")
}

fn is_license_key_field_name(norm: &str) -> bool {
    matches!(
        norm,
        "license key"
            | "product key"
            | "serial number"
            | "serial"
            | "activation key"
            | "registration code"
            | "license"
            | "ライセンスキー"
            | "シリアル番号"
            | "プロダクトキー"
            | "プロダクトコード"
            | "アクティベーションキー"
            | "登録コード"
    ) || norm.contains("license key")
        || norm.contains("product key")
        || norm.contains("serial number")
        || norm.contains("ライセンスキー")
        || norm.contains("シリアル番号")
        || norm.contains("プロダクトキー")
}

// Protected identifiers (card/account/license numbers) remain searchable; short secrets like CVV/PIN do not.
fn is_searchable_formatted_field(name: &str, value: &str) -> bool {
    if is_card_number_field(name, value) {
        return true;
    }
    let norm = normalize_field_name(name);
    is_explicit_card_number_field_name(&norm)
        || is_bank_account_field_name(&norm)
        || is_license_key_field_name(&norm)
}

fn strip_separators_lower(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) const UNKNOWN_SEMANTIC_RANK: u16 = 1000;
const SECURITY_QA_RANK: u16 = 600;

fn card_field_rank(norm: &str) -> Option<u16> {
    if matches!(
        norm,
        "cardholder"
            | "cardholder name"
            | "card holder"
            | "card holder name"
            | "name on card"
            | "holder"
            | "holder name"
            | "名義"
            | "カード名義"
            | "名義人"
            | "カード名義人"
    ) || norm.contains("cardholder")
        || norm.contains("name on card")
        || norm.contains("カード名義")
    {
        return Some(10);
    }
    if matches!(
        norm,
        "brand"
            | "card brand"
            | "card type"
            | "type"
            | "network"
            | "card network"
            | "ブランド"
            | "カードブランド"
            | "カード種別"
            | "カードの種類"
            | "種別"
            | "種類"
    ) {
        return Some(20);
    }
    if matches!(
        norm,
        "card number"
            | "number"
            | "cc"
            | "cc number"
            | "credit card number"
            | "カード番号"
            | "番号"
    ) || norm.contains("card number")
        || norm.contains("カード番号")
    {
        return Some(30);
    }
    if matches!(
        norm,
        "valid from"
            | "issue date"
            | "issued date"
            | "start date"
            | "member since"
            | "発行日"
            | "有効開始"
            | "開始日"
    ) {
        return Some(35);
    }
    if matches!(
        norm,
        "expiration"
            | "expiration date"
            | "expiry"
            | "expiry date"
            | "exp"
            | "exp date"
            | "valid thru"
            | "valid until"
            | "valid through"
            | "expires"
            | "有効期限"
            | "期限"
    ) || norm.contains("expir")
        || norm.contains("valid thru")
        || norm.contains("有効期限")
    {
        return Some(40);
    }
    if matches!(
        norm,
        "cvv"
            | "cvc"
            | "cvv2"
            | "cvc2"
            | "cid"
            | "cvn"
            | "security code"
            | "verification number"
            | "card verification"
            | "verification code"
            | "セキュリティコード"
    ) || norm.contains("security code")
        || norm.contains("verification number")
        || norm.contains("セキュリティコード")
    {
        return Some(45);
    }
    if matches!(
        norm,
        "pin" | "card pin" | "atm pin" | "pin code" | "pin number" | "暗証番号"
    ) || norm.contains("暗証番号")
    {
        return Some(50);
    }
    if matches!(
        norm,
        "credit limit" | "limit" | "spending limit" | "利用限度額" | "限度額" | "利用枠"
    ) {
        return Some(55);
    }
    if matches!(
        norm,
        "cash withdrawal limit" | "cash limit" | "キャッシング枠" | "キャッシング限度額"
    ) {
        return Some(57);
    }
    if matches!(
        norm,
        "issuing bank" | "issuer" | "発行会社" | "発行銀行" | "カード会社"
    ) {
        return Some(60);
    }
    if matches!(norm, "billing address" | "請求先住所") {
        return Some(65);
    }
    None
}

fn bank_field_rank(norm: &str) -> Option<u16> {
    if matches!(
        norm,
        "bank name"
            | "bank"
            | "financial institution"
            | "institution"
            | "銀行名"
            | "銀行"
            | "金融機関"
            | "金融機関名"
    ) {
        return Some(110);
    }
    if matches!(norm, "branch name" | "branch" | "支店名" | "支店") {
        return Some(120);
    }
    if matches!(
        norm,
        "branch code" | "branch number" | "支店番号" | "支店コード" | "店番"
    ) {
        return Some(125);
    }
    if matches!(
        norm,
        "account type" | "口座種別" | "預金種別" | "口座種類" | "科目"
    ) {
        return Some(130);
    }
    if matches!(
        norm,
        "account holder" | "name on account" | "口座名義" | "口座名義人"
    ) {
        return Some(135);
    }
    if matches!(norm, "account number" | "口座番号") || norm.contains("account number") {
        return Some(140);
    }
    if matches!(
        norm,
        "bank code"
            | "routing number"
            | "sort code"
            | "bsb"
            | "transit number"
            | "金融機関コード"
            | "銀行コード"
    ) {
        return Some(145);
    }
    if matches!(
        norm,
        "swift" | "bic" | "swift/bic" | "swift code" | "bic code"
    ) {
        return Some(150);
    }
    if norm == "iban" {
        return Some(155);
    }
    None
}

fn wifi_field_rank(norm: &str) -> Option<u16> {
    if matches!(
        norm,
        "network name" | "ssid" | "base station name" | "wi fi name" | "wifi name"
    ) || norm.contains("ssid")
    {
        return Some(210);
    }
    if matches!(
        norm,
        "wireless password"
            | "network password"
            | "wifi password"
            | "wi fi password"
            | "security key"
            | "wpa"
            | "wpa2"
            | "wpa3"
    ) {
        return Some(220);
    }
    if matches!(norm, "wireless security" | "encryption" | "security type") {
        return Some(230);
    }
    if matches!(
        norm,
        "base station password" | "router password" | "admin password"
    ) {
        return Some(240);
    }
    if matches!(norm, "gateway" | "router ip") {
        return Some(250);
    }
    None
}

fn server_field_rank(norm: &str) -> Option<u16> {
    if matches!(
        norm,
        "server" | "host" | "hostname" | "endpoint" | "ip address" | "ip"
    ) {
        return Some(310);
    }
    if matches!(norm, "port" | "ポート" | "ポート番号") {
        return Some(320);
    }
    if matches!(norm, "database" | "db" | "schema" | "sid" | "alias") {
        return Some(330);
    }
    if matches!(norm, "public key" | "ssh public key") {
        return Some(340);
    }
    if matches!(norm, "private key" | "ssh private key") {
        return Some(350);
    }
    None
}

fn license_field_rank(norm: &str) -> Option<u16> {
    if matches!(norm, "version" | "バージョン") {
        return Some(410);
    }
    if matches!(
        norm,
        "license key"
            | "product key"
            | "serial number"
            | "serial"
            | "activation key"
            | "registration code"
            | "license"
            | "ライセンスキー"
            | "シリアル番号"
            | "プロダクトキー"
    ) {
        return Some(420);
    }
    if matches!(
        norm,
        "licensed to" | "registered to" | "registered name" | "登録名"
    ) {
        return Some(430);
    }
    if matches!(
        norm,
        "registered email" | "登録メール" | "登録メールアドレス"
    ) {
        return Some(440);
    }
    if matches!(norm, "order number" | "注文番号") {
        return Some(450);
    }
    if matches!(norm, "purchase date" | "購入日") {
        return Some(460);
    }
    None
}

fn identity_field_rank(norm: &str) -> Option<u16> {
    if matches!(norm, "full name" | "name" | "氏名" | "名前") {
        return Some(510);
    }
    if matches!(norm, "first name" | "given name" | "名") {
        return Some(512);
    }
    if norm == "middle name" {
        return Some(514);
    }
    if matches!(norm, "last name" | "family name" | "surname" | "姓") {
        return Some(516);
    }
    if matches!(
        norm,
        "id number"
            | "passport number"
            | "driver license"
            | "drivers license"
            | "license number"
            | "my number"
            | "ssn"
            | "social security number"
            | "マイナンバー"
            | "パスポート番号"
            | "免許証番号"
            | "身分証番号"
            | "個人番号"
    ) || norm.contains("passport number")
        || norm.contains("マイナンバー")
        || norm.contains("パスポート番号")
        || norm.contains("免許証番号")
    {
        return Some(518);
    }
    if matches!(
        norm,
        "email" | "e mail" | "email address" | "メールアドレス" | "メール"
    ) {
        return Some(520);
    }
    if matches!(
        norm,
        "recovery email" | "secondary email" | "backup email" | "予備メール"
    ) {
        return Some(525);
    }
    if matches!(
        norm,
        "phone"
            | "phone number"
            | "telephone"
            | "mobile"
            | "contact phone"
            | "電話番号"
            | "携帯番号"
            | "連絡先"
    ) || norm.starts_with("phone (")
    {
        return Some(530);
    }
    if matches!(norm, "recovery phone" | "backup phone") {
        return Some(535);
    }
    if matches!(norm, "address" | "street" | "住所") {
        return Some(540);
    }
    if matches!(norm, "website" | "support url" | "login url") {
        return Some(545);
    }
    if matches!(
        norm,
        "member id"
            | "customer id"
            | "user id"
            | "client id"
            | "会員番号"
            | "顧客番号"
            | "契約番号"
    ) {
        return Some(550);
    }
    if matches!(
        norm,
        "recovery code"
            | "recovery codes"
            | "recovery key"
            | "backup code"
            | "backup codes"
            | "リカバリーコード"
            | "バックアップコード"
    ) {
        return Some(700);
    }
    None
}

pub(crate) fn semantic_field_rank(raw_name: &str) -> (u16, u32) {
    let norm = normalize_field_name(raw_name);
    if let Some((is_answer, idx)) = parse_security_qa(&norm) {
        return (
            SECURITY_QA_RANK,
            idx.saturating_mul(2) + u32::from(is_answer),
        );
    }
    let rank = card_field_rank(&norm)
        .or_else(|| bank_field_rank(&norm))
        .or_else(|| wifi_field_rank(&norm))
        .or_else(|| server_field_rank(&norm))
        .or_else(|| license_field_rank(&norm))
        .or_else(|| identity_field_rank(&norm))
        .unwrap_or(UNKNOWN_SEMANTIC_RANK);
    (rank, 0)
}

fn parse_security_qa(norm: &str) -> Option<(bool, u32)> {
    let is_answer = norm.contains("security answer")
        || norm.contains("secret answer")
        || norm.contains("秘密の質問の答え")
        || norm.starts_with("answer")
        || norm.starts_with("回答");
    let is_question = !is_answer
        && (norm.contains("security question")
            || norm.contains("secret question")
            || norm.contains("秘密の質問")
            || norm.starts_with("question"));
    if !is_answer && !is_question {
        return None;
    }
    let idx = norm
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .last()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    Some((is_answer, idx))
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let a_low = a.to_lowercase();
    let b_low = b.to_lowercase();
    let mut ai = a_low.chars().peekable();
    let mut bi = b_low.chars().peekable();

    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ac), Some(bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let mut an = String::new();
                while let Some(&c) = ai.peek() {
                    if c.is_ascii_digit() {
                        an.push(c);
                        ai.next();
                    } else {
                        break;
                    }
                }
                let mut bn = String::new();
                while let Some(&c) = bi.peek() {
                    if c.is_ascii_digit() {
                        bn.push(c);
                        bi.next();
                    } else {
                        break;
                    }
                }
                let a_trimmed = an.trim_start_matches('0');
                let b_trimmed = bn.trim_start_matches('0');
                let ord = a_trimmed
                    .len()
                    .cmp(&b_trimmed.len())
                    .then_with(|| a_trimmed.cmp(b_trimmed))
                    .then_with(|| an.len().cmp(&bn.len()));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(ac), Some(bc)) => {
                ai.next();
                bi.next();
                if ac != bc {
                    return ac.cmp(&bc);
                }
            }
        }
    }
}

fn extract_additional_urls(entry: &EntryRef<'_>) -> Vec<String> {
    let mut items: Vec<(&str, String)> = entry
        .fields
        .iter()
        .filter(|(k, _)| is_additional_url_field(k))
        .filter_map(|(k, _)| {
            let val = entry.get(k).unwrap_or_default().trim();
            (!val.is_empty()).then(|| (k.as_str(), val.to_string()))
        })
        .collect();
    items.sort_by(|(ka, _), (kb, _)| natural_cmp(ka, kb));
    items.into_iter().map(|(_, v)| v).collect()
}

fn extract_custom_fields(entry: &EntryRef<'_>) -> Vec<CustomField> {
    entry
        .fields
        .iter()
        .filter(|(k, _)| {
            !is_standard_field(k) && !is_passkey_field(k) && !is_additional_url_field(k)
        })
        .map(|(k, v)| match v {
            Value::Unprotected(s) => CustomField {
                name: k.clone(),
                value: s.clone(),
                protected: false,
            },
            Value::Protected(sec) => CustomField {
                name: k.clone(),
                value: sec.expose_secret().clone(),
                protected: true,
            },
        })
        .collect()
}

fn entry_icon_for_ref(
    entry: &EntryRef<'_>,
    explicit_template: Option<EntryTemplate>,
    title: &str,
    url: &str,
    username: &str,
    has_password: bool,
    custom_fields: &[CustomField],
) -> EntryIcon {
    let explicit_builtin = custom_data_str(&entry.custom_data, ENTRY_ICON_CUSTOM_DATA_KEY)
        .filter(|s| !s.trim().is_empty());
    let custom_icon_id = entry.custom_icon().map(|ci| ci.id().uuid());
    resolve_entry_icon_with_template(
        explicit_builtin.as_deref(),
        custom_icon_id,
        explicit_template,
        title,
        url,
        username,
        has_password,
        custom_fields,
    )
}

fn format_db_version(version: &DatabaseVersion) -> String {
    match version {
        DatabaseVersion::KDB(_) => "KDB (KeePass 1)".to_string(),
        DatabaseVersion::KDB2(_) => "KDBX 2".to_string(),
        DatabaseVersion::KDB3(minor) => format!("KDBX 3.{minor}"),
        DatabaseVersion::KDB4(minor) => format!("KDBX 4.{minor}"),
    }
}

fn on_disk_kdb3_version(path: &Path) -> Option<DatabaseVersion> {
    let mut f = File::open(path).ok()?;
    let mut header = [0u8; 12];
    f.read_exact(&mut header).ok()?;
    match DatabaseVersion::parse(&header).ok()? {
        v @ DatabaseVersion::KDB3(_) => Some(v),
        _ => None,
    }
}

fn build_database_key(password: &SecretString, keyfile: Option<&Path>) -> Result<DatabaseKey> {
    let mut key = DatabaseKey::new().with_password(password.expose_secret());
    if let Some(kf_path) = keyfile {
        let mut kf = File::open(kf_path)?;
        key = key.with_keyfile(&mut kf)?;
    }
    Ok(key)
}

// keepass-rs decodes any canonical base64 CustomData string (e.g. "true", browser keys)
// as Binary; re-encoding restores the exact original text.
pub(crate) fn custom_data_str(
    map: &std::collections::HashMap<String, CustomDataItem>,
    key: &str,
) -> Option<String> {
    custom_data_item_text(map.get(key)?)
}

pub(crate) fn custom_data_item_text(item: &CustomDataItem) -> Option<String> {
    match item.value.as_ref()? {
        CustomDataValue::String(s) => Some(s.clone()),
        CustomDataValue::Binary(b) => {
            use base64::Engine as _;
            Some(base64::engine::general_purpose::STANDARD.encode(b))
        }
    }
}

fn count_entries_recursive(
    group: GroupRef<'_>,
    skip_group_a: Option<GroupId>,
    skip_group_b: Option<GroupId>,
) -> usize {
    if Some(group.id()) == skip_group_a || Some(group.id()) == skip_group_b {
        return 0;
    }
    let mut total = group.entries().count();
    for sub in group.groups() {
        total += count_entries_recursive(sub, skip_group_a, skip_group_b);
    }
    total
}

fn collect_entry_ids(group: GroupRef<'_>, out: &mut Vec<Uuid>) {
    for e in group.entries() {
        out.push(e.id().uuid());
    }
    for sub in group.groups() {
        collect_entry_ids(sub, out);
    }
}

// EntryMut::move_to leaves LocationChanged unset, which KDBX merges require to apply moves.
fn move_entry_stamped(db: &mut Database, id: Uuid, target: GroupId) -> Result<()> {
    let mut entry = db
        .entry_mut(id.into())
        .ok_or(VaultError::EntryNotFound(id))?;
    entry
        .move_to(target)
        .map_err(|e| VaultError::MoveEntry(e.to_string()))?;
    entry.times.location_changed = Some(Times::now());
    Ok(())
}

// GroupMut::move_to leaves LocationChanged unset, which KDBX merges require to apply moves.
fn move_group_stamped(db: &mut Database, id: GroupId, target: GroupId) -> Result<()> {
    let mut group = db
        .group_mut(id)
        .ok_or(VaultError::GroupNotFound(id.uuid()))?;
    group
        .move_to(target)
        .map_err(|e| VaultError::InvalidInput(e.to_string()))?;
    group.times.location_changed = Some(Times::now());
    Ok(())
}

#[derive(Clone, Copy)]
struct RecycleBin {
    uuid: Option<Uuid>,
    changed: Option<NaiveDateTime>,
    enabled: Option<bool>,
}

impl RecycleBin {
    fn of(meta: &keepass::db::Meta) -> Self {
        Self {
            uuid: meta.recyclebin_uuid,
            changed: meta.recyclebin_changed,
            enabled: meta.recyclebin_enabled,
        }
    }

    fn exists_in(&self, db: &Database) -> bool {
        self.uuid.is_some_and(|u| {
            u != db.root().id().uuid() && db.group(GroupId::from_uuid(u)).is_some()
        })
    }
}

fn reconcile_recycle_bin(db: &mut Database, ours: RecycleBin, theirs: RecycleBin) -> Result<usize> {
    let mut changes = 0;
    let keep = match (ours.exists_in(db), theirs.exists_in(db)) {
        (true, true) if ours.uuid != theirs.uuid => {
            // Keep the older bin (smaller UUID on tie) so every replica converges.
            let (keep, drop) = if (theirs.changed, theirs.uuid) < (ours.changed, ours.uuid) {
                (theirs, ours)
            } else {
                (ours, theirs)
            };
            if let (Some(from), Some(into)) = (drop.uuid, keep.uuid) {
                consolidate_group_into(db, GroupId::from_uuid(from), GroupId::from_uuid(into))?;
                changes += 1;
            }
            Some(keep)
        }
        (true, _) => Some(ours),
        (false, true) => Some(theirs),
        (false, false) => None,
    };
    if let Some(keep) = keep
        && db.meta.recyclebin_uuid != keep.uuid
    {
        db.meta.recyclebin_uuid = keep.uuid;
        db.meta.recyclebin_changed = keep.changed;
        db.meta.recyclebin_enabled = keep.enabled.or(Some(true));
        changes += 1;
    }
    Ok(changes)
}

fn reconcile_archive_groups(db: &mut Database) -> Result<usize> {
    let bin = db.meta.recyclebin_uuid.map(GroupId::from_uuid);
    let mut archives: Vec<(Option<NaiveDateTime>, Uuid)> = db
        .root()
        .groups()
        .filter(|g| Some(g.id()) != bin)
        .filter(|g| {
            custom_data_str(&g.custom_data, ARCHIVE_ROLE_KEY).as_deref() == Some(ARCHIVE_ROLE_VALUE)
        })
        .map(|g| (g.times.creation, g.id().uuid()))
        .collect();
    archives.sort();
    let mut changes = 0;
    if let Some(&(_, keep)) = archives.first() {
        for &(_, drop) in &archives[1..] {
            consolidate_group_into(db, GroupId::from_uuid(drop), GroupId::from_uuid(keep))?;
            changes += 1;
        }
    }
    Ok(changes)
}

fn reconcile_special_groups(
    db: &mut Database,
    ours: RecycleBin,
    theirs: RecycleBin,
) -> Result<usize> {
    let bin_changes = reconcile_recycle_bin(db, ours, theirs)?;
    let archive_changes = reconcile_archive_groups(db)?;
    Ok(bin_changes + archive_changes)
}

fn consolidate_group_into(db: &mut Database, from: GroupId, into: GroupId) -> Result<()> {
    let Some(group) = db.group(from) else {
        return Ok(());
    };
    let entries: Vec<Uuid> = group.entries().map(|e| e.id().uuid()).collect();
    let groups: Vec<GroupId> = group.groups().map(|g| g.id()).collect();
    for id in entries {
        move_entry_stamped(db, id, into)?;
    }
    for id in groups {
        move_group_stamped(db, id, into)?;
    }
    if let Some(mut group) = db.group_mut(from) {
        group
            .track_changes()
            .remove()
            .map_err(|e| VaultError::InvalidInput(e.to_string()))?;
    }
    Ok(())
}

fn first_non_empty_line(s: &str) -> Option<String> {
    s.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn format_subtitle_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return trimmed[8..].trim_end_matches('/').to_string();
    }
    if lower.starts_with("http://") {
        return trimmed[7..].trim_end_matches('/').to_string();
    }
    trimmed.to_string()
}

fn extract_server_host(url: &str, custom_fields: &[CustomField]) -> Option<String> {
    let trimmed = url.trim();
    if !trimmed.is_empty() {
        let parsed = if trimmed.contains("://") {
            url::Url::parse(trimmed).ok()
        } else {
            url::Url::parse(&format!("https://{trimmed}")).ok()
        };
        if let Some(parsed) = parsed
            && let Some(host) = parsed.host_str()
        {
            let host = host.trim_end_matches('.');
            if !host.is_empty() {
                return Some(match parsed.port() {
                    Some(port) => format!("{host}:{port}"),
                    None => host.to_string(),
                });
            }
        }
    }

    custom_fields.iter().find_map(|cf| {
        if cf.protected {
            return None;
        }
        let norm = normalize_field_name(&cf.name);
        if matches!(
            norm.as_str(),
            "server" | "host" | "hostname" | "endpoint" | "ip address" | "ip"
        ) {
            first_non_empty_line(&cf.value)
        } else {
            None
        }
    })
}

fn card_last4_subtitle(custom_fields: &[CustomField]) -> Option<String> {
    let card = custom_fields
        .iter()
        .find(|cf| is_card_number_field(&cf.name, &cf.value))?;
    let digits: String = card.value.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 4 {
        return None;
    }
    Some(format!("**** {}", &digits[digits.len() - 4..]))
}

fn wifi_ssid_subtitle(custom_fields: &[CustomField]) -> Option<String> {
    custom_fields.iter().find_map(|cf| {
        if cf.protected {
            return None;
        }
        let norm = normalize_field_name(&cf.name);
        if matches!(
            norm.as_str(),
            "network name" | "ssid" | "base station name" | "wi fi name" | "wifi name"
        ) || norm.contains("ssid")
        {
            first_non_empty_line(&cf.value)
        } else {
            None
        }
    })
}

fn compute_entry_subtitle(
    category: EntryCategory,
    username: &str,
    url: &str,
    notes: &str,
    passkey_username: &str,
    passkey_rp: &str,
    custom_fields: &[CustomField],
    explicit_order: Option<&[String]>,
) -> String {
    let user = username.trim();
    let short_url = format_subtitle_url(url);

    match category {
        EntryCategory::CreditCard => {
            if let Some(masked) = card_last4_subtitle(custom_fields) {
                return masked;
            }
        }
        EntryCategory::Server => {
            let host = extract_server_host(url, custom_fields);
            match (user.is_empty(), host) {
                (false, Some(h)) => return format!("{user}@{h}"),
                (true, Some(h)) => return h,
                (false, None) => return user.to_string(),
                (true, None) => {}
            }
        }
        EntryCategory::Wifi => {
            if let Some(ssid) = wifi_ssid_subtitle(custom_fields) {
                return ssid;
            }
            if !short_url.is_empty() {
                return short_url;
            }
            if !user.is_empty() {
                return user.to_string();
            }
        }
        EntryCategory::Login
        | EntryCategory::Note
        | EntryCategory::Password
        | EntryCategory::BankAccount
        | EntryCategory::License
        | EntryCategory::Identity => {}
    }

    if !user.is_empty() {
        return user.to_string();
    }
    let pk_user = passkey_username.trim();
    if !pk_user.is_empty() {
        return pk_user.to_string();
    }
    if !short_url.is_empty() {
        return short_url;
    }
    let pk_rp = passkey_rp.trim();
    if !pk_rp.is_empty() {
        return pk_rp.to_string();
    }

    if let Some(line) = first_plain_custom_field_value(custom_fields, explicit_order) {
        return line;
    }

    first_non_empty_line(notes).unwrap_or_default()
}

fn first_plain_custom_field_value(
    custom_fields: &[CustomField],
    explicit_order: Option<&[String]>,
) -> Option<String> {
    let mut plain_customs: Vec<(&str, &str)> = custom_fields
        .iter()
        .filter(|cf| !cf.protected && !cf.value.trim().is_empty())
        .map(|cf| (cf.name.as_str(), cf.value.trim()))
        .collect();
    plain_customs.sort_by(|a, b| compare_custom_field_names(a.0, b.0, explicit_order));
    plain_customs
        .first()
        .and_then(|(_, val)| first_non_empty_line(val))
}

fn custom_fields_match_query(entry: &EntryRef<'_>, query_lower: &str, query_compact: &str) -> bool {
    entry.fields.iter().any(|(k, v)| {
        if is_standard_field(k) || is_passkey_field(k) {
            return false;
        }
        if !is_additional_url_field(k) && k.to_lowercase().contains(query_lower) {
            return true;
        }
        match v {
            Value::Unprotected(s) => {
                s.to_lowercase().contains(query_lower)
                    || (!query_compact.is_empty()
                        && is_searchable_formatted_field(k, s)
                        && strip_separators_lower(s).contains(query_compact))
            }
            Value::Protected(sec) => {
                let s = sec.expose_secret();
                if !is_searchable_formatted_field(k, s) {
                    return false;
                }
                s.to_lowercase().contains(query_lower)
                    || (!query_compact.is_empty()
                        && strip_separators_lower(s).contains(query_compact))
            }
        }
    })
}

fn collect_entries(
    group: GroupRef<'_>,
    in_archive: bool,
    in_trash: bool,
    skip_group_a: Option<GroupId>,
    skip_group_b: Option<GroupId>,
    query_lower: &str,
    out: &mut Vec<EntrySummary>,
) {
    if Some(group.id()) == skip_group_a || Some(group.id()) == skip_group_b {
        return;
    }
    let group_id = group.id().uuid();
    let group_name = group.name.clone();
    let query_compact = strip_separators_lower(query_lower);

    for entry in group.entries() {
        let title = entry.get(fields::TITLE).unwrap_or_default().to_string();
        let username = entry.get(fields::USERNAME).unwrap_or_default().to_string();
        let url = entry.get(fields::URL).unwrap_or_default().to_string();
        let notes = entry.get(fields::NOTES).unwrap_or_default();
        let passkey_username = entry.get(ATTR_USERNAME).unwrap_or_default();
        let passkey_rp = entry.get(ATTR_RELYING_PARTY).unwrap_or_default();
        let favorite = has_favorite_tag(&entry.tags);
        let tags: Vec<String> = entry
            .tags
            .iter()
            .filter(|t| !is_internal_tag(t))
            .cloned()
            .collect();

        let matches_attachment = !query_lower.is_empty()
            && entry
                .attachments_named()
                .any(|(name, _)| name.to_lowercase().contains(query_lower));

        let matches = query_lower.is_empty()
            || title.to_lowercase().contains(query_lower)
            || username.to_lowercase().contains(query_lower)
            || url.to_lowercase().contains(query_lower)
            || notes.to_lowercase().contains(query_lower)
            || passkey_username.to_lowercase().contains(query_lower)
            || passkey_rp.to_lowercase().contains(query_lower)
            || tags.iter().any(|t| t.to_lowercase().contains(query_lower))
            || (!query_lower.is_empty()
                && custom_fields_match_query(&entry, query_lower, &query_compact))
            || matches_attachment;

        if matches {
            let has_password = !entry.get(fields::PASSWORD).unwrap_or_default().is_empty();
            let has_passkey = entry_has_passkey(&entry);
            let has_totp = entry.get(fields::OTP).is_some();
            let custom_fields = extract_custom_fields(&entry);
            let explicit_template = parse_entry_template(&entry.custom_data);
            let category = classify_entry_category_with_template(
                explicit_template,
                &title,
                &url,
                &username,
                has_password,
                has_totp,
                has_passkey,
                &custom_fields,
            );
            let explicit_order = parse_field_order(&entry.custom_data);
            let subtitle = compute_entry_subtitle(
                category,
                &username,
                &url,
                notes,
                passkey_username,
                passkey_rp,
                &custom_fields,
                explicit_order.as_deref(),
            );
            let icon = entry_icon_for_ref(
                &entry,
                explicit_template,
                &title,
                &url,
                &username,
                has_password,
                &custom_fields,
            );
            let attachment_count = entry.attachments_named().count();

            out.push(EntrySummary {
                id: entry.id().uuid(),
                title,
                username,
                url,
                subtitle,
                group_id,
                group_name: group_name.clone(),
                tags,
                favorite,
                in_archive,
                in_trash,
                category,
                has_passkey,
                has_totp,
                attachment_count,
                icon,
                created: entry.times.creation,
                last_modified: entry.times.last_modification,
                last_access: entry.times.last_access,
                usage_count: entry.times.usage_count.unwrap_or(0),
            });
        }
    }

    for sub in group.groups() {
        collect_entries(
            sub,
            in_archive,
            in_trash,
            skip_group_a,
            skip_group_b,
            query_lower,
            out,
        );
    }
}

#[cfg(test)]
mod merge_tests;

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    #[test]
    fn save_file_keeps_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v.kdbx");
        let pw = SecretString::from("pw".to_string());
        let v = super::Vault::new("x");
        v.save_file(&path, &pw, None).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        v.save_file(&path, &pw, None).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    use super::*;
    use std::process::Command;

    #[test]
    fn from_opened_upgrades_kdbx3_and_kdbx40_only() {
        let mut db3 = Database::new();
        db3.config.version = DatabaseVersion::KDB3(1);
        let v3 = Vault::from_opened(db3);
        assert_eq!(v3.db.config.version, DatabaseVersion::KDB4(1));
        assert_eq!(v3.db.config.kdf_config, default_kdf_config());

        let mut db40 = Database::new();
        db40.config.version = DatabaseVersion::KDB4(0);
        let v40 = Vault::from_opened(db40);
        assert_eq!(v40.db.config.version, DatabaseVersion::KDB4(1));
        assert_eq!(v40.db.config.kdf_config, default_kdf_config());

        let mut db1 = Database::new();
        db1.config.version = DatabaseVersion::KDB(3);
        let v1 = Vault::from_opened(db1);
        assert_eq!(v1.db.config.version, DatabaseVersion::KDB(3));

        let mut db42 = Database::new();
        db42.config.version = DatabaseVersion::KDB4(2);
        let v42 = Vault::from_opened(db42);
        assert_eq!(v42.db.config.version, DatabaseVersion::KDB4(2));
    }

    #[test]
    fn kdf_defaults_for_new_and_upgraded_vaults_only() {
        assert_eq!(Vault::new("x").db.config.kdf_config, default_kdf_config());

        let mut db3 = Database::new();
        db3.config.version = DatabaseVersion::KDB3(1);
        db3.config.kdf_config = KdfConfig::Aes { rounds: 60_000 };
        assert_eq!(
            Vault::from_opened(db3).db.config.kdf_config,
            default_kdf_config()
        );

        let mut db41 = Database::new();
        db41.config.version = DatabaseVersion::KDB4(1);
        db41.config.kdf_config = KdfConfig::Aes { rounds: 60_000 };
        assert_eq!(
            Vault::from_opened(db41).db.config.kdf_config,
            KdfConfig::Aes { rounds: 60_000 }
        );
    }

    #[test]
    fn new_vault_round_trips_with_argon2id_header() {
        let pw = SecretString::from("pw".to_string());
        let bytes = Vault::new("x").save_bytes(&pw, None).unwrap();
        let reopened = Vault::open_bytes(&bytes, &pw, None).unwrap();
        assert_eq!(reopened.db.config.kdf_config, default_kdf_config());
    }

    #[test]
    fn kdb1_and_newer_kdbx4_refuse_to_save() {
        let dir = tempfile::tempdir().unwrap();
        let pw = SecretString::from("pw".to_string());

        let mut db1 = Database::new();
        db1.config.version = DatabaseVersion::KDB(3);
        let v1 = Vault::from_opened(db1);
        let err1 = v1.save_bytes(&pw, None).unwrap_err();
        assert!(matches!(err1, VaultError::UnsupportedVersion(_)));
        assert!(err1.to_string().contains("KeePass 1"));

        let path = dir.path().join("future.kdbx");
        let mut db42 = Database::new();
        db42.config.version = DatabaseVersion::KDB4(2);
        let v42 = Vault::from_opened(db42);
        let err42 = v42.save_file(&path, &pw, None).unwrap_err();
        assert!(matches!(err42, VaultError::UnsupportedVersion(_)));
        assert!(err42.to_string().contains("KDBX 4.2"));
        assert!(!path.exists());
    }

    #[test]
    fn save_file_backs_up_on_disk_kdbx3_once_before_upgrading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.kdbx");
        let pw = SecretString::from("pw".to_string());

        let original_bytes = [
            0x03, 0xd9, 0xa2, 0x9a, 0x67, 0xfb, 0x4b, 0xb5, 0x01, 0x00, 0x03, 0x00, 0xde, 0xad,
            0xbe, 0xef,
        ];
        fs::write(&path, original_bytes).unwrap();

        let mut db = Database::new();
        db.config.version = DatabaseVersion::KDB3(1);
        db.meta.database_name = Some("Legacy".into());
        let vault = Vault::from_opened(db);

        let report1 = vault.save_file_with_report(&path, &pw, None).unwrap();
        assert_eq!(report1.upgraded_from.as_deref(), Some("KDBX 3.1"));
        let backup = report1
            .backup_path
            .expect("backup should be created on KDBX 3.x upgrade");
        assert!(backup.exists());
        assert_eq!(fs::read(&backup).unwrap(), original_bytes);

        let saved_bytes = fs::read(&path).unwrap();
        assert_eq!(
            DatabaseVersion::parse(&saved_bytes).unwrap(),
            DatabaseVersion::KDB4(1)
        );
        let reopened = Vault::open_file(&path, &pw, None).unwrap();
        assert_eq!(reopened.name(), "Legacy");

        let report2 = vault.save_file_with_report(&path, &pw, None).unwrap();
        assert_eq!(report2.upgraded_from, None);
        assert_eq!(report2.backup_path, None);
        assert_eq!(report2.sha256, sha256_hex(&fs::read(&path).unwrap()));
        let backup_dir = dir.path().join(".keepassz-backups");
        assert_eq!(fs::read_dir(&backup_dir).unwrap().count(), 1);
    }

    #[test]
    fn save_file_upgrades_kdbx40_silently_without_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v40.kdbx");
        let pw = SecretString::from("pw".to_string());

        let header40 = [
            0x03, 0xd9, 0xa2, 0x9a, 0x67, 0xfb, 0x4b, 0xb5, 0x00, 0x00, 0x04, 0x00,
        ];
        fs::write(&path, header40).unwrap();

        let mut db = Database::new();
        db.config.version = DatabaseVersion::KDB4(0);
        let vault = Vault::from_opened(db);

        let report = vault.save_file_with_report(&path, &pw, None).unwrap();
        assert_eq!(report.upgraded_from, None);
        assert_eq!(report.backup_path, None);
        assert!(!dir.path().join(".keepassz-backups").exists());
        let saved_bytes = fs::read(&path).unwrap();
        assert_eq!(
            DatabaseVersion::parse(&saved_bytes).unwrap(),
            DatabaseVersion::KDB4(1)
        );
    }

    #[test]
    fn otpauth_uri_without_digits_yields_six_digit_code() {
        let mut vault = Vault::new("Personal");
        let digits_of = |vault: &mut Vault, uri: &str| {
            let id = vault
                .add_entry(EntryDraft {
                    title: "Site".into(),
                    totp_uri: uri.into(),
                    ..Default::default()
                })
                .unwrap();
            let totp = vault
                .get_entry(id)
                .unwrap()
                .totp
                .expect("TOTP should parse");
            assert!(totp.code.chars().all(|c| c.is_ascii_digit()));
            totp.code.len()
        };
        let base = "otpauth://totp/GitHub:alex?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";
        assert_eq!(digits_of(&mut vault, base), 6);
        assert_eq!(
            digits_of(
                &mut vault,
                "otpauth://totp/X:a?secret=jbswy3dpehpk3pxp&algorithm=sha1"
            ),
            6
        );
        assert_eq!(digits_of(&mut vault, &format!("{base}&digits=8")), 8);
    }

    #[test]
    fn create_update_totp_trash_and_reopen_kdbx4() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.kdbx");
        let master = SecretString::from("correct-horse-battery-staple".to_string());

        let mut vault = Vault::new("Personal");
        let work_gid = vault.add_group("Work");

        let id = vault
            .add_entry(EntryDraft {
                title: "GitHub #1".into(),
                username: "yayugu".into(),
                password: "S3cur3!Password".into(),
                url: "https://github.com".into(),
                totp_uri: "JBSWY3DPEHPK3PXP".into(),
                notes: "OSS account".into(),
                custom_fields: vec![
                    CustomField {
                        name: "Recovery Email".into(),
                        value: "backup@example.com".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "PIN".into(),
                        value: "9482".into(),
                        protected: true,
                    },
                ],
                tags: vec!["dev".into()],
                favorite: true,
                group_id: Some(work_gid),
                ..Default::default()
            })
            .unwrap();

        assert_eq!(vault.active_count(), 1);
        assert_eq!(vault.favorites_count(), 1);
        assert_eq!(vault.groups().len(), 1);
        assert_eq!(vault.groups()[0].count, 1);
        assert_eq!(vault.search_entries("backup@example.com").len(), 1);
        assert!(vault.get_entry(id).unwrap().totp.is_some());

        vault
            .update_entry(
                id,
                EntryDraft {
                    title: "GitHub Main".into(),
                    username: "yayugu".into(),
                    password: "New!Stronger!Password2026".into(),
                    url: "https://github.com".into(),
                    totp_uri: "JBSWY3DPEHPK3PXP".into(),
                    notes: "Updated".into(),
                    custom_fields: vec![
                        CustomField {
                            name: "Cardholder".into(),
                            value: "TARO YAMADA".into(),
                            protected: false,
                        },
                        CustomField {
                            name: "Security Code".into(),
                            value: "742".into(),
                            protected: true,
                        },
                    ],
                    tags: vec!["dev".into(), "oss".into()],
                    favorite: true,
                    group_id: Some(work_gid),
                    ..Default::default()
                },
            )
            .unwrap();

        let detail = vault.get_entry(id).unwrap();
        assert_eq!(detail.title, "GitHub Main");
        assert_eq!(detail.password.expose_secret(), "New!Stronger!Password2026");
        assert_eq!(detail.custom_fields.len(), 2);
        assert_eq!(detail.custom_fields[0].name, "Cardholder");
        assert!(!detail.custom_fields[0].protected);
        assert_eq!(detail.custom_fields[1].name, "Security Code");
        assert!(detail.custom_fields[1].protected);
        let totp = detail.totp.expect("TOTP should compute from base32 secret");
        assert_eq!(totp.code.len(), 6);
        assert_eq!(totp.formatted.len(), 7);

        vault.save_file(&path, &master, None).unwrap();
        let mut reopened = Vault::open_file(&path, &master, None).unwrap();
        assert_eq!(reopened.name(), "Personal");
        assert_eq!(reopened.active_count(), 1);
        assert_eq!(reopened.tags().len(), 2);
        let reopened_detail = reopened.get_entry(id).unwrap();
        assert_eq!(reopened_detail.custom_fields.len(), 2);
        assert_eq!(reopened_detail.custom_fields[1].value, "742");
        assert!(reopened_detail.custom_fields[1].protected);

        reopened.archive_entry(id).unwrap();
        assert_eq!(reopened.active_count(), 0);
        assert_eq!(reopened.archive_count(), 1);
        assert!(reopened.search_entries("GitHub").is_empty());
        assert_eq!(
            reopened
                .list_entries(&SidebarFilter::Archive, "GitHub", SortField::Title)
                .len(),
            1
        );
        assert!(reopened.get_entry(id).unwrap().in_archive);
        reopened.save_file(&path, &master, None).unwrap();
        let mut reopened = Vault::open_file(&path, &master, None).unwrap();
        assert_eq!(reopened.archive_count(), 1);
        assert_eq!(reopened.active_count(), 0);
        let archive_gid = reopened.archive_group_id().expect("Archive group exists");
        let archive_grp = reopened.db.group(archive_gid).unwrap();
        assert_eq!(archive_grp.enable_searching, Some(false));
        assert_eq!(archive_grp.enable_autotype, Some(false));

        reopened.unarchive_entry(id).unwrap();
        assert_eq!(reopened.archive_count(), 0);
        assert_eq!(reopened.active_count(), 1);
        let restored = reopened.get_entry(id).unwrap();
        assert!(!restored.in_archive);
        assert_eq!(restored.group_name, "Work");

        reopened.move_to_trash(id).unwrap();
        assert_eq!(reopened.active_count(), 0);
        assert_eq!(reopened.trash_count(), 1);
        assert!(reopened.get_entry(id).unwrap().in_trash);

        reopened.restore_from_trash(id).unwrap();
        assert_eq!(reopened.active_count(), 1);
        assert_eq!(reopened.trash_count(), 0);

        reopened.move_to_trash(id).unwrap();
        reopened.empty_trash();
        assert_eq!(reopened.trash_count(), 0);
        assert!(reopened.is_empty());

        if let Ok(mut child) = Command::new("keepassxc-cli")
            .args(["ls", "-q", "-R", path.to_str().unwrap()])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                writeln!(stdin, "{}", master.expose_secret()).unwrap();
            }
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "keepassxc-cli failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                stdout.contains("GitHub Main"),
                "expected GitHub Main in keepassxc-cli output, got: {stdout}"
            );
        }
    }

    #[test]
    fn usage_tracking_sorting_and_conflict_free_merge() {
        let mut vault = Vault::new("UsageTest");
        let a = vault
            .add_entry(EntryDraft {
                title: "Alpha".into(),
                ..Default::default()
            })
            .unwrap();
        let b = vault
            .add_entry(EntryDraft {
                title: "Beta".into(),
                ..Default::default()
            })
            .unwrap();
        let c = vault
            .add_entry(EntryDraft {
                title: "Gamma".into(),
                ..Default::default()
            })
            .unwrap();

        let mod_before = vault.get_entry(b).unwrap().last_modified;
        assert!(vault.record_entry_usage(b));
        assert!(vault.record_entry_usage(b));
        assert!(vault.record_entry_usage(c));
        assert_eq!(
            vault.get_entry(b).unwrap().last_modified,
            mod_before,
            "record_entry_usage must not alter last_modification"
        );

        let freq = vault.list_entries(&SidebarFilter::All, "", SortField::FrequentlyUsed);
        let titles: Vec<&str> = freq.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["Beta", "Gamma", "Alpha"]);
        assert_eq!(freq[0].usage_count, 2);
        assert_eq!(freq[1].usage_count, 1);
        assert_eq!(freq[2].usage_count, 0);

        let master = SecretString::from("usage-pw".to_string());
        let bytes = vault.save_bytes(&master, None).unwrap();
        let mut remote = Vault::open_bytes(&bytes, &master, None).unwrap();

        for _ in 0..3 {
            vault.record_entry_usage(a);
        }
        for _ in 0..4 {
            remote.record_entry_usage(b);
        }

        let events = vault.merge_from(&remote).unwrap();
        assert_eq!(
            events, 0,
            "usage-only divergence must not trigger merge conflict events"
        );
        let merged = vault.list_entries(&SidebarFilter::All, "", SortField::FrequentlyUsed);
        let counts: Vec<(&str, usize)> = merged
            .iter()
            .map(|e| (e.title.as_str(), e.usage_count))
            .collect();
        assert_eq!(counts, vec![("Beta", 6), ("Alpha", 3), ("Gamma", 1)]);
    }

    #[test]
    fn detail_exposes_deduplicated_kdbx_history_timestamps() {
        let mut vault = Vault::new("History Vault");
        let id = vault
            .add_entry(EntryDraft {
                title: "Bank".into(),
                username: "alice".into(),
                password: "v1".into(),
                ..Default::default()
            })
            .unwrap();

        let t0 = chrono::NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap();
        let t1 = chrono::NaiveDate::from_ymd_opt(2026, 2, 1)
            .unwrap()
            .and_hms_opt(11, 0, 0)
            .unwrap();
        let t2 = chrono::NaiveDate::from_ymd_opt(2026, 3, 1)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let t3 = chrono::NaiveDate::from_ymd_opt(2026, 4, 1)
            .unwrap()
            .and_hms_opt(13, 0, 0)
            .unwrap();

        {
            let mut e = vault.db.entry_mut(id.into()).unwrap();
            e.times.creation = Some(t0);
            e.times.last_modification = Some(t0);
        }
        vault
            .update_entry(
                id,
                EntryDraft {
                    title: "Bank".into(),
                    username: "alice".into(),
                    password: "v2".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        {
            let mut e = vault.db.entry_mut(id.into()).unwrap();
            e.times.last_modification = Some(t1);
        }
        vault
            .update_entry(
                id,
                EntryDraft {
                    title: "Bank".into(),
                    username: "alice".into(),
                    password: "v3".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        {
            let mut e = vault.db.entry_mut(id.into()).unwrap();
            e.times.last_modification = Some(t2);
        }
        vault
            .update_entry(
                id,
                EntryDraft {
                    title: "Bank".into(),
                    username: "alice".into(),
                    password: "v4".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        {
            let mut e = vault.db.entry_mut(id.into()).unwrap();
            e.times.last_modification = Some(t3);
        }

        let detail = vault.get_entry(id).unwrap();
        assert_eq!(detail.created, Some(t0));
        assert_eq!(detail.last_modified, Some(t3));
        assert_eq!(detail.history_timestamps, vec![t2, t1]);
    }

    #[test]
    fn entry_icon_custom_and_builtin_kdbx4_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("icons.kdbx");
        let pw = SecretString::from("pw123".to_string());

        let mut vault = Vault::new("Icons");
        let fake_png = vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4];

        let id_auto = vault
            .add_entry(EntryDraft {
                title: "GitHub".into(),
                url: "https://github.com/yayugu".into(),
                username: "yayugu".into(),
                password: "secret".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(vault.custom_icon_count(), 0);
        assert_eq!(
            vault.get_entry(id_auto).unwrap().icon,
            EntryIcon::BuiltIn("github".into())
        );

        let id_custom_a = vault
            .add_entry(EntryDraft {
                title: "Custom A".into(),
                icon_choice: EntryIconChoice::CustomPng(fake_png.clone()),
                ..Default::default()
            })
            .unwrap();
        let id_custom_b = vault
            .add_entry(EntryDraft {
                title: "Custom B".into(),
                icon_choice: EntryIconChoice::CustomPng(fake_png.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(vault.custom_icon_count(), 1);
        let cid_a = vault
            .get_entry(id_custom_a)
            .unwrap()
            .custom_icon_id
            .unwrap();
        let cid_b = vault
            .get_entry(id_custom_b)
            .unwrap()
            .custom_icon_id
            .unwrap();
        assert_eq!(cid_a, cid_b);

        let builtin_png = vec![0x89, b'P', b'N', b'G', 9, 9, 9, 9];
        let id_manual_builtin = vault
            .add_entry(EntryDraft {
                title: "Office Wi-Fi".into(),
                icon_choice: EntryIconChoice::BuiltIn {
                    id: "wifi".into(),
                    kdbx_png: Some(builtin_png.clone()),
                },
                ..Default::default()
            })
            .unwrap();
        assert_eq!(vault.custom_icon_count(), 2);

        vault.save_file(&path, &pw, None).unwrap();
        let mut reopened = Vault::open_file(&path, &pw, None).unwrap();
        assert_eq!(reopened.custom_icon_count(), 2);

        let d_custom = reopened.get_entry(id_custom_a).unwrap();
        assert_eq!(d_custom.icon, EntryIcon::Custom(cid_a));
        assert_eq!(reopened.custom_icon_bytes(cid_a), Some(fake_png));

        let d_manual = reopened.get_entry(id_manual_builtin).unwrap();
        assert_eq!(d_manual.icon, EntryIcon::BuiltIn("wifi".into()));
        assert_eq!(d_manual.explicit_builtin_icon.as_deref(), Some("wifi"));
        assert!(d_manual.custom_icon_id.is_some());

        reopened
            .update_entry(
                id_custom_a,
                EntryDraft {
                    title: "Custom A Renamed".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            reopened.get_entry(id_custom_a).unwrap().icon,
            EntryIcon::Custom(cid_a)
        );

        reopened
            .update_entry(
                id_manual_builtin,
                EntryDraft {
                    title: "Office Wi-Fi".into(),
                    icon_choice: EntryIconChoice::Automatic,
                    ..Default::default()
                },
            )
            .unwrap();
        let d_reset = reopened.get_entry(id_manual_builtin).unwrap();
        assert!(!d_reset.has_manual_icon());
        assert_eq!(d_reset.icon, EntryIcon::BuiltIn("wifi".into()));
    }

    #[test]
    fn rename_vault_persists_name_and_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rename.kdbx");
        let pw = SecretString::from("pw-123".to_string());

        let mut vault = Vault::new("Personal");
        assert!(!vault.set_name("   "));
        assert!(!vault.set_name("Personal"));
        assert!(vault.db.meta.database_name_changed.is_none());

        assert!(vault.set_name("  Work Vault  "));
        assert_eq!(vault.name(), "Work Vault");
        assert!(vault.db.meta.database_name_changed.is_some());

        vault.save_file(&path, &pw, None).unwrap();
        let reopened = Vault::open_file(&path, &pw, None).unwrap();
        assert_eq!(reopened.name(), "Work Vault");
        assert!(reopened.db.meta.database_name_changed.is_some());
    }

    #[test]
    fn new_password_save_reencrypts_master_password_and_backs_up_previous() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("creds.kdbx");
        let old_pw = SecretString::from("old-secret".to_string());
        let new_pw = SecretString::from("new-secret-!@#".to_string());

        let mut vault = Vault::new("Main");
        vault
            .add_entry(EntryDraft {
                title: "GitHub".into(),
                username: "octocat".into(),
                password: "ghp_secret".into(),
                ..Default::default()
            })
            .unwrap();
        let saved = vault.save_file_with_report(&path, &old_pw, None).unwrap();

        vault.mark_master_key_changed();
        let report = vault
            .save_file_merging_with_new_password(&path, &old_pw, &new_pw, None, Some(&saved.sha256))
            .unwrap();
        assert_eq!(report.merged_external, None);
        let backup = report
            .backup_path
            .expect("backup should be created before replacing vault");
        assert!(backup.exists());

        assert!(Vault::open_file(&path, &old_pw, None).is_err());
        let reopened = Vault::open_file(&path, &new_pw, None).unwrap();
        assert_eq!(reopened.len(), 1);
        assert!(reopened.db.meta.master_key_changed.is_some());

        let from_backup = Vault::open_file(&backup, &old_pw, None).unwrap();
        assert_eq!(from_backup.len(), 1);
    }

    #[test]
    fn custom_fields_preserve_explicit_order_and_rank_credit_cards_semantically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.kdbx");
        let pw = SecretString::from("order-pw".to_string());

        let mut vault = Vault::new("OrderTest");

        let imported_id = {
            let mut root = vault.db.root_mut();
            let mut e = root.add_entry();
            e.set_unprotected(fields::TITLE, "Imported Card");
            e.set_protected("CVV", "412");
            e.set_unprotected("Expiration", "08/29");
            e.set_unprotected("Brand", "VISA");
            e.set_protected("Card Number", "4532-1111-2222-3333");
            e.set_unprotected("Cardholder", "TARO YAMADA");
            e.set_protected("PIN", "1234");
            e.set_unprotected("Issuing Bank", "SMBC");
            e.id().uuid()
        };

        let imported = vault.get_entry(imported_id).unwrap();
        let names: Vec<&str> = imported
            .custom_fields
            .iter()
            .map(|f| f.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "Cardholder",
                "Brand",
                "Card Number",
                "Expiration",
                "CVV",
                "PIN",
                "Issuing Bank",
            ]
        );
        let summaries = vault.list_entries(&SidebarFilter::All, "", SortField::Title);
        assert_eq!(summaries[0].subtitle, "**** 3333");

        let custom_id = vault
            .add_entry(EntryDraft {
                title: "Custom Order".into(),
                custom_fields: vec![
                    CustomField {
                        name: "Zebra".into(),
                        value: "1".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "Alpha".into(),
                        value: "2".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "CVV".into(),
                        value: "999".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            })
            .unwrap();

        vault.save_file(&path, &pw, None).unwrap();
        let mut reopened = Vault::open_file(&path, &pw, None).unwrap();
        let custom_names: Vec<String> = reopened
            .get_entry(custom_id)
            .unwrap()
            .custom_fields
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(custom_names, vec!["Zebra", "Alpha", "CVV"]);

        {
            let mut e = reopened.db.entry_mut(custom_id.into()).unwrap();
            e.set_unprotected("Extra 10", "ten");
            e.set_unprotected("Extra 2", "two");
        }
        let with_extra: Vec<String> = reopened
            .get_entry(custom_id)
            .unwrap()
            .custom_fields
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(
            with_extra,
            vec!["Zebra", "Alpha", "CVV", "Extra 2", "Extra 10"]
        );

        let mut qa = vec![
            CustomField {
                name: "Security Answer 2".into(),
                value: "Tokyo".into(),
                protected: true,
            },
            CustomField {
                name: "Security Question 10".into(),
                value: "Q10".into(),
                protected: false,
            },
            CustomField {
                name: "Security Question 1".into(),
                value: "Pet?".into(),
                protected: false,
            },
            CustomField {
                name: "Security Answer 1".into(),
                value: "Pochi".into(),
                protected: true,
            },
            CustomField {
                name: "Security Question 2".into(),
                value: "City?".into(),
                protected: false,
            },
            CustomField {
                name: "Security Answer 10".into(),
                value: "A10".into(),
                protected: true,
            },
        ];
        sort_custom_fields(&mut qa, None);
        let qa_names: Vec<&str> = qa.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            qa_names,
            vec![
                "Security Question 1",
                "Security Answer 1",
                "Security Question 2",
                "Security Answer 2",
                "Security Question 10",
                "Security Answer 10",
            ]
        );
    }

    #[test]
    fn attachments_crud_kdbx4_roundtrip_merge_and_keepassxc_interop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("attachments.kdbx");
        let pw = SecretString::from("att-secret".to_string());

        let mut vault = Vault::new("Attachments");
        let id = vault
            .add_entry(EntryDraft {
                title: "SSH Server".into(),
                username: "root".into(),
                attachments: Some(vec![
                    DraftAttachment::New {
                        name: "recovery.txt".into(),
                        data: b"code-1\ncode-2\n".to_vec(),
                        protected: true,
                    },
                    DraftAttachment::New {
                        name: "recovery.txt".into(),
                        data: b"second copy".to_vec(),
                        protected: true,
                    },
                ]),
                ..Default::default()
            })
            .unwrap();

        let detail = vault.get_entry(id).unwrap();
        assert_eq!(detail.attachments.len(), 2);
        assert_eq!(detail.attachments[0].name, "recovery (2).txt");
        assert_eq!(detail.attachments[1].name, "recovery.txt");
        assert!(detail.attachments[1].protected);
        assert_eq!(
            vault.get_attachment_data(id, "recovery.txt").unwrap(),
            b"code-1\ncode-2\n"
        );
        assert_eq!(
            vault.get_attachment_data(id, "recovery (2).txt").unwrap(),
            b"second copy"
        );
        let found = vault.search_entries("recovery");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].attachment_count, 2);

        vault.save_file(&path, &pw, None).unwrap();
        let mut reopened = Vault::open_file(&path, &pw, None).unwrap();
        assert_eq!(reopened.attachment_pool_count(), 2);
        assert_eq!(
            reopened.get_attachment_data(id, "recovery.txt").unwrap(),
            b"code-1\ncode-2\n"
        );

        reopened
            .update_entry(
                id,
                EntryDraft {
                    title: "SSH Server Prod".into(),
                    username: "root".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(reopened.get_entry(id).unwrap().attachments.len(), 2);

        reopened
            .update_entry(
                id,
                EntryDraft {
                    title: "SSH Server Prod".into(),
                    username: "root".into(),
                    attachments: Some(vec![
                        DraftAttachment::Existing {
                            original_name: "recovery.txt".into(),
                            name: "backup-codes.txt".into(),
                        },
                        DraftAttachment::New {
                            name: "key.bin".into(),
                            data: vec![0, 1, 2, 255, 254],
                            protected: true,
                        },
                    ]),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(reopened.attachment_pool_count(), 2);
        assert_eq!(
            reopened
                .get_attachment_data(id, "backup-codes.txt")
                .unwrap(),
            b"code-1\ncode-2\n"
        );
        assert_eq!(
            reopened.get_attachment_data(id, "key.bin").unwrap(),
            vec![0, 1, 2, 255, 254]
        );
        assert!(
            reopened
                .get_attachment_data(id, "recovery (2).txt")
                .is_err()
        );

        reopened.save_file(&path, &pw, None).unwrap();
        let reopened2 = Vault::open_file(&path, &pw, None).unwrap();
        assert_eq!(reopened2.attachment_pool_count(), 2);
        assert_eq!(
            reopened2
                .get_attachment_data(id, "backup-codes.txt")
                .unwrap(),
            b"code-1\ncode-2\n"
        );

        let mut replica_a = Vault::open_file(&path, &pw, None).unwrap();
        let mut replica_b = Vault::open_file(&path, &pw, None).unwrap();
        let new_id = replica_b
            .add_entry(EntryDraft {
                title: "Passport".into(),
                attachments: Some(vec![DraftAttachment::New {
                    name: "scan.png".into(),
                    data: vec![0x89, b'P', b'N', b'G', 42],
                    protected: true,
                }]),
                ..Default::default()
            })
            .unwrap();
        replica_a.merge_from(&replica_b).unwrap();
        assert_eq!(
            replica_a.get_attachment_data(new_id, "scan.png").unwrap(),
            vec![0x89, b'P', b'N', b'G', 42]
        );
        assert_eq!(
            replica_a
                .get_attachment_data(id, "backup-codes.txt")
                .unwrap(),
            b"code-1\ncode-2\n"
        );

        let exported = dir.path().join("exported.txt");
        if let Ok(mut child) = Command::new("keepassxc-cli")
            .args([
                "attachment-export",
                "-q",
                path.to_str().unwrap(),
                "SSH Server Prod",
                "backup-codes.txt",
                exported.to_str().unwrap(),
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                writeln!(stdin, "{}", pw.expose_secret()).unwrap();
            }
            let output = child.wait_with_output().unwrap();
            assert!(
                output.status.success(),
                "keepassxc-cli attachment-export failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(fs::read(&exported).unwrap(), b"code-1\ncode-2\n");
        }
    }

    #[test]
    fn group_rename_and_safe_delete_preserve_entries() {
        let mut vault = Vault::new("Test");
        let gid = vault.add_group("OldName");
        let eid = vault
            .add_entry(EntryDraft {
                title: "Item in group".into(),
                group_id: Some(gid),
                ..Default::default()
            })
            .unwrap();

        assert!(vault.rename_group(gid, "   ").is_err());
        assert!(vault.rename_group(vault.root_group_id(), "Hack").is_err());

        vault.rename_group(gid, "  NewName  ").unwrap();
        assert_eq!(vault.groups()[0].name, "NewName");

        let moved = vault.delete_group(gid, true).unwrap();
        assert_eq!(moved, 1);
        assert!(vault.groups().is_empty());
        assert_eq!(vault.active_count(), 1);
        assert_eq!(
            vault.get_entry(eid).unwrap().group_id,
            vault.root_group_id()
        );

        let gid2 = vault.add_group("Disposable");
        let eid2 = vault
            .add_entry(EntryDraft {
                title: "Trash me".into(),
                group_id: Some(gid2),
                ..Default::default()
            })
            .unwrap();
        let moved2 = vault.delete_group(gid2, false).unwrap();
        assert_eq!(moved2, 1);
        assert!(vault.get_entry(eid2).unwrap().in_trash);
        assert_eq!(vault.trash_count(), 1);
    }

    #[test]
    fn tag_rename_merge_and_delete() {
        let mut vault = Vault::new("TagTest");
        let e1 = vault
            .add_entry(EntryDraft {
                title: "A".into(),
                tags: vec!["work".into(), "aws".into()],
                ..Default::default()
            })
            .unwrap();
        let e2 = vault
            .add_entry(EntryDraft {
                title: "B".into(),
                tags: vec!["Work".into(), "finance".into()],
                ..Default::default()
            })
            .unwrap();

        assert!(vault.rename_tag("Favorite", "Star").is_err());
        assert!(vault.rename_tag("work", "Passkey").is_err());
        assert!(vault.delete_tag("Passkey").is_err());

        let updated = vault.rename_tag("work", "finance").unwrap();
        assert_eq!(updated, 2);
        assert_eq!(vault.get_entry(e1).unwrap().tags, vec!["aws", "finance"]);
        assert_eq!(vault.get_entry(e2).unwrap().tags, vec!["finance"]);

        let removed = vault.delete_tag("finance").unwrap();
        assert_eq!(removed, 2);
        assert_eq!(vault.get_entry(e1).unwrap().tags, vec!["aws"]);
        assert!(vault.get_entry(e2).unwrap().tags.is_empty());
    }

    #[test]
    fn auto_categories_and_others_sidebar_filters() {
        let mut vault = Vault::new("CatTest");
        let login_id = vault
            .add_entry(EntryDraft {
                title: "GitHub".into(),
                url: "https://github.com".into(),
                username: "octocat".into(),
                password: "secret".into(),
                totp_uri: "JBSWY3DPEHPK3PXP".into(),
                tags: vec!["dev".into()],
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "Personal Visa".into(),
                custom_fields: vec![CustomField {
                    name: "Card Number".into(),
                    value: "4532-1111-2222-3333".into(),
                    protected: true,
                }],
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "Recovery Note".into(),
                notes: "Keep safe".into(),
                attachments: Some(vec![DraftAttachment::New {
                    name: "codes.txt".into(),
                    data: b"1234".to_vec(),
                    protected: true,
                }]),
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "Disk Encryption Key".into(),
                password: "super-long-passphrase".into(),
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "Home Wi-Fi".into(),
                password: "wifi-password".into(),
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "Prod DB".into(),
                url: "postgres://10.0.0.5:5432".into(),
                username: "pg".into(),
                password: "pw".into(),
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "Main Checking".into(),
                custom_fields: vec![
                    CustomField {
                        name: "Bank Name".into(),
                        value: "SMBC".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "Account Number".into(),
                        value: "1234567".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "JetBrains".into(),
                url: "https://jetbrains.com".into(),
                custom_fields: vec![CustomField {
                    name: "License Key".into(),
                    value: "XXXX-YYYY-ZZZZ".into(),
                    protected: true,
                }],
                ..Default::default()
            })
            .unwrap();
        vault
            .add_entry(EntryDraft {
                title: "Passport".into(),
                custom_fields: vec![CustomField {
                    name: "Passport Number".into(),
                    value: "TZ1234567".into(),
                    protected: true,
                }],
                ..Default::default()
            })
            .unwrap();

        let pk = crate::passkey::StoredPasskey {
            rp_id: "github.com".into(),
            username: "octocat".into(),
            credential_id: "cred-123".into(),
            user_handle: "uh-1".into(),
            private_key_pem: "-----BEGIN PRIVATE KEY-----\nfake\n-----END PRIVATE KEY-----".into(),
            backup_eligible: true,
            backup_state: true,
        };
        vault
            .store_passkey(
                &crate::passkey::PasskeyTarget::Existing(login_id),
                &pk,
                "GitHub",
                "https://github.com",
                None,
            )
            .unwrap();

        let snap = vault.sidebar_snapshot();
        assert_eq!(snap.active_count, 9);
        assert_eq!(snap.passkeys_count, 1);
        assert_eq!(snap.totp_count, 1);
        assert_eq!(snap.attachments_count, 1);
        assert_eq!(snap.categories.len(), 9);
        for cat in EntryCategory::ALL {
            assert_eq!(
                vault
                    .list_entries(&SidebarFilter::Category(cat), "", SortField::Title)
                    .len(),
                1,
                "expected exactly 1 entry in category {cat:?}"
            );
        }

        assert_eq!(
            vault
                .list_entries(&SidebarFilter::Passkeys, "", SortField::Title)
                .len(),
            1
        );
        assert_eq!(
            vault
                .list_entries(&SidebarFilter::Totp, "", SortField::Title)
                .len(),
            1
        );
        assert_eq!(
            vault
                .list_entries(&SidebarFilter::Attachments, "", SortField::Title)
                .len(),
            1
        );

        assert_eq!(snap.tags.len(), 1);
        assert_eq!(snap.tags[0].name, "dev");
        let detail = vault.get_entry(login_id).unwrap();
        assert_eq!(detail.tags, vec!["dev"]);

        vault
            .update_entry(
                login_id,
                EntryDraft {
                    title: "GitHub Updated".into(),
                    url: "https://github.com".into(),
                    username: "octocat".into(),
                    password: "secret".into(),
                    totp_uri: detail.totp_uri,
                    tags: vec!["dev".into()],
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            vault
                .db
                .entry(login_id.into())
                .unwrap()
                .tags
                .iter()
                .any(|t| t == PASSKEY_TAG)
        );
        assert_eq!(vault.sidebar_snapshot().passkeys_count, 1);
        assert_eq!(vault.sidebar_snapshot().tags.len(), 1);
    }

    #[test]
    fn drag_and_drop_helpers_are_idempotent_and_clean() {
        let mut vault = Vault::new("DndTest");
        let work_gid = vault.add_group("Work");
        let eid = vault
            .add_entry(EntryDraft {
                title: "GitHub".into(),
                ..Default::default()
            })
            .unwrap();

        assert!(vault.set_entry_favorite(eid, true).unwrap());
        assert!(!vault.set_entry_favorite(eid, true).unwrap());
        assert!(vault.get_entry(eid).unwrap().favorite);

        assert!(vault.move_entry_to_group(eid, work_gid).unwrap());
        assert!(!vault.move_entry_to_group(eid, work_gid).unwrap());
        assert_eq!(vault.get_entry(eid).unwrap().group_id, work_gid);

        vault.archive_entry(eid).unwrap();
        assert!(vault.get_entry(eid).unwrap().in_archive);
        assert!(vault.move_entry_to_group(eid, work_gid).unwrap());
        assert!(!vault.get_entry(eid).unwrap().in_archive);

        assert!(vault.add_tag_to_entry(eid, "dev").unwrap());
        assert!(!vault.add_tag_to_entry(eid, "DEV").unwrap());
        assert!(vault.add_tag_to_entry(eid, "Passkey").is_err());
        assert_eq!(vault.get_entry(eid).unwrap().tags, vec!["dev"]);

        assert!(vault.remove_tag_from_entry(eid, "DEV").unwrap());
        assert!(!vault.remove_tag_from_entry(eid, "dev").unwrap());
        assert!(vault.remove_tag_from_entry(eid, "Passkey").is_err());
        assert!(vault.get_entry(eid).unwrap().tags.is_empty());

        vault
            .update_entry(
                eid,
                EntryDraft {
                    title: "GitHub".into(),
                    group_id: Some(vault.root_group_id()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            vault.get_entry(eid).unwrap().group_id,
            vault.root_group_id()
        );
    }

    #[test]
    fn search_scope_matches_notes_passkey_and_selected_protected_identifiers() {
        let mut vault = Vault::new("SearchScope");

        vault
            .add_entry(EntryDraft {
                title: "Rakuten VISA".into(),
                custom_fields: vec![
                    CustomField {
                        name: "Cardholder".into(),
                        value: "YAYUGU TARO".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "Card Number".into(),
                        value: "4532-1111-2222-3333".into(),
                        protected: true,
                    },
                    CustomField {
                        name: "CVV".into(),
                        value: "749".into(),
                        protected: true,
                    },
                    CustomField {
                        name: "PIN".into(),
                        value: "8642".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            })
            .unwrap();

        vault
            .add_entry(EntryDraft {
                title: "SMBC Main".into(),
                custom_fields: vec![
                    CustomField {
                        name: "銀行名".into(),
                        value: "三井住友銀行".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "口座番号".into(),
                        value: "012-3456789".into(),
                        protected: true,
                    },
                    CustomField {
                        name: "IBAN".into(),
                        value: "DE89 3704 0044 0532 0130 00".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            })
            .unwrap();

        vault
            .add_entry(EntryDraft {
                title: "Sublime Text".into(),
                custom_fields: vec![
                    CustomField {
                        name: "License Key".into(),
                        value: "AB12-CD34-EF56-GH78".into(),
                        protected: true,
                    },
                    CustomField {
                        name: "Recovery Code".into(),
                        value: "ZZZZ-9999-SECRET".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            })
            .unwrap();

        let login_id = vault
            .add_entry(EntryDraft {
                title: "GitHub".into(),
                username: "octocat".into(),
                password: "SuperSecretPasswordXYZ".into(),
                url: "https://github.com".into(),
                notes: "Primary developer account.\nBackup SSH key stored on YubiKey.".into(),
                ..Default::default()
            })
            .unwrap();
        {
            let mut e = vault.db.entry_mut(login_id.into()).unwrap();
            e.set_unprotected(ATTR_USERNAME, "passkey-alice@example.com");
            e.set_unprotected(ATTR_RELYING_PARTY, "passkey.github.dev");
            e.set_protected(
                crate::passkey::ATTR_PRIVATE_KEY_PEM,
                "PRIVATE_KEY_MATERIAL_DO_NOT_SEARCH",
            );
        }

        vault
            .add_entry(EntryDraft {
                title: "Plain Note".into(),
                notes: "Just text".into(),
                ..Default::default()
            })
            .unwrap();

        assert_eq!(vault.search_entries("3333").len(), 1);
        assert_eq!(vault.search_entries("3333")[0].title, "Rakuten VISA");
        assert_eq!(vault.search_entries("1111").len(), 1);
        assert_eq!(vault.search_entries("45321111").len(), 1);
        assert_eq!(vault.search_entries("2222 3333").len(), 1);

        assert_eq!(vault.search_entries("3456789").len(), 1);
        assert_eq!(vault.search_entries("0123456789")[0].title, "SMBC Main");
        assert_eq!(vault.search_entries("de893704")[0].title, "SMBC Main");

        assert_eq!(vault.search_entries("cd34-ef56")[0].title, "Sublime Text");
        assert_eq!(vault.search_entries("ab12cd34")[0].title, "Sublime Text");

        assert_eq!(vault.search_entries("yubikey")[0].title, "GitHub");

        assert_eq!(vault.search_entries("passkey-alice")[0].title, "GitHub");
        assert_eq!(
            vault.search_entries("passkey.github.dev")[0].title,
            "GitHub"
        );

        assert!(vault.search_entries("749").is_empty(), "CVV must not match");
        assert!(
            vault.search_entries("8642").is_empty(),
            "PIN must not match"
        );
        assert!(
            vault.search_entries("SuperSecretPasswordXYZ").is_empty(),
            "Password must not match"
        );
        assert!(
            vault.search_entries("ZZZZ-9999-SECRET").is_empty(),
            "Generic protected recovery code must not match"
        );
        assert!(
            vault.search_entries("PRIVATE_KEY_MATERIAL").is_empty(),
            "Passkey private key must not match"
        );

        assert_eq!(vault.search_entries("-").len(), 4);
        assert!(vault.search_entries("---").is_empty());
    }

    #[test]
    fn subtitles_adapt_to_entry_category_and_fallbacks() {
        let mut vault = Vault::new("Subtitles");

        let card_id = vault
            .add_entry(EntryDraft {
                title: "My VISA".into(),
                url: "https://card.example.com".into(),
                custom_fields: vec![
                    CustomField {
                        name: "Cardholder".into(),
                        value: "YAYUGU TARO".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "Card Number".into(),
                        value: "4532 1111 2222 9876".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            })
            .unwrap();

        let note_id = vault
            .add_entry(EntryDraft {
                title: "Apartment Info".into(),
                notes: "\n  \n  Door code: 4412\nSecond line".into(),
                ..Default::default()
            })
            .unwrap();

        let pw_id = vault
            .add_entry(EntryDraft {
                title: "FileVault Key".into(),
                password: "ABCD-1234-EFGH".into(),
                notes: "MacBook Pro 14 recovery key".into(),
                ..Default::default()
            })
            .unwrap();

        let srv_id = vault
            .add_entry(EntryDraft {
                title: "Prod Bastion".into(),
                username: "root".into(),
                url: "ssh://10.0.1.50".into(),
                ..Default::default()
            })
            .unwrap();

        let db_id = vault
            .add_entry(EntryDraft {
                title: "Analytics DB".into(),
                url: "postgres://db.prod.internal:5432/app".into(),
                ..Default::default()
            })
            .unwrap();

        let wifi_id = vault
            .add_entry(EntryDraft {
                title: "Home Wi-Fi".into(),
                username: "admin".into(),
                url: "http://192.168.1.1".into(),
                custom_fields: vec![CustomField {
                    name: "SSID".into(),
                    value: "MyHome-5G".into(),
                    protected: false,
                }],
                ..Default::default()
            })
            .unwrap();

        let pk_id = vault
            .add_entry(EntryDraft {
                title: "Passkey Site".into(),
                ..Default::default()
            })
            .unwrap();
        {
            let mut e = vault.db.entry_mut(pk_id.into()).unwrap();
            e.set_unprotected(ATTR_USERNAME, "alice@passkey.example");
            e.set_unprotected(ATTR_RELYING_PARTY, "passkey.example");
            e.set_protected(crate::passkey::ATTR_CREDENTIAL_ID, "cred-1");
            e.set_protected(crate::passkey::ATTR_PRIVATE_KEY_PEM, "pem");
            e.set_protected(crate::passkey::ATTR_USER_HANDLE, "uh");
        }

        let url_only_id = vault
            .add_entry(EntryDraft {
                title: "Docs Portal".into(),
                url: "https://docs.keepassz.dev/".into(),
                password: "pw".into(),
                ..Default::default()
            })
            .unwrap();

        let bank_id = vault
            .add_entry(EntryDraft {
                title: "Main Bank".into(),
                custom_fields: vec![
                    CustomField {
                        name: "Bank Name".into(),
                        value: "SMBC".into(),
                        protected: false,
                    },
                    CustomField {
                        name: "Account Number".into(),
                        value: "1234567".into(),
                        protected: true,
                    },
                ],
                ..Default::default()
            })
            .unwrap();

        let by_id: std::collections::HashMap<Uuid, EntrySummary> = vault
            .list_entries(&SidebarFilter::All, "", SortField::Title)
            .into_iter()
            .map(|e| (e.id, e))
            .collect();

        assert_eq!(by_id[&card_id].subtitle, "**** 9876");
        assert_eq!(by_id[&note_id].subtitle, "Door code: 4412");
        assert_eq!(by_id[&pw_id].subtitle, "MacBook Pro 14 recovery key");
        assert_eq!(by_id[&srv_id].subtitle, "root@10.0.1.50");
        assert_eq!(by_id[&db_id].subtitle, "db.prod.internal:5432");
        assert_eq!(by_id[&wifi_id].subtitle, "MyHome-5G");
        assert_eq!(by_id[&pk_id].subtitle, "alice@passkey.example");
        assert_eq!(by_id[&url_only_id].subtitle, "docs.keepassz.dev");
        assert_eq!(by_id[&bank_id].subtitle, "SMBC");
    }

    #[test]
    fn explicit_entry_template_persists_through_kdbx4_and_overrides_heuristics() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("templates.kdbx");
        let pw = SecretString::from("test1234".to_string());
        let mut vault = Vault::new("Templates");

        let lic_id = vault
            .add_entry(EntryDraft {
                title: "Sublime Text".into(),
                url: "https://sublimetext.com".into(),
                template: Some(EntryTemplate::License),
                ..Default::default()
            })
            .unwrap();

        let card_id = vault
            .add_entry(EntryDraft {
                title: "Upcoming Card".into(),
                template: Some(EntryTemplate::CreditCard),
                ..Default::default()
            })
            .unwrap();

        let ssh_id = vault
            .add_entry(EntryDraft {
                title: "Bastion".into(),
                url: "ssh://bastion.example.com".into(),
                username: "ops".into(),
                template: Some(EntryTemplate::Login),
                ..Default::default()
            })
            .unwrap();

        let bank_login_id = vault
            .add_entry(EntryDraft {
                title: "SMBC Direct".into(),
                url: "https://direct3.smbc.co.jp/".into(),
                username: "1234567890".into(),
                password: "secret".into(),
                custom_fields: vec![CustomField {
                    name: "Account Number".into(),
                    value: "7654321".into(),
                    protected: true,
                }],
                ..Default::default()
            })
            .unwrap();

        let smbc_acct_id = vault
            .add_entry(EntryDraft {
                title: "SMBC Account".into(),
                url: "https://direct3.smbc.co.jp/".into(),
                template: Some(EntryTemplate::BankAccount),
                custom_fields: vec![CustomField {
                    name: "Bank Name".into(),
                    value: "SMBC".into(),
                    protected: false,
                }],
                ..Default::default()
            })
            .unwrap();

        vault.save_file(&path, &pw, None).unwrap();
        let reopened = Vault::open_file(&path, &pw, None).unwrap();

        let lic = reopened.get_entry(lic_id).unwrap();
        assert_eq!(lic.explicit_template, Some(EntryTemplate::License));
        assert_eq!(lic.template, EntryTemplate::License);
        assert_eq!(lic.icon, EntryIcon::BuiltIn("license".into()));

        let card = reopened.get_entry(card_id).unwrap();
        assert_eq!(card.explicit_template, Some(EntryTemplate::CreditCard));
        assert_eq!(card.icon, EntryIcon::BuiltIn("card".into()));

        let ssh = reopened.get_entry(ssh_id).unwrap();
        assert_eq!(ssh.explicit_template, Some(EntryTemplate::Login));
        assert_eq!(ssh.icon, EntryIcon::BuiltIn("server".into()));

        let bank_login = reopened.get_entry(bank_login_id).unwrap();
        assert_eq!(bank_login.explicit_template, None);
        assert_eq!(bank_login.template, EntryTemplate::Login);

        let smbc_acct = reopened.get_entry(smbc_acct_id).unwrap();
        assert_eq!(
            smbc_acct.explicit_template,
            Some(EntryTemplate::BankAccount)
        );
        assert_eq!(smbc_acct.icon, EntryIcon::BuiltIn("smbc-bank".into()));
    }

    #[test]
    fn additional_urls_round_trip_and_stay_out_of_custom_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("multi_url.kdbx");
        let pw = SecretString::from("test1234".to_string());

        let mut vault = Vault::new("Multi URL");
        let id = vault
            .add_entry(EntryDraft {
                title: "Amazon".into(),
                username: "alice@example.com".into(),
                password: "secret".into(),
                url: "https://amazon.co.jp".into(),
                additional_urls: vec![
                    "https://aws.amazon.com".into(),
                    "  ".into(),
                    "https://console.aws.amazon.com".into(),
                ],
                custom_fields: vec![CustomField {
                    name: "Account ID".into(),
                    value: "123456789012".into(),
                    protected: false,
                }],
                ..Default::default()
            })
            .unwrap();

        vault.save_file(&path, &pw, None).unwrap();
        let reopened = Vault::open_file(&path, &pw, None).unwrap();
        let detail = reopened.get_entry(id).unwrap();

        assert_eq!(detail.url, "https://amazon.co.jp");
        assert_eq!(
            detail.additional_urls,
            vec![
                "https://aws.amazon.com".to_string(),
                "https://console.aws.amazon.com".to_string()
            ]
        );
        assert_eq!(detail.custom_fields.len(), 1);
        assert_eq!(detail.custom_fields[0].name, "Account ID");

        assert_eq!(
            reopened
                .list_entries(&SidebarFilter::All, "aws.amazon.com", SortField::default())
                .len(),
            1
        );
        assert!(
            reopened
                .list_entries(&SidebarFilter::All, "kp2a_url", SortField::default())
                .is_empty()
        );

        let mut v2 = reopened;
        v2.update_entry(
            id,
            EntryDraft {
                title: "Amazon".into(),
                username: "alice@example.com".into(),
                password: "secret".into(),
                url: String::new(),
                additional_urls: vec![
                    "https://aws.amazon.com".into(),
                    "https://signin.aws.amazon.com".into(),
                ],
                ..Default::default()
            },
        )
        .unwrap();
        let promoted = v2.get_entry(id).unwrap();
        assert_eq!(promoted.url, "https://aws.amazon.com");
        assert_eq!(
            promoted.additional_urls,
            vec!["https://signin.aws.amazon.com".to_string()]
        );

        v2.browser_kpz_save_entry(
            Some(id),
            "",
            "alice@example.com",
            "new-secret",
            "",
            vec![],
            None,
            None,
            None,
        )
        .unwrap();
        let after_browser = v2.get_entry(id).unwrap();
        assert_eq!(after_browser.url, "https://aws.amazon.com");
        assert_eq!(
            after_browser.additional_urls,
            vec!["https://signin.aws.amazon.com".to_string()]
        );
    }
}
