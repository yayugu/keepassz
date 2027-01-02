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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Activate,
    Quit,
    AvailabilityChanged(bool),
}

pub struct SystemTray {
    inner: Option<platform::PlatformTray>,
}

impl SystemTray {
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

    pub fn set_icon_appearance(&self, style: TrayIconStyle, theme: TrayIconTheme) {
        if let Some(inner) = &self.inner {
            inner.set_icon_appearance(style, theme);
        }
    }

    pub fn refresh_labels(&self) {
        if let Some(inner) = &self.inner {
            inner.refresh_labels();
        }
    }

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
