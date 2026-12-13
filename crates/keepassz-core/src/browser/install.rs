//! Native messaging host manifest installation for KeePassXC-Browser.
//!
//! The extension always connects to the host named `org.keepassxc.keepassxc_browser`, so
//! enabling KeePassZ for a browser replaces an existing KeePassXC manifest. That manifest is
//! kept as `<name>.json.keepassz-backup` and restored when KeePassZ is disabled again.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::protocol::{
    CHROME_EXTENSION_ORIGINS, FIREFOX_EXTENSION_ID, KPZ_CHROME_EXTENSION_ORIGINS,
    KPZ_FIREFOX_EXTENSION_ID, KPZ_NATIVE_HOST_NAME, NATIVE_HOST_NAME,
};

pub const PROXY_BINARY_NAME: &str = if cfg!(windows) {
    "keepassz-proxy.exe"
} else {
    "keepassz-proxy"
};
#[cfg(not(windows))]
const BACKUP_SUFFIX: &str = ".keepassz-backup";
#[cfg(windows)]
const WIN_BACKUP_VALUE: &str = "keepassz-backup";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SupportedBrowser {
    Chromium,
    Chrome,
    Brave,
    Vivaldi,
    Edge,
    Firefox,
    LibreWolf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManifestStatus {
    NotInstalled,
    /// Points at a `keepassz-proxy`.
    KeePassZ {
        path: String,
    },
    /// Owned by another app (usually KeePassXC Desktop app's `keepassxc-proxy`).
    Other {
        path: String,
    },
}

/// One independent native-messaging manifest location (file or registry key) on the current OS.
///
/// On Windows, Google Chrome, Brave, and Vivaldi all share Chrome's HKCU `NativeMessagingHosts`
/// registry key, so they are represented as a single `"chrome"` slot instead of three separate rows
/// that mutate together. On Linux and macOS each browser has its own manifest directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserSlot {
    /// Stable slot ID persisted in `AppConfig` (e.g. `"chrome"`, `"chromium"`, `"firefox"`).
    pub id: &'static str,
    /// Representative browser used to read, install, and uninstall this slot's manifest.
    pub primary: SupportedBrowser,
    /// All supported browsers sharing this manifest slot on the current platform.
    pub browsers: &'static [SupportedBrowser],
}

#[cfg(windows)]
pub const BROWSER_SLOTS: &[BrowserSlot] = &[
    BrowserSlot {
        id: "chrome",
        primary: SupportedBrowser::Chrome,
        browsers: &[
            SupportedBrowser::Chrome,
            SupportedBrowser::Brave,
            SupportedBrowser::Vivaldi,
        ],
    },
    BrowserSlot {
        id: "chromium",
        primary: SupportedBrowser::Chromium,
        browsers: &[SupportedBrowser::Chromium],
    },
    BrowserSlot {
        id: "edge",
        primary: SupportedBrowser::Edge,
        browsers: &[SupportedBrowser::Edge],
    },
    BrowserSlot {
        id: "firefox",
        primary: SupportedBrowser::Firefox,
        browsers: &[SupportedBrowser::Firefox, SupportedBrowser::LibreWolf],
    },
];

#[cfg(not(windows))]
pub const BROWSER_SLOTS: &[BrowserSlot] = &[
    BrowserSlot {
        id: "chromium",
        primary: SupportedBrowser::Chromium,
        browsers: &[SupportedBrowser::Chromium],
    },
    BrowserSlot {
        id: "chrome",
        primary: SupportedBrowser::Chrome,
        browsers: &[SupportedBrowser::Chrome],
    },
    BrowserSlot {
        id: "brave",
        primary: SupportedBrowser::Brave,
        browsers: &[SupportedBrowser::Brave],
    },
    BrowserSlot {
        id: "vivaldi",
        primary: SupportedBrowser::Vivaldi,
        browsers: &[SupportedBrowser::Vivaldi],
    },
    BrowserSlot {
        id: "edge",
        primary: SupportedBrowser::Edge,
        browsers: &[SupportedBrowser::Edge],
    },
    BrowserSlot {
        id: "firefox",
        primary: SupportedBrowser::Firefox,
        browsers: &[SupportedBrowser::Firefox],
    },
    BrowserSlot {
        id: "librewolf",
        primary: SupportedBrowser::LibreWolf,
        browsers: &[SupportedBrowser::LibreWolf],
    },
];

/// Snapshot of a [`BrowserSlot`]'s detected browsers and current native-messaging registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserSlotState {
    pub slot: &'static BrowserSlot,
    pub detected: Vec<SupportedBrowser>,
    pub status: ManifestStatus,
    pub has_backup: bool,
}

impl BrowserSlotState {
    pub fn is_detected(&self) -> bool {
        !self.detected.is_empty()
    }

    pub fn is_shared_group(&self) -> bool {
        self.slot.browsers.len() > 1
    }

    pub fn is_keepassz(&self) -> bool {
        matches!(self.status, ManifestStatus::KeePassZ { .. })
    }

    pub fn is_other(&self) -> bool {
        matches!(self.status, ManifestStatus::Other { .. })
    }

    pub fn is_keepassxc(&self) -> bool {
        matches!(
            &self.status,
            ManifestStatus::Other { path } if path.to_ascii_lowercase().contains("keepassxc")
        )
    }

    /// Human-readable label for this slot.
    pub fn display_label(&self) -> String {
        self.slot.primary.label().to_string()
    }
}

pub fn browser_slots() -> &'static [BrowserSlot] {
    BROWSER_SLOTS
}

pub fn slot_by_id(id: &str) -> Option<&'static BrowserSlot> {
    BROWSER_SLOTS.iter().find(|s| s.id == id)
}

pub fn slot_for_browser(browser: SupportedBrowser) -> &'static BrowserSlot {
    BROWSER_SLOTS
        .iter()
        .find(|s| s.browsers.contains(&browser))
        .expect("every SupportedBrowser belongs to a BrowserSlot")
}

pub fn browser_slot_states() -> Vec<BrowserSlotState> {
    BROWSER_SLOTS
        .iter()
        .map(|slot| {
            let detected = slot
                .browsers
                .iter()
                .copied()
                .filter(|b| b.is_detected())
                .collect();
            BrowserSlotState {
                slot,
                detected,
                status: manifest_status(slot.primary),
                has_backup: has_backup(slot.primary),
            }
        })
        .collect()
}

/// `$KEEPASSZ_BROWSER_HOME` overrides `$HOME` for manifest locations (used by tests and the
/// dev sandbox so Firefox's `~/.mozilla` is never touched).
#[cfg(not(windows))]
fn home() -> Option<PathBuf> {
    std::env::var_os("KEEPASSZ_BROWSER_HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("HOME"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".config")))
}

#[cfg(windows)]
fn win_local_app_data() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("KEEPASSZ_BROWSER_HOME").filter(|h| !h.is_empty()) {
        return Some(PathBuf::from(h).join("AppData").join("Local"));
    }
    std::env::var_os("LOCALAPPDATA")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

#[cfg(windows)]
fn win_roaming_app_data() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("KEEPASSZ_BROWSER_HOME").filter(|h| !h.is_empty()) {
        return Some(PathBuf::from(h).join("AppData").join("Roaming"));
    }
    std::env::var_os("APPDATA")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

impl SupportedBrowser {
    pub const ALL: [SupportedBrowser; 7] = [
        SupportedBrowser::Chromium,
        SupportedBrowser::Chrome,
        SupportedBrowser::Brave,
        SupportedBrowser::Vivaldi,
        SupportedBrowser::Edge,
        SupportedBrowser::Firefox,
        SupportedBrowser::LibreWolf,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SupportedBrowser::Chromium => "Chromium",
            SupportedBrowser::Chrome => "Google Chrome",
            SupportedBrowser::Brave => "Brave",
            SupportedBrowser::Vivaldi => "Vivaldi",
            SupportedBrowser::Edge => "Microsoft Edge",
            SupportedBrowser::Firefox => "Firefox",
            SupportedBrowser::LibreWolf => "LibreWolf",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            SupportedBrowser::Chromium => "chromium",
            SupportedBrowser::Chrome => "chrome",
            SupportedBrowser::Brave => "brave",
            SupportedBrowser::Vivaldi => "vivaldi",
            SupportedBrowser::Edge => "edge",
            SupportedBrowser::Firefox => "firefox",
            SupportedBrowser::LibreWolf => "librewolf",
        }
    }

    pub fn is_firefox_family(self) -> bool {
        matches!(
            self,
            SupportedBrowser::Firefox | SupportedBrowser::LibreWolf
        )
    }

    /// Browser profile root; its existence is how we detect an installed browser.
    pub fn profile_root(self) -> Option<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            let support = home()?.join("Library").join("Application Support");
            Some(match self {
                SupportedBrowser::Chromium => support.join("Chromium"),
                SupportedBrowser::Chrome => support.join("Google").join("Chrome"),
                SupportedBrowser::Brave => support.join("BraveSoftware").join("Brave-Browser"),
                SupportedBrowser::Vivaldi => support.join("Vivaldi"),
                SupportedBrowser::Edge => support.join("Microsoft Edge"),
                SupportedBrowser::Firefox => support.join("Mozilla"),
                SupportedBrowser::LibreWolf => support.join("LibreWolf"),
            })
        }
        #[cfg(windows)]
        {
            Some(match self {
                SupportedBrowser::Chromium => {
                    win_local_app_data()?.join("Chromium").join("User Data")
                }
                SupportedBrowser::Chrome => win_local_app_data()?
                    .join("Google")
                    .join("Chrome")
                    .join("User Data"),
                SupportedBrowser::Brave => win_local_app_data()?
                    .join("BraveSoftware")
                    .join("Brave-Browser")
                    .join("User Data"),
                SupportedBrowser::Vivaldi => {
                    win_local_app_data()?.join("Vivaldi").join("User Data")
                }
                SupportedBrowser::Edge => win_local_app_data()?
                    .join("Microsoft")
                    .join("Edge")
                    .join("User Data"),
                SupportedBrowser::Firefox => {
                    win_roaming_app_data()?.join("Mozilla").join("Firefox")
                }
                SupportedBrowser::LibreWolf => win_roaming_app_data()?.join("librewolf"),
            })
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            Some(match self {
                SupportedBrowser::Chromium => config_home()?.join("chromium"),
                SupportedBrowser::Chrome => config_home()?.join("google-chrome"),
                SupportedBrowser::Brave => {
                    config_home()?.join("BraveSoftware").join("Brave-Browser")
                }
                SupportedBrowser::Vivaldi => config_home()?.join("vivaldi"),
                SupportedBrowser::Edge => config_home()?.join("microsoft-edge"),
                SupportedBrowser::Firefox => home()?.join(".mozilla"),
                SupportedBrowser::LibreWolf => home()?.join(".librewolf"),
            })
        }
    }

    pub fn manifest_dir(self) -> Option<PathBuf> {
        #[cfg(windows)]
        {
            // Chrome/Brave/Vivaldi share Chrome's HKCU key, and Firefox/LibreWolf share Mozilla's.
            let slot = match self {
                SupportedBrowser::Chrome | SupportedBrowser::Brave | SupportedBrowser::Vivaldi => {
                    "chrome"
                }
                SupportedBrowser::Firefox | SupportedBrowser::LibreWolf => "firefox",
                other => other.key(),
            };
            Some(
                win_roaming_app_data()?
                    .join("keepassz")
                    .join("native-messaging")
                    .join(slot),
            )
        }
        #[cfg(not(windows))]
        {
            let root = self.profile_root()?;
            Some(if self.is_firefox_family() {
                if cfg!(target_os = "macos") {
                    root.join("NativeMessagingHosts")
                } else {
                    root.join("native-messaging-hosts")
                }
            } else {
                root.join("NativeMessagingHosts")
            })
        }
    }

    pub fn manifest_path(self) -> Option<PathBuf> {
        Some(
            self.manifest_dir()?
                .join(format!("{NATIVE_HOST_NAME}.json")),
        )
    }

    pub fn kpz_manifest_path(self) -> Option<PathBuf> {
        Some(
            self.manifest_dir()?
                .join(format!("{KPZ_NATIVE_HOST_NAME}.json")),
        )
    }

    pub fn is_detected(self) -> bool {
        #[cfg(windows)]
        {
            self.profile_root().is_some_and(|p| p.is_dir())
        }
        #[cfg(target_os = "macos")]
        {
            if matches!(self, SupportedBrowser::Firefox) {
                let fx = home()
                    .map(|h| {
                        h.join("Library")
                            .join("Application Support")
                            .join("Firefox")
                    })
                    .is_some_and(|p| p.is_dir());
                return fx
                    || self
                        .profile_root()
                        .is_some_and(|p| dir_has_non_manifest_entry(&p, "NativeMessagingHosts"));
            }
            self.profile_root()
                .is_some_and(|p| dir_has_non_manifest_entry(&p, "NativeMessagingHosts"))
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            match self {
                // Firefox 147+ moved profiles to `$XDG_CONFIG_HOME/mozilla/firefox` while still
                // reading native-messaging manifests from `~/.mozilla/native-messaging-hosts/`.
                SupportedBrowser::Firefox => {
                    home().is_some_and(|h| h.join(".mozilla").join("firefox").is_dir())
                        || config_home().is_some_and(|c| c.join("mozilla").join("firefox").is_dir())
                }
                SupportedBrowser::LibreWolf => {
                    home().is_some_and(|h| {
                        dir_has_non_manifest_entry(&h.join(".librewolf"), "native-messaging-hosts")
                    }) || config_home().is_some_and(|c| c.join("librewolf").is_dir())
                }
                // Ignore stub directories that contain *only* `NativeMessagingHosts/` created by
                // other password managers (e.g. 1Password, Omarchy) for browsers not installed.
                _ => self
                    .profile_root()
                    .is_some_and(|p| dir_has_non_manifest_entry(&p, "NativeMessagingHosts")),
            }
        }
    }
}

#[cfg(not(windows))]
fn dir_has_non_manifest_entry(dir: &Path, manifest_subdir: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries
        .flatten()
        .any(|e| e.file_name() != std::ffi::OsStr::new(manifest_subdir))
}

/// Default proxy location: next to the running `keepassz` executable.
pub fn default_proxy_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidate = exe.parent()?.join(PROXY_BINARY_NAME);
    candidate.is_file().then_some(candidate)
}

pub fn manifest_json(browser: SupportedBrowser, proxy_path: &Path) -> Value {
    let mut v = json!({
        "name": NATIVE_HOST_NAME,
        "description": "KeePassZ integration with KeePassXC-Browser (native messaging)",
        "path": proxy_path.display().to_string(),
        "type": "stdio",
    });
    if browser.is_firefox_family() {
        v["allowed_extensions"] = json!([FIREFOX_EXTENSION_ID]);
    } else {
        v["allowed_origins"] = json!(CHROME_EXTENSION_ORIGINS);
    }
    v
}

pub fn kpz_manifest_json(browser: SupportedBrowser, proxy_path: &Path) -> Value {
    let mut v = json!({
        "name": KPZ_NATIVE_HOST_NAME,
        "description": "KeePassZ Browser Extension (native messaging)",
        "path": proxy_path.display().to_string(),
        "type": "stdio",
    });
    if browser.is_firefox_family() {
        v["allowed_extensions"] = json!([KPZ_FIREFOX_EXTENSION_ID]);
    } else {
        v["allowed_origins"] = json!(KPZ_CHROME_EXTENSION_ORIGINS);
    }
    v
}

fn manifest_proxy_path(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    v.get("path").and_then(Value::as_str).map(str::to_string)
}

fn is_keepassz_proxy(path: &str) -> bool {
    Path::new(path).file_name().is_some_and(|n| {
        n.to_string_lossy()
            .to_ascii_lowercase()
            .starts_with("keepassz-proxy")
    })
}

#[cfg(windows)]
mod win_reg {
    use super::*;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
        REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteValueW,
        RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    struct RegKey(HKEY);

    impl Drop for RegKey {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }

    fn wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn err_from_win32(code: WIN32_ERROR) -> io::Error {
        io::Error::from_raw_os_error(code.0 as i32)
    }

    pub fn subkey_for(browser: SupportedBrowser) -> String {
        subkey_for_host(browser, NATIVE_HOST_NAME)
    }

    pub fn subkey_for_host(browser: SupportedBrowser, host_name: &str) -> String {
        let base = match browser {
            SupportedBrowser::Chrome | SupportedBrowser::Brave | SupportedBrowser::Vivaldi => {
                format!(r"Software\Google\Chrome\NativeMessagingHosts\{host_name}")
            }
            SupportedBrowser::Chromium => {
                format!(r"Software\Chromium\NativeMessagingHosts\{host_name}")
            }
            SupportedBrowser::Edge => {
                format!(r"Software\Microsoft\Edge\NativeMessagingHosts\{host_name}")
            }
            SupportedBrowser::Firefox | SupportedBrowser::LibreWolf => {
                format!(r"Software\Mozilla\NativeMessagingHosts\{host_name}")
            }
        };
        if let Ok(prefix) = std::env::var("KEEPASSZ_BROWSER_REG_PREFIX")
            && !prefix.is_empty()
        {
            format!(r"{prefix}\{base}")
        } else {
            base
        }
    }

    pub fn read_value(subkey: &str, name: &str) -> Option<String> {
        let sub_w = wide_null(subkey);
        let name_w = wide_null(name);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let _guard = RegKey(hkey);

        let mut val_type = REG_VALUE_TYPE::default();
        let mut bytes_len = 0u32;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&mut val_type),
                None,
                Some(&mut bytes_len),
            )
        };
        if rc != ERROR_SUCCESS || bytes_len == 0 {
            return None;
        }
        let mut buf = vec![0u16; (bytes_len as usize).div_ceil(2)];
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&mut val_type),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut bytes_len),
            )
        };
        if rc != ERROR_SUCCESS {
            return None;
        }
        let u16_len = (bytes_len as usize) / 2;
        buf.truncate(u16_len);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        Some(String::from_utf16_lossy(&buf))
    }

    pub fn write_value(subkey: &str, name: &str, value: &str) -> io::Result<()> {
        let sub_w = wide_null(subkey);
        let name_w = wide_null(name);
        let val_w = wide_null(value);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(err_from_win32(rc));
        }
        let _guard = RegKey(hkey);
        let bytes =
            unsafe { std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2) };
        let rc =
            unsafe { RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), Some(0), REG_SZ, Some(bytes)) };
        if rc != ERROR_SUCCESS {
            return Err(err_from_win32(rc));
        }
        Ok(())
    }

    pub fn delete_value(subkey: &str, name: &str) -> io::Result<()> {
        let sub_w = wide_null(subkey);
        let name_w = wide_null(name);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                KEY_WRITE,
                &mut hkey,
            )
        };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if rc != ERROR_SUCCESS {
            return Err(err_from_win32(rc));
        }
        let _guard = RegKey(hkey);
        let rc = unsafe { RegDeleteValueW(hkey, PCWSTR(name_w.as_ptr())) };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(err_from_win32(rc));
        }
        Ok(())
    }

    pub fn delete_key(subkey: &str) -> io::Result<()> {
        let sub_w = wide_null(subkey);
        let rc = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr())) };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            return Err(err_from_win32(rc));
        }
        Ok(())
    }
}

pub fn manifest_status(browser: SupportedBrowser) -> ManifestStatus {
    #[cfg(windows)]
    {
        let subkey = win_reg::subkey_for(browser);
        let Some(manifest_file) = win_reg::read_value(&subkey, "") else {
            return ManifestStatus::NotInstalled;
        };
        let manifest_path = PathBuf::from(&manifest_file);
        if !manifest_path.exists() {
            return ManifestStatus::NotInstalled;
        }
        let target = manifest_proxy_path(&manifest_path).unwrap_or_default();
        if is_keepassz_proxy(&target) {
            ManifestStatus::KeePassZ { path: target }
        } else {
            ManifestStatus::Other { path: target }
        }
    }
    #[cfg(not(windows))]
    {
        let Some(path) = browser.manifest_path() else {
            return ManifestStatus::NotInstalled;
        };
        if !path.exists() {
            return ManifestStatus::NotInstalled;
        }
        let target = manifest_proxy_path(&path).unwrap_or_default();
        if is_keepassz_proxy(&target) {
            ManifestStatus::KeePassZ { path: target }
        } else {
            ManifestStatus::Other { path: target }
        }
    }
}

#[cfg(not(windows))]
fn backup_path(manifest: &Path) -> PathBuf {
    let mut s = manifest.as_os_str().to_owned();
    s.push(BACKUP_SUFFIX);
    PathBuf::from(s)
}

/// Point `browser` at `proxy_path`, backing up a foreign manifest first.
pub fn install(browser: SupportedBrowser, proxy_path: &Path) -> io::Result<PathBuf> {
    let path = browser
        .manifest_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "unsupported platform"))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    #[cfg(windows)]
    {
        let subkey = win_reg::subkey_for(browser);
        if let ManifestStatus::Other { .. } = manifest_status(browser)
            && win_reg::read_value(&subkey, WIN_BACKUP_VALUE).is_none()
            && let Some(prev) = win_reg::read_value(&subkey, "")
        {
            win_reg::write_value(&subkey, WIN_BACKUP_VALUE, &prev)?;
        }
        let body = serde_json::to_string_pretty(&manifest_json(browser, proxy_path))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(&path, body)?;
        win_reg::write_value(&subkey, "", &path.display().to_string())?;
        let _ = install_kpz_host(browser, proxy_path);
        Ok(path)
    }
    #[cfg(not(windows))]
    {
        if let ManifestStatus::Other { .. } = manifest_status(browser) {
            let backup = backup_path(&path);
            if !backup.exists() {
                fs::rename(&path, &backup)?;
            }
        }
        let body = serde_json::to_string_pretty(&manifest_json(browser, proxy_path))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        fs::write(&path, body)?;
        let _ = install_kpz_host(browser, proxy_path);
        Ok(path)
    }
}

/// Install the dedicated `org.keepassz.keepassz_browser` manifest (never collides with KeePassXC).
pub fn install_kpz_host(browser: SupportedBrowser, proxy_path: &Path) -> io::Result<PathBuf> {
    let path = browser
        .kpz_manifest_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "unsupported platform"))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let body = serde_json::to_string_pretty(&kpz_manifest_json(browser, proxy_path))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&path, body)?;
    #[cfg(windows)]
    {
        let subkey = win_reg::subkey_for_host(browser, KPZ_NATIVE_HOST_NAME);
        win_reg::write_value(&subkey, "", &path.display().to_string())?;
    }
    Ok(path)
}

/// Remove the dedicated `org.keepassz.keepassz_browser` manifest.
pub fn uninstall_kpz_host(browser: SupportedBrowser) -> io::Result<()> {
    #[cfg(windows)]
    {
        let subkey = win_reg::subkey_for_host(browser, KPZ_NATIVE_HOST_NAME);
        if let Some(manifest_file) = win_reg::read_value(&subkey, "") {
            let _ = fs::remove_file(manifest_file);
        }
        let _ = win_reg::delete_key(&subkey);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let Some(path) = browser.kpz_manifest_path() else {
            return Ok(());
        };
        if path.exists() {
            fs::remove_file(&path)?;
        }
        Ok(())
    }
}

/// Returns `true` if a backed-up foreign manifest (usually KeePassXC Desktop app) is saved for
/// this browser and would be restored by [`uninstall`].
pub fn has_backup(browser: SupportedBrowser) -> bool {
    #[cfg(windows)]
    {
        win_reg::read_value(&win_reg::subkey_for(browser), WIN_BACKUP_VALUE).is_some()
    }
    #[cfg(not(windows))]
    {
        browser
            .manifest_path()
            .is_some_and(|p| backup_path(&p).exists())
    }
}

/// Policy controlling how [`sync_manifests`] reconciles browser slots on startup and while running.
#[derive(Debug, Clone, Copy, Default)]
pub struct ManifestSyncPolicy<'a> {
    /// Slot IDs the user enabled (or KeePassZ previously set up cleanly).
    pub enabled_slots: &'a [String],
    /// Slot IDs the user explicitly turned off; never auto-installed or restored.
    pub disabled_slots: &'a [String],
    /// When `true`, any slot in `enabled_slots` that was overwritten by another app (e.g.
    /// KeePassXC Desktop app writing its own manifests at startup) is automatically restored to
    /// `keepassz-proxy`. Unclaimed foreign slots are never overwritten.
    pub auto_restore: bool,
}

/// What [`sync_manifests`] / [`ensure_manifests`] did for one browser slot.
#[derive(Debug)]
pub enum EnsureOutcome {
    Installed,
    Updated,
    /// An enabled slot had been overwritten by another app and was restored to KeePassZ.
    Restored,
    Failed(io::Error),
}

/// Reconcile every [`BrowserSlot`] against `proxy_path` according to `policy`:
///
/// - `disabled_slots` are never touched.
/// - Detected (or explicitly enabled) slots with no manifest get `keepassz-proxy`.
/// - Existing KeePassZ manifests pointing at another proxy location are repointed.
/// - Foreign manifests (e.g. KeePassXC Desktop app) are left alone unless the slot is in
///   `enabled_slots` **and** `policy.auto_restore` is `true`.
pub fn sync_manifests(
    proxy_path: &Path,
    policy: ManifestSyncPolicy<'_>,
) -> Vec<(&'static BrowserSlot, EnsureOutcome)> {
    let wanted = proxy_path.display().to_string();
    let mut out = Vec::new();
    for slot in BROWSER_SLOTS {
        let is_disabled = policy.disabled_slots.iter().any(|s| s == slot.id);
        if is_disabled {
            continue;
        }
        let is_enabled = policy.enabled_slots.iter().any(|s| s == slot.id);
        let is_detected = slot.browsers.iter().any(|b| b.is_detected());
        if is_enabled || is_detected {
            let needs_kpz = slot
                .primary
                .kpz_manifest_path()
                .is_none_or(|p| manifest_proxy_path(&p).as_deref() != Some(wanted.as_str()));
            if needs_kpz {
                let _ = install_kpz_host(slot.primary, proxy_path);
            }
        }
        let outcome = match manifest_status(slot.primary) {
            ManifestStatus::NotInstalled if is_enabled || is_detected => {
                install(slot.primary, proxy_path).map(|_| EnsureOutcome::Installed)
            }
            ManifestStatus::KeePassZ { path } if path != wanted => {
                install(slot.primary, proxy_path).map(|_| EnsureOutcome::Updated)
            }
            ManifestStatus::Other { .. } if is_enabled && policy.auto_restore => {
                install(slot.primary, proxy_path).map(|_| EnsureOutcome::Restored)
            }
            _ => continue,
        };
        out.push((slot, outcome.unwrap_or_else(EnsureOutcome::Failed)));
    }
    out
}

/// Convenience wrapper for [`sync_manifests`] with default policy (install missing detected slots,
/// repoint stale KeePassZ manifests, never touch foreign manifests).
pub fn ensure_manifests(proxy_path: &Path) -> Vec<(&'static BrowserSlot, EnsureOutcome)> {
    sync_manifests(proxy_path, ManifestSyncPolicy::default())
}

/// Remove our manifest (never touches a foreign one) and restore a backed-up manifest.
pub fn uninstall(browser: SupportedBrowser) -> io::Result<()> {
    #[cfg(windows)]
    {
        let subkey = win_reg::subkey_for(browser);
        if let ManifestStatus::KeePassZ { .. } = manifest_status(browser) {
            if let Some(manifest_file) = win_reg::read_value(&subkey, "") {
                let _ = fs::remove_file(manifest_file);
            }
            if let Some(backup) = win_reg::read_value(&subkey, WIN_BACKUP_VALUE) {
                win_reg::write_value(&subkey, "", &backup)?;
                win_reg::delete_value(&subkey, WIN_BACKUP_VALUE)?;
            } else {
                win_reg::delete_key(&subkey)?;
            }
        }
        let _ = uninstall_kpz_host(browser);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = uninstall_kpz_host(browser);
        let Some(path) = browser.manifest_path() else {
            return Ok(());
        };
        if let ManifestStatus::KeePassZ { .. } = manifest_status(browser) {
            fs::remove_file(&path)?;
        }
        let backup = backup_path(&path);
        if backup.exists() && !path.exists() {
            fs::rename(&backup, &path)?;
        }
        Ok(())
    }
}

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn manifest_shapes() {
        let p = Path::new("/opt/kpz/keepassz-proxy");
        let c = manifest_json(SupportedBrowser::Chromium, p);
        assert_eq!(c["name"], NATIVE_HOST_NAME);
        assert_eq!(c["type"], "stdio");
        assert_eq!(c["path"], "/opt/kpz/keepassz-proxy");
        assert!(c["allowed_origins"].as_array().unwrap().contains(&json!(
            "chrome-extension://oboonakemofpalcgghocfoadofidjkkk/"
        )));
        let f = manifest_json(SupportedBrowser::Firefox, p);
        assert_eq!(f["allowed_extensions"], json!([FIREFOX_EXTENSION_ID]));
        assert!(f.get("allowed_origins").is_none());
        assert!(is_keepassz_proxy("/usr/bin/keepassz-proxy"));
        assert!(!is_keepassz_proxy("/usr/bin/keepassxc-proxy"));
    }

    #[test]
    fn ensure_install_takeover_and_uninstall() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let cfg = dir.path().join("cfg");
        // Firefox 147+ XDG profile dir (manifest still lives in ~/.mozilla/native-messaging-hosts).
        fs::create_dir_all(cfg.join("mozilla/firefox")).unwrap();
        // Chromium with a real profile entry plus a KeePassXC manifest.
        fs::create_dir_all(cfg.join("chromium/Default")).unwrap();
        fs::create_dir_all(cfg.join("chromium/NativeMessagingHosts")).unwrap();
        let kpxc = cfg.join("chromium/NativeMessagingHosts/org.keepassxc.keepassxc_browser.json");
        fs::write(&kpxc, r#"{"path":"/usr/bin/keepassxc-proxy"}"#).unwrap();
        // Stub Google Chrome dir created by another app (only NativeMessagingHosts): must NOT be detected.
        fs::create_dir_all(cfg.join("google-chrome/NativeMessagingHosts")).unwrap();
        // SAFETY: serialized by ENV_LOCK; test-only environment override.
        unsafe {
            std::env::set_var("KEEPASSZ_BROWSER_HOME", &home);
            std::env::set_var("XDG_CONFIG_HOME", &cfg);
        }
        assert!(SupportedBrowser::Firefox.is_detected());
        assert!(SupportedBrowser::Chromium.is_detected());
        assert!(!SupportedBrowser::Chrome.is_detected());

        let proxy = Path::new("/opt/a/keepassz-proxy");
        let done = ensure_manifests(proxy);
        // Firefox installed; Chromium (KeePassXC-owned) untouched; stub Chrome untouched
        assert!(
            done.iter()
                .any(|(s, o)| s.id == "firefox" && matches!(o, EnsureOutcome::Installed))
        );
        assert!(matches!(
            manifest_status(SupportedBrowser::Chromium),
            ManifestStatus::Other { .. }
        ));
        assert_eq!(
            manifest_status(SupportedBrowser::Chrome),
            ManifestStatus::NotInstalled
        );
        // Moving the app repoints our manifests
        let done = ensure_manifests(Path::new("/opt/b/keepassz-proxy"));
        assert!(
            done.iter()
                .any(|(s, o)| s.id == "firefox" && matches!(o, EnsureOutcome::Updated))
        );
        // Explicit takeover backs up KeePassXC's manifest; uninstall restores it
        assert!(!has_backup(SupportedBrowser::Chromium));
        install(SupportedBrowser::Chromium, proxy).unwrap();
        assert!(has_backup(SupportedBrowser::Chromium));
        assert!(matches!(
            manifest_status(SupportedBrowser::Chromium),
            ManifestStatus::KeePassZ { .. }
        ));
        uninstall(SupportedBrowser::Chromium).unwrap();
        assert!(!has_backup(SupportedBrowser::Chromium));
        assert!(
            fs::read_to_string(&kpxc)
                .unwrap()
                .contains("keepassxc-proxy")
        );
        unsafe {
            std::env::remove_var("KEEPASSZ_BROWSER_HOME");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
    }

    #[test]
    fn sync_policy_respects_disabled_and_auto_restores_enabled() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let cfg = dir.path().join("cfg");
        fs::create_dir_all(home.join(".mozilla/firefox")).unwrap();
        fs::create_dir_all(cfg.join("chromium/Default")).unwrap();
        fs::create_dir_all(cfg.join("chromium/NativeMessagingHosts")).unwrap();
        let kpxc = cfg.join("chromium/NativeMessagingHosts/org.keepassxc.keepassxc_browser.json");
        fs::write(&kpxc, r#"{"path":"/usr/bin/keepassxc-proxy"}"#).unwrap();

        unsafe {
            std::env::set_var("KEEPASSZ_BROWSER_HOME", &home);
            std::env::set_var("XDG_CONFIG_HOME", &cfg);
        }

        let proxy = Path::new("/opt/kpz/keepassz-proxy");

        // Disabled Firefox stays uninstalled; unclaimed Chromium stays KeePassXC even with auto_restore=true.
        let disabled = vec!["firefox".to_string()];
        let done = sync_manifests(
            proxy,
            ManifestSyncPolicy {
                enabled_slots: &[],
                disabled_slots: &disabled,
                auto_restore: true,
            },
        );
        assert!(done.is_empty());
        assert_eq!(
            manifest_status(SupportedBrowser::Firefox),
            ManifestStatus::NotInstalled
        );
        assert!(matches!(
            manifest_status(SupportedBrowser::Chromium),
            ManifestStatus::Other { .. }
        ));

        // Once Chromium is in enabled_slots:
        // - auto_restore=false leaves KeePassXC alone
        let enabled = vec!["chromium".to_string()];
        let done = sync_manifests(
            proxy,
            ManifestSyncPolicy {
                enabled_slots: &enabled,
                disabled_slots: &disabled,
                auto_restore: false,
            },
        );
        assert!(done.is_empty());

        // - auto_restore=true restores KeePassZ (and keeps the KeePassXC backup!)
        let done = sync_manifests(
            proxy,
            ManifestSyncPolicy {
                enabled_slots: &enabled,
                disabled_slots: &disabled,
                auto_restore: true,
            },
        );
        assert!(
            done.iter()
                .any(|(s, o)| s.id == "chromium" && matches!(o, EnsureOutcome::Restored))
        );
        assert!(matches!(
            manifest_status(SupportedBrowser::Chromium),
            ManifestStatus::KeePassZ { .. }
        ));
        assert!(has_backup(SupportedBrowser::Chromium));

        unsafe {
            std::env::remove_var("KEEPASSZ_BROWSER_HOME");
            std::env::remove_var("XDG_CONFIG_HOME");
        }
    }

    #[test]
    fn backup_and_restore_paths() {
        let p = Path::new("/x/org.keepassxc.keepassxc_browser.json");
        assert_eq!(
            backup_path(p),
            PathBuf::from("/x/org.keepassxc.keepassxc_browser.json.keepassz-backup")
        );
    }

    #[test]
    fn shared_slot_uses_primary_label() {
        static SHARED: BrowserSlot = BrowserSlot {
            id: "chrome",
            primary: SupportedBrowser::Chrome,
            browsers: &[
                SupportedBrowser::Chrome,
                SupportedBrowser::Brave,
                SupportedBrowser::Vivaldi,
            ],
        };
        let state = |detected| BrowserSlotState {
            slot: &SHARED,
            detected,
            status: ManifestStatus::NotInstalled,
            has_backup: false,
        };

        assert_eq!(
            state(vec![SupportedBrowser::Chrome]).display_label(),
            "Google Chrome"
        );
        assert_eq!(
            state(vec![SupportedBrowser::Brave]).display_label(),
            "Google Chrome"
        );
        assert!(state(vec![SupportedBrowser::Brave]).is_detected());
        assert!(!state(vec![]).is_detected());
    }
}

#[cfg(all(test, windows))]
mod win_tests {
    use super::*;
    use uuid::Uuid;
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteTreeW};
    use windows::core::PCWSTR;

    #[test]
    fn registry_ensure_install_takeover_and_uninstall() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let reg_prefix = format!(r"Software\KeePassZ-Test-{}", Uuid::new_v4());

        fs::create_dir_all(home.join(r"AppData\Roaming\Mozilla\Firefox")).unwrap();
        fs::create_dir_all(home.join(r"AppData\Local\Google\Chrome\User Data")).unwrap();

        let kpxc_manifest = dir.path().join("kpxc_chrome.json");
        fs::write(
            &kpxc_manifest,
            r#"{"path":"C:\\Program Files\\KeePassXC\\keepassxc-proxy.exe"}"#,
        )
        .unwrap();

        // SAFETY: test-only environment override; no other test in this crate reads these.
        unsafe {
            std::env::set_var("KEEPASSZ_BROWSER_HOME", &home);
            std::env::set_var("KEEPASSZ_BROWSER_REG_PREFIX", &reg_prefix);
        }

        // Pre-seed KeePassXC's registry entry for Chrome.
        let chrome_key = win_reg::subkey_for(SupportedBrowser::Chrome);
        win_reg::write_value(&chrome_key, "", &kpxc_manifest.display().to_string()).unwrap();

        let proxy_a = Path::new(r"C:\keepassz\a\keepassz-proxy.exe");
        let done = ensure_manifests(proxy_a);
        assert!(
            done.iter()
                .any(|(s, o)| s.id == "firefox" && matches!(o, EnsureOutcome::Installed))
        );
        assert!(matches!(
            manifest_status(SupportedBrowser::Chrome),
            ManifestStatus::Other { .. }
        ));

        // Moving the app repoints our manifests.
        let proxy_b = Path::new(r"C:\keepassz\b\keepassz-proxy.exe");
        let done = ensure_manifests(proxy_b);
        assert!(
            done.iter()
                .any(|(s, o)| s.id == "firefox" && matches!(o, EnsureOutcome::Updated))
        );

        // Explicit takeover backs up KeePassXC's registry pointer; uninstall restores it.
        install(SupportedBrowser::Chrome, proxy_b).unwrap();
        assert!(matches!(
            manifest_status(SupportedBrowser::Chrome),
            ManifestStatus::KeePassZ { .. }
        ));
        uninstall(SupportedBrowser::Chrome).unwrap();
        assert!(matches!(
            manifest_status(SupportedBrowser::Chrome),
            ManifestStatus::Other { .. }
        ));
        assert_eq!(
            win_reg::read_value(&chrome_key, "").as_deref(),
            Some(kpxc_manifest.to_str().unwrap())
        );

        // Clean up Firefox manifest and the entire test registry tree.
        uninstall(SupportedBrowser::Firefox).unwrap();
        assert_eq!(
            manifest_status(SupportedBrowser::Firefox),
            ManifestStatus::NotInstalled
        );

        unsafe {
            std::env::remove_var("KEEPASSZ_BROWSER_HOME");
            std::env::remove_var("KEEPASSZ_BROWSER_REG_PREFIX");
            let prefix_w: Vec<u16> = reg_prefix.encode_utf16().chain(Some(0)).collect();
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(prefix_w.as_ptr()));
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn macos_detection_install_backup_and_restore() {
        let _guard = ENV_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let support = home.join("Library/Application Support");

        // Firefox profile dir lives under `Firefox`, manifests under `Mozilla/NativeMessagingHosts`.
        fs::create_dir_all(support.join("Firefox/Profiles")).unwrap();
        // Chrome with an active profile and an existing KeePassXC manifest.
        fs::create_dir_all(support.join("Google/Chrome/Default")).unwrap();
        fs::create_dir_all(support.join("Google/Chrome/NativeMessagingHosts")).unwrap();
        let kpxc =
            support.join("Google/Chrome/NativeMessagingHosts/org.keepassxc.keepassxc_browser.json");
        fs::write(
            &kpxc,
            r#"{"path":"/Applications/KeePassXC.app/Contents/MacOS/keepassxc-proxy"}"#,
        )
        .unwrap();
        // Stub Brave dir with only NativeMessagingHosts must NOT be detected.
        fs::create_dir_all(support.join("BraveSoftware/Brave-Browser/NativeMessagingHosts"))
            .unwrap();

        unsafe {
            std::env::set_var("KEEPASSZ_BROWSER_HOME", &home);
        }

        assert!(SupportedBrowser::Firefox.is_detected());
        assert!(SupportedBrowser::Chrome.is_detected());
        assert!(!SupportedBrowser::Brave.is_detected());

        let proxy_a = Path::new("/Applications/KeePassZ.app/Contents/MacOS/keepassz-proxy");
        let done = ensure_manifests(proxy_a);
        assert!(
            done.iter()
                .any(|(s, o)| s.id == "firefox" && matches!(o, EnsureOutcome::Installed))
        );
        assert_eq!(
            SupportedBrowser::Firefox.manifest_path().unwrap(),
            support.join("Mozilla/NativeMessagingHosts/org.keepassxc.keepassxc_browser.json")
        );
        assert!(matches!(
            manifest_status(SupportedBrowser::Chrome),
            ManifestStatus::Other { .. }
        ));
        assert_eq!(
            manifest_status(SupportedBrowser::Brave),
            ManifestStatus::NotInstalled
        );

        // Take over Chrome, then uninstall to restore KeePassXC's manifest.
        assert!(!has_backup(SupportedBrowser::Chrome));
        install(SupportedBrowser::Chrome, proxy_a).unwrap();
        assert!(has_backup(SupportedBrowser::Chrome));
        assert!(matches!(
            manifest_status(SupportedBrowser::Chrome),
            ManifestStatus::KeePassZ { .. }
        ));
        uninstall(SupportedBrowser::Chrome).unwrap();
        assert!(matches!(
            manifest_status(SupportedBrowser::Chrome),
            ManifestStatus::Other { .. }
        ));

        uninstall(SupportedBrowser::Firefox).unwrap();
        assert_eq!(
            manifest_status(SupportedBrowser::Firefox),
            ManifestStatus::NotInstalled
        );

        unsafe {
            std::env::remove_var("KEEPASSZ_BROWSER_HOME");
        }
    }
}
