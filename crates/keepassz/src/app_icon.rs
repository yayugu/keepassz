//! Native OS window & taskbar icon synchronization.
//!
//! - **Windows**: `build.rs` embeds both `keepassz-light.ico` (resource ID `1`, default executable
//!   & GPUI class icon) and `keepassz-dark.ico` (resource ID `2`) into `keepassz.exe`. At runtime
//!   we query the Windows taskbar theme (`SystemUsesLightTheme`) and apply the matching icon via
//!   `WM_SETICON` (`ICON_BIG` and `ICON_SMALL`), updating live whenever OS appearance changes.
//! - **Linux**: Window icons are resolved by the compositor (Wayland/X11) from
//!   `app_id = "org.keepassz.KeePassZ"` via `org.keepassz.KeePassZ.desktop` and the `hicolor`
//!   icon theme (`data/icons/linux/hicolor/`).
//! - **macOS**: App bundle icons are managed natively via `.xcassets` / Icon Composer (`.icon`)
//!   from `data/icons/src/macos-layers/`.

use gpui_kit::Window;

/// Apply the OS-appropriate runtime window icon for the current system taskbar/shell theme.
#[cfg(windows)]
pub fn sync_window_icon(window: &Window) {
    win_impl::sync_window_icon(window);
}

#[cfg(not(windows))]
pub fn sync_window_icon(_window: &Window) {}

/// Embedded Win32 icon resource IDs (`1` = light taskbar, `2` = dark taskbar; defined in `build.rs`).
#[cfg(windows)]
pub const ICON_RES_LIGHT: u16 = 1;
#[cfg(windows)]
pub const ICON_RES_DARK: u16 = 2;

/// Detect whether the Windows taskbar currently uses Dark mode (`SystemUsesLightTheme == 0`).
#[cfg(windows)]
pub fn is_taskbar_dark() -> bool {
    win_impl::is_windows_taskbar_dark(None)
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;

    use gpui_kit::{Window, WindowAppearance};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW,
        SM_CXSMICON, SM_CYSMICON, SendMessageW, WM_SETICON,
    };
    use windows::core::{PCWSTR, w};

    use super::{ICON_RES_DARK, ICON_RES_LIGHT};

    pub fn taskbar_icon_resource_id(window: Option<&Window>) -> u16 {
        if is_windows_taskbar_dark(window) {
            ICON_RES_DARK
        } else {
            ICON_RES_LIGHT
        }
    }

    pub fn sync_window_icon(window: &Window) {
        let Some(hwnd) = window_hwnd(window) else {
            return;
        };
        let res_id = taskbar_icon_resource_id(Some(window));

        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            let res_name = PCWSTR(usize::from(res_id) as *const u16);

            if let Ok(big) = LoadImageW(
                Some(module.into()),
                res_name,
                IMAGE_ICON,
                0,
                0,
                LR_DEFAULTSIZE | LR_SHARED,
            ) {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_BIG as usize)),
                    Some(LPARAM(big.0 as isize)),
                );
            }

            let sm_cx = GetSystemMetrics(SM_CXSMICON).max(16);
            let sm_cy = GetSystemMetrics(SM_CYSMICON).max(16);
            if let Ok(small) = LoadImageW(
                Some(module.into()),
                res_name,
                IMAGE_ICON,
                sm_cx,
                sm_cy,
                LR_SHARED,
            ) {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_SMALL as usize)),
                    Some(LPARAM(small.0 as isize)),
                );
            }
        }
    }

    fn window_hwnd(window: &Window) -> Option<HWND> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(win32) => Some(HWND(win32.hwnd.get() as *mut c_void)),
            _ => None,
        }
    }

    /// Detect whether the Windows taskbar uses Dark mode.
    ///
    /// On Windows 11, taskbar color is controlled by `SystemUsesLightTheme` (independent of
    /// `AppsUseLightTheme` in Custom color mode). Falls back to GPUI's `window.appearance()`.
    pub(super) fn is_windows_taskbar_dark(window: Option<&Window>) -> bool {
        #[cfg(debug_assertions)]
        if let Ok(override_theme) = std::env::var("KEEPASSZ_ICON_THEME") {
            match override_theme.trim().to_ascii_lowercase().as_str() {
                "dark" => return true,
                "light" => return false,
                _ => {}
            }
        }

        if let Some(uses_light) = read_system_uses_light_theme() {
            return uses_light == 0;
        }
        window.is_some_and(|window| {
            matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            )
        })
    }

    fn read_system_uses_light_theme() -> Option<u32> {
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("SystemUsesLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32).cast::<c_void>()),
                Some(&mut size),
            )
        };
        if status.is_ok() { Some(value) } else { None }
    }
}
