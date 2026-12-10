//! Cross-platform system tray integration.
//!
//! - **Linux**: Pure-Rust `org.kde.StatusNotifierItem` (SNI) over D-Bus via `ksni` (no GTK /
//!   `libappindicator` dependency). Watches `org.freedesktop.portal.Settings` `color-scheme` so
//!   `TrayIconTheme::System` updates live even while the window is closed in the tray, and detects
//!   whether an SNI watcher/host is present so desktops without a tray (e.g. stock GNOME without
//!   AppIndicator) safely fall back to quitting on close.
//! - **Windows**: Native Win32 `Shell_NotifyIconW` on a dedicated hidden message window thread,
//!   handling left-click activation, right-click context menu (`Open KeePassZ` / `Quit KeePassZ`),
//!   `TaskbarCreated` recovery after Explorer restarts, and live Color/Monochrome + Light/Dark
//!   taskbar icon updates on `WM_SETTINGCHANGE`.
//! - **macOS**: Native AppKit `NSStatusBar` / `NSStatusItem` in the menu bar with a Retina
//!   padlock icon (template image in Monochrome+System mode so macOS adapts it automatically to
//!   light/dark menu bars and wallpapers) and an `NSMenu` (`Open KeePassZ` / `Quit KeePassZ`).
//! - **Other platforms**: No-op stub (`available = false`).

pub mod icon;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

use keepassz_core::{TrayIconStyle, TrayIconTheme};

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
use stub as platform;
#[cfg(windows)]
use windows as platform;

/// Events emitted by the platform system tray to the GPUI application loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// Primary click on the tray icon or "Open KeePassZ" menu item.
    Activate,
    /// "Quit KeePassZ" menu item.
    Quit,
    /// System tray host availability changed at runtime.
    AvailabilityChanged(bool),
}

/// Active system tray controller. Dropping it removes/unregisters the tray icon.
pub struct SystemTray {
    inner: Option<platform::PlatformTray>,
}

impl SystemTray {
    /// Start the platform system tray asynchronously (never blocks the UI thread).
    ///
    /// Availability starts as `false` and flips via [`TrayEvent::AvailabilityChanged`] once
    /// the platform backend registers with the OS tray host.
    pub fn start(
        style: TrayIconStyle,
        theme: TrayIconTheme,
    ) -> (Self, async_channel::Receiver<TrayEvent>) {
        let (tx, rx) = async_channel::unbounded();

        #[cfg(debug_assertions)]
        if let Ok(mock) = std::env::var("KEEPASSZ_TRAY_MOCK")
            && matches!(
                mock.trim().to_ascii_lowercase().as_str(),
                "off" | "none" | "unavailable" | "0" | "false"
            )
        {
            let _ = tx.try_send(TrayEvent::AvailabilityChanged(false));
            return (Self { inner: None }, rx);
        }

        let inner = platform::PlatformTray::start(style, theme, tx);
        (Self { inner: Some(inner) }, rx)
    }

    /// Update the tray icon style and light/dark theme live.
    pub fn set_icon_appearance(&self, style: TrayIconStyle, theme: TrayIconTheme) {
        if let Some(inner) = &self.inner {
            inner.set_icon_appearance(style, theme);
        }
    }

    /// Refresh localized tray menu labels after a live language change.
    pub fn refresh_labels(&self) {
        if let Some(inner) = &self.inner {
            inner.refresh_labels();
        }
    }

    /// Unregister and remove the tray icon cleanly before exiting.
    pub fn shutdown(&mut self) {
        if let Some(mut inner) = self.inner.take() {
            inner.shutdown();
        }
    }
}

impl Drop for SystemTray {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod stub {
    use keepassz_core::{TrayIconStyle, TrayIconTheme};

    use super::TrayEvent;

    pub struct PlatformTray;

    impl PlatformTray {
        pub fn start(
            _style: TrayIconStyle,
            _theme: TrayIconTheme,
            tx: async_channel::Sender<TrayEvent>,
        ) -> Self {
            let _ = tx.try_send(TrayEvent::AvailabilityChanged(false));
            Self
        }

        pub fn set_icon_appearance(&self, _style: TrayIconStyle, _theme: TrayIconTheme) {}

        pub fn refresh_labels(&self) {}

        pub fn shutdown(&mut self) {}
    }
}
