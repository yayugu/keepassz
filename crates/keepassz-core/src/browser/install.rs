//! Native messaging host manifest installation for KeePassXC-Browser.
//!
//! The extension always connects to the host named `org.keepassxc.keepassxc_browser`, so
//! enabling KeePassZ for a browser replaces an existing KeePassXC manifest. That manifest is
//! kept as `<name>.json.keepassz-backup` and restored when KeePassZ is disabled again.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::protocol::{CHROME_EXTENSION_ORIGINS, FIREFOX_EXTENSION_ID, NATIVE_HOST_NAME};

pub const PROXY_BINARY_NAME: &str = if cfg!(windows) {
    "keepassz-proxy.exe"
} else {
    "keepassz-proxy"
};
const BACKUP_SUFFIX: &str = ".keepassz-backup";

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
    /// Owned by another app (usually KeePassXC's `keepassxc-proxy`).
    Other {
        path: String,
    },
}

/// `$KEEPASSZ_BROWSER_HOME` overrides `$HOME` for manifest locations (used by tests and the
/// dev sandbox so Firefox's `~/.mozilla` is never touched).
fn home() -> Option<PathBuf> {
    std::env::var_os("KEEPASSZ_BROWSER_HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("HOME"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|h| h.join(".config")))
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
        if cfg!(target_os = "macos") {
            let support = home()?.join("Library").join("Application Support");
            return Some(match self {
                SupportedBrowser::Chromium => support.join("Chromium"),
                SupportedBrowser::Chrome => support.join("Google").join("Chrome"),
                SupportedBrowser::Brave => support.join("BraveSoftware").join("Brave-Browser"),
                SupportedBrowser::Vivaldi => support.join("Vivaldi"),
                SupportedBrowser::Edge => support.join("Microsoft Edge"),
                SupportedBrowser::Firefox => support.join("Mozilla"),
                SupportedBrowser::LibreWolf => support.join("LibreWolf"),
            });
        }
        if cfg!(windows) {
            return None; // Windows uses registry entries (not implemented yet)
        }
        Some(match self {
            SupportedBrowser::Chromium => config_home()?.join("chromium"),
            SupportedBrowser::Chrome => config_home()?.join("google-chrome"),
            SupportedBrowser::Brave => config_home()?.join("BraveSoftware").join("Brave-Browser"),
            SupportedBrowser::Vivaldi => config_home()?.join("vivaldi"),
            SupportedBrowser::Edge => config_home()?.join("microsoft-edge"),
            SupportedBrowser::Firefox => home()?.join(".mozilla"),
            SupportedBrowser::LibreWolf => home()?.join(".librewolf"),
        })
    }

    pub fn manifest_dir(self) -> Option<PathBuf> {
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

    pub fn manifest_path(self) -> Option<PathBuf> {
        Some(
            self.manifest_dir()?
                .join(format!("{NATIVE_HOST_NAME}.json")),
        )
    }

    pub fn is_detected(self) -> bool {
        self.profile_root().is_some_and(|p| p.is_dir())
    }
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

fn manifest_proxy_path(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    v.get("path").and_then(Value::as_str).map(str::to_string)
}

fn is_keepassz_proxy(path: &str) -> bool {
    Path::new(path)
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("keepassz-proxy"))
}

pub fn manifest_status(browser: SupportedBrowser) -> ManifestStatus {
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
    if let ManifestStatus::Other { .. } = manifest_status(browser) {
        let backup = backup_path(&path);
        if !backup.exists() {
            fs::rename(&path, &backup)?;
        }
    }
    let body = serde_json::to_string_pretty(&manifest_json(browser, proxy_path))
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    fs::write(&path, body)?;
    Ok(path)
}

/// What [`ensure_manifests`] did for one browser.
#[derive(Debug)]
pub enum EnsureOutcome {
    Installed,
    Updated,
    Failed(io::Error),
}

/// Make every detected browser reach `proxy_path`: install missing manifests and repoint
/// KeePassZ manifests that reference another proxy location. Manifests owned by other apps
/// (KeePassXC) are left alone; replacing them is an explicit user action.
pub fn ensure_manifests(proxy_path: &Path) -> Vec<(SupportedBrowser, EnsureOutcome)> {
    let wanted = proxy_path.display().to_string();
    let mut out = Vec::new();
    for browser in SupportedBrowser::ALL {
        let outcome = match manifest_status(browser) {
            ManifestStatus::NotInstalled if browser.is_detected() => {
                install(browser, proxy_path).map(|_| EnsureOutcome::Installed)
            }
            ManifestStatus::KeePassZ { path } if path != wanted => {
                install(browser, proxy_path).map(|_| EnsureOutcome::Updated)
            }
            _ => continue,
        };
        out.push((browser, outcome.unwrap_or_else(EnsureOutcome::Failed)));
    }
    out
}

/// Remove our manifest (never touches a foreign one) and restore a backed-up manifest.
pub fn uninstall(browser: SupportedBrowser) -> io::Result<()> {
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

#[cfg(all(test, unix, not(target_os = "macos")))]
mod tests {
    use super::*;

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
        // Serialized with other env-mutating tests by using a unique override per test.
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let cfg = dir.path().join("cfg");
        fs::create_dir_all(home.join(".mozilla")).unwrap();
        fs::create_dir_all(cfg.join("chromium/NativeMessagingHosts")).unwrap();
        let kpxc = cfg.join("chromium/NativeMessagingHosts/org.keepassxc.keepassxc_browser.json");
        fs::write(&kpxc, r#"{"path":"/usr/bin/keepassxc-proxy"}"#).unwrap();
        // SAFETY: test-only environment override; no other test in this crate reads these.
        unsafe {
            std::env::set_var("KEEPASSZ_BROWSER_HOME", &home);
            std::env::set_var("XDG_CONFIG_HOME", &cfg);
        }
        let proxy = Path::new("/opt/a/keepassz-proxy");
        let done = ensure_manifests(proxy);
        // Firefox installed; Chromium (KeePassXC-owned) untouched
        assert!(
            done.iter()
                .any(|(b, o)| *b == SupportedBrowser::Firefox
                    && matches!(o, EnsureOutcome::Installed))
        );
        assert!(matches!(
            manifest_status(SupportedBrowser::Chromium),
            ManifestStatus::Other { .. }
        ));
        // Moving the app repoints our manifests
        let done = ensure_manifests(Path::new("/opt/b/keepassz-proxy"));
        assert!(
            done.iter().any(
                |(b, o)| *b == SupportedBrowser::Firefox && matches!(o, EnsureOutcome::Updated)
            )
        );
        // Explicit takeover backs up KeePassXC's manifest; uninstall restores it
        install(SupportedBrowser::Chromium, proxy).unwrap();
        assert!(matches!(
            manifest_status(SupportedBrowser::Chromium),
            ManifestStatus::KeePassZ { .. }
        ));
        uninstall(SupportedBrowser::Chromium).unwrap();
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
    fn backup_and_restore_paths() {
        let p = Path::new("/x/org.keepassxc.keepassxc_browser.json");
        assert_eq!(
            backup_path(p),
            PathBuf::from("/x/org.keepassxc.keepassxc_browser.json.keepassz-backup")
        );
    }
}
