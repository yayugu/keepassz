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
    ENTRY_ICON_CUSTOM_DATA_KEY, EntryIcon, EntryIconChoice, resolve_entry_icon,
};
use crate::error::{Result, VaultError};
use crate::passkey::is_passkey_field;

pub const FAVORITE_TAG: &str = "Favorite";
pub const ARCHIVE_GROUP_NAME: &str = "Archive";
const ARCHIVE_ROLE_KEY: &str = "keepassz.role";
const ARCHIVE_ROLE_VALUE: &str = "archive";
const ARCHIVED_FROM_KEY: &str = "keepassz.archived_from";

/// KeePassZ's KDF for new vaults and for vaults upgraded from KDBX 3.x / 4.0.
///
/// Argon2id, 32 MiB, 3 passes, 2 lanes:
/// - 32 MiB keeps iOS AutoFill (KeePassium/Strongbox, ~120 MB budget shared with the XML DOM)
///   working while still forcing a GPU/ASIC attacker to hold 32 MiB per guess.
/// - 3 passes keeps unlock well under a second on low-end phones (Snapdragon 680 class);
///   ~30–50 ms on an M1-class desktop.
/// - 2 lanes: up to ~1.7x faster on multi-core devices, ~5% slower when forced single-threaded.
pub fn default_kdf_config() -> KdfConfig {
    KdfConfig::Argon2id {
        iterations: 3,
        memory: 32 * 1024 * 1024,
        parallelism: 2,
        version: argon2::Version::Version13,
    }
}

/// Sidebar navigation filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarFilter {
    All,
    Favorites,
    Group(Uuid),
    Tag(String),
    Archive,
    Trash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortField {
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

    pub fn default_direction(self) -> SortDirection {
        match self {
            SortField::Title => SortDirection::Ascending,
            SortField::Created
            | SortField::Modified
            | SortField::FrequentlyUsed
            | SortField::RecentlyUsed => SortDirection::Descending,
        }
    }

    /// Direction choices in display order for the sort menu.
    pub fn direction_choices(self) -> [(SortDirection, &'static str); 2] {
        match self {
            SortField::Title => [
                (SortDirection::Ascending, "A to Z"),
                (SortDirection::Descending, "Z to A"),
            ],
            SortField::Created | SortField::Modified | SortField::RecentlyUsed => [
                (SortDirection::Descending, "Newest First"),
                (SortDirection::Ascending, "Oldest First"),
            ],
            SortField::FrequentlyUsed => [
                (SortDirection::Descending, "Most Used"),
                (SortDirection::Ascending, "Least Used"),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SortSpec {
    pub field: SortField,
    pub direction: SortDirection,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self::title_asc()
    }
}

impl SortSpec {
    pub const fn new(field: SortField, direction: SortDirection) -> Self {
        Self { field, direction }
    }

    pub const fn title_asc() -> Self {
        Self {
            field: SortField::Title,
            direction: SortDirection::Ascending,
        }
    }

    pub fn for_field(field: SortField) -> Self {
        Self {
            field,
            direction: field.default_direction(),
        }
    }

    pub fn direction_label(self) -> &'static str {
        let choices = self.field.direction_choices();
        if choices[0].0 == self.direction {
            choices[0].1
        } else {
            choices[1].1
        }
    }
}

/// Summary of a user-visible group (excluding Recycle Bin).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupSummary {
    pub id: Uuid,
    pub name: String,
    pub count: usize,
}

/// Summary of a tag across active entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagSummary {
    pub name: String,
    pub count: usize,
}

/// Precomputed sidebar statistics captured in a single traversal (fast even for 1,000+ entries).
#[derive(Debug, Clone, Default)]
pub struct SidebarSnapshot {
    pub active_count: usize,
    pub favorites_count: usize,
    pub archive_count: usize,
    pub trash_count: usize,
    pub groups: Vec<GroupSummary>,
    pub tags: Vec<TagSummary>,
}

/// User-defined custom KDBX string field (plain or memory-protected secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomField {
    pub name: String,
    pub value: String,
    pub protected: bool,
}

/// Lightweight summary of a vault entry for list views and search results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySummary {
    pub id: Uuid,
    pub title: String,
    pub username: String,
    pub url: String,
    /// Best secondary preview text for list rows (username -> url -> first plain custom field).
    pub subtitle: String,
    pub group_id: Uuid,
    pub group_name: String,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub in_archive: bool,
    pub in_trash: bool,
    pub has_totp: bool,
    pub icon: EntryIcon,
    pub created: Option<NaiveDateTime>,
    pub last_modified: Option<NaiveDateTime>,
    pub last_access: Option<NaiveDateTime>,
    pub usage_count: usize,
}

/// Editable fields for creating or updating an entry.
#[derive(Debug, Clone, Default)]
pub struct EntryDraft {
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: String,
    pub totp_uri: String,
    pub notes: String,
    pub custom_fields: Vec<CustomField>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub group_id: Option<Uuid>,
    pub icon_choice: EntryIconChoice,
}

/// Current TOTP code snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TotpSnapshot {
    pub code: String,
    pub formatted: String,
    pub remaining_secs: u64,
    pub period_secs: u64,
}

/// Full view of a single entry (password remains wrapped until explicitly exposed).
#[derive(Debug, Clone)]
pub struct EntryDetail {
    pub id: Uuid,
    pub title: String,
    pub username: String,
    pub password: SecretString,
    pub url: String,
    pub totp_uri: String,
    pub totp: Option<TotpSnapshot>,
    pub notes: String,
    pub custom_fields: Vec<CustomField>,
    pub tags: Vec<String>,
    pub favorite: bool,
    pub in_archive: bool,
    pub in_trash: bool,
    pub group_id: Uuid,
    pub group_name: String,
    pub icon: EntryIcon,
    /// Explicit built-in `EntryIcon` override stored in `custom_data["keepassz.icon"]`, if any.
    pub explicit_builtin_icon: Option<String>,
    /// KDBX4 `CustomIcon` UUID attached to this entry, if any.
    pub custom_icon_id: Option<Uuid>,
    pub created: Option<NaiveDateTime>,
    pub last_modified: Option<NaiveDateTime>,
    /// Intermediate historical modification timestamps (newest-first, deduplicated against
    /// `last_modified` and `created`), populated from KDBX entry history.
    pub history_timestamps: Vec<NaiveDateTime>,
    /// Passkey stored in this entry (KeePassXC `KPEX_PASSKEY_*` fields), if any.
    pub passkey: Option<PasskeySummary>,
}

impl EntryDetail {
    /// True when the entry has an explicit user-chosen icon (built-in override or KDBX4 custom icon).
    pub fn has_manual_icon(&self) -> bool {
        self.explicit_builtin_icon.is_some() || self.custom_icon_id.is_some()
    }
}

/// Display info for an entry's passkey (the private key never leaves the vault).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeySummary {
    pub rp_id: String,
    pub username: String,
}

/// Outcome of saving a vault to disk.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveReport {
    /// Original format label (e.g. `"KDBX 3.1"`) when this save upgraded an on-disk
    /// KDBX 3.x vault to KDBX 4.1.
    pub upgraded_from: Option<String>,
    /// Automatic backup created in `.keepassz-backups/` before upgrading, if any.
    pub backup_path: Option<PathBuf>,
}

/// In-memory unlocked KeePassZ vault backed by `keepass-rs`.
#[derive(Clone)]
pub struct Vault {
    pub(crate) db: Database,
}

impl Vault {
    /// Create a brand-new empty KDBX4 vault with Recycle Bin enabled.
    pub fn new(name: impl Into<String>) -> Self {
        let mut db = Database::new();
        db.config.kdf_config = default_kdf_config();
        db.meta.database_name = Some(name.into());
        db.meta.recyclebin_enabled = Some(true);
        Self { db }
    }

    /// Open an existing `.kdbx` file from disk using a master password (and optional keyfile).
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

    /// Open a `.kdbx` database directly from encrypted bytes in memory.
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

    /// `keepass-rs` only writes KDBX 4.1:
    /// - KDBX 4.0 (KeePassXC's default) is upgraded silently in memory on open.
    /// - KDBX 3.x is also upgraded in memory so saves and sync merges succeed; the first
    ///   `save_file*` call that overwrites an on-disk KDBX 3.x file backs it up first.
    /// - KeePass 1 (`.kdb`) and newer KDBX 4.2+ files are intentionally NOT auto-converted.
    /// - Upgraded files also switch to [`default_kdf_config`] unconditionally (legacy AES-KDF with
    ///   tens of millions of rounds unlocks slowly and is not memory-hard). Existing KDBX 4.1
    ///   files keep their KDF.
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
            DatabaseVersion::KDB4(minor) if minor > 1 => Err(VaultError::UnsupportedVersion(
                format!(
                    "KDBX 4.{minor} is newer than KDBX 4.1 and cannot be saved without data loss"
                ),
            )),
            ref other => Err(VaultError::UnsupportedVersion(format!(
                "unsupported database version for saving: {}",
                format_db_version(other)
            ))),
        }
    }

    /// Encrypt and serialize this vault into KDBX4 bytes in memory.
    pub fn save_bytes(
        &self,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<Vec<u8>> {
        self.ensure_writable_version()?;
        let key = build_database_key(password, keyfile)?;
        let mut buf = Vec::new();
        self.db.save(&mut buf, key)?;
        Ok(buf)
    }

    /// Perform an entry-level KDBX merge from another decrypted vault into `self`.
    /// Returns the number of merged events applied.
    pub fn merge_from(&mut self, other: &Vault) -> Result<usize> {
        let log = self
            .db
            .merge(&other.db)
            .map_err(|e| VaultError::Merge(e.to_string()))?;

        // `keepass-rs` ignores `usage_count` and `last_access` during entry merges.
        // Monotonically keep the higher usage count and latest access time without touching
        // `last_modification`, so usage updates never create merge conflicts or history noise.
        let mut other_ids = Vec::new();
        collect_entry_ids(other.db.root(), &mut other_ids);
        for id in other_ids {
            let Some(other_entry) = other.db.entry(id.into()) else {
                continue;
            };
            let other_usage = other_entry.times.usage_count;
            let other_access = other_entry.times.last_access;
            if let Some(mut dest_entry) = self.db.entry_mut(id.into()) {
                dest_entry.times.usage_count = match (dest_entry.times.usage_count, other_usage) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
                dest_entry.times.last_access = match (dest_entry.times.last_access, other_access) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    (a, b) => a.or(b),
                };
            }
        }

        Ok(log.events.len())
    }

    /// Increment an entry's standard KDBX4 `<UsageCount>` and update `<LastAccessTime>` without
    /// modifying `<LastModificationTime>` (so usage tracking never creates KDBX merge conflicts).
    pub fn record_entry_usage(&mut self, id: Uuid) -> bool {
        let Some(mut entry) = self.db.entry_mut(id.into()) else {
            return false;
        };
        let next = entry.times.usage_count.unwrap_or(0).saturating_add(1);
        entry.times.usage_count = Some(next);
        entry.times.last_access = Some(Times::now());
        true
    }

    /// Atomically save the vault to disk (write temp file in same directory -> sync -> rename).
    /// When overwriting an on-disk KDBX 3.x file for the first time, automatically creates a
    /// rotating backup in `.keepassz-backups/` before upgrading it to KDBX 4.1.
    pub fn save_file(
        &self,
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<()> {
        self.save_file_with_report(path, password, keyfile)
            .map(|_| ())
    }

    /// Like [`Vault::save_file`], returning details if this save upgraded an on-disk KDBX 3.x file.
    pub fn save_file_with_report(
        &self,
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<SaveReport> {
        self.save_file_inner(path.as_ref(), password, keyfile, false)
    }

    /// Atomically save the vault to disk, always copying the previous on-disk `.kdbx` into
    /// `.keepassz-backups/` first (used for sensitive operations like changing the master password).
    pub fn save_file_with_backup(
        &self,
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<SaveReport> {
        self.save_file_inner(path.as_ref(), password, keyfile, true)
    }

    fn save_file_inner(
        &self,
        path: &Path,
        password: &SecretString,
        keyfile: Option<&Path>,
        always_backup: bool,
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

        let key = build_database_key(password, keyfile)?;
        let written = (|| -> Result<SaveReport> {
            let mut tmp_file = File::create(&tmp_path)?;
            // Keep the vault's existing permissions (owner-only for new vaults) instead of the
            // umask default the fresh temp file gets.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mode = fs::metadata(path)
                    .map(|m| m.permissions().mode() & 0o7777)
                    .unwrap_or(0o600);
                tmp_file.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            #[cfg(not(unix))]
            if let Ok(meta) = fs::metadata(path) {
                tmp_file.set_permissions(meta.permissions())?;
            }
            self.db.save(&mut tmp_file, key)?;
            tmp_file.flush()?;
            tmp_file.sync_all()?;
            drop(tmp_file);

            // Back up the previous on-disk file when requested (e.g. master password change) or
            // once before upgrading an on-disk KDBX 3.x file to KDBX 4.1.
            let upgraded_from = on_disk_kdb3_version(path).map(|prev| format_db_version(&prev));
            let backup_path = if always_backup || upgraded_from.is_some() {
                crate::sync::engine::backup_file_io(path)?
            } else {
                None
            };
            let report = SaveReport {
                upgraded_from,
                backup_path,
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

    /// Rename the vault (`Meta/DatabaseName` + `DatabaseNameChanged`).
    /// Returns `false` if the trimmed name is empty or unchanged.
    pub fn set_name(&mut self, name: impl Into<String>) -> bool {
        let trimmed = name.into().trim().to_string();
        if trimmed.is_empty() || self.db.meta.database_name.as_deref() == Some(trimmed.as_str()) {
            return false;
        }
        self.db.meta.database_name = Some(trimmed);
        self.db.meta.database_name_changed = Some(Times::now());
        true
    }

    /// Record the current timestamp in KDBX4 `Meta/MasterKeyChanged`.
    pub fn mark_master_key_changed(&mut self) {
        self.db.meta.master_key_changed = Some(Times::now());
    }

    pub fn root_group_id(&self) -> Uuid {
        self.db.root().id().uuid()
    }

    pub(crate) fn recycle_bin_id(&self) -> Option<GroupId> {
        self.db.recycle_bin().map(|g| g.id())
    }

    /// Locate the KDBX4-interoperable Archive group (prefers explicit `keepassz.role=archive`,
    /// falling back to a top-level `"Archive"` group with `EnableSearching=false`).
    pub(crate) fn archive_group_id(&self) -> Option<GroupId> {
        let bin_id = self.recycle_bin_id();
        let mut fallback: Option<GroupId> = None;
        for sub in self.db.root().groups() {
            if Some(sub.id()) == bin_id {
                continue;
            }
            if custom_data_str(&sub.custom_data, ARCHIVE_ROLE_KEY).as_deref() == Some(ARCHIVE_ROLE_VALUE) {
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

    /// Add a top-level group under the root group.
    pub fn add_group(&mut self, name: impl Into<String>) -> Uuid {
        let mut root = self.db.root_mut();
        let mut group = root.add_group();
        group.name = name.into();
        group.id().uuid()
    }

    /// Add a new entry and return its UUID.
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
        apply_kdbx_custom_icon(&mut self.db, entry_uuid, &draft.icon_choice)?;
        Ok(entry_uuid)
    }

    /// Update an existing entry while recording its prior version in KDBX history.
    pub fn update_entry(&mut self, id: Uuid, draft: EntryDraft) -> Result<()> {
        let now = Times::now();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry.track_changes().edit(|e| {
            apply_draft_fields(e, &draft, now);
            e.times.last_modification = Some(now);
        });
        apply_kdbx_custom_icon(&mut self.db, id, &draft.icon_choice)?;
        if let Some(target_gid) = draft.group_id {
            let current_parent = self
                .db
                .entry(id.into())
                .map(|e| e.parent().id().uuid());
            if current_parent != Some(target_gid) {
                let mut entry = self
                    .db
                    .entry_mut(id.into())
                    .ok_or(VaultError::EntryNotFound(id))?;
                entry
                    .move_to(GroupId::from_uuid(target_gid))
                    .map_err(|e| VaultError::MoveEntry(e.to_string()))?;
            }
        }
        Ok(())
    }

    /// Retrieve raw image bytes (typically PNG) for a KDBX4 `CustomIcon` stored in the vault.
    pub fn custom_icon_bytes(&self, icon_uuid: Uuid) -> Option<Vec<u8>> {
        self.db
            .iter_all_custom_icons()
            .find(|ci| ci.id().uuid() == icon_uuid)
            .map(|ci| ci.data.clone())
    }

    /// Number of KDBX4 `CustomIcons` currently stored in `Meta/CustomIcons`.
    pub fn custom_icon_count(&self) -> usize {
        self.db.num_custom_icons()
    }

    /// Toggle whether an entry is marked as Favorite.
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

    /// Move an entry into the KDBX4-interoperable Archive group (`EnableSearching=false`,
    /// `EnableAutoType=false`), remembering its original group so `unarchive_entry` restores it.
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
        Ok(())
    }

    /// Restore an archived entry back to its original group (or root if that group no longer exists).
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
        Ok(())
    }

    /// Move an entry to the Recycle Bin (or delete permanently if already in Trash).
    pub fn move_to_trash(&mut self, id: Uuid) -> Result<()> {
        if self.is_entry_in_trash(id) {
            return self.delete_permanently(id);
        }
        let bin_id = self.ensure_recycle_bin();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry
            .move_to(bin_id)
            .map_err(|e| VaultError::MoveEntry(e.to_string()))?;
        Ok(())
    }

    /// Restore an entry from the Recycle Bin back to the root group.
    pub fn restore_from_trash(&mut self, id: Uuid) -> Result<()> {
        let root_id = self.db.root().id();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry
            .move_to(root_id)
            .map_err(|e| VaultError::MoveEntry(e.to_string()))?;
        Ok(())
    }

    /// Permanently delete an entry from the database.
    pub fn delete_permanently(&mut self, id: Uuid) -> Result<()> {
        let entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry.remove();
        Ok(())
    }

    /// Permanently delete all entries currently in the Recycle Bin.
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

    /// List all non-trash, non-archive subgroups under root with recursive entry counts.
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

    /// List all user tags across active (non-trash) entries, excluding the internal Favorite tag.
    pub fn tags(&self) -> Vec<TagSummary> {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for item in self.list_entries(&SidebarFilter::All, "", SortSpec::title_asc()) {
            for tag in item.tags {
                if !tag.eq_ignore_ascii_case(FAVORITE_TAG) {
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
        self.list_entries(&SidebarFilter::All, "", SortSpec::title_asc())
            .len()
    }

    pub fn favorites_count(&self) -> usize {
        self.list_entries(&SidebarFilter::Favorites, "", SortSpec::title_asc())
            .len()
    }

    pub fn archive_count(&self) -> usize {
        self.list_entries(&SidebarFilter::Archive, "", SortSpec::title_asc())
            .len()
    }

    pub fn trash_count(&self) -> usize {
        self.list_entries(&SidebarFilter::Trash, "", SortSpec::title_asc())
            .len()
    }

    /// Compute all sidebar counts, groups, and tags in one pass for smooth UI rendering.
    pub fn sidebar_snapshot(&self) -> SidebarSnapshot {
        let bin_id = self.recycle_bin_id();
        let archive_id = self.archive_group_id();
        let mut active_count = 0usize;
        let mut favorites_count = 0usize;
        let mut tag_counts: BTreeMap<String, usize> = BTreeMap::new();

        fn walk_active(
            group: GroupRef<'_>,
            bin_id: Option<GroupId>,
            archive_id: Option<GroupId>,
            active_count: &mut usize,
            favorites_count: &mut usize,
            tag_counts: &mut BTreeMap<String, usize>,
        ) {
            if Some(group.id()) == bin_id || Some(group.id()) == archive_id {
                return;
            }
            for entry in group.entries() {
                *active_count += 1;
                if has_favorite_tag(&entry.tags) {
                    *favorites_count += 1;
                }
                for tag in &entry.tags {
                    if !tag.eq_ignore_ascii_case(FAVORITE_TAG) {
                        *tag_counts.entry(tag.clone()).or_insert(0) += 1;
                    }
                }
            }
            for sub in group.groups() {
                walk_active(
                    sub,
                    bin_id,
                    archive_id,
                    active_count,
                    favorites_count,
                    tag_counts,
                );
            }
        }

        walk_active(
            self.db.root(),
            bin_id,
            archive_id,
            &mut active_count,
            &mut favorites_count,
            &mut tag_counts,
        );

        let archive_count = archive_id
            .and_then(|aid| self.db.group(aid))
            .map(|grp| count_entries_recursive(grp, bin_id, None))
            .unwrap_or(0);
        let trash_count = self
            .db
            .recycle_bin()
            .map(|bin| count_entries_recursive(bin, None, None))
            .unwrap_or(0);
        let groups = self.groups();
        let tags = tag_counts
            .into_iter()
            .map(|(name, count)| TagSummary { name, count })
            .collect();

        SidebarSnapshot {
            active_count,
            favorites_count,
            archive_count,
            trash_count,
            groups,
            tags,
        }
    }

    /// List entries matching the sidebar filter, search query, and sort spec.
    pub fn list_entries(
        &self,
        filter: &SidebarFilter,
        query: &str,
        sort: SortSpec,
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
            SidebarFilter::All | SidebarFilter::Favorites | SidebarFilter::Tag(_) => {
                collect_entries(
                    self.db.root(),
                    false,
                    false,
                    bin_id,
                    archive_id,
                    &q,
                    &mut out,
                );
                if matches!(filter, SidebarFilter::Favorites) {
                    out.retain(|e| e.favorite);
                } else if let SidebarFilter::Tag(tag) = filter {
                    out.retain(|e| e.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)));
                }
            }
        }

        let asc = sort.direction == SortDirection::Ascending;
        let cmp_title = |a: &EntrySummary, b: &EntrySummary| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        };

        out.sort_by(|a, b| match sort.field {
            SortField::Title => {
                let ord = cmp_title(a, b);
                if asc { ord } else { ord.reverse() }
            }
            SortField::Created => {
                let ord = a.created.cmp(&b.created);
                let ord = if asc { ord } else { ord.reverse() };
                ord.then_with(|| cmp_title(a, b))
            }
            SortField::Modified => {
                let ord = a.last_modified.cmp(&b.last_modified);
                let ord = if asc { ord } else { ord.reverse() };
                ord.then_with(|| cmp_title(a, b))
            }
            SortField::FrequentlyUsed => {
                let ord = a.usage_count.cmp(&b.usage_count);
                let ord = if asc { ord } else { ord.reverse() };
                ord.then_with(|| b.last_access.cmp(&a.last_access))
                    .then_with(|| cmp_title(a, b))
            }
            SortField::RecentlyUsed => {
                let ord = a.last_access.cmp(&b.last_access);
                let ord = if asc { ord } else { ord.reverse() };
                ord.then_with(|| b.usage_count.cmp(&a.usage_count))
                    .then_with(|| cmp_title(a, b))
            }
        });
        out
    }

    /// Convenience search across all active entries sorted alphabetically.
    pub fn search_entries(&self, query: &str) -> Vec<EntrySummary> {
        self.list_entries(&SidebarFilter::All, query, SortSpec::title_asc())
    }

    /// Retrieve full entry details (including current live TOTP snapshot) by UUID.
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
            .filter(|t| !t.eq_ignore_ascii_case(FAVORITE_TAG))
            .cloned()
            .collect();

        let mut custom_fields: Vec<CustomField> = entry
            .fields
            .iter()
            .filter(|(k, _)| !is_standard_field(k) && !is_passkey_field(k))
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
        custom_fields.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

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
        let icon = resolve_entry_icon(
            explicit_builtin_icon.as_deref(),
            custom_icon_id,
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
            totp_uri,
            totp,
            notes: entry.get(fields::NOTES).unwrap_or_default().to_string(),
            custom_fields,
            tags,
            favorite: has_favorite_tag(&entry.tags),
            in_archive: self.is_entry_in_archive(id),
            in_trash: self.is_entry_in_trash(id),
            group_id: parent.id().uuid(),
            group_name: parent.name.clone(),
            icon,
            explicit_builtin_icon,
            custom_icon_id,
            created,
            last_modified,
            history_timestamps,
            passkey: self.entry_passkey(id).map(|pk| PasskeySummary {
                rp_id: pk.rp_id,
                username: pk.username,
            }),
        })
    }

    /// Return the total number of entries in the vault (including trash).
    pub fn len(&self) -> usize {
        self.db.num_entries()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Normalize user TOTP input: accepts either a full `otpauth://` URI or a raw Base32 secret.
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

fn apply_draft_fields(entry: &mut keepass::db::Entry, draft: &EntryDraft, now: NaiveDateTime) {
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

    if draft.url.trim().is_empty() {
        entry.fields.remove(fields::URL);
    } else {
        entry.set_unprotected(fields::URL, draft.url.trim());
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

    // Replace all non-standard custom fields cleanly (keeping KDBX history via track_changes).
    // Passkey fields are not editable custom fields and must survive edits.
    entry.fields.retain(|k, _| is_standard_field(k) || is_passkey_field(k));
    for cf in &draft.custom_fields {
        let name = cf.name.trim();
        if name.is_empty() || is_standard_field(name) {
            continue;
        }
        if cf.protected {
            entry.set_protected(name, cf.value.clone());
        } else {
            entry.set_unprotected(name, cf.value.clone());
        }
    }

    let mut clean_tags: Vec<String> = draft
        .tags
        .iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case(FAVORITE_TAG))
        .collect();
    clean_tags.sort();
    clean_tags.dedup();
    if draft.favorite {
        clean_tags.push(FAVORITE_TAG.to_string());
    }
    entry.tags = clean_tags;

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
            let mut entry = db.entry_mut(id.into()).ok_or(VaultError::EntryNotFound(id))?;
            if matches!(entry.icon(), Some(Icon::Custom(_))) {
                entry.set_icon_none();
            }
        }
        EntryIconChoice::BuiltIn { kdbx_png: None, .. } => {
            let mut entry = db.entry_mut(id.into()).ok_or(VaultError::EntryNotFound(id))?;
            if matches!(entry.icon(), Some(Icon::Custom(_))) {
                entry.set_icon_none();
            }
        }
        EntryIconChoice::BuiltIn {
            id: icon_name,
            kdbx_png: Some(png_bytes),
        } => {
            let existing = find_matching_custom_icon(db, png_bytes);
            let mut entry = db.entry_mut(id.into()).ok_or(VaultError::EntryNotFound(id))?;
            if let Some(cid) = existing {
                let _ = entry.set_icon_custom(cid);
            } else {
                let mut ci = entry.set_icon_custom_new(png_bytes.clone());
                ci.name = Some(format!("{icon_name}.png"));
            }
        }
        EntryIconChoice::CustomPng(png_bytes) => {
            let existing = find_matching_custom_icon(db, png_bytes);
            let mut entry = db.entry_mut(id.into()).ok_or(VaultError::EntryNotFound(id))?;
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

fn entry_icon_for_ref(
    entry: &EntryRef<'_>,
    title: &str,
    url: &str,
    username: &str,
) -> EntryIcon {
    let explicit_builtin = custom_data_str(&entry.custom_data, ENTRY_ICON_CUSTOM_DATA_KEY)
        .filter(|s| !s.trim().is_empty());
    let custom_icon_id = entry.custom_icon().map(|ci| ci.id().uuid());
    let has_password = !entry.get(fields::PASSWORD).unwrap_or_default().is_empty();
    let custom_fields: Vec<CustomField> = entry
        .fields
        .iter()
        .filter(|(k, _)| !is_standard_field(k) && !is_passkey_field(k))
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
    resolve_entry_icon(
        explicit_builtin.as_deref(),
        custom_icon_id,
        title,
        url,
        username,
        has_password,
        &custom_fields,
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

/// Text value of a custom data item. `keepass-rs` parses any value that happens to be valid
/// base64 (e.g. KeePassXC browser keys, `"true"`) as `Binary`; re-encoding restores the exact
/// original text because the decoder only accepts canonical base64.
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

#[allow(clippy::too_many_arguments)]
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

    for entry in group.entries() {
        let title = entry.get(fields::TITLE).unwrap_or_default().to_string();
        let username = entry.get(fields::USERNAME).unwrap_or_default().to_string();
        let url = entry.get(fields::URL).unwrap_or_default().to_string();
        let favorite = has_favorite_tag(&entry.tags);
        let tags: Vec<String> = entry
            .tags
            .iter()
            .filter(|t| !t.eq_ignore_ascii_case(FAVORITE_TAG))
            .cloned()
            .collect();

        let matches_custom = !query_lower.is_empty()
            && entry.fields.iter().any(|(k, v)| {
                if is_standard_field(k) {
                    return false;
                }
                if k.to_lowercase().contains(query_lower) {
                    return true;
                }
                match v {
                    Value::Unprotected(s) => s.to_lowercase().contains(query_lower),
                    Value::Protected(_) => false,
                }
            });

        let matches = query_lower.is_empty()
            || title.to_lowercase().contains(query_lower)
            || username.to_lowercase().contains(query_lower)
            || url.to_lowercase().contains(query_lower)
            || tags.iter().any(|t| t.to_lowercase().contains(query_lower))
            || matches_custom;

        if matches {
            let subtitle = if !username.is_empty() {
                username.clone()
            } else if !url.is_empty() {
                url.clone()
            } else {
                // Show first non-empty unprotected custom field (e.g., Cardholder / Brand / Bank)
                let mut plain_customs: Vec<(&str, &str)> = entry
                    .fields
                    .iter()
                    .filter(|(k, _)| !is_standard_field(k))
                    .filter_map(|(k, v)| match v {
                        Value::Unprotected(s) if !s.trim().is_empty() => {
                            Some((k.as_str(), s.trim()))
                        }
                        _ => None,
                    })
                    .collect();
                plain_customs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
                plain_customs
                    .first()
                    .map(|(_, v)| v.lines().next().unwrap_or_default().to_string())
                    .unwrap_or_default()
            };

            let icon = entry_icon_for_ref(&entry, &title, &url, &username);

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
                has_totp: entry.get(fields::OTP).is_some(),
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
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        v.save_file(&path, &pw, None).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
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

        // KDBX 3.1 with legacy AES-KDF switches to Argon2id on upgrade.
        let mut db3 = Database::new();
        db3.config.version = DatabaseVersion::KDB3(1);
        db3.config.kdf_config = KdfConfig::Aes { rounds: 60_000 };
        assert_eq!(
            Vault::from_opened(db3).db.config.kdf_config,
            default_kdf_config()
        );

        // An existing KDBX 4.1 file keeps whatever KDF it already has.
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

        // Write a KDBX 3.1 header (magic + latest id + minor=1 + major=3) with dummy body.
        let original_bytes = [
            0x03, 0xd9, 0xa2, 0x9a, // KDBX_IDENTIFIER
            0x67, 0xfb, 0x4b, 0xb5, // KEEPASS_LATEST_ID
            0x01, 0x00, // minor = 1
            0x03, 0x00, // major = 3
            0xde, 0xad, 0xbe, 0xef,
        ];
        fs::write(&path, original_bytes).unwrap();

        let mut db = Database::new();
        db.config.version = DatabaseVersion::KDB3(1);
        db.meta.database_name = Some("Legacy".into());
        let vault = Vault::from_opened(db);

        // First save backs up the original KDBX 3.1 bytes and upgrades the file to KDBX 4.1.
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

        // Second save sees KDBX 4.1 on disk: no duplicate backup or upgrade notice.
        let report2 = vault.save_file_with_report(&path, &pw, None).unwrap();
        assert_eq!(report2, SaveReport::default());
        let backup_dir = dir.path().join(".keepassz-backups");
        assert_eq!(fs::read_dir(&backup_dir).unwrap().count(), 1);
    }

    #[test]
    fn save_file_upgrades_kdbx40_silently_without_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v40.kdbx");
        let pw = SecretString::from("pw".to_string());

        // Write a KDBX 4.0 header (minor=0, major=4).
        let header40 = [
            0x03, 0xd9, 0xa2, 0x9a, 0x67, 0xfb, 0x4b, 0xb5, 0x00, 0x00, 0x04, 0x00,
        ];
        fs::write(&path, header40).unwrap();

        let mut db = Database::new();
        db.config.version = DatabaseVersion::KDB4(0);
        let vault = Vault::from_opened(db);

        let report = vault.save_file_with_report(&path, &pw, None).unwrap();
        assert_eq!(report, SaveReport::default());
        assert!(!dir.path().join(".keepassz-backups").exists());
        let saved_bytes = fs::read(&path).unwrap();
        assert_eq!(
            DatabaseVersion::parse(&saved_bytes).unwrap(),
            DatabaseVersion::KDB4(1)
        );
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

        // Update entry & verify TOTP + custom field persistence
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
        assert_eq!(totp.formatted.len(), 7); // "123 456"

        // Save atomically & reopen
        vault.save_file(&path, &master, None).unwrap();
        let mut reopened = Vault::open_file(&path, &master, None).unwrap();
        assert_eq!(reopened.name(), "Personal");
        assert_eq!(reopened.active_count(), 1);
        assert_eq!(reopened.tags().len(), 2);
        let reopened_detail = reopened.get_entry(id).unwrap();
        assert_eq!(reopened_detail.custom_fields.len(), 2);
        assert_eq!(reopened_detail.custom_fields[1].value, "742");
        assert!(reopened_detail.custom_fields[1].protected);

        // Archive & Unarchive (KDBX4 EnableSearching=false + original group restore)
        reopened.archive_entry(id).unwrap();
        assert_eq!(reopened.active_count(), 0);
        assert_eq!(reopened.archive_count(), 1);
        assert!(reopened.search_entries("GitHub").is_empty());
        assert_eq!(
            reopened
                .list_entries(&SidebarFilter::Archive, "GitHub", SortSpec::title_asc())
                .len(),
            1
        );
        assert!(reopened.get_entry(id).unwrap().in_archive);
        // Persist & verify Archive group preserves KDBX4 flags across save/reopen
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

        // Move to Trash & Restore
        reopened.move_to_trash(id).unwrap();
        assert_eq!(reopened.active_count(), 0);
        assert_eq!(reopened.trash_count(), 1);
        assert!(reopened.get_entry(id).unwrap().in_trash);

        reopened.restore_from_trash(id).unwrap();
        assert_eq!(reopened.active_count(), 1);
        assert_eq!(reopened.trash_count(), 0);

        // Permanent delete via second move_to_trash
        reopened.move_to_trash(id).unwrap();
        reopened.empty_trash();
        assert_eq!(reopened.trash_count(), 0);
        assert!(reopened.is_empty());

        // Optional KDBX4 interoperability check with keepassxc-cli when installed.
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

        let freq_desc = vault.list_entries(
            &SidebarFilter::All,
            "",
            SortSpec::new(SortField::FrequentlyUsed, SortDirection::Descending),
        );
        let titles: Vec<&str> = freq_desc.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["Beta", "Gamma", "Alpha"]);
        assert_eq!(freq_desc[0].usage_count, 2);
        assert_eq!(freq_desc[1].usage_count, 1);
        assert_eq!(freq_desc[2].usage_count, 0);

        let freq_asc = vault.list_entries(
            &SidebarFilter::All,
            "",
            SortSpec::new(SortField::FrequentlyUsed, SortDirection::Ascending),
        );
        assert_eq!(freq_asc[0].title, "Alpha");
        assert_eq!(freq_asc[2].title, "Beta");

        // Save & reopen preserves standard KDBX4 <UsageCount> & <LastAccessTime>.
        let master = SecretString::from("usage-pw".to_string());
        let bytes = vault.save_bytes(&master, None).unwrap();
        let mut remote = Vault::open_bytes(&bytes, &master, None).unwrap();

        // Device A uses Alpha 3 times; Device B uses Beta 4 more times (total 6) without editing.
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
        let merged = vault.list_entries(
            &SidebarFilter::All,
            "",
            SortSpec::for_field(SortField::FrequentlyUsed),
        );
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

        // Seed distinct timestamps across creation and two edits so history captures t1 & t2.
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
        // Intermediate edits only (t0 == created and t3 == last_modified are excluded), newest-first.
        assert_eq!(detail.history_timestamps, vec![t2, t1]);
    }

    #[test]
    fn entry_icon_custom_and_builtin_kdbx4_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("icons.kdbx");
        let pw = SecretString::from("pw123".to_string());

        let mut vault = Vault::new("Icons");
        let fake_png = vec![0x89, b'P', b'N', b'G', 1, 2, 3, 4];

        // 1. Auto-matched entry writes zero CustomIcons into the vault.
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

        // 2. Two entries sharing identical CustomPng bytes deduplicate to 1 CustomIcon.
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
        let cid_a = vault.get_entry(id_custom_a).unwrap().custom_icon_id.unwrap();
        let cid_b = vault.get_entry(id_custom_b).unwrap().custom_icon_id.unwrap();
        assert_eq!(cid_a, cid_b);

        // 3. Explicit BuiltIn choice with KDBX PNG sets both keepassz.icon and CustomIcon.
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

        // Save & reload KDBX4 from disk.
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

        // 4. Editing other fields with EntryIconChoice::Unchanged preserves custom icon.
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

        // 5. Resetting manual builtin to Automatic clears both keepassz.icon and CustomIcon.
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
        assert_eq!(d_reset.icon, EntryIcon::BuiltIn("wifi".into())); // auto-detected from title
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
    fn save_file_with_backup_reencrypts_master_password_and_backs_up_previous() {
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
        vault.save_file(&path, &old_pw, None).unwrap();

        vault.mark_master_key_changed();
        let report = vault.save_file_with_backup(&path, &new_pw, None).unwrap();
        let backup = report
            .backup_path
            .expect("backup should be created before replacing vault");
        assert!(backup.exists());

        // Main vault now requires the new master password and records MasterKeyChanged.
        assert!(Vault::open_file(&path, &old_pw, None).is_err());
        let reopened = Vault::open_file(&path, &new_pw, None).unwrap();
        assert_eq!(reopened.len(), 1);
        assert!(reopened.db.meta.master_key_changed.is_some());

        // Backup still decrypts with the old master password.
        let from_backup = Vault::open_file(&backup, &old_pw, None).unwrap();
        assert_eq!(from_backup.len(), 1);
    }
}
