//! Debug-build-only launch overrides for fast GUI inspection and automated verification.
//!
//! Compiled strictly under `#[cfg(debug_assertions)]` so release binaries contain none of
//! this code and never read credentials or UI-state overrides from environment variables.
//!
//! Supported environment variables:
//! - `KEEPASSZ_DEBUG_PASSWORD`: Auto-unlock the target vault (CLI arg or most-recent vault)
//!   directly into the workspace on the first frame, skipping the unlock screen animation.
//! - `KEEPASSZ_DEBUG_KEYFILE`: Optional keyfile path paired with `KEEPASSZ_DEBUG_PASSWORD`.
//! - `KEEPASSZ_DEBUG_THEME`: Override theme mode for this run (`system` | `light` | `dark`).
//! - `KEEPASSZ_DEBUG_LOCALE`: Override UI language for this run (`system` | `en` | `ja`).
//! - `KEEPASSZ_DEBUG_ZOOM`: Override UI zoom percent for this run (`75`–`200`, normalized).
//!
//!   These three never reach `config.json`; a new value picked in the app is still saved
//!   (see [`AppConfig::override_for_session`]).
//! - `KEEPASSZ_DEBUG_SELECT`: Case-insensitive title substring to select after auto-unlock.
//! - `KEEPASSZ_DEBUG_VIEW`: Initial screen/state after auto-unlock:
//!   - `workspace` (default)
//!   - `search` or `search:<query>` (focus search bar, optionally pre-populated)
//!   - `settings` or `settings:<general|vault|sync|browser|security|about>`
//!   - `new-item` (or `new`)
//!   - `edit`
//!   - `generator`

use std::path::{Path, PathBuf};

use keepassz_core::{AppConfig, EntryTemplate, ThemePreference, Vault, normalize_ui_zoom_percent};
use secrecy::SecretString;

use crate::settings_view::SettingsSection;
use crate::unlock::UnlockedVault;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DebugInitialView {
    Workspace,
    Search(Option<String>),
    Settings(SettingsSection),
    NewItem,
    NewItemTemplate(EntryTemplate),
    Edit,
    Generator,
}

#[derive(Debug, Clone)]
pub(crate) struct DebugLaunchOptions {
    pub password: Option<SecretString>,
    pub keyfile: Option<PathBuf>,
    pub theme: Option<ThemePreference>,
    pub locale: Option<Option<String>>,
    pub ui_zoom_percent: Option<u32>,
    pub select_query: Option<String>,
    pub initial_view: Option<DebugInitialView>,
}

impl DebugLaunchOptions {
    pub(crate) fn from_env() -> Self {
        let password = std::env::var("KEEPASSZ_DEBUG_PASSWORD")
            .ok()
            .filter(|v| !v.is_empty())
            .map(SecretString::from);
        let keyfile = std::env::var_os("KEEPASSZ_DEBUG_KEYFILE")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let theme = std::env::var("KEEPASSZ_DEBUG_THEME")
            .ok()
            .and_then(|v| parse_theme(&v));
        let locale = std::env::var("KEEPASSZ_DEBUG_LOCALE")
            .ok()
            .and_then(|v| parse_locale(&v));
        let ui_zoom_percent = std::env::var("KEEPASSZ_DEBUG_ZOOM")
            .ok()
            .and_then(|v| parse_zoom(&v));
        let select_query = std::env::var("KEEPASSZ_DEBUG_SELECT")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let initial_view = std::env::var("KEEPASSZ_DEBUG_VIEW")
            .ok()
            .and_then(|v| parse_view(&v));

        Self {
            password,
            keyfile,
            theme,
            locale,
            ui_zoom_percent,
            select_query,
            initial_view,
        }
    }

    /// Applies the theme / locale / zoom overrides for this run only: saving the config keeps
    /// the user's values unless they change that setting in the app.
    pub(crate) fn apply_to_config(&self, config: &mut AppConfig) {
        config.override_for_session(|config| {
            if let Some(theme) = self.theme {
                config.theme = theme;
            }
            if let Some(locale) = &self.locale {
                config.language = locale.clone();
            }
            if let Some(zoom) = self.ui_zoom_percent {
                config.ui_zoom_percent = zoom;
            }
        });
    }

    /// Attempt to open `vault_path` synchronously using `KEEPASSZ_DEBUG_PASSWORD`.
    /// Returns `None` if auto-unlock wasn't requested, no vault path was available, or opening failed.
    pub(crate) fn try_auto_unlock(&self, vault_path: Option<&Path>) -> Option<UnlockedVault> {
        let password = self.password.as_ref()?;
        let Some(path) = vault_path else {
            eprintln!("keepassz[debug]: KEEPASSZ_DEBUG_PASSWORD set, but no vault path provided");
            return None;
        };
        match Vault::open_file_with_sha256(path, password, self.keyfile.as_deref()) {
            Ok((vault, disk_sha256)) => Some(UnlockedVault {
                path: path.to_path_buf(),
                vault,
                disk_sha256: Some(disk_sha256),
                master_password: password.clone(),
                keyfile: self.keyfile.clone(),
                initial_sync_profile: None,
                reveal_sweep_ms: None,
                import_report: None,
            }),
            Err(err) => {
                eprintln!(
                    "keepassz[debug]: auto-unlock failed for {}: {err}",
                    path.display()
                );
                None
            }
        }
    }
}

fn parse_theme(raw: &str) -> Option<ThemePreference> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "system" => Some(ThemePreference::System),
        "dark" => Some(ThemePreference::Dark),
        "light" => Some(ThemePreference::Light),
        other if !other.is_empty() => {
            eprintln!("keepassz[debug]: ignoring unknown KEEPASSZ_DEBUG_THEME={raw:?}");
            None
        }
        _ => None,
    }
}

fn parse_locale(raw: &str) -> Option<Option<String>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "system" | "auto" | "default"
    ) {
        return Some(None);
    }
    match crate::i18n::normalize_supported_locale(trimmed) {
        Some(code) => Some(Some(code.to_string())),
        None => {
            eprintln!("keepassz[debug]: ignoring unknown KEEPASSZ_DEBUG_LOCALE={raw:?}");
            None
        }
    }
}

fn parse_zoom(raw: &str) -> Option<u32> {
    let trimmed = raw.trim().trim_end_matches('%');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.parse::<u32>() {
        Ok(pct) => Some(normalize_ui_zoom_percent(pct)),
        Err(_) => {
            eprintln!("keepassz[debug]: ignoring invalid KEEPASSZ_DEBUG_ZOOM={raw:?}");
            None
        }
    }
}

fn parse_view(raw: &str) -> Option<DebugInitialView> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed
        .strip_prefix("search:")
        .or_else(|| trimmed.strip_prefix("SEARCH:"))
    {
        let query = rest.trim();
        return Some(DebugInitialView::Search(
            (!query.is_empty()).then(|| query.to_string()),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(section) = lower.strip_prefix("settings:") {
        return parse_settings_section(section)
            .map(DebugInitialView::Settings)
            .or_else(|| {
                eprintln!("keepassz[debug]: ignoring unknown KEEPASSZ_DEBUG_VIEW={raw:?}");
                None
            });
    }
    if let Some(tpl) = lower
        .strip_prefix("new-item:")
        .or_else(|| lower.strip_prefix("new:"))
    {
        return EntryTemplate::from_id(tpl)
            .map(DebugInitialView::NewItemTemplate)
            .or_else(|| {
                eprintln!("keepassz[debug]: ignoring unknown KEEPASSZ_DEBUG_VIEW={raw:?}");
                None
            });
    }
    match lower.as_str() {
        "workspace" => Some(DebugInitialView::Workspace),
        "search" => Some(DebugInitialView::Search(None)),
        "settings" => Some(DebugInitialView::Settings(SettingsSection::General)),
        "new-item" | "new" => Some(DebugInitialView::NewItem),
        "edit" => Some(DebugInitialView::Edit),
        "generator" => Some(DebugInitialView::Generator),
        _ => {
            eprintln!("keepassz[debug]: ignoring unknown KEEPASSZ_DEBUG_VIEW={raw:?}");
            None
        }
    }
}

fn parse_settings_section(raw: &str) -> Option<SettingsSection> {
    match raw.trim() {
        "general" => Some(SettingsSection::General),
        "vault" => Some(SettingsSection::Vault),
        "sync" => Some(SettingsSection::Sync),
        "browser" => Some(SettingsSection::Browser),
        "security" => Some(SettingsSection::Security),
        "about" => Some(SettingsSection::About),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_theme_and_zoom_overrides() {
        assert_eq!(parse_theme("system"), Some(ThemePreference::System));
        assert_eq!(parse_theme("dark"), Some(ThemePreference::Dark));
        assert_eq!(parse_theme("LIGHT"), Some(ThemePreference::Light));
        assert_eq!(parse_theme("nope"), None);

        assert_eq!(parse_locale("system"), Some(None));
        assert_eq!(parse_locale("auto"), Some(None));
        assert_eq!(parse_locale("ja"), Some(Some("ja".into())));
        assert_eq!(parse_locale("ja_JP.UTF-8"), Some(Some("ja".into())));
        assert_eq!(parse_locale("en-US"), Some(Some("en".into())));
        assert_eq!(parse_locale("fr"), None);

        assert_eq!(parse_zoom("150"), Some(150));
        assert_eq!(parse_zoom("125%"), Some(125));
        assert_eq!(parse_zoom("999"), Some(200));
        assert_eq!(parse_zoom("abc"), None);
    }

    #[test]
    fn parses_initial_view_variants() {
        assert_eq!(parse_view("workspace"), Some(DebugInitialView::Workspace));
        assert_eq!(parse_view("search"), Some(DebugInitialView::Search(None)));
        assert_eq!(
            parse_view("search:GitHub"),
            Some(DebugInitialView::Search(Some("GitHub".to_string())))
        );
        assert_eq!(
            parse_view("settings"),
            Some(DebugInitialView::Settings(SettingsSection::General))
        );
        assert_eq!(
            parse_view("settings:browser"),
            Some(DebugInitialView::Settings(SettingsSection::Browser))
        );
        assert_eq!(
            parse_view("settings:security"),
            Some(DebugInitialView::Settings(SettingsSection::Security))
        );
        assert_eq!(parse_view("new-item"), Some(DebugInitialView::NewItem));
        assert_eq!(
            parse_view("new-item:credit_card"),
            Some(DebugInitialView::NewItemTemplate(EntryTemplate::CreditCard))
        );
        assert_eq!(parse_view("new-item:unknown"), None);
        assert_eq!(parse_view("edit"), Some(DebugInitialView::Edit));
        assert_eq!(parse_view("generator"), Some(DebugInitialView::Generator));
        assert_eq!(parse_view("settings:unknown"), None);
        assert_eq!(parse_view("bogus"), None);
    }
}
