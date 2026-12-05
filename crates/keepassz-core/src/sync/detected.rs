use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Well-known desktop cloud-sync or local-sync service detected for a vault's directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncedFolderProvider {
    Dropbox,
    OneDrive,
    ICloudDrive,
    GoogleDrive,
    Syncthing,
    Nextcloud,
    OwnCloud,
    ProtonDrive,
    PCloud,
}

impl SyncedFolderProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Dropbox => "Dropbox",
            Self::OneDrive => "OneDrive",
            Self::ICloudDrive => "iCloud Drive",
            Self::GoogleDrive => "Google Drive",
            Self::Syncthing => "Syncthing",
            Self::Nextcloud => "Nextcloud",
            Self::OwnCloud => "ownCloud",
            Self::ProtonDrive => "Proton Drive",
            Self::PCloud => "pCloud",
        }
    }
}

/// Result of detecting that a `.kdbx` vault already lives inside a locally-synced folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedSyncFolder {
    pub provider: SyncedFolderProvider,
    pub root_path: PathBuf,
}

#[derive(Debug, Default)]
pub(crate) struct DetectionEnv {
    pub home: Option<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub local_appdata: Option<PathBuf>,
    pub onedrive_vars: Vec<PathBuf>,
    pub case_insensitive: bool,
}

impl DetectionEnv {
    fn from_os() -> Self {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
            .map(PathBuf::from);
        let appdata = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let local_appdata = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let mut onedrive_vars = Vec::new();
        for key in ["OneDriveConsumer", "OneDriveCommercial", "OneDrive"] {
            if let Some(val) = std::env::var_os(key).filter(|v| !v.is_empty()) {
                onedrive_vars.push(PathBuf::from(val));
            }
        }
        Self {
            home,
            appdata,
            local_appdata,
            onedrive_vars,
            case_insensitive: cfg!(windows),
        }
    }
}

/// Detect whether `vault_path` is located inside a well-known cloud or peer-to-peer synced folder
/// (e.g., Dropbox, OneDrive, iCloud Drive, Google Drive, Syncthing, Nextcloud, Proton Drive).
///
/// Detection is strictly local and fast: it checks provider metadata (`info.json`, env vars),
/// sync-root marker files (`.stfolder`, `.sync_*.db`), macOS `Library/CloudStorage` /
/// `Library/Mobile Documents`, and standard home-directory folder names.
pub fn detect_synced_folder(vault_path: &Path) -> Option<DetectedSyncFolder> {
    detect_synced_folder_with_env(vault_path, &DetectionEnv::from_os())
}

pub(crate) fn detect_synced_folder_with_env(
    vault_path: &Path,
    env: &DetectionEnv,
) -> Option<DetectedSyncFolder> {
    let target = normalize_path(vault_path);
    let target_dir = if target.is_dir() {
        target.clone()
    } else {
        target.parent().map(Path::to_path_buf).unwrap_or(target)
    };

    // 1. Exact configured roots from provider metadata / environment variables.
    for root in dropbox_info_roots(env) {
        if path_is_within(&target_dir, &root, env.case_insensitive) {
            return Some(DetectedSyncFolder {
                provider: SyncedFolderProvider::Dropbox,
                root_path: root,
            });
        }
    }

    for root in &env.onedrive_vars {
        let root = normalize_path(root);
        if path_is_within(&target_dir, &root, env.case_insensitive) {
            return Some(DetectedSyncFolder {
                provider: SyncedFolderProvider::OneDrive,
                root_path: root,
            });
        }
    }

    // 2. macOS File Provider & iCloud Drive roots (`~/Library/CloudStorage/...`,
    //    `~/Library/Mobile Documents/com~apple~CloudDocs`).
    if let Some(home) = env.home.as_deref() {
        let home = normalize_path(home);
        let icloud_macos = home
            .join("Library")
            .join("Mobile Documents")
            .join("com~apple~CloudDocs");
        if path_is_within(&target_dir, &icloud_macos, env.case_insensitive) {
            return Some(DetectedSyncFolder {
                provider: SyncedFolderProvider::ICloudDrive,
                root_path: icloud_macos,
            });
        }

        let cloud_storage = home.join("Library").join("CloudStorage");
        if let Some(detected) = detect_macos_cloud_storage(&target_dir, &cloud_storage, env) {
            return Some(detected);
        }
    }

    // 3. Filesystem sync-root markers on ancestor directories (works anywhere on disk).
    if let Some(detected) = detect_by_ancestor_markers(&target_dir) {
        return Some(detected);
    }

    // 4. Well-known default folder names directly under `$HOME` / `%USERPROFILE%`.
    if let Some(home) = env.home.as_deref() {
        let home = normalize_path(home);
        let candidates: &[(&str, SyncedFolderProvider)] = &[
            ("Dropbox", SyncedFolderProvider::Dropbox),
            ("OneDrive", SyncedFolderProvider::OneDrive),
            ("iCloudDrive", SyncedFolderProvider::ICloudDrive),
            ("Google Drive", SyncedFolderProvider::GoogleDrive),
            ("GoogleDrive", SyncedFolderProvider::GoogleDrive),
            ("Nextcloud", SyncedFolderProvider::Nextcloud),
            ("ownCloud", SyncedFolderProvider::OwnCloud),
            ("Proton Drive", SyncedFolderProvider::ProtonDrive),
            ("pCloudDrive", SyncedFolderProvider::PCloud),
        ];
        for (folder_name, provider) in candidates {
            let root = home.join(folder_name);
            if path_is_within(&target_dir, &root, env.case_insensitive) {
                return Some(DetectedSyncFolder {
                    provider: *provider,
                    root_path: root,
                });
            }
        }
        // Windows also uses `OneDrive - <Name>` or `Dropbox (...)` under `%USERPROFILE%`.
        if let Ok(rel) = strip_prefix_compat(&target_dir, &home, env.case_insensitive)
            && let Some(first) = rel.components().next()
        {
            let name = first.as_os_str().to_string_lossy();
            let lower = name.to_ascii_lowercase();
            let provider = if lower.starts_with("onedrive - ") || lower.starts_with("onedrive-") {
                Some(SyncedFolderProvider::OneDrive)
            } else if lower.starts_with("dropbox (") {
                Some(SyncedFolderProvider::Dropbox)
            } else {
                None
            };
            if let Some(provider) = provider {
                return Some(DetectedSyncFolder {
                    provider,
                    root_path: home.join(first.as_os_str()),
                });
            }
        }
    }

    None
}

#[derive(Debug, Deserialize)]
struct DropboxInfoFile {
    #[serde(default)]
    personal: Option<DropboxInfoAccount>,
    #[serde(default)]
    business: Option<DropboxInfoAccount>,
}

#[derive(Debug, Deserialize)]
struct DropboxInfoAccount {
    #[serde(default)]
    path: String,
}

fn dropbox_info_roots(env: &DetectionEnv) -> Vec<PathBuf> {
    let mut info_paths = Vec::new();
    if let Some(home) = &env.home {
        info_paths.push(home.join(".dropbox").join("info.json"));
    }
    if let Some(appdata) = &env.appdata {
        info_paths.push(appdata.join("Dropbox").join("info.json"));
    }
    if let Some(local) = &env.local_appdata {
        info_paths.push(local.join("Dropbox").join("info.json"));
    }

    let mut roots = Vec::new();
    for path in info_paths {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(parsed) = serde_json::from_str::<DropboxInfoFile>(&raw) else {
            continue;
        };
        for acc in [parsed.personal, parsed.business].into_iter().flatten() {
            let trimmed = acc.path.trim();
            if !trimmed.is_empty() {
                roots.push(normalize_path(Path::new(trimmed)));
            }
        }
    }
    roots
}

fn detect_macos_cloud_storage(
    target_dir: &Path,
    cloud_storage: &Path,
    env: &DetectionEnv,
) -> Option<DetectedSyncFolder> {
    let rel = strip_prefix_compat(target_dir, cloud_storage, env.case_insensitive).ok()?;
    let first = rel.components().next()?;
    let name = first.as_os_str().to_string_lossy();
    let lower = name.to_ascii_lowercase();
    let provider = if lower == "dropbox" || lower.starts_with("dropbox-") {
        SyncedFolderProvider::Dropbox
    } else if lower == "onedrive" || lower.starts_with("onedrive-") {
        SyncedFolderProvider::OneDrive
    } else if lower.starts_with("googledrive") || lower.starts_with("google drive") {
        SyncedFolderProvider::GoogleDrive
    } else if lower.starts_with("nextcloud") {
        SyncedFolderProvider::Nextcloud
    } else if lower.starts_with("owncloud") {
        SyncedFolderProvider::OwnCloud
    } else if lower.starts_with("protondrive") || lower.starts_with("proton drive") {
        SyncedFolderProvider::ProtonDrive
    } else if lower.starts_with("pcloud") {
        SyncedFolderProvider::PCloud
    } else {
        return None;
    };
    Some(DetectedSyncFolder {
        provider,
        root_path: cloud_storage.join(first.as_os_str()),
    })
}

fn detect_by_ancestor_markers(target_dir: &Path) -> Option<DetectedSyncFolder> {
    for ancestor in target_dir.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        // Syncthing always creates `.stfolder` at the root of every synced folder.
        if ancestor.join(".stfolder").exists() {
            return Some(DetectedSyncFolder {
                provider: SyncedFolderProvider::Syncthing,
                root_path: ancestor.to_path_buf(),
            });
        }
        // Google Drive for Desktop virtual drive root marker (`My Drive` / localized + `.shortcut-targets-by-id`).
        if ancestor.join(".shortcut-targets-by-id").exists() {
            return Some(DetectedSyncFolder {
                provider: SyncedFolderProvider::GoogleDrive,
                root_path: ancestor.to_path_buf(),
            });
        }
        // Nextcloud / ownCloud desktop client stores `.sync_<hash>.db` in the sync root.
        if has_nextcloud_sync_db(ancestor) {
            let is_owncloud = ancestor
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().contains("owncloud"));
            return Some(DetectedSyncFolder {
                provider: if is_owncloud {
                    SyncedFolderProvider::OwnCloud
                } else {
                    SyncedFolderProvider::Nextcloud
                },
                root_path: ancestor.to_path_buf(),
            });
        }
    }
    None
}

fn has_nextcloud_sync_db(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if (name.starts_with(".sync_") || name.starts_with("._sync_")) && name.ends_with(".db") {
            return true;
        }
    }
    false
}

fn normalize_path(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_verbatim_prefix(canonical)
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

fn path_is_within(path: &Path, root: &Path, case_insensitive: bool) -> bool {
    if root.as_os_str().is_empty() {
        return false;
    }
    strip_prefix_compat(path, root, case_insensitive).is_ok()
}

fn strip_prefix_compat(
    path: &Path,
    root: &Path,
    case_insensitive: bool,
) -> std::result::Result<PathBuf, ()> {
    if !case_insensitive {
        return path
            .strip_prefix(root)
            .map(Path::to_path_buf)
            .map_err(|_| ());
    }
    let path_comps: Vec<_> = path.components().collect();
    let root_comps: Vec<_> = root.components().collect();
    if root_comps.is_empty() || path_comps.len() < root_comps.len() {
        return Err(());
    }
    for (a, b) in path_comps.iter().zip(root_comps.iter()) {
        if a.as_os_str().to_string_lossy().to_ascii_lowercase()
            != b.as_os_str().to_string_lossy().to_ascii_lowercase()
        {
            return Err(());
        }
    }
    let mut rest = PathBuf::new();
    for c in &path_comps[root_comps.len()..] {
        rest.push(c.as_os_str());
    }
    Ok(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_dropbox_from_info_json_even_in_custom_path() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let custom_dbx = dir.path().join("mnt").join("MySyncVaults");
        let vault_path = custom_dbx.join("Passwords").join("Personal.kdbx");
        fs::create_dir_all(home.join(".dropbox")).unwrap();
        fs::create_dir_all(vault_path.parent().unwrap()).unwrap();
        fs::write(&vault_path, b"dummy").unwrap();
        fs::write(
            home.join(".dropbox").join("info.json"),
            serde_json::json!({
                "personal": { "path": custom_dbx.display().to_string() }
            })
            .to_string(),
        )
        .unwrap();

        let env = DetectionEnv {
            home: Some(home),
            ..Default::default()
        };
        let detected = detect_synced_folder_with_env(&vault_path, &env).unwrap();
        assert_eq!(detected.provider, SyncedFolderProvider::Dropbox);
    }

    #[test]
    fn detects_onedrive_from_env_var() {
        let dir = tempfile::tempdir().unwrap();
        let od_root = dir.path().join("OneDriveCustom");
        let vault_path = od_root.join("Vaults").join("Main.kdbx");
        fs::create_dir_all(vault_path.parent().unwrap()).unwrap();
        fs::write(&vault_path, b"dummy").unwrap();

        let env = DetectionEnv {
            onedrive_vars: vec![od_root],
            ..Default::default()
        };
        let detected = detect_synced_folder_with_env(&vault_path, &env).unwrap();
        assert_eq!(detected.provider, SyncedFolderProvider::OneDrive);
    }

    #[test]
    fn detects_syncthing_and_nextcloud_by_ancestor_markers() {
        let dir = tempfile::tempdir().unwrap();
        let st_root = dir.path().join("SyncBox");
        let st_vault = st_root.join("nested").join("Vault.kdbx");
        fs::create_dir_all(st_root.join(".stfolder")).unwrap();
        fs::create_dir_all(st_vault.parent().unwrap()).unwrap();
        fs::write(&st_vault, b"dummy").unwrap();

        let detected = detect_synced_folder_with_env(&st_vault, &DetectionEnv::default()).unwrap();
        assert_eq!(detected.provider, SyncedFolderProvider::Syncthing);

        let nc_root = dir.path().join("CustomCloud");
        let nc_vault = nc_root.join("KeePass").join("Vault.kdbx");
        fs::create_dir_all(nc_vault.parent().unwrap()).unwrap();
        fs::write(nc_root.join(".sync_a1b2c3.db"), b"").unwrap();
        fs::write(&nc_vault, b"dummy").unwrap();

        let detected = detect_synced_folder_with_env(&nc_vault, &DetectionEnv::default()).unwrap();
        assert_eq!(detected.provider, SyncedFolderProvider::Nextcloud);
    }

    #[test]
    fn detects_macos_icloud_and_cloud_storage_and_home_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("Users").join("alice");
        let icloud_vault = home
            .join("Library")
            .join("Mobile Documents")
            .join("com~apple~CloudDocs")
            .join("Passwords")
            .join("Vault.kdbx");
        let gdrive_vault = home
            .join("Library")
            .join("CloudStorage")
            .join("GoogleDrive-alice@example.com")
            .join("My Drive")
            .join("Vault.kdbx");
        let od_macos = home
            .join("Library")
            .join("CloudStorage")
            .join("OneDrive-Personal")
            .join("Vault.kdbx");
        let home_dbx = home.join("Dropbox").join("Vault.kdbx");
        let plain_docs = home.join("Documents").join("Vault.kdbx");

        for p in [
            &icloud_vault,
            &gdrive_vault,
            &od_macos,
            &home_dbx,
            &plain_docs,
        ] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, b"dummy").unwrap();
        }

        let env = DetectionEnv {
            home: Some(home),
            ..Default::default()
        };
        assert_eq!(
            detect_synced_folder_with_env(&icloud_vault, &env)
                .unwrap()
                .provider,
            SyncedFolderProvider::ICloudDrive
        );
        assert_eq!(
            detect_synced_folder_with_env(&gdrive_vault, &env)
                .unwrap()
                .provider,
            SyncedFolderProvider::GoogleDrive
        );
        assert_eq!(
            detect_synced_folder_with_env(&od_macos, &env)
                .unwrap()
                .provider,
            SyncedFolderProvider::OneDrive
        );
        assert_eq!(
            detect_synced_folder_with_env(&home_dbx, &env)
                .unwrap()
                .provider,
            SyncedFolderProvider::Dropbox
        );
        assert!(detect_synced_folder_with_env(&plain_docs, &env).is_none());
    }
}
