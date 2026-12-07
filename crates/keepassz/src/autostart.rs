//! Cross-platform login autostart management.
//!
//! Launches KeePassZ with `--minimized` when the user signs in:
//! - **Linux**: XDG Autostart desktop entry (`$XDG_CONFIG_HOME/autostart/org.keepassz.KeePassZ.desktop`).
//! - **Windows**: Registry Run value (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run\KeePassZ`).
//! - **macOS**: User LaunchAgent plist (`~/Library/LaunchAgents/org.keepassz.KeePassZ.plist`).

use std::io;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
use std::path::Path;
use std::path::PathBuf;

/// CLI flag passed by autostart entries so KeePassZ opens directly in the system tray.
pub const MINIMIZED_FLAG: &str = "--minimized";

/// Resolve the executable path to register for login autostart.
///
/// On Linux AppImage runs, `current_exe()` points inside a transient `/tmp/.mount_*` directory
/// that disappears on reboot; prefer `$APPIMAGE` when present.
fn autostart_executable() -> io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(appimage));
    }
    std::env::current_exe()
}

/// Escape an executable path for a freedesktop `.desktop` `Exec=` field.
#[cfg(any(target_os = "linux", test))]
fn format_desktop_exec(exe: &Path) -> String {
    let raw = exe.to_string_lossy();
    let mut escaped = String::with_capacity(raw.len() + 2);
    escaped.push('"');
    for ch in raw.chars() {
        match ch {
            '"' | '`' | '$' | '\\' => {
                escaped.push('\\');
                escaped.push(ch);
            }
            '%' => escaped.push_str("%%"),
            _ => escaped.push(ch),
        }
    }
    escaped.push('"');
    format!("{escaped} {MINIMIZED_FLAG}")
}

#[cfg(any(target_os = "linux", test))]
fn render_desktop_entry(exe: &Path) -> String {
    let exec = format_desktop_exec(exe);
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Version=1.0\n\
         Name=KeePassZ\n\
         Comment=Fast, modern, open-source password manager\n\
         Exec={exec}\n\
         Icon=org.keepassz.KeePassZ\n\
         Terminal=false\n\
         Categories=Utility;Security;\n\
         StartupWMClass=org.keepassz.KeePassZ\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(any(target_os = "linux", test))]
fn desktop_entry_is_active(contents: &str) -> bool {
    let mut hidden = false;
    let mut gnome_enabled = true;
    for line in contents.lines() {
        let trimmed = line.trim();
        if let Some(val) = trimmed.strip_prefix("Hidden=") {
            hidden = val.trim().eq_ignore_ascii_case("true");
        } else if let Some(val) = trimmed.strip_prefix("X-GNOME-Autostart-enabled=") {
            gnome_enabled = !val.trim().eq_ignore_ascii_case("false");
        }
    }
    !hidden && gnome_enabled
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::fs;

    const DESKTOP_FILENAME: &str = "org.keepassz.KeePassZ.desktop";

    fn desktop_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join("autostart").join(DESKTOP_FILENAME));
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .map(|h| {
                PathBuf::from(h)
                    .join(".config")
                    .join("autostart")
                    .join(DESKTOP_FILENAME)
            })
    }

    pub fn is_enabled() -> bool {
        let Some(path) = desktop_path() else {
            return false;
        };
        fs::read_to_string(&path)
            .map(|body| desktop_entry_is_active(&body))
            .unwrap_or(false)
    }

    pub fn set_enabled(enabled: bool) -> io::Result<()> {
        let path = desktop_path().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "could not resolve XDG autostart directory",
            )
        })?;
        if enabled {
            let exe = autostart_executable()?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, render_desktop_entry(&exe))
        } else {
            match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WRITE,
        REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW,
        RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    };
    use windows::core::PCWSTR;

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE_NAME: &str = "KeePassZ";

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

    pub fn is_enabled() -> bool {
        let sub_w = wide_null(RUN_SUBKEY);
        let name_w = wide_null(VALUE_NAME);
        let mut hkey = HKEY::default();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                KEY_QUERY_VALUE,
                &mut hkey,
            )
        };
        if rc != ERROR_SUCCESS {
            return false;
        }
        let _guard = RegKey(hkey);
        let mut kind = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&mut kind),
                None,
                Some(&mut size),
            )
        };
        rc == ERROR_SUCCESS && size > 2
    }

    pub fn set_enabled(enabled: bool) -> io::Result<()> {
        let sub_w = wide_null(RUN_SUBKEY);
        let name_w = wide_null(VALUE_NAME);
        if enabled {
            let exe = autostart_executable()?;
            let command = format!("\"{}\" {MINIMIZED_FLAG}", exe.display());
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
            let value_w = wide_null(&command);
            let bytes = unsafe {
                std::slice::from_raw_parts(value_w.as_ptr() as *const u8, value_w.len() * 2)
            };
            let rc = unsafe {
                RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), Some(0), REG_SZ, Some(bytes))
            };
            if rc != ERROR_SUCCESS {
                return Err(err_from_win32(rc));
            }
            Ok(())
        } else {
            let mut hkey = HKEY::default();
            let rc = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(sub_w.as_ptr()),
                    Some(0),
                    KEY_SET_VALUE,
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
    }
}

#[cfg(any(target_os = "macos", test))]
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(test)]
fn render_launch_agent_plist(exe: &Path) -> String {
    render_launch_agent_plist_with_bundle_id(exe, "org.keepassz.KeePassZ")
}

#[cfg(any(target_os = "macos", test))]
fn render_launch_agent_plist_with_bundle_id(exe: &Path, bundle_id: &str) -> String {
    let exe_xml = xml_escape(&exe.to_string_lossy());
    let bundle_xml = xml_escape(bundle_id);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
           <key>Label</key>\n\
           <string>org.keepassz.KeePassZ</string>\n\
           <key>AssociatedBundleIdentifiers</key>\n\
           <string>{bundle_xml}</string>\n\
           <key>ProgramArguments</key>\n\
           <array>\n\
             <string>{exe_xml}</string>\n\
             <string>{MINIMIZED_FLAG}</string>\n\
           </array>\n\
           <key>ProcessType</key>\n\
           <string>Interactive</string>\n\
           <key>RunAtLoad</key>\n\
           <true/>\n\
         </dict>\n\
         </plist>\n"
    )
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;
    use std::fs;

    const PLIST_NAME: &str = "org.keepassz.KeePassZ.plist";

    fn plist_path() -> Option<PathBuf> {
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .map(|h| {
                PathBuf::from(h)
                    .join("Library")
                    .join("LaunchAgents")
                    .join(PLIST_NAME)
            })
    }

    pub fn is_enabled() -> bool {
        plist_path().is_some_and(|p| p.exists())
    }

    fn active_bundle_id() -> String {
        objc2_foundation::NSBundle::mainBundle()
            .bundleIdentifier()
            .map(|id| id.to_string())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| "org.keepassz.KeePassZ".to_string())
    }

    pub fn set_enabled(enabled: bool) -> io::Result<()> {
        let path = plist_path().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "could not resolve LaunchAgents dir",
            )
        })?;
        if enabled {
            let exe = autostart_executable()?;
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let bundle_id = active_bundle_id();
            fs::write(
                &path,
                render_launch_agent_plist_with_bundle_id(&exe, &bundle_id),
            )
        } else {
            match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            }
        }
    }
}

/// Whether KeePassZ is currently registered to start at OS login.
pub fn is_enabled() -> bool {
    imp::is_enabled()
}

/// Register or unregister KeePassZ login autostart (minimized in the system tray).
pub fn set_enabled(enabled: bool) -> io::Result<()> {
    imp::set_enabled(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_exec_escapes_special_chars_and_appends_minimized() {
        let exec = format_desktop_exec(Path::new(r#"/opt/My "Apps"/$100%/keepassz"#));
        assert_eq!(exec, r#""/opt/My \"Apps\"/\$100%%/keepassz" --minimized"#);
    }

    #[test]
    fn desktop_entry_active_parsing() {
        let active = render_desktop_entry(Path::new("/usr/bin/keepassz"));
        assert!(desktop_entry_is_active(&active));
        assert!(active.contains("Exec=\"/usr/bin/keepassz\" --minimized"));
        assert!(!desktop_entry_is_active(&format!("{active}Hidden=true\n")));
        assert!(!desktop_entry_is_active(
            "[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n"
        ));
    }

    #[test]
    fn launch_agent_plist_escapes_xml_and_binds_bundle_id() {
        let plist = render_launch_agent_plist(Path::new(
            "/Applications/KeePassZ & Co.app/Contents/MacOS/keepassz",
        ));
        assert!(plist.contains("<string>org.keepassz.KeePassZ</string>"));
        assert!(plist.contains("<key>AssociatedBundleIdentifiers</key>"));
        assert!(plist.contains(
            "<string>/Applications/KeePassZ &amp; Co.app/Contents/MacOS/keepassz</string>"
        ));
        assert!(plist.contains("<string>--minimized</string>"));
    }
}
