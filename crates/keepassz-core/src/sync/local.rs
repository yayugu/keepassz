use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

use uuid::Uuid;

use crate::sync::engine::sha256_hex;
use crate::sync::{RemoteMeta, SyncBackend, SyncError, SyncResultVal};

/// Syncs against a `.kdbx` file in a local or externally-synced folder
/// (e.g., Dropbox/iCloud/Syncthing folder or mounted network drive).
pub struct LocalFolderBackend {
    remote_path: PathBuf,
}

impl LocalFolderBackend {
    pub fn new(remote_path: PathBuf) -> Self {
        Self { remote_path }
    }
}

impl SyncBackend for LocalFolderBackend {
    fn kind_label(&self) -> &'static str {
        "Local Folder"
    }

    fn stat(&self) -> SyncResultVal<Option<RemoteMeta>> {
        if !self.remote_path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&self.remote_path)?;
        let rev = sha256_hex(&bytes);
        Ok(Some(RemoteMeta {
            revision: rev,
            size: Some(bytes.len() as u64),
            modified: None,
        }))
    }

    fn download(&self) -> SyncResultVal<Vec<u8>> {
        if !self.remote_path.exists() {
            return Err(SyncError::NotFound);
        }
        Ok(fs::read(&self.remote_path)?)
    }

    fn upload(&self, bytes: &[u8], expected_rev: Option<&str>) -> SyncResultVal<RemoteMeta> {
        if let Some(expected) = expected_rev
            && self.remote_path.exists()
        {
            let current = sha256_hex(&fs::read(&self.remote_path)?);
            if current != expected {
                return Err(SyncError::Conflict);
            }
        }

        let parent = self
            .remote_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        fs::create_dir_all(parent)?;

        let file_name = self
            .remote_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("vault.kdbx");
        let tmp_path = parent.join(format!(".{file_name}.{}.tmp", Uuid::new_v4()));

        {
            let mut tmp = File::create(&tmp_path)?;
            tmp.write_all(bytes)?;
            tmp.flush()?;
            tmp.sync_all()?;
        }
        fs::rename(&tmp_path, &self.remote_path)?;

        Ok(RemoteMeta {
            revision: sha256_hex(bytes),
            size: Some(bytes.len() as u64),
            modified: None,
        })
    }
}
