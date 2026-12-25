//! Linux system tray backend using pure-Rust `ksni` (StatusNotifierItem over D-Bus)
//! with live `org.freedesktop.portal.Settings` `color-scheme` tracking.

use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt as _;
use keepassz_core::{TrayIconStyle, TrayIconTheme};
use ksni::blocking::{Handle, TrayMethods as _};
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Category, Error as KsniError, Icon, Status, ToolTip, Tray};
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

use super::TrayEvent;
use super::icon;

const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
const APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
const COLOR_SCHEME_KEY: &str = "color-scheme";

struct KeePassZTray {
    tx: async_channel::Sender<TrayEvent>,
    style: TrayIconStyle,
    theme: TrayIconTheme,
    os_dark: bool,
    icons: Vec<Icon>,
    available: Arc<AtomicBool>,
}

impl KeePassZTray {
    fn rebuild_icons(&mut self) {
        self.icons = build_ksni_icons(self.style, self.theme, self.os_dark);
    }

    fn set_appearance(&mut self, style: TrayIconStyle, theme: TrayIconTheme) {
        if self.style != style || self.theme != theme {
            self.style = style;
            self.theme = theme;
            self.rebuild_icons();
        }
    }

    fn set_os_dark(&mut self, os_dark: bool) {
        if self.os_dark != os_dark {
            self.os_dark = os_dark;
            if self.theme == TrayIconTheme::System {
                self.rebuild_icons();
            }
        }
    }
}

impl Tray for KeePassZTray {
    // Left-click invokes `activate` directly on KDE, Hyprland/Quickshell, Waybar, XFCE, etc.
    // Hosts that prefer menus on click (e.g. Ubuntu AppIndicator) still get `menu()` with
    // "Open KeePassZ" as the primary item.
    const MENU_ON_ACTIVATE: bool = false;

    fn id(&self) -> String {
        "org.keepassz.KeePassZ".into()
    }

    fn title(&self) -> String {
        "KeePassZ".into()
    }

    fn category(&self) -> Category {
        Category::ApplicationStatus
    }

    fn status(&self) -> Status {
        Status::Active
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: "KeePassZ".into(),
            description: String::new(),
            icon_name: String::new(),
            icon_pixmap: Vec::new(),
        }
    }

    fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
        let _ = self.tx.try_send(TrayEvent::Activate);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: crate::i18n::ts("tray.open_keepassz"),
                activate: Box::new(|this: &mut Self, _| {
                    let _ = this.tx.try_send(TrayEvent::Activate);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: crate::i18n::ts("tray.quit_keepassz"),
                activate: Box::new(|this: &mut Self, _| {
                    let _ = this.tx.try_send(TrayEvent::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn tray_available(&self) {
        if !self.available.swap(true, Ordering::SeqCst) {
            let _ = self.tx.try_send(TrayEvent::AvailabilityChanged(true));
        }
    }

    fn tray_unavailable(&self, _reason: KsniError) -> bool {
        if self.available.swap(false, Ordering::SeqCst) {
            let _ = self.tx.try_send(TrayEvent::AvailabilityChanged(false));
        }
        // Keep the service listening so tray icons recover automatically when the shell
        // restarts or an SNI host (such as AppIndicator) is enabled later.
        true
    }
}

struct SharedState {
    handle: Option<Handle<KeePassZTray>>,
    style: TrayIconStyle,
    theme: TrayIconTheme,
    shutdown_requested: bool,
}

pub struct PlatformTray {
    shared: Arc<Mutex<SharedState>>,
    shutdown_flag: Arc<AtomicBool>,
}

impl PlatformTray {
    pub fn start(
        style: TrayIconStyle,
        theme: TrayIconTheme,
        tx: async_channel::Sender<TrayEvent>,
    ) -> Self {
        let shared = Arc::new(Mutex::new(SharedState {
            handle: None,
            style,
            theme,
            shutdown_requested: false,
        }));
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let shared_bg = Arc::clone(&shared);
        let shutdown_bg = Arc::clone(&shutdown_flag);

        std::thread::Builder::new()
            .name("keepassz-tray-init".into())
            .spawn(move || {
                // Default to dark panel when the desktop does not declare a color-scheme
                // preference (most Linux top bars / panels default dark).
                let os_dark = read_portal_color_scheme_dark().unwrap_or(true);
                let (cur_style, cur_theme) = {
                    let guard = shared_bg.lock().expect("tray mutex poisoned");
                    (guard.style, guard.theme)
                };
                let icons = build_ksni_icons(cur_style, cur_theme, os_dark);
                let available = Arc::new(AtomicBool::new(true));
                let tray = KeePassZTray {
                    tx: tx.clone(),
                    style: cur_style,
                    theme: cur_theme,
                    os_dark,
                    icons,
                    available: Arc::clone(&available),
                };
                // Flatpak sandboxes cannot own arbitrary well-known bus names.
                let is_flatpak = Path::new("/.flatpak-info").exists();

                match tray
                    .disable_dbus_name(is_flatpak)
                    .assume_sni_available(true)
                    .spawn()
                {
                    Ok(handle) => {
                        let (should_shutdown_now, latest) = {
                            let mut guard = shared_bg.lock().expect("tray mutex poisoned");
                            if guard.shutdown_requested {
                                (true, (guard.style, guard.theme))
                            } else {
                                guard.handle = Some(handle.clone());
                                (false, (guard.style, guard.theme))
                            }
                        };
                        if should_shutdown_now {
                            handle.shutdown().wait();
                            return;
                        }
                        if latest != (cur_style, cur_theme) {
                            handle.update(|t| t.set_appearance(latest.0, latest.1));
                        }
                        if available.load(Ordering::SeqCst) {
                            let _ = tx.try_send(TrayEvent::AvailabilityChanged(true));
                        }
                        spawn_portal_theme_watcher(handle, shutdown_bg);
                    }
                    Err(err) => {
                        eprintln!("keepassz: system tray unavailable: {err}");
                        available.store(false, Ordering::SeqCst);
                        let _ = tx.try_send(TrayEvent::AvailabilityChanged(false));
                    }
                }
            })
            .ok();

        Self {
            shared,
            shutdown_flag,
        }
    }

    pub fn set_icon_appearance(&self, style: TrayIconStyle, theme: TrayIconTheme) {
        let handle = {
            let mut guard = self.shared.lock().expect("tray mutex poisoned");
            guard.style = style;
            guard.theme = theme;
            guard.handle.clone()
        };
        if let Some(handle) = handle {
            // Update off the GPUI thread so D-Bus I/O never stalls rendering.
            std::thread::Builder::new()
                .name("keepassz-tray-icon".into())
                .spawn(move || {
                    handle.update(|t| t.set_appearance(style, theme));
                })
                .ok();
        }
    }

    pub fn refresh_labels(&self) {
        let handle = {
            let guard = self.shared.lock().expect("tray mutex poisoned");
            guard.handle.clone()
        };
        if let Some(handle) = handle {
            std::thread::Builder::new()
                .name("keepassz-tray-labels".into())
                .spawn(move || {
                    handle.update(|_| {});
                })
                .ok();
        }
    }

    pub fn shutdown(&mut self) {
        self.shutdown_flag.store(true, Ordering::SeqCst);
        let handle = {
            let mut guard = self.shared.lock().expect("tray mutex poisoned");
            guard.shutdown_requested = true;
            guard.handle.take()
        };
        if let Some(handle) = handle {
            handle.shutdown().wait();
        }
    }
}

fn build_ksni_icons(style: TrayIconStyle, theme: TrayIconTheme, os_dark: bool) -> Vec<Icon> {
    icon::render_argb32_variants(style, theme, os_dark)
        .into_iter()
        .map(|(width, height, data)| Icon {
            width,
            height,
            data,
        })
        .collect()
}

/// Parse Freedesktop `color-scheme` (`1` = prefer dark, `2` = prefer light, `0` = no preference)
/// out of either a direct `Variant::U32` or a nested `Variant::Variant(...)`.
fn parse_color_scheme_dark(mut value: &Variant<'_>) -> Option<bool> {
    while let Variant::Variant(inner) = value {
        value = inner;
    }
    match value {
        Variant::U32(1) => Some(true),
        Variant::U32(2) => Some(false),
        _ => None,
    }
}

/// Read the current Freedesktop portal `color-scheme` setting once at startup.
fn read_portal_color_scheme_dark() -> Option<bool> {
    zbus::block_on(async {
        let conn = Connection::session().await.ok()?;
        let reply = conn
            .call_method(
                Some(PORTAL_BUS),
                PORTAL_PATH,
                Some(PORTAL_SETTINGS_IFACE),
                "Read",
                &(APPEARANCE_NAMESPACE, COLOR_SCHEME_KEY),
            )
            .await
            .ok()?;
        let val: OwnedVariant = reply.body().deserialize().ok()?;
        parse_color_scheme_dark(&Variant::from(val))
    })
}

/// Watch `org.freedesktop.portal.Settings::SettingChanged` in the background so scheduled or
/// manual OS light/dark theme switches update the tray icon immediately (even when closed to tray).
fn spawn_portal_theme_watcher(handle: Handle<KeePassZTray>, shutdown: Arc<AtomicBool>) {
    std::thread::Builder::new()
        .name("keepassz-portal-theme".into())
        .spawn(move || {
            zbus::block_on(async move {
                let Ok(conn) = Connection::session().await else {
                    return;
                };
                let Ok(rule) = MatchRule::builder()
                    .msg_type(MessageType::Signal)
                    .interface(PORTAL_SETTINGS_IFACE)
                    .member("SettingChanged")
                    .build()
                else {
                    return;
                };
                let Ok(mut stream) =
                    MessageStream::for_match_rule(rule, &conn, NonZeroUsize::new(16)).await
                else {
                    return;
                };
                while let Some(item) = stream.next().await {
                    if shutdown.load(Ordering::SeqCst) || handle.is_stopped() {
                        break;
                    }
                    let Ok(msg) = item else {
                        continue;
                    };
                    let Ok((ns, key, val)): Result<(String, String, OwnedVariant), _> =
                        msg.body().deserialize()
                    else {
                        continue;
                    };
                    if ns == APPEARANCE_NAMESPACE
                        && key == COLOR_SCHEME_KEY
                        && let Some(dark) = parse_color_scheme_dark(&Variant::from(val))
                    {
                        handle.update(|t| t.set_os_dark(dark));
                    }
                }
            });
        })
        .ok();
}
