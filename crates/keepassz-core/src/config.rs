use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, VaultError};
use crate::sync::SyncProfile;
use crate::vault::SortSpec;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub recent_vaults: Vec<PathBuf>,
    #[serde(default)]
    pub dark_mode: bool,
    #[serde(default)]
    pub compact_density: bool,
    #[serde(default = "default_clipboard_clear_secs")]
    pub clipboard_clear_secs: u64,
    #[serde(default = "default_auto_lock_minutes")]
    pub auto_lock_minutes: u64,
    #[serde(default)]
    pub sync_profiles: BTreeMap<String, SyncProfile>,
    #[serde(default)]
    pub oauth_dropbox_app_key: String,
    #[serde(default)]
    pub oauth_google_client_id: String,
    #[serde(default)]
    pub oauth_google_client_secret: String,
    /// Serve KeePassXC-Browser requests (via `keepassz-proxy`) while the app runs. On by default.
    #[serde(default = "default_true")]
    pub browser_integration: bool,
    /// After a master-password unlock, allow unlocking again with OS authentication
    /// (fingerprint / Touch ID / Windows Hello) until the app quits. On by default; only
    /// takes effect when system authentication is available.
    #[serde(default = "default_true")]
    pub quick_unlock: bool,
    /// Keep KeePassZ running in the system tray when the window is closed. On by default;
    /// falls back to quitting when the desktop environment has no system tray host.
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Preferred item list sort field and direction.
    #[serde(default)]
    pub sort: SortSpec,
}

fn default_true() -> bool {
    true
}

fn default_clipboard_clear_secs() -> u64 {
    30
}

fn default_auto_lock_minutes() -> u64 {
    15
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            recent_vaults: Vec::new(),
            dark_mode: false,
            compact_density: false,
            clipboard_clear_secs: default_clipboard_clear_secs(),
            auto_lock_minutes: default_auto_lock_minutes(),
            sync_profiles: BTreeMap::new(),
            oauth_dropbox_app_key: String::new(),
            oauth_google_client_id: String::new(),
            oauth_google_client_secret: String::new(),
            browser_integration: true,
            quick_unlock: true,
            close_to_tray: true,
            sort: SortSpec::default(),
        }
    }
}

impl AppConfig {
    pub fn default_path() -> Option<PathBuf> {
        #[cfg(windows)]
        {
            if let Some(appdata) = std::env::var_os("APPDATA").filter(|p| !p.is_empty()) {
                return Some(PathBuf::from(appdata).join("keepassz").join("config.json"));
            }
            if let Some(profile) = std::env::var_os("USERPROFILE").filter(|p| !p.is_empty()) {
                return Some(
                    PathBuf::from(profile)
                        .join(".config")
                        .join("keepassz")
                        .join("config.json"),
                );
            }
            None
        }
        #[cfg(not(windows))]
        {
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
                && !xdg.is_empty()
            {
                return Some(PathBuf::from(xdg).join("keepassz").join("config.json"));
            }
            std::env::var("HOME")
                .ok()
                .filter(|h| !h.is_empty())
                .map(|h| PathBuf::from(h).join(".config").join("keepassz").join("config.json"))
        }
    }

    pub fn load() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        Self::load_from(&path).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)?;
        serde_json::from_str(&raw).map_err(|e| VaultError::Config(e.to_string()))
    }

    pub fn save(&self) -> Result<()> {
        let Some(path) = Self::default_path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let body =
            serde_json::to_string_pretty(self).map_err(|e| VaultError::Config(e.to_string()))?;
        fs::write(path, body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn remember_vault(&mut self, vault_path: PathBuf) {
        self.recent_vaults.retain(|p| p != &vault_path);
        self.recent_vaults.insert(0, vault_path);
        self.recent_vaults.truncate(10);
    }

    pub fn vault_key(vault_path: &Path) -> String {
        fs::canonicalize(vault_path)
            .unwrap_or_else(|_| vault_path.to_path_buf())
            .display()
            .to_string()
    }

    pub fn get_sync_profile(&self, vault_path: &Path) -> Option<&SyncProfile> {
        let key = Self::vault_key(vault_path);
        self.sync_profiles
            .get(&key)
            .or_else(|| self.sync_profiles.get(&vault_path.display().to_string()))
    }

    pub fn set_sync_profile(&mut self, vault_path: &Path, profile: SyncProfile) {
        let key = Self::vault_key(vault_path);
        self.sync_profiles.insert(key, profile);
    }

    pub fn remove_sync_profile(&mut self, vault_path: &Path) {
        let key = Self::vault_key(vault_path);
        self.sync_profiles.remove(&key);
        self.sync_profiles.remove(&vault_path.display().to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_to_tray_defaults_to_true_and_round_trips() {
        assert!(AppConfig::default().close_to_tray);

        let legacy: AppConfig = serde_json::from_str("{}").expect("parse legacy config");
        assert!(legacy.close_to_tray);

        let mut cfg = AppConfig::default();
        cfg.close_to_tray = false;
        let json = serde_json::to_string(&cfg).expect("serialize config");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize config");
        assert!(!parsed.close_to_tray);
    }
}
