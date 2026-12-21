//! Native OS window & taskbar icon synchronization.
//!
//! - **Windows**: `build.rs` embeds Light/Dark icons in regular and compact groups. At runtime
//!   we query the Windows taskbar theme (`SystemUsesLightTheme`) and apply the matching icon via
//!   `WM_SETICON` (`ICON_BIG` and `ICON_SMALL`), updating live whenever OS appearance changes.
//! - **Linux**: Window icons are resolved by the compositor (Wayland/X11) from
//!   `app_id = "org.keepassz.KeePassZ"` via `org.keepassz.KeePassZ.desktop` and the `hicolor`
//!   icon theme (`data/icons/linux/hicolor/`).
//! - **macOS**: App bundle icons are packaged with `Assets.car` (Light + Dark appearances) and
//!   `KeePassZ.icns` from `data/icons/macos/`. At runtime, [`sync_app_icon`] applies the matching
//!   Apple HIG Light or Dark Dock icon (`NSApplication.applicationIconImage`) following macOS's
//!   system appearance (`AppleInterfaceStyle`) and updates live when macOS switches Light/Dark.
//!   [`set_dock_visible`] toggles `NSApplicationActivationPolicy` between `Regular` (Dock + menu
//!   bar while a window is open) and `Accessory` (menu bar only while closed to tray).

use gpui_kit::Window;

/// Apply the OS-appropriate application icon at startup and subscribe to live OS theme changes.
#[cfg(target_os = "macos")]
pub fn sync_app_icon() {
    mac_impl::sync_app_icon();
}

#[cfg(not(target_os = "macos"))]
pub fn sync_app_icon() {}

/// Show (`Regular`) or hide (`Accessory`) KeePassZ in the macOS Dock and App Switcher.
#[cfg(target_os = "macos")]
pub fn set_dock_visible(visible: bool) {
    mac_impl::set_dock_visible(visible);
}

#[cfg(not(target_os = "macos"))]
pub fn set_dock_visible(_visible: bool) {}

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

/// ICON_SMALL and notification icons stay compact even at high display scale.
#[cfg(windows)]
pub fn small_icon_resource_id(dark: bool) -> u16 {
    if dark { 4 } else { 3 }
}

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
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTSIZE, LR_SHARED, LoadImageW,
        SM_CXICON, SM_CXSMICON, SM_CYSMICON, SendMessageW, WM_SETICON,
    };
    use windows::core::{PCWSTR, w};

    use super::{ICON_RES_DARK, ICON_RES_LIGHT};

    pub fn sync_window_icon(window: &Window) {
        let Some(hwnd) = window_hwnd(window) else {
            return;
        };
        let dark = is_windows_taskbar_dark(Some(window));
        let small_id = super::small_icon_resource_id(dark);

        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            // Query the default ICON_BIG slot in DIPs. LoadImageW still picks the actual
            // backing resolution, e.g. the compact 64px frame for a 32 DIP slot at 200%.
            let big_id = if GetSystemMetricsForDpi(SM_CXICON, 96) <= 32 {
                small_id
            } else if dark {
                ICON_RES_DARK
            } else {
                ICON_RES_LIGHT
            };
            let res_name = PCWSTR(usize::from(big_id) as *const u16);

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
                PCWSTR(usize::from(small_id) as *const u16),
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

#[cfg(target_os = "macos")]
mod mac_impl {
    use std::cell::OnceCell;

    use objc2::rc::Retained;
    use objc2::{AnyThread as _, MainThreadOnly as _, define_class, sel};
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSImage};
    use objc2_foundation::{
        MainThreadMarker, NSData, NSDistributedNotificationCenter, NSNotification, NSObject,
        NSObjectProtocol, NSString, NSUserDefaults,
    };

    const MACOS_ICON_LIGHT_PNG: &[u8] =
        include_bytes!("../../../data/icons/macos/keepassz-light-1024.png");
    const MACOS_ICON_DARK_PNG: &[u8] =
        include_bytes!("../../../data/icons/macos/keepassz-dark-1024.png");

    define_class!(
        #[unsafe(super(NSObject))]
        #[thread_kind = objc2::MainThreadOnly]
        struct KeePassZAppIconObserver;

        unsafe impl NSObjectProtocol for KeePassZAppIconObserver {}

        impl KeePassZAppIconObserver {
            #[unsafe(method(systemThemeChanged:))]
            fn system_theme_changed(&self, _notification: Option<&NSNotification>) {
                apply_icon(self.mtm());
            }
        }
    );

    impl KeePassZAppIconObserver {
        fn new(mtm: MainThreadMarker) -> Retained<Self> {
            let this = Self::alloc(mtm).set_ivars(());
            unsafe { objc2::msg_send![super(this), init] }
        }
    }

    thread_local! {
        static OBSERVER: OnceCell<Retained<KeePassZAppIconObserver>> = const { OnceCell::new() };
    }

    fn is_macos_dark() -> bool {
        let defaults = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str("AppleInterfaceStyle");
        defaults
            .stringForKey(&key)
            .is_some_and(|style| style.to_string().eq_ignore_ascii_case("dark"))
    }

    fn apply_icon(mtm: MainThreadMarker) {
        let bytes = if is_macos_dark() {
            MACOS_ICON_DARK_PNG
        } else {
            MACOS_ICON_LIGHT_PNG
        };
        let data = NSData::with_bytes(bytes);
        let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        unsafe { app.setApplicationIconImage(Some(&image)) };
    }

    fn ensure_theme_observer(mtm: MainThreadMarker) {
        OBSERVER.with(|cell| {
            cell.get_or_init(|| {
                let observer = KeePassZAppIconObserver::new(mtm);
                let center = NSDistributedNotificationCenter::defaultCenter();
                let note = NSString::from_str("AppleInterfaceThemeChangedNotification");
                unsafe {
                    center.addObserver_selector_name_object(
                        &observer,
                        sel!(systemThemeChanged:),
                        Some(&note),
                        None,
                    );
                }
                observer
            });
        });
    }

    /// Sync the Dock / App Switcher icon to macOS's Light or Dark appearance and keep it updated
    /// live when macOS switches appearance.
    pub fn sync_app_icon() {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        ensure_theme_observer(mtm);
        apply_icon(mtm);
    }

    /// Toggle whether KeePassZ appears in the Dock and App Switcher (`Regular`) or runs strictly
    /// in the menu bar (`Accessory`).
    pub fn set_dock_visible(visible: bool) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let target = if visible {
            NSApplicationActivationPolicy::Regular
        } else {
            NSApplicationActivationPolicy::Accessory
        };
        if app.activationPolicy() != target {
            app.setActivationPolicy(target);
        }
        if visible {
            // Re-apply after transitioning Accessory -> Regular so the Dock tile picks up the
            // matching Light/Dark icon immediately.
            apply_icon(mtm);
        }
    }
}
