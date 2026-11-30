//! Linux system tray backend using pure-Rust `ksni` (StatusNotifierItem over D-Bus).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ksni::blocking::{Handle, TrayMethods as _};
use ksni::menu::{MenuItem, StandardItem};
use ksni::{Category, Icon, OfflineReason, Status, ToolTip, Tray};

use super::TrayEvent;

/// Canonical KeePassZ Linux icon (high contrast on both dark and light panels).
const TRAY_ICON_SVG: &[u8] = include_bytes!("../../../../data/icons/src/keepassz-light.svg");

struct KeePassZTray {
    tx: async_channel::Sender<TrayEvent>,
    icons: Vec<Icon>,
    available: Arc<AtomicBool>,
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

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.try_send(TrayEvent::Activate);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Open KeePassZ".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.try_send(TrayEvent::Activate);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit KeePassZ".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.try_send(TrayEvent::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }

    fn watcher_online(&self) {
        if !self.available.swap(true, Ordering::SeqCst) {
            let _ = self.tx.try_send(TrayEvent::AvailabilityChanged(true));
        }
    }

    fn watcher_offline(&self, _reason: OfflineReason) -> bool {
        if self.available.swap(false, Ordering::SeqCst) {
            let _ = self.tx.try_send(TrayEvent::AvailabilityChanged(false));
        }
        // Keep the service listening so tray icons recover automatically when the shell
        // restarts or an SNI host (such as AppIndicator) is enabled later.
        true
    }
}

struct SharedHandle {
    handle: Option<Handle<KeePassZTray>>,
    shutdown_requested: bool,
}

pub struct PlatformTray {
    shared: Arc<Mutex<SharedHandle>>,
}

impl PlatformTray {
    pub fn start(tx: async_channel::Sender<TrayEvent>) -> Self {
        let shared = Arc::new(Mutex::new(SharedHandle {
            handle: None,
            shutdown_requested: false,
        }));
        let shared_bg = Arc::clone(&shared);

        std::thread::Builder::new()
            .name("keepassz-tray-init".into())
            .spawn(move || {
                let icons = rasterize_tray_icons();
                let available = Arc::new(AtomicBool::new(true));
                let tray = KeePassZTray {
                    tx: tx.clone(),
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
                        let should_shutdown_now = {
                            let mut guard = shared_bg.lock().expect("tray mutex poisoned");
                            if guard.shutdown_requested {
                                true
                            } else {
                                guard.handle = Some(handle.clone());
                                false
                            }
                        };
                        if should_shutdown_now {
                            handle.shutdown().wait();
                            return;
                        }
                        // If `watcher_offline` was not triggered during spawn, a StatusNotifierWatcher
                        // is online and hosting our icon.
                        if available.load(Ordering::SeqCst) {
                            let _ = tx.try_send(TrayEvent::AvailabilityChanged(true));
                        }
                    }
                    Err(err) => {
                        eprintln!("keepassz: system tray unavailable: {err}");
                        available.store(false, Ordering::SeqCst);
                        let _ = tx.try_send(TrayEvent::AvailabilityChanged(false));
                    }
                }
            })
            .ok();

        Self { shared }
    }

    pub fn shutdown(&mut self) {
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

/// Rasterize the bundled KeePassZ padlock SVG into ARGB32 (network byte order) SNI pixmaps.
fn rasterize_tray_icons() -> Vec<Icon> {
    let Ok(tree) = resvg::usvg::Tree::from_data(TRAY_ICON_SVG, &resvg::usvg::Options::default())
    else {
        return Vec::new();
    };
    let src_size = tree.size();
    let mut icons = Vec::with_capacity(2);
    for side in [24u32, 48u32] {
        let Some(mut pixmap) = tiny_skia::Pixmap::new(side, side) else {
            continue;
        };
        let scale = (side as f32 / src_size.width()).min(side as f32 / src_size.height());
        let tx = (side as f32 - src_size.width() * scale) * 0.5;
        let ty = (side as f32 - src_size.height() * scale) * 0.5;
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
        resvg::render(&tree, transform, &mut pixmap.as_mut());

        // SNI `IconPixmap` uses big-endian non-premultiplied ARGB32 (`[A, R, G, B]`).
        let mut argb = Vec::with_capacity((side * side * 4) as usize);
        for px in pixmap.pixels() {
            let c = px.demultiply();
            argb.push(c.alpha());
            argb.push(c.red());
            argb.push(c.green());
            argb.push(c.blue());
        }
        icons.push(Icon {
            width: side as i32,
            height: side as i32,
            data: argb,
        });
    }
    icons
}
