use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::sync::{SyncBackend, SyncError, SyncResultVal, SyncState};
use crate::vault::Vault;

const MAX_ROTATING_BACKUPS: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    UpToDate,
    Uploaded,
    Pushed,
    Pulled,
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
    pub updated_vault: Option<Vault>,
    pub state: SyncState,
    pub backup_path: Option<PathBuf>,
    pub refreshed_access_token: Option<String>,
    pub refreshed_refresh_token: Option<String>,
    pub resolved_remote_id: Option<String>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn create_rotating_backup(local_path: &Path) -> SyncResultVal<Option<PathBuf>> {
    Ok(backup_file_io(local_path)?)
}

fn prune_old_backups(backup_dir: &Path, stem: &str) -> std::io::Result<()> {
    let prefix = format!("{stem}.");
    let mut existing: Vec<PathBuf> = fs::read_dir(backup_dir)?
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
    Ok(())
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
    prune_old_backups(&backup_dir, stem)?;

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

fn build_sync_result(
    outcome: SyncOutcome,
    local_hash: String,
    remote_rev: String,
    synced_at: DateTime<Utc>,
    updated_vault: Option<Vault>,
    backup_path: Option<PathBuf>,
    backend: &dyn SyncBackend,
) -> SyncResult {
    SyncResult {
        state: SyncState {
            last_local_sha256: Some(local_hash),
            last_remote_rev: Some(remote_rev),
            last_synced_at: Some(synced_at),
            last_summary: Some(outcome.summary()),
        },
        outcome,
        updated_vault,
        backup_path,
        refreshed_access_token: backend.refreshed_access_token(),
        refreshed_refresh_token: backend.refreshed_refresh_token(),
        resolved_remote_id: backend.resolved_remote_id(),
    }
}

pub fn sync_vault(
    local_path: &Path,
    password: &SecretString,
    keyfile: Option<&Path>,
    backend: &dyn SyncBackend,
    prev_state: &SyncState,
) -> SyncResultVal<SyncResult> {
    let attempt = || sync_once(local_path, password, keyfile, backend, prev_state);
    match attempt() {
        Err(SyncError::Conflict) => attempt(),
        result => result,
    }
}

fn sync_once(
    local_path: &Path,
    password: &SecretString,
    keyfile: Option<&Path>,
    backend: &dyn SyncBackend,
    prev_state: &SyncState,
) -> SyncResultVal<SyncResult> {
    let local_bytes = fs::read(local_path)?;
    let local_hash = sha256_hex(&local_bytes);
    let now = Utc::now();

    let Some(meta) = backend.stat()? else {
        let uploaded = backend.upload(&local_bytes, None)?;
        return Ok(build_sync_result(
            SyncOutcome::Uploaded,
            local_hash,
            uploaded.revision,
            now,
            None,
            None,
            backend,
        ));
    };

    let local_changed = prev_state.last_local_sha256.as_deref() != Some(local_hash.as_str());
    let remote_changed = prev_state.last_remote_rev.as_deref() != Some(meta.revision.as_str());

    if !local_changed && !remote_changed {
        return Ok(build_sync_result(
            SyncOutcome::UpToDate,
            local_hash,
            meta.revision,
            now,
            None,
            None,
            backend,
        ));
    }

    let push = || {
        let uploaded = backend.upload(&local_bytes, Some(&meta.revision))?;
        Ok(build_sync_result(
            SyncOutcome::Pushed,
            local_hash.clone(),
            uploaded.revision,
            now,
            None,
            None,
            backend,
        ))
    };
    if !remote_changed {
        return push();
    }

    let remote_bytes = backend.download()?;
    let remote_hash = sha256_hex(&remote_bytes);

    if remote_hash == local_hash {
        return Ok(build_sync_result(
            SyncOutcome::UpToDate,
            local_hash,
            meta.revision,
            now,
            None,
            None,
            backend,
        ));
    }

    if prev_state.last_local_sha256.as_deref() == Some(remote_hash.as_str()) {
        return push();
    }

    let remote_vault = Vault::open_bytes(&remote_bytes, password, keyfile)?;

    if !local_changed {
        let backup_path = create_rotating_backup(local_path)?;
        write_bytes_atomic(local_path, &remote_bytes)?;
        return Ok(build_sync_result(
            SyncOutcome::Pulled,
            remote_hash,
            meta.revision,
            now,
            Some(remote_vault),
            backup_path,
            backend,
        ));
    }

    let mut local_vault = Vault::open_bytes(&local_bytes, password, keyfile)?;
    let merged_events = local_vault.merge_from(&remote_vault)?;
    let merged_bytes = local_vault.save_bytes(password, keyfile)?;
    let merged_hash = sha256_hex(&merged_bytes);

    let uploaded = backend.upload(&merged_bytes, Some(&meta.revision))?;
    let backup_path = create_rotating_backup(local_path)?;
    write_bytes_atomic(local_path, &merged_bytes)?;

    Ok(build_sync_result(
        SyncOutcome::Merged { merged_events },
        merged_hash,
        uploaded.revision,
        now,
        Some(local_vault),
        backup_path,
        backend,
    ))
}
