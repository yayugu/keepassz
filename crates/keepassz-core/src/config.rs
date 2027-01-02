use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, VaultError};
use crate::sync::SyncProfile;
use crate::vault::SortField;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedWindowBounds {
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
    // Restored on Windows only; Wayland compositors manage window placement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayIconStyle {
    Color,
    Monochrome,
}

impl Default for TrayIconStyle {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Monochrome
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::Color
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayIconTheme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SidebarCollapsed {
    #[serde(default)]
    pub categories: bool,
    #[serde(default)]
    pub groups: bool,
    #[serde(default)]
    pub tags: bool,
    #[serde(default)]
    pub others: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub struct AppConfig {
    #[serde(default)]
    pub recent_vaults: Vec<PathBuf>,
    #[serde(default)]
    pub theme: ThemePreference,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default)]
    pub compact_density: bool,
    #[serde(default = "default_clipboard_clear_secs")]
    pub clipboard_clear_secs: u64,
    #[serde(default = "default_auto_lock_minutes")]
    pub auto_lock_minutes: u64,
    #[serde(default, deserialize_with = "deserialize_sync_profiles")]
    pub sync_profiles: BTreeMap<String, SyncProfile>,
    #[serde(default)]
    pub oauth_dropbox_app_key: String,
    #[serde(default)]
    pub oauth_google_client_id: String,
    #[serde(default)]
    pub oauth_google_client_secret: String,
    #[serde(default)]
    pub oauth_onedrive_client_id: String,
    #[serde(default = "default_true")]
    pub browser_integration: bool,
    #[serde(default = "default_true")]
    pub quick_unlock: bool,
    #[serde(default = "default_true")]
    pub quick_unlock_keep_after_restart: bool,
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    #[serde(default)]
    pub tray_icon_style: TrayIconStyle,
    #[serde(default)]
    pub tray_icon_theme: TrayIconTheme,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_bounds: Option<SavedWindowBounds>,
    #[serde(default, deserialize_with = "deserialize_sort_field")]
    pub sort: SortField,
    #[serde(default = "default_ui_zoom_percent")]
    pub ui_zoom_percent: u32,
    #[serde(default)]
    pub sidebar_collapsed: SidebarCollapsed,
    #[serde(skip)]
    session_overrides: Vec<SessionOverride>,
}

#[derive(Debug, Clone)]
struct SessionOverride {
    key: String,
    active_value: Option<serde_json::Value>,
    original_value: Option<serde_json::Value>,
}

pub const UI_ZOOM_STEPS: [u32; 9] = [75, 80, 90, 100, 110, 125, 150, 175, 200];
pub const DEFAULT_UI_ZOOM_PERCENT: u32 = 100;
const DEFAULT_AUTO_LOCK_MINUTES: u64 = 15;
const MAX_RECENT_VAULTS: usize = 10;

fn default_ui_zoom_percent() -> u32 {
    DEFAULT_UI_ZOOM_PERCENT
}

pub fn normalize_ui_zoom_percent(percent: u32) -> u32 {
    percent.clamp(UI_ZOOM_STEPS[0], UI_ZOOM_STEPS[UI_ZOOM_STEPS.len() - 1])
}

pub fn step_ui_zoom_percent(current: u32, zoom_in: bool) -> u32 {
    let current = normalize_ui_zoom_percent(current);
    if zoom_in {
        UI_ZOOM_STEPS
            .iter()
            .copied()
            .find(|&s| s > current)
            .unwrap_or(current)
    } else {
        UI_ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|&s| s < current)
            .unwrap_or(current)
    }
}

fn deserialize_sort_field<'de, D>(deserializer: D) -> std::result::Result<SortField, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum SortFieldCompat {
        Field(SortField),
        Legacy { field: SortField },
    }
    match SortFieldCompat::deserialize(deserializer)? {
        SortFieldCompat::Field(field) | SortFieldCompat::Legacy { field } => Ok(field),
    }
}

// Drop unparseable profiles (e.g. removed backends) rather than failing the whole config.
fn deserialize_sync_profiles<'de, D>(
    deserializer: D,
) -> std::result::Result<BTreeMap<String, SyncProfile>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = BTreeMap::<String, serde_json::Value>::deserialize(deserializer)?;
    Ok(raw
        .into_iter()
        .filter_map(|(key, value)| Some((key, serde_json::from_value(value).ok()?)))
        .collect())
}

fn default_true() -> bool {
    true
}

pub const CLIPBOARD_CLEAR_SECS: u64 = 90;

fn default_clipboard_clear_secs() -> u64 {
    CLIPBOARD_CLEAR_SECS
}

fn default_auto_lock_minutes() -> u64 {
    DEFAULT_AUTO_LOCK_MINUTES
}

fn apply_legacy_dark_mode_migration(raw: &serde_json::Value, config: &mut AppConfig) {
    let explicit_theme_missing = raw.get("theme").is_none();
    let legacy_dark_mode = raw.get("dark_mode").and_then(|v| v.as_bool()) == Some(true);
    if explicit_theme_missing && legacy_dark_mode {
        config.theme = ThemePreference::Dark;
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            recent_vaults: Vec::new(),
            theme: ThemePreference::default(),
            language: None,
            compact_density: false,
            clipboard_clear_secs: default_clipboard_clear_secs(),
            auto_lock_minutes: default_auto_lock_minutes(),
            sync_profiles: BTreeMap::new(),
            oauth_dropbox_app_key: String::new(),
            oauth_google_client_id: String::new(),
            oauth_google_client_secret: String::new(),
            oauth_onedrive_client_id: String::new(),
            browser_integration: true,
            quick_unlock: true,
            quick_unlock_keep_after_restart: true,
            close_to_tray: true,
            tray_icon_style: TrayIconStyle::default(),
            tray_icon_theme: TrayIconTheme::default(),
            window_bounds: None,
            sort: SortField::default(),
            ui_zoom_percent: DEFAULT_UI_ZOOM_PERCENT,
            sidebar_collapsed: SidebarCollapsed::default(),
            session_overrides: Vec::new(),
        }
    }
}

impl Serialize for AppConfig {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        Self::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for AppConfig {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let mut config = Self::deserialize(&value).map_err(serde::de::Error::custom)?;
        apply_legacy_dark_mode_migration(&value, &mut config);
        Ok(config)
    }
}

impl AppConfig {
    pub fn ui_zoom(&self) -> f32 {
        normalize_ui_zoom_percent(self.ui_zoom_percent) as f32 / 100.0
    }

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
        #[cfg(target_os = "macos")]
        {
            // Honor XDG_CONFIG_HOME (used by sandboxed test runs) before the native macOS path.
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
                && !xdg.is_empty()
            {
                return Some(PathBuf::from(xdg).join("keepassz").join("config.json"));
            }
            std::env::var("HOME")
                .ok()
                .filter(|h| !h.is_empty())
                .map(|h| {
                    PathBuf::from(h)
                        .join("Library")
                        .join("Application Support")
                        .join("KeePassZ")
                        .join("config.json")
                })
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
                && !xdg.is_empty()
            {
                return Some(PathBuf::from(xdg).join("keepassz").join("config.json"));
            }
            std::env::var("HOME")
                .ok()
                .filter(|h| !h.is_empty())
                .map(|h| {
                    PathBuf::from(h)
                        .join(".config")
                        .join("keepassz")
                        .join("config.json")
                })
        }
    }

    #[cfg(target_os = "macos")]
    fn legacy_macos_xdg_path() -> Option<PathBuf> {
        // Do not read the real ~/.config when XDG_CONFIG_HOME isolates this run.
        if std::env::var("XDG_CONFIG_HOME")
            .ok()
            .is_some_and(|v| !v.is_empty())
        {
            return None;
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .map(|h| {
                PathBuf::from(h)
                    .join(".config")
                    .join("keepassz")
                    .join("config.json")
            })
    }

    pub fn load() -> Self {
        let Some(path) = Self::default_path() else {
            return Self::default();
        };
        if let Ok(cfg) = Self::load_from(&path) {
            return cfg;
        }
        #[cfg(target_os = "macos")]
        if !path.exists()
            && let Some(legacy) = Self::legacy_macos_xdg_path()
            && legacy != path
            && let Ok(cfg) = Self::load_from(&legacy)
        {
            let _ = cfg.save_to(&path);
            return cfg;
        }
        Self::default()
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)?;
        let mut config: Self =
            serde_json::from_str(&raw).map_err(|e| VaultError::Config(e.to_string()))?;
        // Any non-zero legacy delay collapses to the single supported auto-clear duration.
        if config.clipboard_clear_secs != 0 {
            config.clipboard_clear_secs = CLIPBOARD_CLEAR_SECS;
        }
        Ok(config)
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
        let body = if self.session_overrides.is_empty() {
            serde_json::to_string_pretty(self)
        } else {
            serde_json::to_string_pretty(&self.persisted_json())
        }
        .map_err(|e| VaultError::Config(e.to_string()))?;
        fs::write(path, body)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    pub fn override_for_session(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.json_fields();
        change(self);
        let after = self.json_fields();
        let keys: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        for key in keys {
            let (old, new) = (before.get(key), after.get(key));
            if old == new {
                continue;
            }
            match self.session_overrides.iter_mut().find(|o| &o.key == key) {
                Some(entry) => entry.active_value = new.cloned(),
                None => self.session_overrides.push(SessionOverride {
                    key: key.clone(),
                    active_value: new.cloned(),
                    original_value: old.cloned(),
                }),
            }
        }
    }

    fn json_fields(&self) -> serde_json::Map<String, serde_json::Value> {
        match serde_json::to_value(self) {
            Ok(serde_json::Value::Object(fields)) => fields,
            _ => serde_json::Map::new(),
        }
    }

    fn persisted_json(&self) -> serde_json::Value {
        let mut fields = self.json_fields();
        for entry in &self.session_overrides {
            let still_at_override = fields.get(&entry.key) == entry.active_value.as_ref();
            if !still_at_override {
                continue;
            }
            match &entry.original_value {
                Some(value) => fields.insert(entry.key.clone(), value.clone()),
                None => fields.remove(&entry.key),
            };
        }
        serde_json::Value::Object(fields)
    }

    pub fn remember_vault(&mut self, vault_path: PathBuf) {
        self.recent_vaults.retain(|p| p != &vault_path);
        self.recent_vaults.insert(0, vault_path);
        self.recent_vaults.truncate(MAX_RECENT_VAULTS);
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
    #[test]
    fn ui_zoom_steps_and_clamping() {
        use super::{normalize_ui_zoom_percent, step_ui_zoom_percent};
        assert_eq!(step_ui_zoom_percent(100, true), 110);
        assert_eq!(step_ui_zoom_percent(100, false), 90);
        assert_eq!(step_ui_zoom_percent(200, true), 200);
        assert_eq!(step_ui_zoom_percent(75, false), 75);
        assert_eq!(step_ui_zoom_percent(95, true), 100);
        assert_eq!(step_ui_zoom_percent(95, false), 90);
        assert_eq!(normalize_ui_zoom_percent(10), 75);
        assert_eq!(normalize_ui_zoom_percent(900), 200);
        let cfg: super::AppConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(cfg.ui_zoom_percent, 100);
        assert_eq!(cfg.ui_zoom(), 1.0);
    }

    use super::*;

    #[test]
    fn session_overrides_are_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let saved = || AppConfig::load_from(&path).unwrap();

        let mut cfg = AppConfig {
            theme: ThemePreference::Light,
            ..AppConfig::default()
        };
        cfg.override_for_session(|c| {
            c.theme = ThemePreference::Dark;
            c.language = Some("ja".into());
            c.ui_zoom_percent = 150;
        });
        assert_eq!(cfg.theme, ThemePreference::Dark);

        cfg.remember_vault(PathBuf::from("/vaults/a.kdbx"));
        cfg.save_to(&path).unwrap();
        let on_disk = saved();
        assert_eq!(on_disk.recent_vaults, [PathBuf::from("/vaults/a.kdbx")]);
        assert_eq!(on_disk.theme, ThemePreference::Light);
        assert_eq!(on_disk.language, None);
        assert_eq!(on_disk.ui_zoom_percent, 100);
        assert!(!fs::read_to_string(&path).unwrap().contains("\"language\""));

        cfg.ui_zoom_percent = 175;
        cfg.save_to(&path).unwrap();
        let on_disk = saved();
        assert_eq!(on_disk.ui_zoom_percent, 175);
        assert_eq!(on_disk.theme, ThemePreference::Light);

        cfg.override_for_session(|c| c.theme = ThemePreference::System);
        cfg.save_to(&path).unwrap();
        assert_eq!(saved().theme, ThemePreference::Light);
    }

    #[test]
    fn close_to_tray_defaults_to_true_and_round_trips() {
        assert!(AppConfig::default().close_to_tray);

        let legacy: AppConfig = serde_json::from_str("{}").expect("parse legacy config");
        assert!(legacy.close_to_tray);

        let mut cfg = AppConfig::default();
        cfg.close_to_tray = false;
        cfg.tray_icon_style = TrayIconStyle::Monochrome;
        cfg.tray_icon_theme = TrayIconTheme::Dark;
        cfg.window_bounds = Some(SavedWindowBounds {
            width: 1360.0,
            height: 820.0,
            maximized: true,
            x: Some(120.0),
            y: Some(80.0),
        });
        let json = serde_json::to_string(&cfg).expect("serialize config");
        let parsed: AppConfig = serde_json::from_str(&json).expect("deserialize config");
        assert!(!parsed.close_to_tray);
        assert_eq!(parsed.tray_icon_style, TrayIconStyle::Monochrome);
        assert_eq!(parsed.tray_icon_theme, TrayIconTheme::Dark);
        assert_eq!(parsed.window_bounds, cfg.window_bounds);
    }

    #[test]
    fn unknown_sync_backend_is_dropped_without_resetting_config() {
        let json = r#"{
            "dark_mode": true,
            "sync_profiles": {
                "/vaults/old.kdbx": {
                    "backend": { "kind": "sftp", "host": "h", "username": "u", "remote_path": "/v.kdbx" }
                },
                "/vaults/local.kdbx": {
                    "backend": { "kind": "local_folder", "remote_path": "/mnt/share/v.kdbx" }
                },
                "/vaults/dav.kdbx": {
                    "backend": { "kind": "web_dav", "url": "https://dav.example.com/v.kdbx" },
                    "auto_sync": false
                }
            }
        }"#;
        let cfg: AppConfig = serde_json::from_str(json).expect("config still parses");
        assert_eq!(cfg.theme, ThemePreference::Dark);
        assert_eq!(cfg.sync_profiles.len(), 1);
        let dav = &cfg.sync_profiles["/vaults/dav.kdbx"];
        assert_eq!(dav.backend.kind(), crate::sync::SyncBackendKind::WebDav);
        assert!(!dav.auto_sync);
    }

    #[test]
    fn tray_icon_defaults_follow_platform() {
        let legacy: AppConfig = serde_json::from_str("{}").expect("parse legacy config");
        assert_eq!(legacy.tray_icon_theme, TrayIconTheme::System);
        assert!(legacy.window_bounds.is_none());
        #[cfg(target_os = "macos")]
        assert_eq!(legacy.tray_icon_style, TrayIconStyle::Monochrome);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(legacy.tray_icon_style, TrayIconStyle::Color);
    }

    #[test]
    fn sort_field_deserializes_new_and_legacy_config_formats() {
        let legacy: AppConfig =
            serde_json::from_str(r#"{"sort": {"field": "modified", "direction": "descending"}}"#)
                .expect("parse legacy sort object");
        assert_eq!(legacy.sort, SortField::Modified);

        let modern: AppConfig =
            serde_json::from_str(r#"{"sort": "frequently_used"}"#).expect("parse sort string");
        assert_eq!(modern.sort, SortField::FrequentlyUsed);

        let json = serde_json::to_string(&modern).expect("serialize config");
        assert!(json.contains(r#""sort":"frequently_used""#));
    }

    #[test]
    fn theme_preference_defaults_to_system_and_migrates_legacy_dark_mode() {
        assert_eq!(AppConfig::default().theme, ThemePreference::System);

        let empty: AppConfig = serde_json::from_str("{}").expect("parse empty config");
        assert_eq!(empty.theme, ThemePreference::System);

        let legacy_dark: AppConfig =
            serde_json::from_str(r#"{"dark_mode": true}"#).expect("parse legacy dark");
        assert_eq!(legacy_dark.theme, ThemePreference::Dark);

        let legacy_default: AppConfig =
            serde_json::from_str(r#"{"dark_mode": false}"#).expect("parse legacy default");
        assert_eq!(legacy_default.theme, ThemePreference::System);

        let explicit_light: AppConfig =
            serde_json::from_str(r#"{"theme": "light", "dark_mode": true}"#)
                .expect("parse explicit light");
        assert_eq!(explicit_light.theme, ThemePreference::Light);

        let mut cfg = AppConfig::default();
        cfg.theme = ThemePreference::Light;
        let json = serde_json::to_string(&cfg).expect("serialize config");
        assert!(json.contains(r#""theme":"light""#));
        assert!(!json.contains("dark_mode"));
        let roundtrip: AppConfig = serde_json::from_str(&json).expect("round-trip config");
        assert_eq!(roundtrip.theme, ThemePreference::Light);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_default_path_uses_application_support_unless_xdg_overridden() {
        let path = AppConfig::default_path().expect("default path on macOS");
        if std::env::var("XDG_CONFIG_HOME")
            .ok()
            .is_some_and(|v| !v.is_empty())
        {
            assert!(path.ends_with("keepassz/config.json"));
        } else {
            assert!(
                path.ends_with("Library/Application Support/KeePassZ/config.json"),
                "unexpected macOS config path: {}",
                path.display()
            );
        }
    }
}
