use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Utc;
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::sync::{SyncBackend, SyncError, SyncResultVal, SyncState};
use crate::vault::Vault;

const MAX_ROTATING_BACKUPS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    /// Local and remote already match last synced state.
    UpToDate,
    /// Remote file did not exist; uploaded local vault.
    Uploaded,
    /// Only local vault changed; pushed to remote.
    Pushed,
    /// Only remote vault changed; pulled and replaced local vault.
    Pulled,
    /// Both local and remote changed; merged entries & history and synced both sides.
    Merged { merged_events: usize },
}

impl SyncOutcome {
    pub fn summary(&self) -> String {
        match self {
            Self::UpToDate => "Up to date".into(),
            Self::Uploaded => "Uploaded initial vault".into(),
            Self::Pushed => "Pushed local changes".into(),
            Self::Pulled => "Pulled remote changes".into(),
            Self::Merged { merged_events } => format!("Merged ({merged_events} changes)"),
        }
    }
}

pub struct SyncResult {
    pub outcome: SyncOutcome,
    /// Present when the local vault changed on disk (Pulled or Merged) so the UI reloads it.
    pub updated_vault: Option<Vault>,
    pub state: SyncState,
    pub backup_path: Option<PathBuf>,
    /// Present when an OAuth backend refreshed its access token during sync.
    pub refreshed_access_token: Option<String>,
    /// Present when an OAuth backend rotated its refresh token during sync (e.g. OneDrive).
    pub refreshed_refresh_token: Option<String>,
    /// Present when a backend created or resolved a stable remote item ID (Google Drive / OneDrive).
    pub resolved_remote_id: Option<String>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Create a rotating timestamped backup in `<vault_dir>/.keepassz-backups/` before overwriting
/// or merging a local `.kdbx` file.
pub fn create_rotating_backup(local_path: &Path) -> SyncResultVal<Option<PathBuf>> {
    Ok(backup_file_io(local_path)?)
}

pub(crate) fn backup_file_io(local_path: &Path) -> std::io::Result<Option<PathBuf>> {
    if !local_path.exists() {
        return Ok(None);
    }
    let parent = local_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let backup_dir = parent.join(".keepassz-backups");
    fs::create_dir_all(&backup_dir)?;

    let stem = local_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("vault");
    let ts = Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
    let backup_path = backup_dir.join(format!("{stem}.{ts}.kdbx"));
    fs::copy(local_path, &backup_path)?;

    // Prune older backups for this vault stem.
    let prefix = format!("{stem}.");
    let mut existing: Vec<PathBuf> = fs::read_dir(&backup_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".kdbx"))
        })
        .collect();
    existing.sort();
    if existing.len() > MAX_ROTATING_BACKUPS {
        let excess = existing.len() - MAX_ROTATING_BACKUPS;
        for old in existing.into_iter().take(excess) {
            let _ = fs::remove_file(old);
        }
    }

    Ok(Some(backup_path))
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> SyncResultVal<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("vault.kdbx");
    let tmp = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Synchronize a local `.kdbx` vault file with any `SyncBackend` using conflict-safe
/// entry-level KDBX merging and automatic rotating local backups.
pub fn sync_vault(
    local_path: &Path,
    password: &SecretString,
    keyfile: Option<&Path>,
    backend: &dyn SyncBackend,
    prev_state: &SyncState,
) -> SyncResultVal<SyncResult> {
    let local_bytes = fs::read(local_path)?;
    let local_hash = sha256_hex(&local_bytes);
    let now = Utc::now();

    let remote_meta = backend.stat()?;

    // Case 1: Remote file does not exist yet -> upload local vault.
    let Some(meta) = remote_meta else {
        let uploaded = backend.upload(&local_bytes, None)?;
        let outcome = SyncOutcome::Uploaded;
        return Ok(SyncResult {
            state: SyncState {
                last_local_sha256: Some(local_hash),
                last_remote_rev: Some(uploaded.revision),
                last_synced_at: Some(now),
                last_summary: Some(outcome.summary()),
            },
            outcome,
            updated_vault: None,
            backup_path: None,
            refreshed_access_token: backend.refreshed_access_token(),
            refreshed_refresh_token: backend.refreshed_refresh_token(),
            resolved_remote_id: backend.resolved_remote_id(),
        });
    };

    let local_changed = prev_state.last_local_sha256.as_deref() != Some(local_hash.as_str());
    let remote_changed = prev_state.last_remote_rev.as_deref() != Some(meta.revision.as_str());

    // Case 2: Neither side changed since last sync.
    if !local_changed && !remote_changed {
        let outcome = SyncOutcome::UpToDate;
        return Ok(SyncResult {
            state: SyncState {
                last_local_sha256: Some(local_hash),
                last_remote_rev: Some(meta.revision),
                last_synced_at: Some(now),
                last_summary: Some(outcome.summary()),
            },
            outcome,
            updated_vault: None,
            backup_path: None,
            refreshed_access_token: backend.refreshed_access_token(),
            refreshed_refresh_token: backend.refreshed_refresh_token(),
            resolved_remote_id: backend.resolved_remote_id(),
        });
    }

    // Case 3: Only local changed -> push with optimistic concurrency check.
    if local_changed && !remote_changed {
        match backend.upload(&local_bytes, Some(&meta.revision)) {
            Ok(uploaded) => {
                let outcome = SyncOutcome::Pushed;
                return Ok(SyncResult {
                    state: SyncState {
                        last_local_sha256: Some(local_hash),
                        last_remote_rev: Some(uploaded.revision),
                        last_synced_at: Some(now),
                        last_summary: Some(outcome.summary()),
                    },
                    outcome,
                    updated_vault: None,
                    backup_path: None,
                    refreshed_access_token: backend.refreshed_access_token(),
                    refreshed_refresh_token: backend.refreshed_refresh_token(),
                    resolved_remote_id: backend.resolved_remote_id(),
                });
            }
            Err(SyncError::Conflict) => {
                // Remote raced between stat and upload; fall through to safe merge below!
            }
            Err(err) => return Err(err),
        }
    }

    // Download remote bytes for Pull or Merge.
    let remote_bytes = backend.download()?;
    let remote_hash = sha256_hex(&remote_bytes);

    // If bytes happen to be identical (e.g., first sync against an already-copied file), no work needed.
    if remote_hash == local_hash {
        let outcome = SyncOutcome::UpToDate;
        return Ok(SyncResult {
            state: SyncState {
                last_local_sha256: Some(local_hash),
                last_remote_rev: Some(meta.revision),
                last_synced_at: Some(now),
                last_summary: Some(outcome.summary()),
            },
            outcome,
            updated_vault: None,
            backup_path: None,
            refreshed_access_token: backend.refreshed_access_token(),
            refreshed_refresh_token: backend.refreshed_refresh_token(),
            resolved_remote_id: backend.resolved_remote_id(),
        });
    }

    // Decrypt remote BEFORE modifying local file to guarantee integrity & matching credentials.
    let remote_vault = Vault::open_bytes(&remote_bytes, password, keyfile)?;

    // Case 4: Only remote changed -> backup local and replace atomically.
    if !local_changed && remote_changed {
        let backup_path = create_rotating_backup(local_path)?;
        write_bytes_atomic(local_path, &remote_bytes)?;
        let outcome = SyncOutcome::Pulled;
        return Ok(SyncResult {
            state: SyncState {
                last_local_sha256: Some(remote_hash),
                last_remote_rev: Some(meta.revision),
                last_synced_at: Some(now),
                last_summary: Some(outcome.summary()),
            },
            outcome,
            updated_vault: Some(remote_vault),
            backup_path,
            refreshed_access_token: backend.refreshed_access_token(),
            refreshed_refresh_token: backend.refreshed_refresh_token(),
            resolved_remote_id: backend.resolved_remote_id(),
        });
    }

    // Case 5: Both local and remote changed -> backup, entry-level KDBX merge, save local & upload.
    let backup_path = create_rotating_backup(local_path)?;
    let mut local_vault = Vault::open_bytes(&local_bytes, password, keyfile)?;
    let merged_events = local_vault.merge_from(&remote_vault)?;
    let merged_bytes = local_vault.save_bytes(password, keyfile)?;
    let merged_hash = sha256_hex(&merged_bytes);

    write_bytes_atomic(local_path, &merged_bytes)?;
    let uploaded = backend.upload(&merged_bytes, None)?;

    let outcome = SyncOutcome::Merged { merged_events };
    Ok(SyncResult {
        state: SyncState {
            last_local_sha256: Some(merged_hash),
            last_remote_rev: Some(uploaded.revision),
            last_synced_at: Some(now),
            last_summary: Some(outcome.summary()),
        },
        outcome,
        updated_vault: Some(local_vault),
        backup_path,
        refreshed_access_token: backend.refreshed_access_token(),
        refreshed_refresh_token: backend.refreshed_refresh_token(),
        resolved_remote_id: backend.resolved_remote_id(),
    })
}
