use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, VaultError};
use crate::sync::SyncProfile;
use crate::vault::SortField;

/// Persisted main-window geometry restored across restarts and tray reopens.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedWindowBounds {
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
    /// Window origin in logical screen pixels (persisted and restored on Windows only;
    /// Wayland compositors manage window placement).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
}

/// Application color theme preference (`system`, `light`, or `dark`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    /// Automatically follow the OS light or dark appearance (updates live).
    #[default]
    System,
    /// Always use the light theme.
    Light,
    /// Always use the dark theme.
    Dark,
}

/// Visual style of the system tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayIconStyle {
    /// Branded teal padlock (default on Windows and Linux).
    Color,
    /// Single-tone silhouette padlock (default on macOS).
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

/// Light/dark variant used for the system tray icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrayIconTheme {
    /// Automatically follow the OS / taskbar light or dark theme (updates live).
    #[default]
    System,
    /// Icon tuned for a light panel or taskbar.
    Light,
    /// Icon tuned for a dark panel or taskbar.
    Dark,
}

/// Persisted collapsed state for collapsible sidebar sections.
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
    /// Application color theme (`system`, `light`, or `dark`). Defaults to `system`.
    #[serde(default)]
    pub theme: ThemePreference,
    /// UI language override (`"en"`, `"ja"`, …). `None` follows the OS language automatically.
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
    /// Serve KeePassXC-Browser requests (via `keepassz-proxy`) while the app runs. On by default.
    #[serde(default = "default_true")]
    pub browser_integration: bool,
    /// Browser manifest slot IDs explicitly enabled for KeePassZ (e.g. `"chromium"`, `"firefox"`,
    /// or `"chrome"` on Windows where Chrome/Brave/Vivaldi share one slot).
    #[serde(default)]
    pub browser_enabled_slots: Vec<String>,
    /// Browser manifest slot IDs explicitly turned off by the user so KeePassZ never re-enables
    /// them automatically on startup.
    #[serde(default)]
    pub browser_disabled_slots: Vec<String>,
    /// Automatically restore `browser_enabled_slots` if overwritten by another app (such as
    /// KeePassXC Desktop app writing its own manifests at startup). On by default.
    #[serde(default = "default_true")]
    pub browser_auto_restore: bool,
    /// After a master-password unlock, allow unlocking again with OS authentication
    /// (fingerprint / Touch ID / Windows Hello) until the app quits (on Windows, also after a
    /// restart: `quick_unlock_keep_after_restart`). On by default; only takes effect when
    /// system authentication is available.
    #[serde(default = "default_true")]
    pub quick_unlock: bool,
    /// Windows: keep Quick Unlock after KeePassZ or Windows restarts, with the master password
    /// saved on this PC behind a TPM-backed Windows Hello key. On by default; only takes effect
    /// with `quick_unlock`.
    #[serde(default = "default_true")]
    pub quick_unlock_keep_after_restart: bool,
    /// Keep KeePassZ running in the system tray when the window is closed. On by default;
    /// falls back to quitting when the desktop environment has no system tray host.
    #[serde(default = "default_true")]
    pub close_to_tray: bool,
    /// Visual style of the system tray icon (`color` or `monochrome`).
    #[serde(default)]
    pub tray_icon_style: TrayIconStyle,
    /// Light/dark variant of the system tray icon (`system`, `light`, or `dark`).
    #[serde(default)]
    pub tray_icon_theme: TrayIconTheme,
    /// Last saved main-window size, maximized state, and (on Windows) position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_bounds: Option<SavedWindowBounds>,
    /// Preferred item list sort field.
    #[serde(default, deserialize_with = "deserialize_sort_field")]
    pub sort: SortField,
    /// UI zoom in percent (`Ctrl` + `+` / `-` / `0`), one of [`UI_ZOOM_STEPS`].
    #[serde(default = "default_ui_zoom_percent")]
    pub ui_zoom_percent: u32,
    /// Collapsed state of sidebar navigation sections (`Categories`, `Groups`, `Tags`, `Others`).
    #[serde(default)]
    pub sidebar_collapsed: SidebarCollapsed,
    /// Settings overridden for this run only ([`AppConfig::override_for_session`]). Never
    /// serialized.
    #[serde(skip)]
    session_overrides: Vec<SessionOverride>,
}

/// One setting overridden for this run: its JSON field with the in-memory value and the value
/// `save` writes instead (`None` = field omitted).
#[derive(Debug, Clone)]
struct SessionOverride {
    key: String,
    session: Option<serde_json::Value>,
    persisted: Option<serde_json::Value>,
}

/// Zoom levels offered by the zoom shortcuts and the Settings stepper, in percent.
pub const UI_ZOOM_STEPS: [u32; 9] = [75, 80, 90, 100, 110, 125, 150, 175, 200];
pub const DEFAULT_UI_ZOOM_PERCENT: u32 = 100;

fn default_ui_zoom_percent() -> u32 {
    DEFAULT_UI_ZOOM_PERCENT
}

/// Clamps a (possibly hand-edited) zoom percentage into the supported range.
pub fn normalize_ui_zoom_percent(percent: u32) -> u32 {
    percent.clamp(UI_ZOOM_STEPS[0], UI_ZOOM_STEPS[UI_ZOOM_STEPS.len() - 1])
}

/// The next zoom step above (`zoom_in`) or below the current percentage, staying put at the ends.
/// A value between steps (e.g. hand-edited `95`) moves to the nearest step in that direction.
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

/// Skip sync profiles that no longer parse (e.g. a backend that was removed, such as SFTP)
/// instead of failing the whole config, which would reset every other setting to defaults.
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

/// The only clipboard auto-clear delay offered (besides never, stored as `0`).
pub const CLIPBOARD_CLEAR_SECS: u64 = 90;

fn default_clipboard_clear_secs() -> u64 {
    CLIPBOARD_CLEAR_SECS
}

fn default_auto_lock_minutes() -> u64 {
    15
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
            browser_enabled_slots: Vec::new(),
            browser_disabled_slots: Vec::new(),
            browser_auto_restore: true,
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
        // Migrate legacy `"dark_mode": true` configs written before `theme` existed.
        // Legacy `"dark_mode": false` (the old default) upgrades cleanly to `ThemePreference::System`.
        if value.get("theme").is_none()
            && value.get("dark_mode").and_then(|v| v.as_bool()) == Some(true)
        {
            config.theme = ThemePreference::Dark;
        }
        Ok(config)
    }
}

impl AppConfig {
    /// UI zoom factor (`1.0` = 100%).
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
            // Honor explicit XDG_CONFIG_HOME overrides (e.g. sandboxed test runs); otherwise use
            // the native macOS location `~/Library/Application Support/KeePassZ/config.json`.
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
        // Never cross-read the user's real `~/.config/keepassz/config.json` when `XDG_CONFIG_HOME`
        // explicitly isolates this run.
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
        // On macOS, transparently migrate an earlier `~/.config/keepassz/config.json` into
        // `~/Library/Application Support/KeePassZ/config.json` on first load.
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
        // Earlier versions offered 15/30/60s; any non-zero delay now means the standard one.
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

    /// Applies `change` for this run only (debug launch overrides such as theme or zoom). The app
    /// sees the new values, but `save` keeps writing the previous value of each setting `change`
    /// touched for as long as that setting still holds the overridden value. Changing it to
    /// anything else in the app is saved as usual.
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
                // Overridden twice: keep the value from disk.
                Some(o) => o.session = new.cloned(),
                None => self.session_overrides.push(SessionOverride {
                    key: key.clone(),
                    session: new.cloned(),
                    persisted: old.cloned(),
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

    /// The config as `save` writes it: settings still at their session override get the value
    /// they hid back.
    fn persisted_json(&self) -> serde_json::Value {
        let mut fields = self.json_fields();
        for o in &self.session_overrides {
            if fields.get(&o.key) != o.session.as_ref() {
                continue; // changed in the app since: save the new value
            }
            match &o.persisted {
                Some(value) => fields.insert(o.key.clone(), value.clone()),
                None => fields.remove(&o.key),
            };
        }
        serde_json::Value::Object(fields)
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

    /// Record a browser manifest slot as enabled for KeePassZ. Returns `true` if config changed.
    pub fn enable_browser_slot(&mut self, slot_id: &str) -> bool {
        let mut changed = false;
        let prev_disabled = self.browser_disabled_slots.len();
        self.browser_disabled_slots.retain(|s| s != slot_id);
        if self.browser_disabled_slots.len() != prev_disabled {
            changed = true;
        }
        if !self.browser_enabled_slots.iter().any(|s| s == slot_id) {
            self.browser_enabled_slots.push(slot_id.to_string());
            changed = true;
        }
        changed
    }

    /// Record a browser manifest slot as explicitly disabled by the user. Returns `true` if
    /// config changed.
    pub fn disable_browser_slot(&mut self, slot_id: &str) -> bool {
        let mut changed = false;
        let prev_enabled = self.browser_enabled_slots.len();
        self.browser_enabled_slots.retain(|s| s != slot_id);
        if self.browser_enabled_slots.len() != prev_enabled {
            changed = true;
        }
        if !self.browser_disabled_slots.iter().any(|s| s == slot_id) {
            self.browser_disabled_slots.push(slot_id.to_string());
            changed = true;
        }
        changed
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
        // Off-step values (hand-edited config) snap to the next step in that direction.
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

        // Unrelated changes are saved; the overridden settings keep their previous values.
        cfg.remember_vault(PathBuf::from("/vaults/a.kdbx"));
        cfg.save_to(&path).unwrap();
        let on_disk = saved();
        assert_eq!(on_disk.recent_vaults, [PathBuf::from("/vaults/a.kdbx")]);
        assert_eq!(on_disk.theme, ThemePreference::Light);
        assert_eq!(on_disk.language, None);
        assert_eq!(on_disk.ui_zoom_percent, 100);
        assert!(!fs::read_to_string(&path).unwrap().contains("\"language\""));

        // A setting changed in the app after the override is saved.
        cfg.ui_zoom_percent = 175;
        cfg.save_to(&path).unwrap();
        let on_disk = saved();
        assert_eq!(on_disk.ui_zoom_percent, 175);
        assert_eq!(on_disk.theme, ThemePreference::Light);

        // Overriding the same setting again still restores the value from disk.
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

        // Legacy default `"dark_mode": false` (no explicit `theme`) upgrades to `System`.
        let legacy_default: AppConfig =
            serde_json::from_str(r#"{"dark_mode": false}"#).expect("parse legacy default");
        assert_eq!(legacy_default.theme, ThemePreference::System);

        // Explicit `theme` always wins over any stale `dark_mode` field.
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
