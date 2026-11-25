pub mod error;

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

pub use error::{Result, VaultError};
use keepass::db::{Database, fields};
use keepass::DatabaseKey;
use secrecy::{ExposeSecret, SecretString};
use uuid::Uuid;

/// Lightweight summary of a vault entry for list views and search results.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySummary {
    pub id: Uuid,
    pub title: String,
    pub username: String,
    pub url: String,
    pub group_name: String,
    pub tags: Vec<String>,
}

/// Editable fields for creating or updating a login entry.
#[derive(Debug, Clone, Default)]
pub struct EntryDraft {
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: String,
    pub notes: String,
    pub tags: Vec<String>,
}

/// Full view of a single entry (password remains wrapped until explicitly exposed).
#[derive(Debug, Clone)]
pub struct EntryDetail {
    pub id: Uuid,
    pub title: String,
    pub username: String,
    pub password: SecretString,
    pub url: String,
    pub notes: String,
    pub tags: Vec<String>,
}

/// In-memory unlocked KeePassZ vault backed by `keepass-rs`.
pub struct Vault {
    db: Database,
}

impl Vault {
    /// Create a brand-new empty KDBX4 vault with the given display name.
    pub fn new(name: impl Into<String>) -> Self {
        let mut db = Database::new();
        db.meta.database_name = Some(name.into());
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
        Ok(Self { db })
    }

    /// Atomically save the vault to disk (write temp file in same directory -> sync -> rename).
    pub fn save_file(
        &self,
        path: impl AsRef<Path>,
        password: &SecretString,
        keyfile: Option<&Path>,
    ) -> Result<()> {
        let path = path.as_ref();
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("vault.kdbx");
        let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

        let key = build_database_key(password, keyfile)?;
        {
            let mut tmp_file = File::create(&tmp_path)?;
            self.db.save(&mut tmp_file, key)?;
            tmp_file.flush()?;
            tmp_file.sync_all()?;
        }

        fs::rename(&tmp_path, path)?;
        Ok(())
    }

    pub fn name(&self) -> &str {
        self.db
            .meta
            .database_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("Vault")
    }

    /// Add an entry to the root group and return its UUID.
    pub fn add_entry(&mut self, draft: EntryDraft) -> Uuid {
        let mut root = self.db.root_mut();
        let mut entry = root.add_entry();
        entry.set_unprotected(fields::TITLE, draft.title);
        entry.set_unprotected(fields::USERNAME, draft.username);
        entry.set_protected(fields::PASSWORD, draft.password);
        if !draft.url.is_empty() {
            entry.set_unprotected(fields::URL, draft.url);
        }
        if !draft.notes.is_empty() {
            entry.set_unprotected(fields::NOTES, draft.notes);
        }
        entry.tags = draft.tags;
        entry.id().uuid()
    }

    /// List all entries across the vault, optionally filtered by a case-insensitive query.
    pub fn search_entries(&self, query: &str) -> Vec<EntrySummary> {
        let q = query.trim().to_lowercase();
        let mut out = Vec::new();
        collect_group_entries(self.db.root(), &q, &mut out);
        out.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        out
    }

    /// Retrieve full entry details by UUID.
    pub fn get_entry(&self, id: Uuid) -> Result<EntryDetail> {
        let entry = self
            .db
            .entry(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        Ok(EntryDetail {
            id: entry.id().uuid(),
            title: entry.get(fields::TITLE).unwrap_or_default().to_string(),
            username: entry.get(fields::USERNAME).unwrap_or_default().to_string(),
            password: SecretString::from(
                entry.get(fields::PASSWORD).unwrap_or_default().to_string(),
            ),
            url: entry.get(fields::URL).unwrap_or_default().to_string(),
            notes: entry.get(fields::NOTES).unwrap_or_default().to_string(),
            tags: entry.tags.clone(),
        })
    }

    /// Return the total number of entries in the vault.
    pub fn len(&self) -> usize {
        self.db.num_entries()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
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

fn collect_group_entries(
    group: keepass::db::GroupRef<'_>,
    query_lower: &str,
    out: &mut Vec<EntrySummary>,
) {
    let group_name = group.name.clone();
    for entry in group.entries() {
        let title = entry.get(fields::TITLE).unwrap_or_default().to_string();
        let username = entry.get(fields::USERNAME).unwrap_or_default().to_string();
        let url = entry.get(fields::URL).unwrap_or_default().to_string();
        let tags = entry.tags.clone();

        let matches = query_lower.is_empty()
            || title.to_lowercase().contains(query_lower)
            || username.to_lowercase().contains(query_lower)
            || url.to_lowercase().contains(query_lower)
            || tags.iter().any(|t| t.to_lowercase().contains(query_lower));

        if matches {
            out.push(EntrySummary {
                id: entry.id().uuid(),
                title,
                username,
                url,
                group_name: group_name.clone(),
                tags,
            });
        }
    }

    for sub in group.groups() {
        collect_group_entries(sub, query_lower, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn create_save_and_reopen_kdbx4() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.kdbx");
        let master = SecretString::from("correct-horse-battery-staple".to_string());

        let mut vault = Vault::new("Personal");
        let id = vault.add_entry(EntryDraft {
            title: "GitHub".into(),
            username: "yayugu".into(),
            password: "S3cur3!Password".into(),
            url: "https://github.com".into(),
            notes: "OSS account".into(),
            tags: vec!["dev".into()],
        });
        assert_eq!(vault.len(), 1);

        vault.save_file(&path, &master, None).unwrap();

        let reopened = Vault::open_file(&path, &master, None).unwrap();
        assert_eq!(reopened.name(), "Personal");
        assert_eq!(reopened.len(), 1);

        let results = reopened.search_entries("git");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].id, id);

        let detail = reopened.get_entry(id).unwrap();
        assert_eq!(detail.title, "GitHub");
        assert_eq!(detail.username, "yayugu");
        assert_eq!(detail.password.expose_secret(), "S3cur3!Password");
        assert_eq!(detail.url, "https://github.com");
        assert_eq!(detail.tags, vec!["dev"]);

        // Optional KDBX4 interoperability check with keepassxc-cli when installed.
        if let Ok(mut child) = Command::new("keepassxc-cli")
            .args(["ls", "-q", path.to_str().unwrap()])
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
                stdout.contains("GitHub"),
                "expected GitHub in keepassxc-cli output, got: {stdout}"
            );
        }
    }
}
