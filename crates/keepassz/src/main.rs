#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

rust_i18n::i18n!("locales", fallback = "en");

mod app_icon;
mod autostart;
mod brand_icon;
mod browser;
#[cfg(debug_assertions)]
mod debug_launch;
mod detail_row;
#[cfg(target_os = "macos")]
mod embedded_touch_id;
mod entry_icon;
mod generator;
mod i18n;
mod os_auth;
mod paint_scale;
mod palette;
mod quick_unlock_store;
mod secret_clipboard;
mod settings_view;
mod single_instance;
mod theme;
mod tray;
mod ui_helpers;
mod unlock;
mod window_chrome;
mod workspace;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[cfg(any(windows, target_os = "macos", test))]
use gpui_kit::Pixels;
use gpui_kit::component::ActiveTheme as _;
#[cfg(target_os = "macos")]
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AssetSource, Bounds, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, KeyBinding, MouseButton, ParentElement as _, QuitMode,
    Render, SharedString, Styled as _, Subscription, Task, Window, WindowBounds, WindowId,
    WindowOptions, actions, div, prelude::FluentBuilder as _, px, size,
};
#[cfg(target_os = "macos")]
use gpui_kit::{Global, Menu, MenuItem, OsAction, SystemMenuType};
use keepassz_auth::{AuthError, Availability, Purpose};
use keepassz_core::browser::install;
use keepassz_core::browser::protocol::{
    ACTION_DATABASE_LOCKED, ACTION_DATABASE_UNLOCKED, broadcast,
};
use keepassz_core::browser::{
    BrowserServer, BrowserSlotState, ClientInfo, ErrorCode, HostResult, ManifestSyncPolicy,
};
use keepassz_core::passkey::PasskeyError;
use keepassz_core::{
    AppConfig, DEFAULT_UI_ZOOM_PERCENT, SavedWindowBounds, ThemePreference, TrayIconStyle,
    TrayIconTheme, normalize_ui_zoom_percent, step_ui_zoom_percent,
};

use crate::browser::{
    BrowserCall, BrowserPromptView, BrowserServerStatus, BrowserStep, PendingPasskey,
    PendingPrompt, PromptCancel, PromptConfirm, PromptDecision, PromptKind, PromptSelectNext,
    PromptSelectPrev, passkey_error,
};
use crate::paint_scale::{ScaleOrigin, paint_scale};
use crate::quick_unlock_store::StoredQuickUnlock;
use crate::settings_view::{SettingsEvent, SettingsSection, SettingsView};
use crate::single_instance::{AcquireOutcome, InstanceCommand, SingleInstance};
use crate::theme::{appearance_is_dark, apply_keepassz_theme, register_bundled_fonts};
use crate::tray::{SystemTray, TrayEvent};
use crate::unlock::{QuickUnlockTicket, UnlockEvent, UnlockView, UnlockedVault};
use crate::workspace::{
    CancelEdit, CloseSettings, FocusSearch, LockVault, NewItem, OpenSettings, QuitApp, SaveItem,
    SelectNext, SelectPrev, SyncNow, ToggleGenerator, VaultWorkspace, WorkspaceEvent, ZoomIn,
    ZoomOut, ZoomReset,
};
use secrecy::SecretString;

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Archive,
        ArrowUpDown,
        Award,
        Check,
        CircleQuestionMark,
        Clock,
        Cloud,
        CloudCheck,
        CloudOff,
        CreditCard,
        Download,
        FingerprintPattern,
        Globe,
        IdCard,
        Image,
        KeyRound,
        Landmark,
        Lock,
        LogOut,
        Paperclip,
        Pencil,
        Plug,
        Puzzle,
        RotateCcw,
        ScanFace,
        Server,
        Sparkles,
        StickyNote,
        Tag,
        Trash,
        Unlink,
        User,
        UserRoundKey,
        Wifi,
        X,
    ]
);

/// Optically centered Lucide folder icon (`y: 3.5..20.5`, center `12.0` in `24x24`).
const CENTERED_FOLDER_SVG: &[u8] = include_bytes!("../assets/icons/folder.svg");
/// Windows Hello's smile (Lucide has none); drawn through [`ui_helpers::auth_method_icon`].
const WINDOWS_HELLO_SVG: &[u8] = include_bytes!("../assets/icons/windows-hello.svg");

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == "icons/folder.svg" {
            return Ok(Some(Cow::Borrowed(CENTERED_FOLDER_SVG)));
        }
        if path == ui_helpers::WINDOWS_HELLO_ICON_PATH {
            return Ok(Some(Cow::Borrowed(WINDOWS_HELLO_SVG)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        if ui_helpers::WINDOWS_HELLO_ICON_PATH.starts_with(path) {
            paths.push(ui_helpers::WINDOWS_HELLO_ICON_PATH.into());
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Maximum time after a browser-triggered tray popup appears during which unlocking will
/// automatically tuck the window back into the system tray. Beyond this, assume the user
/// forgot why the window was opened and keep it visible after unlock.
const BROWSER_UNLOCK_AUTO_HIDE_MAX_AGE: Duration = Duration::from_secs(30);
/// Maximum time a `triggerUnlock` browser call waits while the vault stays locked.
const BROWSER_UNLOCK_HOLD_TIMEOUT: Duration = Duration::from_secs(120);
/// Brief pause after unlock before auto-hiding back to the tray so immediate follow-up prompts
/// (such as browser association or passkey selection) cancel the auto-hide cleanly.
const BROWSER_UNLOCK_POST_HIDE_DELAY: Duration = Duration::from_millis(250);

struct LaunchArgs {
    minimized: bool,
    vault_path: Option<PathBuf>,
}

fn parse_launch_args<I: IntoIterator<Item = String>>(args: I) -> LaunchArgs {
    let mut minimized = false;
    let mut vault_path = None;
    for arg in args.into_iter().skip(1) {
        if arg == autostart::MINIMIZED_FLAG {
            minimized = true;
        } else if !arg.starts_with('-') && vault_path.is_none() {
            vault_path = Some(PathBuf::from(arg));
        }
    }
    LaunchArgs {
        minimized,
        vault_path,
    }
}

actions!(
    keepassz,
    [
        CloseWindow,
        MinimizeWindow,
        ZoomWindow,
        ToggleFullscreen,
        HideApp,
        HideOtherApps,
        ShowAllApps,
        OpenAbout,
    ]
);

/// Global handle to the singleton [`KeePassZApp`] entity (used by macOS `on_reopen` and menus).
#[cfg(target_os = "macos")]
struct KeePassZAppGlobal(Entity<KeePassZApp>);
#[cfg(target_os = "macos")]
impl Global for KeePassZAppGlobal {}

/// Decode a `file://` URL delivered by macOS (`application:openURLs:`) into a local path.
#[cfg(any(target_os = "macos", test))]
fn decode_file_url(url: &str) -> Option<PathBuf> {
    let raw = if let Some(rest) = url.strip_prefix("file://localhost") {
        rest
    } else if let Some(rest) = url.strip_prefix("file://") {
        rest
    } else if url.starts_with('/') {
        url
    } else {
        return None;
    };
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let path = String::from_utf8(out).ok()?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

#[cfg(target_os = "macos")]
fn install_macos_menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu {
            name: "KeePassZ".into(),
            disabled: false,
            items: vec![
                MenuItem::action(i18n::tr("menu.about"), OpenAbout),
                MenuItem::separator(),
                MenuItem::action(i18n::tr("menu.settings"), OpenSettings),
                MenuItem::separator(),
                MenuItem::os_submenu(i18n::tr("menu.services"), SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action(i18n::tr("menu.hide_app"), HideApp),
                MenuItem::action(i18n::tr("menu.hide_others"), HideOtherApps),
                MenuItem::action(i18n::tr("menu.show_all"), ShowAllApps),
                MenuItem::separator(),
                MenuItem::action(i18n::tr("menu.quit_app"), QuitApp),
            ],
        },
        Menu {
            name: i18n::tr("menu.file"),
            disabled: false,
            items: vec![
                MenuItem::action(i18n::tr("menu.new_item"), NewItem),
                MenuItem::separator(),
                MenuItem::action(i18n::tr("menu.sync_now"), SyncNow),
                MenuItem::action(i18n::tr("menu.lock_vault"), LockVault),
                MenuItem::separator(),
                MenuItem::action(i18n::tr("menu.close_window"), CloseWindow),
            ],
        },
        Menu {
            name: i18n::tr("menu.edit"),
            disabled: false,
            items: vec![
                MenuItem::os_action(i18n::tr("menu.undo"), Undo, OsAction::Undo),
                MenuItem::os_action(i18n::tr("menu.redo"), Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action(i18n::tr("menu.cut"), Cut, OsAction::Cut),
                MenuItem::os_action(i18n::tr("menu.copy"), Copy, OsAction::Copy),
                MenuItem::os_action(i18n::tr("menu.paste"), Paste, OsAction::Paste),
                MenuItem::os_action(i18n::tr("menu.select_all"), SelectAll, OsAction::SelectAll),
            ],
        },
        Menu {
            name: i18n::tr("menu.view"),
            disabled: false,
            items: vec![
                MenuItem::action(i18n::tr("menu.find"), FocusSearch),
                MenuItem::action(i18n::tr("menu.password_generator"), ToggleGenerator),
                MenuItem::separator(),
                MenuItem::action(i18n::tr("menu.zoom_in"), ZoomIn),
                MenuItem::action(i18n::tr("menu.zoom_out"), ZoomOut),
                MenuItem::action(i18n::tr("menu.actual_size"), ZoomReset),
                MenuItem::separator(),
                MenuItem::action(i18n::tr("menu.enter_full_screen"), ToggleFullscreen),
            ],
        },
        Menu {
            name: i18n::tr("menu.window"),
            disabled: false,
            items: vec![
                MenuItem::action(i18n::tr("menu.minimize"), MinimizeWindow),
                MenuItem::action(i18n::tr("menu.zoom"), ZoomWindow),
            ],
        },
    ]);
}

fn app_key_bindings() -> Vec<KeyBinding> {
    let bindings = vec![
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-q"
            } else {
                "ctrl-q"
            },
            QuitApp,
            None,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            },
            FocusSearch,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k"
            } else {
                "ctrl-k"
            },
            FocusSearch,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-n"
            } else {
                "ctrl-n"
            },
            NewItem,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-g"
            } else {
                "ctrl-g"
            },
            ToggleGenerator,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-,"
            } else {
                "ctrl-,"
            },
            OpenSettings,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-l"
            } else {
                "ctrl-l"
            },
            LockVault,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-s"
            } else {
                "ctrl-s"
            },
            SaveItem,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-shift-s"
            } else {
                "ctrl-shift-s"
            },
            SyncNow,
            Some("KeePassZWorkspace"),
        ),
        KeyBinding::new("up", SelectPrev, Some("KeePassZWorkspace")),
        KeyBinding::new("down", SelectNext, Some("KeePassZWorkspace")),
        KeyBinding::new("escape", CancelEdit, Some("KeePassZWorkspace")),
        KeyBinding::new("escape", CloseSettings, Some("KeePassZSettings")),
        KeyBinding::new("enter", PromptConfirm, Some("KeePassZBrowserPrompt")),
        KeyBinding::new("escape", PromptCancel, Some("KeePassZBrowserPrompt")),
        KeyBinding::new("up", PromptSelectPrev, Some("KeePassZBrowserPrompt")),
        KeyBinding::new("down", PromptSelectNext, Some("KeePassZBrowserPrompt")),
        // UI zoom (browser-style). `=`/`+` both zoom in so it works with and without Shift.
        // No `*-shift-*` variants: every platform reports a shifted symbol key as the
        // character the layout produces (Shift+= → `+`) with Shift removed.
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-="
            } else {
                "ctrl-="
            },
            ZoomIn,
            None,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-+"
            } else {
                "ctrl-+"
            },
            ZoomIn,
            None,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd--"
            } else {
                "ctrl--"
            },
            ZoomOut,
            None,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-0"
            } else {
                "ctrl-0"
            },
            ZoomReset,
            None,
        ),
    ];
    #[cfg(target_os = "macos")]
    let bindings = {
        let mut bindings = bindings;
        bindings.extend([
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("cmd-m", MinimizeWindow, None),
            KeyBinding::new("cmd-h", HideApp, None),
            KeyBinding::new("cmd-alt-h", HideOtherApps, None),
            KeyBinding::new("ctrl-cmd-f", ToggleFullscreen, None),
        ]);
        bindings
    };
    bindings
}

fn main() {
    let launch = parse_launch_args(std::env::args());
    let command = if launch.minimized {
        InstanceCommand::Noop
    } else {
        InstanceCommand::Activate {
            vault_path: launch.vault_path.clone(),
        }
    };
    let (single_instance_guard, instance_rx) = match SingleInstance::acquire(&command) {
        Ok(AcquireOutcome::Forwarded) => return,
        Ok(AcquireOutcome::Primary { guard, rx }) => (Some(guard), Some(rx)),
        Err(err) => {
            eprintln!("keepassz: single-instance guard unavailable: {err}");
            (None, None)
        }
    };
    let initial_vault_path = launch.vault_path;
    let start_minimized = launch.minimized;

    let gpui_app = gpui_kit::application().with_assets(AppAssets);
    #[cfg(target_os = "macos")]
    let (open_urls_tx, open_urls_rx) = async_channel::unbounded::<Vec<String>>();
    #[cfg(target_os = "macos")]
    {
        gpui_app.on_reopen(|cx| {
            if let Some(global) = cx.try_global::<KeePassZAppGlobal>() {
                let app = global.0.clone();
                app.update(cx, |app, cx| app.cancel_browser_unlock_auto_hide(cx));
                show_or_activate_window(&app, cx);
            }
        });
        let tx = open_urls_tx.clone();
        gpui_app.on_open_urls(move |urls| {
            let _ = tx.try_send(urls);
        });
    }

    gpui_app.run(move |cx| {
        gpui_kit::init(cx);
        register_bundled_fonts(cx);
        app_icon::sync_app_icon();
        cx.bind_keys(app_key_bindings());

        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let mut config = AppConfig::load();
        #[cfg(debug_assertions)]
        let debug_launch = {
            let opts = debug_launch::DebugLaunchOptions::from_env();
            opts.apply_to_config(&mut config);
            opts
        };
        i18n::apply_locale(config.language.as_deref());
        apply_keepassz_theme(config.theme, None, cx);

        let app = cx.new(|cx| {
            KeePassZApp::new(
                initial_vault_path.clone(),
                start_minimized,
                config,
                single_instance_guard,
                instance_rx,
                #[cfg(target_os = "macos")]
                open_urls_rx,
                #[cfg(debug_assertions)]
                Some(debug_launch),
                cx,
            )
        });
        #[cfg(target_os = "macos")]
        cx.set_global(KeePassZAppGlobal(app.clone()));

        // Global app actions (work on every screen and from the macOS menu bar even when
        // no window is open). Actions dispatched mid-window-update defer window changes.
        {
            let a = app.clone();
            cx.on_action(move |_: &QuitApp, cx| {
                a.update(cx, |app, cx| app.request_quit(cx));
            });
            let a = app.clone();
            cx.on_action(move |_: &ZoomIn, cx| defer_ui_zoom_step(&a, Some(true), cx));
            let a = app.clone();
            cx.on_action(move |_: &ZoomOut, cx| defer_ui_zoom_step(&a, Some(false), cx));
            let a = app.clone();
            cx.on_action(move |_: &ZoomReset, cx| defer_ui_zoom_step(&a, None, cx));
            cx.on_action(|_: &HideApp, cx| cx.hide());
            cx.on_action(|_: &HideOtherApps, cx| cx.hide_other_apps());
            cx.on_action(|_: &ShowAllApps, cx| cx.unhide_other_apps());
            let a = app.clone();
            cx.on_action(move |_: &OpenAbout, cx| {
                let app = a.clone();
                cx.defer(move |cx| open_settings_section(&app, SettingsSection::About, cx));
            });
        }

        #[cfg(target_os = "macos")]
        install_macos_menus(cx);

        let app_on_close = app.clone();
        cx.on_window_closed(move |cx, window_id| {
            app_on_close.update(cx, |app, cx| app.on_window_closed(window_id, cx));
        })
        .detach();

        let app_on_quit = app.clone();
        cx.on_app_quit(move |cx| {
            app_on_quit.update(cx, |app, cx| app.shutdown_for_quit(cx));
            async {}
        })
        .detach();

        if start_minimized {
            if app.read(cx).should_keep_running_in_tray() {
                app_icon::set_dock_visible(false);
            }
        } else {
            open_main_window(app, cx);
        }
    });
}

struct ActiveWindow {
    handle: AnyWindowHandle,
    root: Entity<KeePassZRoot>,
}

struct ActivePrompt {
    view: Entity<BrowserPromptView>,
    pending: PendingPrompt,
    _sub: Subscription,
}

/// A `triggerUnlock` browser call waiting for the user to unlock the vault.
struct PendingUnlockCall {
    call: BrowserCall,
    arrived_at: Instant,
}

/// Tracks an unlock screen brought up specifically by a browser `triggerUnlock` request.
struct BrowserUnlockSession {
    /// True only when the window was closed in the tray and opened solely for this request.
    opened_from_tray: bool,
    opened_at: Instant,
    hint: String,
}

/// Application-wide state that persists while the window is closed into the system tray.
///
/// Owns the unlocked [`VaultWorkspace`] (so auto-lock, periodic sync, and browser integration
/// keep running in the background), the KeePassXC-Browser IPC server, the Quick Unlock sealed
/// ticket, and the platform [`SystemTray`].
struct KeePassZApp {
    config: AppConfig,
    /// Pending CLI vault path consumed on the very first unlock screen.
    pending_initial_path: Option<PathBuf>,
    #[cfg(debug_assertions)]
    pending_debug_launch: Option<debug_launch::DebugLaunchOptions>,
    last_vault_path: Option<PathBuf>,
    first_window_opened: bool,
    /// Launched with `--minimized` and waiting in the system tray before the first window opens.
    pending_minimized_start: bool,

    /// Currently unlocked vault workspace (survives window close -> tray -> reopen).
    workspace: Option<Entity<VaultWorkspace>>,
    _workspace_sub: Option<Subscription>,

    // KeePassXC-Browser integration (IPC server + manifest sync + pending prompts)
    browser_server: Option<BrowserServer>,
    browser_status: BrowserServerStatus,
    browser_slots: Vec<BrowserSlotState>,
    browser_notice: Option<String>,
    browser_error: Option<String>,
    browser_queue: VecDeque<PendingPrompt>,
    pending_unlock_calls: Vec<PendingUnlockCall>,
    browser_unlock_session: Option<BrowserUnlockSession>,
    os_auth_verifying: usize,
    _browser_task: Option<Task<()>>,
    _browser_watch_task: Option<Task<()>>,
    _unlock_hold_timeout_task: Option<Task<()>>,
    _browser_unlock_expiry_task: Option<Task<()>>,
    _auto_hide_task: Option<Task<()>>,

    /// OS authentication (polkit / Touch ID / Windows Hello); `None` until probed.
    auth_availability: Option<Availability>,
    /// Sealed credentials of the vault locked last, for Quick Unlock (memory only).
    quick_unlock: Option<QuickUnlockTicket>,
    /// Windows, Keep after restart: the Windows Hello key and the vault kept with it
    /// (`quick-unlock.json`), once the first Quick Unlock has made the key.
    stored_quick_unlock: Option<StoredQuickUnlock>,

    // Single-instance IPC listener
    single_instance: Option<SingleInstance>,
    _instance_task: Option<Task<()>>,
    #[cfg(target_os = "macos")]
    _open_urls_task: Option<Task<()>>,

    // Platform system tray
    tray: Option<SystemTray>,
    tray_available: bool,
    _tray_task: Option<Task<()>>,

    /// Currently visible main window, or `None` while minimized to the system tray.
    active_window: Option<ActiveWindow>,
    /// True while an async `open_window` task is in flight so concurrent activations don't open two.
    opening_window: bool,
    /// Settings section requested while the main window was opening asynchronously.
    pending_settings_section: Option<SettingsSection>,
    /// Whether `config.window_bounds` has unsaved edits pending debounce flush.
    bounds_dirty: bool,
    _bounds_save_task: Option<Task<()>>,
    quitting: bool,
}

impl KeePassZApp {
    fn new(
        initial_path: Option<PathBuf>,
        start_minimized: bool,
        config: AppConfig,
        single_instance: Option<SingleInstance>,
        instance_rx: Option<async_channel::Receiver<InstanceCommand>>,
        #[cfg(target_os = "macos")] open_urls_rx: async_channel::Receiver<Vec<String>>,
        #[cfg(debug_assertions)] debug_launch: Option<debug_launch::DebugLaunchOptions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let last_vault_path = initial_path
            .clone()
            .or_else(|| config.recent_vaults.first().cloned());
        let browser_enabled = config.browser_integration;
        let stored_quick_unlock = keeps_quick_unlock(&config)
            .then(quick_unlock_store::load)
            .flatten();

        let mut this = Self {
            config,
            pending_initial_path: initial_path,
            #[cfg(debug_assertions)]
            pending_debug_launch: debug_launch,
            last_vault_path,
            first_window_opened: false,
            pending_minimized_start: start_minimized,
            workspace: None,
            _workspace_sub: None,
            browser_server: None,
            browser_status: BrowserServerStatus::Disabled,
            browser_slots: install::browser_slot_states(),
            browser_notice: None,
            browser_error: None,
            browser_queue: VecDeque::new(),
            pending_unlock_calls: Vec::new(),
            browser_unlock_session: None,
            os_auth_verifying: 0,
            _browser_task: None,
            _browser_watch_task: None,
            _unlock_hold_timeout_task: None,
            _browser_unlock_expiry_task: None,
            _auto_hide_task: None,
            auth_availability: None,
            quick_unlock: None,
            stored_quick_unlock,
            single_instance,
            _instance_task: None,
            #[cfg(target_os = "macos")]
            _open_urls_task: None,
            tray: None,
            tray_available: false,
            _tray_task: None,
            active_window: None,
            opening_window: false,
            pending_settings_section: None,
            bounds_dirty: false,
            _bounds_save_task: None,
            quitting: false,
        };

        this.sync_quit_mode(cx);
        if let Some(rx) = instance_rx {
            this.start_instance_listener(rx, cx);
        }
        #[cfg(target_os = "macos")]
        this.start_open_urls_listener(open_urls_rx, cx);
        this.start_tray(cx);
        if browser_enabled {
            this.start_browser(cx);
        }
        this.probe_os_auth(cx);
        this
    }

    // ----------------------------------------------------------------- single-instance IPC

    fn start_instance_listener(
        &mut self,
        rx: async_channel::Receiver<InstanceCommand>,
        cx: &mut Context<Self>,
    ) {
        let app_handle = cx.entity().clone();
        self._instance_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(cmd) = rx.recv().await {
                match cmd {
                    InstanceCommand::Activate { vault_path } => {
                        let _ = this.update(cx, |this, cx| {
                            this.cancel_browser_unlock_auto_hide(cx);
                            if this.workspace.is_none()
                                && let Some(path) = vault_path
                            {
                                this.last_vault_path = Some(path.clone());
                                if this.active_window.is_none() {
                                    this.pending_initial_path = Some(path);
                                }
                            }
                        });
                        let app = app_handle.clone();
                        cx.update(|cx| show_or_activate_window(&app, cx));
                    }
                    InstanceCommand::Noop => {}
                }
            }
        }));
    }

    #[cfg(target_os = "macos")]
    fn start_open_urls_listener(
        &mut self,
        rx: async_channel::Receiver<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        let app_handle = cx.entity().clone();
        self._open_urls_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(urls) = rx.recv().await {
                let vault_path = urls.iter().find_map(|u| decode_file_url(u));
                if let Some(path) = vault_path {
                    let _ = this.update(cx, |this, cx| {
                        this.cancel_browser_unlock_auto_hide(cx);
                        if this.workspace.is_none() {
                            this.last_vault_path = Some(path.clone());
                            if this.active_window.is_none() {
                                this.pending_initial_path = Some(path);
                            }
                        }
                    });
                    let app = app_handle.clone();
                    cx.update(|cx| show_or_activate_window(&app, cx));
                }
            }
        }));
    }

    // ----------------------------------------------------------------- system tray & lifecycle

    fn should_keep_running_in_tray(&self) -> bool {
        !self.quitting
            && ((self.config.close_to_tray && self.tray_available) || self.pending_minimized_start)
    }

    fn sync_quit_mode(&self, cx: &mut App) {
        let mode = if self.should_keep_running_in_tray() {
            QuitMode::Explicit
        } else {
            QuitMode::LastWindowClosed
        };
        cx.set_quit_mode(mode);
    }

    fn start_tray(&mut self, cx: &mut Context<Self>) {
        let (tray, rx) =
            SystemTray::start(self.config.tray_icon_style, self.config.tray_icon_theme);
        self.tray = Some(tray);
        let app_handle = cx.entity().clone();
        self._tray_task = Some(cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                match event {
                    TrayEvent::Activate => {
                        let _ = this.update(cx, |this, cx| {
                            this.cancel_browser_unlock_auto_hide(cx);
                        });
                        let app = app_handle.clone();
                        cx.update(|cx| show_or_activate_window(&app, cx));
                    }
                    TrayEvent::Quit => {
                        let _ = this.update(cx, |this, cx| this.request_quit(cx));
                        break;
                    }
                    TrayEvent::AvailabilityChanged(available) => {
                        let _ = this.update(cx, |this, cx| {
                            this.set_tray_available(available, cx);
                        });
                    }
                }
            }
        }));
    }

    fn set_tray_available(&mut self, available: bool, cx: &mut Context<Self>) {
        let changed = self.tray_available != available;
        self.tray_available = available;

        // If started with `--minimized` on a desktop without a system tray (e.g. stock GNOME
        // without AppIndicator), open the window so KeePassZ doesn't stay unreachable.
        if !available && self.pending_minimized_start && self.active_window.is_none() {
            self.pending_minimized_start = false;
            self.sync_quit_mode(cx);
            let app = cx.entity().clone();
            cx.defer(move |cx| show_or_activate_window(&app, cx));
            return;
        }

        if !changed {
            return;
        }
        self.sync_quit_mode(cx);
        if let Some(win) = &self.active_window {
            let root = win.root.clone();
            cx.defer(move |cx| {
                root.update(cx, |r, cx| r.push_tray_availability(available, cx));
            });
        }
    }

    fn set_close_to_tray(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.config.close_to_tray = enabled;
        let _ = self.config.save();
        self.sync_quit_mode(cx);
    }

    fn set_tray_icon_appearance(&mut self, style: TrayIconStyle, theme: TrayIconTheme) {
        self.config.tray_icon_style = style;
        self.config.tray_icon_theme = theme;
        let _ = self.config.save();
        if let Some(tray) = &self.tray {
            tray.set_icon_appearance(style, theme);
        }
    }

    fn note_window_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(next) = capture_window_bounds(window, self.config.window_bounds, cx) else {
            return;
        };
        self.config.window_bounds = Some(next);
        self.bounds_dirty = true;
        // Debounce config writes while the user drags/resizes the window.
        self._bounds_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, _| this.flush_window_bounds());
        }));
    }

    fn flush_window_bounds(&mut self) {
        if self.bounds_dirty {
            self.bounds_dirty = false;
            self._bounds_save_task = None;
            let _ = self.config.save();
        }
    }

    fn on_window_closed(&mut self, window_id: WindowId, cx: &mut Context<Self>) {
        let closed = self
            .active_window
            .as_ref()
            .is_some_and(|w| w.handle.window_id() == window_id);
        if !closed {
            return;
        }
        self.flush_window_bounds();
        self.active_window = None;
        self.browser_unlock_session = None;
        self._browser_unlock_expiry_task = None;
        self._auto_hide_task = None;
        if let Some(ws) = &self.workspace {
            ws.update(cx, |w, cx| w.on_window_detached(cx));
        } else {
            // Closing the unlock window cancels any held browser `triggerUnlock` calls immediately.
            self.reject_pending_unlock_calls(ErrorCode::DatabaseNotOpened);
        }
        // Any queued prompts waiting for the window that the user just closed are cancelled.
        while let Some(pending) = self.browser_queue.pop_front() {
            pending.answer(Err(ErrorCode::ActionCancelledOrDenied));
        }
        if self.should_keep_running_in_tray() {
            app_icon::set_dock_visible(false);
        }
    }

    fn request_quit(&mut self, cx: &mut Context<Self>) {
        self.shutdown_for_quit(cx);
        cx.quit();
    }

    fn shutdown_for_quit(&mut self, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        self.pending_minimized_start = false;
        self.flush_window_bounds();
        self.sync_quit_mode(cx);
        // Before the platform hands the clipboard to an X11 clipboard manager on exit.
        if let Some(ws) = &self.workspace {
            ws.update(cx, |w, cx| w.clear_copied_secret(cx));
        }
        // Dropping `VaultWorkspace` flushes deferred `usage_dirty` updates to disk.
        self._workspace_sub = None;
        self.workspace = None;
        self.quick_unlock = None;
        self.stop_browser(false, cx);
        if let Some(mut guard) = self.single_instance.take() {
            guard.shutdown();
        }
        self._instance_task = None;
        if let Some(mut tray) = self.tray.take() {
            tray.shutdown();
        }
        self._tray_task = None;
    }

    // ----------------------------------------------------------------- OS authentication

    /// (Re-)check whether system authentication can be used (polkit policy installed, Touch ID
    /// enrolled, ...). Cheap; done at startup and when Settings → Security opens.
    fn probe_os_auth(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let availability = os_auth::availability().await;
            let _ = this.update(cx, |this, cx| {
                this.auth_availability = Some(availability);
                this.push_auth_state_to_window(cx);
            });
        })
        .detach();
    }

    fn os_auth_method(&self) -> Option<keepassz_auth::Method> {
        self.auth_availability
            .as_ref()
            .and_then(Availability::method)
    }

    fn quick_unlock_offer(&self) -> Option<(QuickUnlockTicket, keepassz_auth::Method)> {
        let method = self.os_auth_method().filter(|_| self.config.quick_unlock)?;
        if !keeps_quick_unlock(&self.config) {
            return self.quick_unlock.clone().map(|t| (t, method));
        }
        // The vault kept after a restart; else this session's, making the Windows Hello key
        // that keeps it on the way.
        let saved = self
            .stored_quick_unlock
            .as_ref()
            .and_then(QuickUnlockTicket::saved);
        saved
            .or_else(|| {
                self.quick_unlock
                    .clone()
                    .map(QuickUnlockTicket::keeping_after_restart)
            })
            .map(|t| (t, method))
    }

    /// Keep `path`'s credentials for after a restart, sealed to the hardware key (no prompt),
    /// replacing any previously kept vault.
    ///
    /// - When a key already exists in `stored_quick_unlock`, seals and saves synchronously.
    /// - On signed macOS builds (`supports_silent_create`), creates the Secure Enclave key in the
    ///   background right away (zero Touch ID prompt) so quitting immediately after unlocking with
    ///   the master password already enables Touch ID on the next launch.
    /// - On Windows, creating a Windows Hello key always prompts, so it stays deferred until the
    ///   first Quick Unlock in the session.
    fn keep_credentials(
        &mut self,
        path: &Path,
        password: &SecretString,
        keyfile: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        if !keeps_quick_unlock(&self.config) {
            return;
        }
        if let Some(next) = self
            .stored_quick_unlock
            .as_ref()
            .and_then(|stored| stored.with_vault(path, password, keyfile))
        {
            quick_unlock_store::save(&next);
            self.stored_quick_unlock = Some(next);
            return;
        }
        if !keepassz_auth::persist::supports_silent_create() {
            return;
        }
        let path = path.to_path_buf();
        let password = password.clone();
        let keyfile = keyfile.map(Path::to_path_buf);
        cx.spawn(async move |this, cx| {
            let Ok(key) = os_auth::create_hello_key_silent().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if !keeps_quick_unlock(&this.config) {
                    os_auth::forget_hello_key();
                    return;
                }
                let base = StoredQuickUnlock::new(key);
                if let Some(next) = base.with_vault(&path, &password, keyfile.as_deref()) {
                    quick_unlock_store::save(&next);
                    this.stored_quick_unlock = Some(next);
                    this.push_auth_state_to_window(cx);
                }
            });
        })
        .detach();
    }

    /// Drop what Keep after restart saved: the file, and the Windows Hello key with it.
    fn forget_kept_quick_unlock(&mut self) {
        self.stored_quick_unlock = None;
        quick_unlock_store::remove();
        os_auth::forget_hello_key();
    }

    fn push_auth_state_to_window(&self, cx: &mut Context<Self>) {
        let Some(win) = &self.active_window else {
            return;
        };
        let root = win.root.clone();
        let availability = self.auth_availability.clone();
        let offer = self.quick_unlock_offer();
        cx.defer(move |cx| {
            root.update(cx, |r, cx| r.push_auth_state(availability, offer, cx));
        });
    }

    // ----------------------------------------------------------------- browser integration

    fn reconcile_browser_manifests(&mut self) {
        self.browser_error = None;
        let mut config_changed = false;
        let mut restored_slot_ids: Vec<&'static str> = Vec::new();
        let mut failed_slot: Option<(&'static str, String)> = None;
        if let Some(proxy) = install::default_proxy_path() {
            let policy = ManifestSyncPolicy {
                enabled_slots: &self.config.browser_enabled_slots,
                disabled_slots: &self.config.browser_disabled_slots,
                auto_restore: self.config.browser_auto_restore,
            };
            let outcomes = install::sync_manifests(&proxy, policy);
            for (slot, outcome) in outcomes {
                match outcome {
                    install::EnsureOutcome::Installed => {
                        config_changed |= self.config.enable_browser_slot(slot.id);
                    }
                    install::EnsureOutcome::Updated => {}
                    install::EnsureOutcome::Restored => {
                        restored_slot_ids.push(slot.id);
                    }
                    install::EnsureOutcome::Failed(err) => {
                        failed_slot = Some((slot.id, err.to_string()));
                    }
                }
            }
        }
        let fresh = install::browser_slot_states();
        let label_for = |id: &str| {
            fresh
                .iter()
                .find(|s| s.slot.id == id)
                .map(BrowserSlotState::display_label)
                .unwrap_or_else(|| id.to_string())
        };
        if let Some((slot_id, err)) = failed_slot {
            let msg = rust_i18n::t!(
                "app_browser.setup_error",
                label = label_for(slot_id),
                error = err
            )
            .into_owned();
            eprintln!("keepassz: {msg}");
            self.browser_error = Some(msg);
        }
        // Record any already-active KeePassZ slot so existing users get auto-restore protection too.
        for state in &fresh {
            if state.is_keepassz()
                && !self
                    .config
                    .browser_disabled_slots
                    .iter()
                    .any(|s| s == state.slot.id)
            {
                config_changed |= self.config.enable_browser_slot(state.slot.id);
            }
        }
        if config_changed {
            let _ = self.config.save();
        }
        if !restored_slot_ids.is_empty() {
            let names: Vec<String> = restored_slot_ids.into_iter().map(label_for).collect();
            self.browser_notice = Some(
                rust_i18n::t!("app_browser.restored_notice", names = names.join(", ")).into_owned(),
            );
        }
        self.browser_slots = fresh;
    }

    fn start_browser_watcher(&mut self, cx: &mut Context<Self>) {
        self._browser_watch_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let Ok((enabled_slots, disabled_slots, auto_restore)) =
                    this.read_with(cx, |app, _| {
                        (
                            app.config.browser_enabled_slots.clone(),
                            app.config.browser_disabled_slots.clone(),
                            app.config.browser_auto_restore,
                        )
                    })
                else {
                    break;
                };
                let (fresh, installed_ids, restored_labels, err_msg) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut installed_ids: Vec<&'static str> = Vec::new();
                        let mut restored_ids: Vec<&'static str> = Vec::new();
                        let mut failed: Option<(&'static str, String)> = None;
                        if let Some(proxy) = install::default_proxy_path() {
                            let policy = ManifestSyncPolicy {
                                enabled_slots: &enabled_slots,
                                disabled_slots: &disabled_slots,
                                auto_restore,
                            };
                            for (slot, outcome) in install::sync_manifests(&proxy, policy) {
                                match outcome {
                                    install::EnsureOutcome::Installed => {
                                        installed_ids.push(slot.id);
                                    }
                                    install::EnsureOutcome::Restored => {
                                        restored_ids.push(slot.id);
                                    }
                                    install::EnsureOutcome::Failed(err) => {
                                        failed = Some((slot.id, err.to_string()));
                                    }
                                    install::EnsureOutcome::Updated => {}
                                }
                            }
                        }
                        let fresh = install::browser_slot_states();
                        let label_for = |id: &str| {
                            fresh
                                .iter()
                                .find(|s| s.slot.id == id)
                                .map(BrowserSlotState::display_label)
                                .unwrap_or_else(|| id.to_string())
                        };
                        let restored: Vec<String> =
                            restored_ids.into_iter().map(label_for).collect();
                        let err_msg = failed.map(|(id, err)| {
                            rust_i18n::t!(
                                "app_browser.restore_error",
                                label = label_for(id),
                                error = err
                            )
                            .into_owned()
                        });
                        (fresh, installed_ids, restored, err_msg)
                    })
                    .await;
                let updated = this.update(cx, |app, cx| {
                    let mut config_changed = false;
                    for id in installed_ids {
                        config_changed |= app.config.enable_browser_slot(id);
                    }
                    if config_changed {
                        let _ = app.config.save();
                    }
                    let changed = fresh != app.browser_slots
                        || !restored_labels.is_empty()
                        || (err_msg.is_some() && err_msg != app.browser_error);
                    if !changed {
                        return;
                    }
                    app.browser_slots = fresh;
                    if let Some(err) = err_msg {
                        app.browser_error = Some(err);
                    }
                    if !restored_labels.is_empty() {
                        let names = restored_labels.join(", ");
                        app.browser_notice = Some(
                            rust_i18n::t!("app_browser.restored_notice", names = names)
                                .into_owned(),
                        );
                    }
                    app.push_browser_state_to_window(cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        }));
    }

    fn start_browser(&mut self, cx: &mut Context<Self>) {
        if self.browser_server.is_some() {
            return;
        }
        match browser::start_server() {
            Ok((server, rx)) => {
                self.reconcile_browser_manifests();
                self.browser_status = BrowserServerStatus::Listening(server.path().to_path_buf());
                self.browser_server = Some(server);
                self._browser_task = Some(cx.spawn(async move |this, cx| {
                    while let Ok(call) = rx.recv().await {
                        let handled = this.update(cx, |this, cx| {
                            this.on_browser_call(call, cx);
                        });
                        if handled.is_err() {
                            break;
                        }
                    }
                }));
                self.start_browser_watcher(cx);
            }
            Err(msg) => {
                self.browser_status = BrowserServerStatus::Error(msg);
                self.browser_slots = install::browser_slot_states();
            }
        }
        self.push_browser_state_to_window(cx);
    }

    fn stop_browser(&mut self, uninstall_manifests: bool, cx: &mut Context<Self>) {
        if let Some(server) = self.browser_server.take() {
            server.stop();
        }
        self._browser_task = None;
        self._browser_watch_task = None;
        while let Some(pending) = self.browser_queue.pop_front() {
            pending.answer(Err(ErrorCode::ActionCancelledOrDenied));
        }
        self.reject_pending_unlock_calls(ErrorCode::DatabaseNotOpened);
        self.cancel_browser_unlock_auto_hide(cx);
        self.browser_error = None;
        self.browser_notice = None;
        if uninstall_manifests {
            for state in install::browser_slot_states() {
                if state.is_keepassz()
                    && let Err(err) = install::uninstall(state.slot.primary)
                {
                    self.browser_error = Some(
                        rust_i18n::t!(
                            "app_browser.remove_error",
                            label = state.display_label(),
                            error = err
                        )
                        .into_owned(),
                    );
                }
            }
        }
        self.browser_slots = install::browser_slot_states();
        self.browser_status = BrowserServerStatus::Disabled;
        if let Some(win) = &self.active_window {
            let root = win.root.clone();
            let status = self.browser_status.clone();
            let slots = self.browser_slots.clone();
            let notice = self.browser_notice.clone();
            let error = self.browser_error.clone();
            cx.defer(move |cx| {
                root.update(cx, |r, cx| {
                    r.clear_browser_prompt(cx);
                    r.push_browser_state(status, slots, notice, error, cx);
                });
            });
        }
    }

    fn set_browser_slot_enabled(
        &mut self,
        slot_id: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.browser_error = None;
        let Some(slot) = install::slot_by_id(slot_id) else {
            return;
        };
        let prev_state = self
            .browser_slots
            .iter()
            .find(|s| s.slot.id == slot_id)
            .cloned();
        let label = prev_state
            .as_ref()
            .map(BrowserSlotState::display_label)
            .unwrap_or_else(|| slot.primary.label().to_string());
        if enabled {
            let Some(proxy) = install::default_proxy_path() else {
                self.browser_error = Some(i18n::ts("app_browser.proxy_not_found"));
                self.push_browser_state_to_window(cx);
                return;
            };
            let was_other = prev_state.as_ref().is_some_and(BrowserSlotState::is_other);
            match install::install(slot.primary, &proxy) {
                Ok(_) => {
                    self.config.enable_browser_slot(slot_id);
                    let _ = self.config.save();
                    self.browser_notice = if was_other {
                        Some(
                            rust_i18n::t!("app_browser.switched_notice", names = label)
                                .into_owned(),
                        )
                    } else {
                        None
                    };
                }
                Err(err) => {
                    self.browser_error = Some(
                        rust_i18n::t!("app_browser.setup_error", label = label, error = err)
                            .into_owned(),
                    );
                }
            }
        } else {
            let had_backup = install::has_backup(slot.primary);
            match install::uninstall(slot.primary) {
                Ok(_) => {
                    self.config.disable_browser_slot(slot_id);
                    let _ = self.config.save();
                    self.browser_notice = if had_backup {
                        Some(format!("Restored KeePassXC Desktop app for {label}."))
                    } else {
                        None
                    };
                }
                Err(err) => {
                    self.browser_error = Some(
                        rust_i18n::t!("app_browser.disable_error", label = label, error = err)
                            .into_owned(),
                    );
                }
            }
        }
        self.browser_slots = install::browser_slot_states();
        self.push_browser_state_to_window(cx);
    }

    fn claim_all_conflict_slots(&mut self, cx: &mut Context<Self>) {
        self.browser_error = None;
        let Some(proxy) = install::default_proxy_path() else {
            self.browser_error =
                Some("keepassz-proxy was not found next to the KeePassZ executable.".into());
            self.push_browser_state_to_window(cx);
            return;
        };
        let mut switched = Vec::new();
        for state in install::browser_slot_states() {
            if state.is_detected() && state.is_other() {
                match install::install(state.slot.primary, &proxy) {
                    Ok(_) => {
                        self.config.enable_browser_slot(state.slot.id);
                        switched.push(state.display_label());
                    }
                    Err(err) => {
                        self.browser_error = Some(
                            rust_i18n::t!(
                                "app_browser.switch_error",
                                label = state.display_label(),
                                error = err
                            )
                            .into_owned(),
                        );
                    }
                }
            }
        }
        if !switched.is_empty() {
            let _ = self.config.save();
            self.browser_notice = Some(
                rust_i18n::t!("app_browser.switched_notice", names = switched.join(", "))
                    .into_owned(),
            );
        }
        self.browser_slots = install::browser_slot_states();
        self.push_browser_state_to_window(cx);
    }

    fn set_browser_auto_restore(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.config.browser_auto_restore = enabled;
        let _ = self.config.save();
        if enabled && self.browser_server.is_some() {
            self.reconcile_browser_manifests();
        } else {
            self.browser_slots = install::browser_slot_states();
        }
        self.push_browser_state_to_window(cx);
    }

    fn refresh_browser_slots(&mut self, cx: &mut Context<Self>) {
        if self.browser_server.is_some() {
            self.reconcile_browser_manifests();
        } else {
            self.browser_slots = install::browser_slot_states();
        }
        self.push_browser_state_to_window(cx);
    }

    fn push_browser_state_to_window(&self, cx: &mut Context<Self>) {
        let Some(win) = &self.active_window else {
            return;
        };
        let root = win.root.clone();
        let status = self.browser_status.clone();
        let slots = self.browser_slots.clone();
        let notice = self.browser_notice.clone();
        let error = self.browser_error.clone();
        cx.defer(move |cx| {
            root.update(cx, |r, cx| {
                r.push_browser_state(status, slots, notice, error, cx);
            });
        });
    }

    fn browser_broadcast(&self, action: &str) {
        if let Some(server) = &self.browser_server {
            server.broadcast(&broadcast(action));
        }
    }

    fn reject_pending_unlock_calls(&mut self, code: ErrorCode) {
        self._unlock_hold_timeout_task = None;
        for pending in self.pending_unlock_calls.drain(..) {
            let _ = pending.call.reply.send(Err(code));
        }
    }

    fn cancel_browser_unlock_auto_hide(&mut self, cx: &mut Context<Self>) {
        self.browser_unlock_session = None;
        self._browser_unlock_expiry_task = None;
        self._auto_hide_task = None;
        self.push_browser_unlock_hint_to_window(None, cx);
    }

    fn push_browser_unlock_hint_to_window(&self, hint: Option<String>, cx: &mut Context<Self>) {
        let Some(win) = &self.active_window else {
            return;
        };
        let root = win.root.clone();
        cx.defer(move |cx| {
            root.update(cx, |r, cx| r.push_browser_unlock_hint(hint, cx));
        });
    }

    fn active_browser_unlock_hint(&self) -> Option<String> {
        self.browser_unlock_session
            .as_ref()
            .filter(|s| s.opened_at.elapsed() <= BROWSER_UNLOCK_AUTO_HIDE_MAX_AGE)
            .map(|s| s.hint.clone())
    }

    fn schedule_unlock_hold_timeout(&mut self, cx: &mut Context<Self>) {
        if self.pending_unlock_calls.is_empty() {
            self._unlock_hold_timeout_task = None;
            return;
        }
        let Some(oldest) = self.pending_unlock_calls.iter().map(|c| c.arrived_at).min() else {
            return;
        };
        let wait = BROWSER_UNLOCK_HOLD_TIMEOUT.saturating_sub(oldest.elapsed());
        self._unlock_hold_timeout_task = Some(cx.spawn(async move |this, cx| {
            if !wait.is_zero() {
                cx.background_executor().timer(wait).await;
            }
            let _ = this.update(cx, |this, cx| {
                let now = Instant::now();
                let mut still_pending = Vec::new();
                for item in this.pending_unlock_calls.drain(..) {
                    if now.saturating_duration_since(item.arrived_at) >= BROWSER_UNLOCK_HOLD_TIMEOUT
                    {
                        let _ = item.call.reply.send(Err(ErrorCode::DatabaseNotOpened));
                    } else {
                        still_pending.push(item);
                    }
                }
                this.pending_unlock_calls = still_pending;
                this.schedule_unlock_hold_timeout(cx);
            });
        }));
    }

    fn on_browser_call(&mut self, call: BrowserCall, cx: &mut Context<Self>) {
        let Some(ws) = self.workspace.clone() else {
            if matches!(
                call.request,
                keepassz_core::browser::HostRequest::KpzCapabilities
            ) {
                let _ = call.reply.send(Ok(keepassz_core::browser::HostReply::Json(
                    serde_json::json!({
                        "kpzProtocolVersion": keepassz_core::browser::KPZ_PROTOCOL_VERSION,
                        "appVersion": env!("CARGO_PKG_VERSION"),
                        "vaultUnlocked": false,
                        "vaultName": "",
                        "features": keepassz_core::browser::KPZ_FEATURES,
                    }),
                )));
                return;
            }
            if !call.ctx.trigger_unlock {
                let _ = call.reply.send(Err(ErrorCode::DatabaseNotOpened));
                return;
            }
            let browser = call.ctx.client.browser.trim();
            let hint = if browser.is_empty() {
                i18n::ts("app_browser.unlock_hint_generic")
            } else {
                rust_i18n::t!("app_browser.unlock_hint_browser", browser = browser).into_owned()
            };
            self.pending_unlock_calls.push(PendingUnlockCall {
                call,
                arrived_at: Instant::now(),
            });
            self.schedule_unlock_hold_timeout(cx);

            if self.browser_unlock_session.is_none() {
                let opened_from_tray = self.active_window.is_none();
                self.browser_unlock_session = Some(BrowserUnlockSession {
                    opened_from_tray,
                    opened_at: Instant::now(),
                    hint: hint.clone(),
                });
                self._browser_unlock_expiry_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(BROWSER_UNLOCK_AUTO_HIDE_MAX_AGE)
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        // Once the freshness window elapses, drop the auto-hide intent and the
                        // browser hint so unlocking later never surprises the user by hiding the
                        // window.
                        if this.browser_unlock_session.as_ref().is_some_and(|s| {
                            s.opened_at.elapsed() >= BROWSER_UNLOCK_AUTO_HIDE_MAX_AGE
                        }) {
                            this.browser_unlock_session = None;
                            this._browser_unlock_expiry_task = None;
                            this.push_browser_unlock_hint_to_window(None, cx);
                        }
                    });
                }));
                self.push_browser_unlock_hint_to_window(Some(hint), cx);
            }

            let app = cx.entity().clone();
            cx.defer(move |cx| show_or_activate_window(&app, cx));
            return;
        };
        let BrowserCall {
            request,
            ctx,
            reply,
        } = call;
        let step = ws.update(cx, |w, cx| w.browser_request(request, &ctx, cx));
        self.handle_step(step, vec![reply], ctx.client, cx);
    }

    /// Route the next step of a browser request: reply, queue a prompt, or verify the user.
    fn handle_step(
        &mut self,
        step: BrowserStep,
        replies: Vec<std::sync::mpsc::Sender<HostResult>>,
        client: ClientInfo,
        cx: &mut Context<Self>,
    ) {
        match step {
            BrowserStep::Done(result) => {
                for reply in replies {
                    let _ = reply.send(result.clone());
                }
            }
            BrowserStep::Prompt(kind) => self.enqueue_prompt(kind, replies, client, cx),
            BrowserStep::Verify(pending) => self.verify_user(pending, replies, client, cx),
        }
    }

    fn enqueue_prompt(
        &mut self,
        kind: PromptKind,
        replies: Vec<std::sync::mpsc::Sender<HostResult>>,
        client: ClientInfo,
        cx: &mut Context<Self>,
    ) {
        self._auto_hide_task = None;
        self.browser_queue.push_back(PendingPrompt {
            kind,
            replies,
            client,
        });
        let app = cx.entity().clone();
        cx.defer(move |cx| present_next_browser_prompt(&app, cx));
    }

    /// Passkey user verification: OS authentication when available (fingerprint, Touch ID,
    /// Windows Hello), otherwise — or if the OS authenticator turns out to be unusable — the
    /// master password in an in-app prompt.
    fn verify_user(
        &mut self,
        pending: PendingPasskey,
        replies: Vec<std::sync::mpsc::Sender<HostResult>>,
        client: ClientInfo,
        cx: &mut Context<Self>,
    ) {
        self._auto_hide_task = None;
        let Some(ws) = self.workspace.clone() else {
            for reply in replies {
                let _ = reply.send(Err(ErrorCode::DatabaseNotOpened));
            }
            return;
        };
        let Some(method) = self.os_auth_method() else {
            self.enqueue_prompt(PromptKind::VerifyPassword { pending }, replies, client, cx);
            return;
        };
        let ws_id = ws.entity_id();
        ws.update(cx, |w, cx| {
            w.show_toast(
                rust_i18n::t!(
                    "app_browser.verify_toast",
                    method = i18n::auth_method_label(method).as_ref()
                )
                .into_owned(),
                cx,
            );
        });
        let reason = pending.reason();
        self.os_auth_verifying += 1;
        cx.spawn(async move |this, cx| {
            let result = os_auth::authenticate(Purpose::VerifyUser, reason).await;
            let _ = this.update(cx, |this, cx| {
                this.os_auth_verifying = this.os_auth_verifying.saturating_sub(1);
                // The vault may have been locked while the OS dialog was open.
                let Some(ws) = this
                    .workspace
                    .as_ref()
                    .filter(|w| w.entity_id() == ws_id)
                    .cloned()
                else {
                    for reply in &replies {
                        let _ = reply.send(passkey_error(PasskeyError::RequestCanceled));
                    }
                    return;
                };
                match result {
                    Ok(()) => {
                        let step = ws.update(cx, |w, cx| {
                            BrowserStep::Done(w.browser_passkey_finish(pending, true, cx))
                        });
                        this.handle_step(step, replies, client, cx);
                    }
                    Err(AuthError::Cancelled | AuthError::Denied) => {
                        ws.update(cx, |w, cx| {
                            w.show_toast(i18n::ts("app_browser.passkey_cancelled"), cx);
                        });
                        for reply in &replies {
                            let _ = reply.send(passkey_error(PasskeyError::RequestCanceled));
                        }
                    }
                    Err(err) => {
                        eprintln!("keepassz: system authentication unavailable: {err}");
                        this.enqueue_prompt(
                            PromptKind::VerifyPassword { pending },
                            replies,
                            client,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    // ----------------------------------------------------------------- vault unlock / lock

    fn enter_workspace(
        &mut self,
        mut unlocked: UnlockedVault,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<VaultWorkspace>, Option<u64>) {
        self.last_vault_path = Some(unlocked.path.clone());
        self.keep_credentials(
            &unlocked.path,
            &unlocked.master_password,
            unlocked.keyfile.as_deref(),
            cx,
        );
        self.config.remember_vault(unlocked.path.clone());
        if let Some(initial_profile) = unlocked.initial_sync_profile.take() {
            self.config
                .set_sync_profile(&unlocked.path, initial_profile);
        }
        let _ = self.config.save();

        let reveal_sweep_ms = unlocked.reveal_sweep_ms.take();
        let sync_profile = self.config.get_sync_profile(&unlocked.path).cloned();
        let ws = cx.new(|cx| VaultWorkspace::new(unlocked, &self.config, sync_profile, window, cx));

        // App-level subscription (not window-bound) so auto-lock, browser lock, and background
        // sync updates continue working while the window is closed into the system tray.
        let sub = cx.subscribe(&ws, |this, ws, ev, cx| match ev {
            WorkspaceEvent::Lock => {
                this.lock_vault(cx);
            }
            WorkspaceEvent::Quit => {
                this.request_quit(cx);
            }
            WorkspaceEvent::ToggleTheme => {
                let next = if cx.theme().is_dark() {
                    ThemePreference::Light
                } else {
                    ThemePreference::Dark
                };
                this.config.theme = next;
                let _ = this.config.save();
                if let Some(win) = &this.active_window {
                    let handle = win.handle;
                    let root = win.root.clone();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            apply_keepassz_theme(next, Some(window), cx);
                        });
                        root.update(cx, |r, cx| r.push_theme(next, cx));
                    });
                } else {
                    apply_keepassz_theme(next, None, cx);
                }
            }
            WorkspaceEvent::OpenSettings(section) => {
                let section = *section;
                if let Some(win) = &this.active_window {
                    let handle = win.handle;
                    let root = win.root.clone();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            root.update(cx, |r, cx| r.open_settings(section, window, cx));
                        });
                    });
                }
            }
            WorkspaceEvent::SyncProfileChanged => {
                let (path, profile) = ws.read(cx).sync_profile_snapshot();
                match profile {
                    Some(p) => this.config.set_sync_profile(&path, p),
                    None => this.config.remove_sync_profile(&path),
                }
                let _ = this.config.save();
            }
            WorkspaceEvent::BrowserAssociationsChanged => {
                if let Some(win) = &this.active_window {
                    let root = win.root.clone();
                    let assoc = ws.read(cx).browser_associations();
                    cx.defer(move |cx| {
                        root.update(cx, |r, cx| r.push_browser_associations(assoc, cx));
                    });
                }
            }
            WorkspaceEvent::SyncStatusChanged => {
                if let Some(win) = &this.active_window {
                    let root = win.root.clone();
                    let (configured, syncing, state, err) = ws.read(cx).sync_status_snapshot();
                    cx.defer(move |cx| {
                        root.update(cx, |r, cx| {
                            r.push_sync_status(configured, syncing, state, err, cx);
                        });
                    });
                }
            }
            WorkspaceEvent::SortChanged(sort) => {
                this.config.sort = *sort;
                let _ = this.config.save();
            }
            WorkspaceEvent::SidebarCollapsedChanged(collapsed) => {
                this.config.sidebar_collapsed = *collapsed;
                let _ = this.config.save();
            }
            WorkspaceEvent::MasterPasswordChanged(res) => {
                if res.is_ok() {
                    this.quick_unlock = None;
                    let (path, password, keyfile) = ws.read(cx).credentials();
                    let (path, password, keyfile) = (
                        path.to_path_buf(),
                        password.clone(),
                        keyfile.map(Path::to_path_buf),
                    );
                    this.keep_credentials(&path, &password, keyfile.as_deref(), cx);
                }
                if let Some(win) = &this.active_window {
                    let handle = win.handle;
                    let root = win.root.clone();
                    let res = res.clone();
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            root.update(cx, |r, cx| {
                                r.push_master_password_result(res, window, cx);
                            });
                        });
                    });
                }
            }
            WorkspaceEvent::OpenEntry(uuid) => {
                let uuid = *uuid;
                this.cancel_browser_unlock_auto_hide(cx);
                let app = cx.entity().clone();
                let ws = ws.clone();
                cx.defer(move |cx| {
                    show_or_activate_window(&app, cx);
                    if let Some(win) = &app.read(cx).active_window {
                        let handle = win.handle;
                        let root = win.root.clone();
                        let _ = handle.update(cx, |_, window, cx| {
                            root.update(cx, |r, cx| {
                                r.settings = None;
                                r._settings_sub = None;
                                cx.notify();
                            });
                            ws.update(cx, |w, cx| {
                                w.focus_entry_in_list(uuid, Some(window), cx);
                            });
                        });
                    }
                });
            }
        });

        self.workspace = Some(ws.clone());
        self._workspace_sub = Some(sub);

        let browser_session = self.browser_unlock_session.take();
        self._browser_unlock_expiry_task = None;
        self._unlock_hold_timeout_task = None;

        // Replay any browser `triggerUnlock` calls that waited for this unlock.
        let held_calls = std::mem::take(&mut self.pending_unlock_calls);
        for pending in held_calls {
            let BrowserCall {
                request,
                ctx,
                reply,
            } = pending.call;
            let step = ws.update(cx, |w, cx| w.browser_request(request, &ctx, cx));
            self.handle_step(step, vec![reply], ctx.client, cx);
        }

        self.browser_broadcast(ACTION_DATABASE_UNLOCKED);

        // If this window was opened from the system tray solely for a fresh browser unlock,
        // tuck it back into the tray once unlock settles — unless a follow-up prompt or manual
        // interaction needs the window to stay open.
        let auto_hide_eligible = browser_session.is_some_and(|s| {
            s.opened_from_tray && s.opened_at.elapsed() <= BROWSER_UNLOCK_AUTO_HIDE_MAX_AGE
        }) && reveal_sweep_ms.is_some()
            && self.should_keep_running_in_tray()
            && self.browser_queue.is_empty()
            && self.os_auth_verifying == 0;

        if auto_hide_eligible {
            self._auto_hide_task = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(BROWSER_UNLOCK_POST_HIDE_DELAY)
                    .await;
                let handle = this
                    .update(cx, |this, cx| {
                        this._auto_hide_task = None;
                        if this.quitting
                            || this.workspace.is_none()
                            || !this.should_keep_running_in_tray()
                            || !this.browser_queue.is_empty()
                            || this.os_auth_verifying > 0
                        {
                            return None;
                        }
                        let win = this.active_window.as_ref()?;
                        if !win.root.read(cx).can_auto_hide_to_tray() {
                            return None;
                        }
                        Some(win.handle)
                    })
                    .ok()
                    .flatten();
                if let Some(handle) = handle {
                    let _ = cx.update(|cx| {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    });
                }
            }));
        }

        (ws, reveal_sweep_ms)
    }

    fn lock_vault(&mut self, cx: &mut Context<Self>) {
        // Flush deferred KDBX usage_count/last_access updates locally in the background without
        // blocking the lock transition or triggering cloud sync.
        if let Some(ws) = &self.workspace {
            ws.update(cx, |w, cx| {
                w.flush_usage_in_background(cx);
                // Dropping the workspace below would cancel its clear timer.
                w.clear_copied_secret(cx);
            });
        }
        // Keep the master password sealed in memory for Quick Unlock (never written to disk).
        self.quick_unlock = match (
            &self.workspace,
            self.config.quick_unlock,
            self.os_auth_method(),
        ) {
            (Some(ws), true, Some(_)) => ws.read(cx).quick_unlock_ticket(),
            (Some(_), _, _) => None,
            (None, _, _) => self.quick_unlock.take(),
        };
        // Dropping pending prompts answers their browser requests with "cancelled".
        self.browser_queue.clear();
        // Dropping `VaultWorkspace` releases the decrypted Vault from memory.
        self._workspace_sub = None;
        self.workspace = None;
        self.browser_broadcast(ACTION_DATABASE_LOCKED);

        if let Some(win) = &self.active_window {
            let handle = win.handle;
            let root = win.root.clone();
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    root.update(cx, |r, cx| r.on_vault_locked(window, cx));
                });
            });
        }
    }

    fn save_oauth_app_settings(
        &mut self,
        dropbox_app_key: &str,
        google_client_id: &str,
        google_client_secret: &str,
        onedrive_client_id: &str,
    ) {
        if !dropbox_app_key.is_empty() {
            self.config.oauth_dropbox_app_key = dropbox_app_key.to_string();
        }
        if !google_client_id.is_empty() {
            self.config.oauth_google_client_id = google_client_id.to_string();
        }
        if !google_client_secret.is_empty() {
            self.config.oauth_google_client_secret = google_client_secret.to_string();
        }
        if !onedrive_client_id.is_empty() {
            self.config.oauth_onedrive_client_id = onedrive_client_id.to_string();
        }
        let _ = self.config.save();
    }
}

/// Open the main window if closed to the system tray, or activate/focus it if already open.
/// Windows: Quick Unlock is kept after a restart (Settings → Security → Keep after restart).
fn keeps_quick_unlock(config: &AppConfig) -> bool {
    keepassz_auth::persist::supported()
        && config.quick_unlock
        && config.quick_unlock_keep_after_restart
}

fn show_or_activate_window(app: &Entity<KeePassZApp>, cx: &mut App) {
    if app.read(cx).quitting {
        return;
    }
    app_icon::set_dock_visible(true);
    #[cfg(target_os = "macos")]
    cx.activate(true);
    if let Some(handle) = app.read(cx).active_window.as_ref().map(|w| w.handle) {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
        return;
    }
    if app.read(cx).opening_window {
        return;
    }
    open_main_window(app.clone(), cx);
}

fn open_settings_section(app: &Entity<KeePassZApp>, section: SettingsSection, cx: &mut App) {
    if app.read(cx).quitting || app.read(cx).workspace.is_none() {
        return;
    }
    if let Some((handle, root)) = app
        .read(cx)
        .active_window
        .as_ref()
        .map(|w| (w.handle, w.root.clone()))
    {
        show_or_activate_window(app, cx);
        let _ = handle.update(cx, |_, window, cx| {
            root.update(cx, |r, cx| r.open_settings(section, window, cx));
        });
        return;
    }
    app.update(cx, |app, _| {
        app.pending_settings_section = Some(section);
    });
    show_or_activate_window(app, cx);
}

/// Ensure the window is visible and present the next queued browser prompt (if none is active).
fn present_next_browser_prompt(app: &Entity<KeePassZApp>, cx: &mut App) {
    if app.read(cx).quitting {
        return;
    }
    show_or_activate_window(app, cx);
    let Some((handle, root)) = app
        .read(cx)
        .active_window
        .as_ref()
        .map(|w| (w.handle, w.root.clone()))
    else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        root.update(cx, |r, cx| r.maybe_show_next_prompt(window, cx));
    });
}

/// Zoom in (`Some(true)`), out (`Some(false)`) or reset (`None`). Actions are dispatched while
/// the window is mid-update, so the window change is deferred until it is released.
fn defer_ui_zoom_step(app: &Entity<KeePassZApp>, zoom_in: Option<bool>, cx: &mut App) {
    let app = app.clone();
    cx.defer(move |cx| {
        let current = app.read(cx).config.ui_zoom_percent;
        let next = match zoom_in {
            Some(zoom_in) => step_ui_zoom_percent(current, zoom_in),
            None => DEFAULT_UI_ZOOM_PERCENT,
        };
        set_ui_zoom_in_active_window(&app, next, cx);
    });
}

/// Persists a new UI zoom and applies it to the open main window (and its Settings stepper).
fn set_ui_zoom_in_active_window(app: &Entity<KeePassZApp>, percent: u32, cx: &mut App) {
    let percent = normalize_ui_zoom_percent(percent);
    let target = app.update(cx, |app, _| {
        if app.config.ui_zoom_percent != percent {
            app.config.ui_zoom_percent = percent;
            let _ = app.config.save();
        }
        app.active_window
            .as_ref()
            .map(|w| (w.handle, w.root.clone()))
    });
    if let Some((handle, root)) = target {
        // `set_zoom` notifies window-bounds observers, which update `KeePassZRoot`, so it must
        // run outside any `root.update` (callers defer here from event/action handlers).
        let _ = handle.update(cx, |_, window, cx| {
            window.set_zoom(percent as f32 / 100.0, cx);
            root.update(cx, |r, cx| r.ui_zoom_changed(percent, cx));
        });
    }
}

const DEFAULT_WINDOW_WIDTH: f32 = 1200.0;
const DEFAULT_WINDOW_HEIGHT: f32 = 760.0;
const MIN_SAVED_WINDOW_WIDTH: f32 = 640.0;
const MIN_SAVED_WINDOW_HEIGHT: f32 = 440.0;
/// Startup / restore guard in *unzoomed* window pixels; scaled by the UI zoom. The width fits
/// the three panes at their minimums with the default sidebar width (the window is never
/// constrained at the OS level, so this only protects the initial size).
const MIN_RESTORED_WINDOW_WIDTH: f32 = workspace::SIDEBAR_DEFAULT_WIDTH
    + workspace::LIST_PANE_MIN_WIDTH
    + workspace::DETAIL_PANE_MIN_WIDTH;
const MIN_RESTORED_WINDOW_HEIGHT: f32 = 500.0;
/// On Linux the restored size is the whole surface, including the 20px client-side shadow that
/// `gpui-kit`'s `WindowBorder` draws on each side under CSD (GNOME), so leave room for it.
const RESTORED_SHADOW_ALLOWANCE: f32 = if cfg!(target_os = "linux") { 40.0 } else { 0.0 };
const MAX_RESTORED_WINDOW_WIDTH: f32 = 3840.0;
const MAX_RESTORED_WINDOW_HEIGHT: f32 = 2160.0;

fn capture_window_bounds(
    window: &Window,
    prev: Option<SavedWindowBounds>,
    cx: &App,
) -> Option<SavedWindowBounds> {
    if window.is_fullscreen() {
        return None;
    }

    // Some Wayland compositors (e.g. Hyprland) set `xdg_toplevel::State::Maximized` on normal
    // floating windows to suppress CSD shadows. Only treat the window as genuinely maximized
    // when its live size actually fills most of its display; otherwise save `window.bounds()`.
    let live = window.bounds();
    let genuinely_maximized = window.is_maximized()
        && window.display(cx).is_none_or(|d| {
            let ds = d.bounds().size;
            f32::from(live.size.width) >= f32::from(ds.width) * 0.9
                && f32::from(live.size.height) >= f32::from(ds.height) * 0.85
        });

    let (rect, maximized) = if genuinely_maximized {
        match window.window_bounds() {
            WindowBounds::Maximized(b) => (b, true),
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Fullscreen(_) => return None,
        }
    } else {
        (live, false)
    };

    let width = f32::from(rect.size.width).round();
    let height = f32::from(rect.size.height).round();
    if width < MIN_SAVED_WINDOW_WIDTH || height < MIN_SAVED_WINDOW_HEIGHT {
        return None;
    }

    #[cfg(any(windows, target_os = "macos"))]
    let (x, y) = (
        Some(f32::from(rect.origin.x).round()),
        Some(f32::from(rect.origin.y).round()),
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    let (x, y) = (None, None);

    let next = SavedWindowBounds {
        width,
        height,
        maximized,
        x,
        y,
    };
    (Some(next) != prev).then_some(next)
}

#[cfg(any(windows, target_os = "macos", test))]
fn rect_is_visible_on_displays(rect: Bounds<Pixels>, displays: &[Bounds<Pixels>]) -> bool {
    const MIN_VISIBLE_W: f32 = 120.0;
    const MIN_VISIBLE_H: f32 = 80.0;

    let rx0 = f32::from(rect.origin.x);
    let ry0 = f32::from(rect.origin.y);
    let rx1 = rx0 + f32::from(rect.size.width);
    let ry1 = ry0 + f32::from(rect.size.height);

    displays.iter().any(|d| {
        let dx0 = f32::from(d.origin.x);
        let dy0 = f32::from(d.origin.y);
        let dx1 = dx0 + f32::from(d.size.width);
        let dy1 = dy0 + f32::from(d.size.height);
        let overlap_w = rx1.min(dx1) - rx0.max(dx0);
        let overlap_h = ry1.min(dy1) - ry0.max(dy0);
        overlap_w >= MIN_VISIBLE_W && overlap_h >= MIN_VISIBLE_H
    })
}

fn resolve_initial_window_bounds(
    saved: Option<SavedWindowBounds>,
    zoom: f32,
    cx: &App,
) -> WindowBounds {
    // Saved sizes are in OS logical pixels; the minimum layout grows with the UI zoom. Never
    // demand more than (most of) the display though, or a large zoom could open off-screen.
    let display = cx.primary_display().map(|d| d.bounds().size);
    let (min_w, min_h) = restored_window_minimum(
        zoom,
        display.map(|s| (f32::from(s.width), f32::from(s.height))),
    );
    let win_size = match saved {
        Some(b) => size(
            px(b.width.clamp(min_w, MAX_RESTORED_WINDOW_WIDTH.max(min_w))),
            px(b.height.clamp(min_h, MAX_RESTORED_WINDOW_HEIGHT.max(min_h))),
        ),
        None => size(
            px(DEFAULT_WINDOW_WIDTH.max(min_w)),
            px(DEFAULT_WINDOW_HEIGHT.max(min_h)),
        ),
    };

    #[cfg(any(windows, target_os = "macos"))]
    let bounds = {
        let saved_rect =
            saved.and_then(|b| Some(Bounds::new(gpui_kit::point(px(b.x?), px(b.y?)), win_size)));
        let display_bounds: Vec<Bounds<Pixels>> =
            cx.displays().into_iter().map(|d| d.bounds()).collect();
        match saved_rect {
            Some(rect) if rect_is_visible_on_displays(rect, &display_bounds) => rect,
            _ => Bounds::centered(None, win_size, cx),
        }
    };

    #[cfg(not(any(windows, target_os = "macos")))]
    let bounds = Bounds::centered(None, win_size, cx);

    if saved.is_some_and(|b| b.maximized) {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    }
}

/// Minimum restored window size `(width, height)` in OS logical pixels for a UI zoom, capped to
/// 95% of the display when known.
fn restored_window_minimum(zoom: f32, display: Option<(f32, f32)>) -> (f32, f32) {
    let (mut w, mut h) = (
        (MIN_RESTORED_WINDOW_WIDTH + RESTORED_SHADOW_ALLOWANCE) * zoom,
        (MIN_RESTORED_WINDOW_HEIGHT + RESTORED_SHADOW_ALLOWANCE) * zoom,
    );
    if let Some((dw, dh)) = display {
        w = w.min(dw * 0.95);
        h = h.min(dh * 0.95);
    }
    (w.round(), h.round())
}

fn open_main_window(app: Entity<KeePassZApp>, cx: &mut App) {
    if app.read(cx).opening_window {
        return;
    }
    app.update(cx, |app, _| app.opening_window = true);
    app_icon::set_dock_visible(true);
    let config = &app.read(cx).config;
    let window_bounds = resolve_initial_window_bounds(config.window_bounds, config.ui_zoom(), cx);
    let app_for_root = app.clone();
    let open_task = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(window_bounds),
            titlebar: Some(window_chrome::titlebar_options()),
            window_decorations: window_chrome::window_decorations(),
            app_owns_titlebar_drag: window_chrome::app_owns_titlebar_drag(),
            app_id: Some("org.keepassz.KeePassZ".into()),
            ..Default::default()
        },
        cx,
        move |window, cx| cx.new(|cx| KeePassZRoot::new(app_for_root, window, cx)),
    );
    cx.spawn(async move |cx| {
        let result = open_task.await;
        cx.update(|cx| match result {
            Ok((handle, root)) => {
                let pending_section = app.update(cx, |app, cx| {
                    app.opening_window = false;
                    app.pending_minimized_start = false;
                    app.active_window = Some(ActiveWindow {
                        handle,
                        root: root.clone(),
                    });
                    app.sync_quit_mode(cx);
                    app.pending_settings_section.take()
                });
                let _ = handle.update(cx, |_, window, cx| {
                    window.activate_window();
                    if let Some(section) = pending_section {
                        root.update(cx, |r, cx| r.open_settings(section, window, cx));
                    }
                    root.update(cx, |r, cx| r.maybe_show_next_prompt(window, cx));
                });
            }
            Err(err) => {
                app.update(cx, |app, _| {
                    app.opening_window = false;
                    app.pending_settings_section = None;
                });
                eprintln!("keepassz: failed to open window: {err}");
            }
        });
    })
    .detach();
}

/// Per-window root view attached to the active GPUI [`Window`].
struct KeePassZRoot {
    app: Entity<KeePassZApp>,
    unlock_view: Option<Entity<UnlockView>>,
    _unlock_sub: Option<Subscription>,
    settings: Option<Entity<SettingsView>>,
    _settings_sub: Option<Subscription>,
    /// Active post-unlock zoom-through.
    unlock_reveal: Option<UnlockReveal>,
    /// Active KeePassXC-Browser modal prompt shown above every screen.
    browser_prompt: Option<ActivePrompt>,
    /// Window appearance / activation / bounds subscriptions.
    _window_subs: Vec<Subscription>,
}

impl KeePassZRoot {
    fn new(app: Entity<KeePassZApp>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        app_icon::sync_window_icon(window);
        // Apply the persisted UI zoom before the first frame (and before the bounds observer
        // below exists, since changing the zoom notifies bounds observers).
        let (zoom, initial_theme) = {
            let cfg = &app.read(cx).config;
            (cfg.ui_zoom(), cfg.theme)
        };
        window.set_zoom(zoom, cx);
        if initial_theme == ThemePreference::System {
            // Re-sync against `window.appearance()` once the window exists (more reliable than
            // pre-window appearance on Linux desktop portals).
            apply_keepassz_theme(ThemePreference::System, Some(window), cx);
        }

        let app_for_bounds = app.clone();
        let mut _window_subs = vec![
            cx.observe_window_appearance(window, |this, window, cx| {
                app_icon::sync_window_icon(window);
                if this.app.read(cx).config.theme == ThemePreference::System {
                    let appearance = if cfg!(target_os = "macos") {
                        cx.window_appearance()
                    } else {
                        window.appearance()
                    };
                    if appearance_is_dark(appearance) != cx.theme().is_dark() {
                        apply_keepassz_theme(ThemePreference::System, Some(window), cx);
                        cx.notify();
                    }
                }
            }),
            cx.observe_window_bounds(window, move |_, window, cx| {
                app_for_bounds.update(cx, |app, cx| app.note_window_bounds(window, cx));
                if window_chrome::INTEGRATED_CHROME {
                    cx.notify();
                }
            }),
        ];
        if window_chrome::INTEGRATED_CHROME {
            _window_subs.push(cx.observe_window_activation(window, |_, _, cx| cx.notify()));
            #[cfg(target_os = "linux")]
            _window_subs.push(cx.observe_button_layout_changed(window, |_, _, cx| cx.notify()));
        }

        let (workspace, cold_launch, initial_path, config, quick_unlock_offer, browser_unlock_hint) =
            app.update(cx, |app, _| {
                let cold = !app.first_window_opened;
                app.first_window_opened = true;
                let path = app
                    .pending_initial_path
                    .take()
                    .or_else(|| app.last_vault_path.clone());
                (
                    app.workspace.clone(),
                    cold,
                    path,
                    app.config.clone(),
                    app.quick_unlock_offer(),
                    app.active_browser_unlock_hint(),
                )
            });

        #[cfg(debug_assertions)]
        let debug_launch = app.update(cx, |app, _| app.pending_debug_launch.take());

        #[cfg(debug_assertions)]
        let mut debug_post_unlock: Option<(
            Entity<VaultWorkspace>,
            debug_launch::DebugLaunchOptions,
        )> = None;

        let (unlock_view, _unlock_sub) = if let Some(ws) = workspace {
            ws.update(cx, |w, cx| w.rebind_window(window, cx));
            (None, None)
        } else {
            #[cfg(debug_assertions)]
            let auto_unlocked = debug_launch.and_then(|opts| {
                let unlocked = opts.try_auto_unlock(initial_path.as_deref())?;
                let (ws, _) = app.update(cx, |app, cx| app.enter_workspace(unlocked, window, cx));
                Some((ws, opts))
            });
            #[cfg(not(debug_assertions))]
            let auto_unlocked: Option<()> = None;

            #[cfg(debug_assertions)]
            if let Some(pair) = auto_unlocked {
                debug_post_unlock = Some(pair);
                (None, None)
            } else {
                let (view, sub) = Self::build_unlock_screen(
                    initial_path,
                    cold_launch,
                    &config,
                    quick_unlock_offer,
                    browser_unlock_hint,
                    window,
                    cx,
                );
                (Some(view), Some(sub))
            }

            #[cfg(not(debug_assertions))]
            {
                let _ = auto_unlocked;
                let (view, sub) = Self::build_unlock_screen(
                    initial_path,
                    cold_launch,
                    &config,
                    quick_unlock_offer,
                    browser_unlock_hint,
                    window,
                    cx,
                );
                (Some(view), Some(sub))
            }
        };

        #[cfg_attr(not(debug_assertions), allow(unused_mut))]
        let mut root = Self {
            app,
            unlock_view,
            _unlock_sub,
            settings: None,
            _settings_sub: None,
            unlock_reveal: None,
            browser_prompt: None,
            _window_subs,
        };

        #[cfg(debug_assertions)]
        if let Some((ws, opts)) = debug_post_unlock {
            if let Some(needle) = opts.select_query.as_deref() {
                ws.update(cx, |w, cx| {
                    w.debug_select_matching(needle, cx);
                });
            }
            match opts.initial_view {
                Some(debug_launch::DebugInitialView::Settings(section)) => {
                    root.open_settings(section, window, cx);
                }
                Some(view) => {
                    ws.update(cx, |w, cx| w.debug_apply_initial_view(&view, window, cx));
                }
                None => {
                    let fh = ws.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
            }
        }

        root
    }

    fn build_unlock_screen(
        initial_path: Option<PathBuf>,
        cold_launch: bool,
        config: &AppConfig,
        quick_unlock_offer: Option<(QuickUnlockTicket, keepassz_auth::Method)>,
        browser_unlock_hint: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<UnlockView>, Subscription) {
        let view = cx.new(|cx| {
            let mut v = UnlockView::new(initial_path, cold_launch, config, window, cx);
            v.set_quick_unlock(quick_unlock_offer, cx);
            v.set_browser_unlock_hint(browser_unlock_hint, cx);
            v
        });
        let sub = cx.subscribe_in(&view, window, |this, view, ev, window, cx| match ev {
            UnlockEvent::Unlocked => {
                let unlocked = view.update(cx, |v, _| v.take_unlocked());
                if let Some(unlocked) = unlocked {
                    this.on_unlocked(unlocked, window, cx);
                }
            }
            UnlockEvent::QuickUnlockInvalid => {
                // The master password changed (or the keyfile moved): require it again. The
                // Windows Hello key stays, to keep the password typed next.
                this.app.update(cx, |app, _| {
                    app.quick_unlock = None;
                    if let Some(stored) = &app.stored_quick_unlock {
                        let stored = stored.without_vault();
                        quick_unlock_store::save(&stored);
                        app.stored_quick_unlock = Some(stored);
                    }
                });
                if let Some(v) = &this.unlock_view {
                    v.update(cx, |v, cx| v.set_quick_unlock(None, cx));
                }
            }
            UnlockEvent::QuickUnlockKept(stored) => {
                quick_unlock_store::save(stored);
                this.app
                    .update(cx, |app, _| app.stored_quick_unlock = Some(stored.clone()));
            }
            UnlockEvent::QuickUnlockKeyLost => {
                // Windows Hello (or the TPM) was reset: the saved password is gone for good. The
                // next Quick Unlock in this session makes a new key.
                this.app.update(cx, |app, _| {
                    app.stored_quick_unlock = None;
                    quick_unlock_store::remove();
                });
                if let Some(v) = &this.unlock_view {
                    v.update(cx, |v, cx| v.set_quick_unlock(None, cx));
                }
            }
            UnlockEvent::UserNavigated => {
                this.app
                    .update(cx, |app, cx| app.cancel_browser_unlock_auto_hide(cx));
            }
            UnlockEvent::OAuthAppUpdated {
                dropbox_app_key,
                google_client_id,
                google_client_secret,
                onedrive_client_id,
            } => {
                this.app.update(cx, |app, _| {
                    app.save_oauth_app_settings(
                        dropbox_app_key,
                        google_client_id,
                        google_client_secret,
                        onedrive_client_id,
                    );
                });
            }
        });
        (view, sub)
    }

    fn on_unlocked(
        &mut self,
        unlocked: UnlockedVault,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (ws, reveal_sweep_ms) = self
            .app
            .update(cx, |app, cx| app.enter_workspace(unlocked, window, cx));

        let prev_lock = match (self.unlock_view.take(), reveal_sweep_ms) {
            (Some(view), Some(ms)) => Some((view, ms)),
            _ => None,
        };
        self._unlock_sub = None;
        self.settings = None;
        self._settings_sub = None;
        self.unlock_reveal = prev_lock.map(|(lock_view, ms)| UnlockReveal {
            lock_view,
            clock: RevealClock::FirstFrame,
            duration_secs: ms as f32 / 1000.0,
        });
        // With a reveal, `render` hands focus to the workspace once it has played out.
        if self.unlock_reveal.is_none() {
            let fh = ws.read(cx).focus_handle(cx);
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    fn on_vault_locked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings = None;
        self._settings_sub = None;
        self.unlock_reveal = None;
        self.browser_prompt = None;
        let (last_path, config, offer) = {
            let app = self.app.read(cx);
            (
                app.last_vault_path.clone(),
                app.config.clone(),
                app.quick_unlock_offer(),
            )
        };
        let (view, sub) =
            Self::build_unlock_screen(last_path, false, &config, offer, None, window, cx);
        self.unlock_view = Some(view);
        self._unlock_sub = Some(sub);
        cx.notify();
    }

    // ----------------------------------------------------------------- state pushes from KeePassZApp

    fn push_auth_state(
        &mut self,
        availability: Option<Availability>,
        offer: Option<(QuickUnlockTicket, keepassz_auth::Method)>,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| s.set_auth_availability(availability, cx));
        }
        if let Some(view) = &self.unlock_view {
            view.update(cx, |v, cx| v.set_quick_unlock(offer, cx));
        }
        cx.notify();
    }

    fn push_browser_state(
        &mut self,
        status: BrowserServerStatus,
        slots: Vec<BrowserSlotState>,
        notice: Option<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| {
                s.set_browser_state(status, slots, notice, error, cx);
            });
        }
    }

    fn push_browser_associations(
        &mut self,
        assoc: Vec<keepassz_core::browser::BrowserAssociation>,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| s.set_browser_associations(assoc, cx));
        }
    }

    fn push_sync_status(
        &mut self,
        configured: bool,
        syncing: bool,
        state: Option<keepassz_core::SyncState>,
        err: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| {
                s.set_sync_status(configured, syncing, state, err, cx);
            });
        }
    }

    fn push_theme(&mut self, theme: ThemePreference, cx: &mut Context<Self>) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| s.set_theme_indicator(theme, cx));
        }
        cx.notify();
    }

    fn push_tray_availability(&mut self, available: bool, cx: &mut Context<Self>) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| s.set_tray_available(available, cx));
        }
    }

    fn push_browser_unlock_hint(&mut self, hint: Option<String>, cx: &mut Context<Self>) {
        if let Some(view) = &self.unlock_view {
            view.update(cx, |v, cx| v.set_browser_unlock_hint(hint, cx));
        }
    }

    fn can_auto_hide_to_tray(&self) -> bool {
        self.browser_prompt.is_none() && self.settings.is_none()
    }

    fn push_master_password_result(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| {
                s.finish_master_password_change(result, window, cx);
            });
        }
    }

    fn clear_browser_prompt(&mut self, cx: &mut Context<Self>) {
        if self.browser_prompt.take().is_some() {
            cx.notify();
        }
    }

    // ----------------------------------------------------------------- browser prompts

    fn maybe_show_next_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser_prompt.is_some() {
            return;
        }
        let pending = self.app.update(cx, |app, _| app.browser_queue.pop_front());
        let Some(pending) = pending else {
            return;
        };
        let vault_name = match self.app.read(cx).workspace.as_ref() {
            Some(ws) => ws.read(cx).vault_name(),
            None => {
                pending.answer(Err(ErrorCode::DatabaseNotOpened));
                return;
            }
        };
        let kind = pending.kind.clone();
        let extension = browser::extension_name(&pending.client);
        let view = cx.new(|cx| BrowserPromptView::new(kind, vault_name, extension, window, cx));
        let sub = cx.subscribe_in(
            &view,
            window,
            |this, _, decision: &PromptDecision, window, cx| {
                this.resolve_prompt(decision.clone(), window, cx);
            },
        );
        self.browser_prompt = Some(ActivePrompt {
            view,
            pending,
            _sub: sub,
        });
        window.activate_window();
        cx.notify();
    }

    fn resolve_prompt(
        &mut self,
        decision: PromptDecision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.app.read(cx).workspace.clone();
        // A wrong master password keeps the verification prompt open.
        if let (Some(active), PromptDecision::Password(pw), Some(ws)) =
            (&self.browser_prompt, &decision, &workspace)
            && !ws.read(cx).verify_master_password(pw)
        {
            active.view.update(cx, |v, cx| {
                v.show_error("Incorrect master password.", window, cx)
            });
            return;
        }
        let Some(active) = self.browser_prompt.take() else {
            return;
        };
        let PendingPrompt {
            kind,
            replies,
            client,
        } = active.pending;
        let step = match &workspace {
            Some(ws) => ws.update(cx, |w, cx| w.browser_resolve(kind, decision, cx)),
            None => BrowserStep::Done(Err(ErrorCode::DatabaseNotOpened)),
        };
        self.app
            .update(cx, |app, cx| app.handle_step(step, replies, client, cx));

        let queue_empty = self.app.read(cx).browser_queue.is_empty();
        if self.browser_prompt.is_some() {
            // A follow-up prompt is already visible.
        } else if !queue_empty {
            self.maybe_show_next_prompt(window, cx);
        } else {
            match (&self.settings, self.app.read(cx).workspace.as_ref()) {
                (Some(settings), _) => {
                    let fh = settings.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
                (None, Some(ws)) => {
                    let fh = ws.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
                _ => {}
            }
        }
        cx.notify();
    }

    // ----------------------------------------------------------------- settings

    fn ui_zoom_changed(&mut self, percent: u32, cx: &mut Context<Self>) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| s.set_ui_zoom_indicator(percent, cx));
        }
        cx.notify();
    }

    fn set_theme(&mut self, theme: ThemePreference, window: &mut Window, cx: &mut Context<Self>) {
        self.app.update(cx, |app, _| {
            app.config.theme = theme;
            let _ = app.config.save();
        });
        apply_keepassz_theme(theme, Some(window), cx);
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| s.set_theme_indicator(theme, cx));
        }
        cx.notify();
    }

    fn open_settings(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws) = self.app.read(cx).workspace.clone() else {
            return;
        };
        let (vault_path, profile) = ws.read(cx).sync_profile_snapshot();
        let default_file_name = ws.read(cx).default_file_name();
        let vault_name = ws.read(cx).vault_name();
        let has_keyfile = ws.read(cx).has_keyfile();
        let (configured, syncing, state, err) = ws.read(cx).sync_status_snapshot();
        let detected_sync_folder = ws.read(cx).detected_sync_folder();
        let associations = ws.read(cx).browser_associations();

        let (
            config,
            browser_status,
            browser_slots,
            browser_notice,
            browser_error,
            auth_availability,
            tray_available,
            needs_auth_probe,
        ) = {
            let app = self.app.read(cx);
            (
                app.config.clone(),
                app.browser_status.clone(),
                install::browser_slot_states(),
                app.browser_notice.clone(),
                app.browser_error.clone(),
                app.auth_availability.clone(),
                app.tray_available,
                section == SettingsSection::Security || app.os_auth_method().is_none(),
            )
        };

        let view = cx.new(|cx| {
            let mut sv = SettingsView::new(
                section,
                profile.as_ref(),
                detected_sync_folder,
                &config,
                &default_file_name,
                &vault_name,
                vault_path,
                has_keyfile,
                window,
                cx,
            );
            sv.set_sync_status(configured, syncing, state, err, cx);
            sv.set_browser_state(
                browser_status,
                browser_slots,
                browser_notice,
                browser_error,
                cx,
            );
            sv.set_browser_associations(associations, cx);
            sv.set_auth_availability(auth_availability, cx);
            sv.set_tray_available(tray_available, cx);
            sv.set_launch_at_login(autostart::is_enabled(), None, cx);
            sv
        });

        if needs_auth_probe {
            self.app.update(cx, |app, cx| app.probe_os_auth(cx));
        }

        let sub = cx.subscribe_in(&view, window, move |this, sv, ev, window, cx| match ev {
            SettingsEvent::Close => {
                this.settings = None;
                this._settings_sub = None;
                if let Some(w) = this.app.read(cx).workspace.as_ref() {
                    let fh = w.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
                cx.notify();
            }
            SettingsEvent::SetTheme(theme) => {
                this.set_theme(*theme, window, cx);
            }
            SettingsEvent::SetLanguage(language) => {
                let lang = language.clone();
                this.app.update(cx, |app, _cx| {
                    app.config.language = lang.clone();
                    let _ = app.config.save();
                    i18n::apply_locale(lang.as_deref());
                    if let Some(tray) = &app.tray {
                        tray.refresh_labels();
                    }
                    #[cfg(target_os = "macos")]
                    install_macos_menus(_cx);
                });
                sv.update(cx, |s, cx| s.refresh_locale(window, cx));
                if let Some(ws) = this.app.read(cx).workspace.clone() {
                    ws.update(cx, |w, cx| w.refresh_locale(window, cx));
                }
                cx.refresh_windows();
            }
            SettingsEvent::SetUiZoom(percent) => {
                let (app, percent) = (this.app.clone(), *percent);
                cx.defer(move |cx| set_ui_zoom_in_active_window(&app, percent, cx));
            }
            SettingsEvent::SetCompactDensity(compact) => {
                let (clip, lock) = this.app.update(cx, |app, _| {
                    app.config.compact_density = *compact;
                    let _ = app.config.save();
                    (
                        app.config.clipboard_clear_secs,
                        app.config.auto_lock_minutes,
                    )
                });
                ws.update(cx, |w, cx| w.apply_preferences(*compact, clip, lock, cx));
            }
            SettingsEvent::SetLaunchAtLogin(enabled) => match autostart::set_enabled(*enabled) {
                Ok(()) => {
                    sv.update(cx, |s, cx| {
                        s.set_launch_at_login(autostart::is_enabled(), None, cx);
                    });
                }
                Err(err) => {
                    sv.update(cx, |s, cx| {
                        s.set_launch_at_login(
                            autostart::is_enabled(),
                            Some(
                                rust_i18n::t!("settings.general.start_at_login_error", error = err)
                                    .into_owned(),
                            ),
                            cx,
                        );
                    });
                }
            },
            SettingsEvent::SetCloseToTray(enabled) => {
                this.app
                    .update(cx, |app, cx| app.set_close_to_tray(*enabled, cx));
            }
            SettingsEvent::SetTrayIconAppearance { style, theme } => {
                this.app
                    .update(cx, |app, _| app.set_tray_icon_appearance(*style, *theme));
            }
            SettingsEvent::SetSecurity {
                clipboard_clear_secs,
                auto_lock_minutes,
            } => {
                let compact = this.app.update(cx, |app, _| {
                    app.config.clipboard_clear_secs = *clipboard_clear_secs;
                    app.config.auto_lock_minutes = *auto_lock_minutes;
                    let _ = app.config.save();
                    app.config.compact_density
                });
                ws.update(cx, |w, cx| {
                    w.apply_preferences(compact, *clipboard_clear_secs, *auto_lock_minutes, cx);
                });
            }
            SettingsEvent::RenameVault(new_name) => {
                let res = ws.update(cx, |w, cx| w.rename_vault(new_name.clone(), cx));
                sv.update(cx, |s, cx| s.set_rename_result(res, window, cx));
            }
            SettingsEvent::ChangeMasterPassword => {
                if let Some((current, new_pw)) =
                    sv.update(cx, |s, _| s.take_pending_password_change())
                {
                    ws.update(cx, |w, cx| {
                        w.change_master_password(current, new_pw, cx);
                    });
                }
            }
            SettingsEvent::SaveSync { sync_now } => {
                if let Some(profile) = sv.update(cx, |s, _| s.take_profile()) {
                    ws.update(cx, |w, cx| w.apply_sync_profile(profile, *sync_now, cx));
                }
            }
            SettingsEvent::TriggerSyncNow => {
                ws.update(cx, |w, cx| w.trigger_sync(cx));
            }
            SettingsEvent::DisconnectSync => {
                ws.update(cx, |w, cx| w.disconnect_sync(cx));
            }
            SettingsEvent::OAuthAppUpdated {
                dropbox_app_key,
                google_client_id,
                google_client_secret,
                onedrive_client_id,
            } => {
                this.app.update(cx, |app, _| {
                    app.save_oauth_app_settings(
                        dropbox_app_key,
                        google_client_id,
                        google_client_secret,
                        onedrive_client_id,
                    );
                });
            }
            SettingsEvent::SetBrowserIntegration(enabled) => {
                this.app.update(cx, |app, cx| {
                    app.config.browser_integration = *enabled;
                    let _ = app.config.save();
                    if *enabled {
                        app.start_browser(cx);
                    } else {
                        app.stop_browser(true, cx);
                    }
                });
            }
            SettingsEvent::SetBrowserAutoRestore(enabled) => {
                this.app
                    .update(cx, |app, cx| app.set_browser_auto_restore(*enabled, cx));
            }
            SettingsEvent::SetBrowserSlotEnabled { slot_id, enabled } => {
                this.app.update(cx, |app, cx| {
                    app.set_browser_slot_enabled(slot_id, *enabled, cx);
                });
            }
            SettingsEvent::ClaimAllConflictSlots => {
                this.app
                    .update(cx, |app, cx| app.claim_all_conflict_slots(cx));
            }
            SettingsEvent::RefreshBrowserSlots => {
                this.app.update(cx, |app, cx| app.refresh_browser_slots(cx));
            }
            SettingsEvent::SetQuickUnlock(enabled) => {
                let creds = (*enabled).then(|| {
                    let (p, pw, kf) = ws.read(cx).credentials();
                    (p.to_path_buf(), pw.clone(), kf.map(Path::to_path_buf))
                });
                this.app.update(cx, |app, cx| {
                    app.config.quick_unlock = *enabled;
                    let _ = app.config.save();
                    if !*enabled {
                        app.quick_unlock = None;
                        app.forget_kept_quick_unlock();
                    } else if let Some((path, password, keyfile)) = creds {
                        app.keep_credentials(&path, &password, keyfile.as_deref(), cx);
                    }
                });
            }
            SettingsEvent::SetQuickUnlockKeepAfterRestart(enabled) => {
                let creds = (*enabled).then(|| {
                    let (p, pw, kf) = ws.read(cx).credentials();
                    (p.to_path_buf(), pw.clone(), kf.map(Path::to_path_buf))
                });
                this.app.update(cx, |app, cx| {
                    app.config.quick_unlock_keep_after_restart = *enabled;
                    let _ = app.config.save();
                    if !*enabled {
                        app.forget_kept_quick_unlock();
                    } else if let Some((path, password, keyfile)) = creds {
                        app.keep_credentials(&path, &password, keyfile.as_deref(), cx);
                    }
                });
            }
            SettingsEvent::RemoveBrowserAssociation(id) => {
                ws.update(cx, |w, cx| w.remove_browser_association(id, cx));
                let assoc = ws.read(cx).browser_associations();
                sv.update(cx, |s, cx| s.set_browser_associations(assoc, cx));
            }
        });

        self.settings = Some(view);
        self._settings_sub = Some(sub);
        cx.notify();
    }

    fn request_quit(&mut self, cx: &mut Context<Self>) {
        self.app.update(cx, |app, cx| app.request_quit(cx));
    }
}

struct UnlockReveal {
    lock_view: Entity<UnlockView>,
    clock: RevealClock,
    duration_secs: f32,
}

/// The reveal's clock starts on its second frame: the first one builds the workspace for the
/// first time and can take long enough to otherwise skip a good part of the motion.
#[derive(Clone, Copy)]
enum RevealClock {
    FirstFrame,
    SecondFrame,
    Running(Instant),
}

/// One frame of the post-unlock zoom-through: the lock screen accelerates toward the viewer
/// past its padlock while fading out, and the workspace settles in from slightly behind,
/// overlapping it. All scales are around the padlock's center.
#[derive(Clone, Copy, Debug, PartialEq)]
struct UnlockRevealFrame {
    lock_scale: f32,
    /// Extra scale of the padlock itself, on top of `lock_scale` (it leads the zoom).
    hero_scale: f32,
    lock_opacity: f32,
    workspace_scale: f32,
    workspace_opacity: f32,
}

/// Lock screen leaves over the first 130ms of the 330ms quick-unlock timeline...
const REVEAL_LOCK_END: f32 = 130.0 / 330.0;
/// ...and the workspace arrives from 100ms to the end: a short overlap ("fade through"), as
/// the lock screen's large controls read as a double exposure over the item list.
const REVEAL_WORKSPACE_START: f32 = 100.0 / 330.0;
const REVEAL_LOCK_ZOOM: f32 = 0.12;
const REVEAL_HERO_ZOOM: f32 = 0.20;
const REVEAL_WORKSPACE_FROM: f32 = 0.94;

/// The zoom-through at normalized time `t` (0..=1 of the reveal duration).
fn unlock_reveal_frame(t: f32) -> UnlockRevealFrame {
    let t = t.clamp(0.0, 1.0);
    // Outgoing: ease-in (quadratic), so it starts gently and is moving fastest as it vanishes.
    let out = (t / REVEAL_LOCK_END).min(1.0);
    let out_in = out * out;
    // Incoming: ease-out, so it decelerates into place (quintic scale, gentler cubic fade).
    let inc = ((t - REVEAL_WORKSPACE_START) / (1.0 - REVEAL_WORKSPACE_START)).clamp(0.0, 1.0);
    let scale_in = 1.0 - (1.0 - inc).powi(5);
    let fade_in = 1.0 - (1.0 - inc).powi(3);
    UnlockRevealFrame {
        lock_scale: 1.0 + REVEAL_LOCK_ZOOM * out_in,
        hero_scale: 1.0 + REVEAL_HERO_ZOOM * out_in,
        // Fades linearly, so it is mostly gone before the workspace is: no double exposure.
        lock_opacity: 1.0 - out,
        workspace_scale: REVEAL_WORKSPACE_FROM + (1.0 - REVEAL_WORKSPACE_FROM) * scale_in,
        workspace_opacity: fade_in,
    }
}

impl Render for KeePassZRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = self.app.read(cx).workspace.clone();
        let base = match (&self.settings, &workspace, &self.unlock_view) {
            (Some(settings), _, _) => settings.clone().into_any_element(),
            (None, Some(ws), _) => ws.clone().into_any_element(),
            (None, None, Some(view)) => view.clone().into_any_element(),
            (None, None, None) => div().size_full().into_any_element(),
        };

        // Post-unlock zoom-through over the live workspace, focused on the opened padlock.
        let mut reveal = None;
        if self.settings.is_none()
            && let Some(state) = &mut self.unlock_reveal
        {
            let t = match state.clock {
                RevealClock::FirstFrame => {
                    state.clock = RevealClock::SecondFrame;
                    0.0
                }
                RevealClock::SecondFrame => {
                    state.clock = RevealClock::Running(Instant::now());
                    0.0
                }
                RevealClock::Running(started_at) => {
                    started_at.elapsed().as_secs_f32() / state.duration_secs
                }
            };
            if t < 1.0 {
                let viewport = window.viewport_size();
                let origin = state
                    .lock_view
                    .read(cx)
                    .hero_center()
                    .unwrap_or(gpui_kit::point(viewport.width / 2.0, viewport.height / 2.0));
                reveal = Some((state.lock_view.clone(), unlock_reveal_frame(t), origin));
            } else {
                self.unlock_reveal = None;
                if let Some(ws) = &workspace {
                    let fh = ws.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
            }
        }
        let base = match &reveal {
            Some((lock_view, frame, origin)) => {
                window.request_animation_frame();
                lock_view.update(cx, |view, _| {
                    view.set_reveal_hero_scale(Some(frame.hero_scale));
                });
                div()
                    .size_full()
                    .opacity(frame.workspace_opacity)
                    .child(paint_scale(
                        base,
                        frame.workspace_scale,
                        ScaleOrigin::Window(*origin),
                    ))
                    .into_any_element()
            }
            None => base,
        };

        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let mut root = div()
            .font(theme::ui_font())
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            // The lock screen's background stays put (unscaled) under the zoom while the
            // workspace fades in over it.
            .when(reveal.is_some(), |root| root.bg(cx.theme().background))
            .on_action(cx.listener(|this, _: &QuitApp, _, cx| {
                this.request_quit(cx);
            }))
            .on_action(|_: &CloseWindow, window, _| {
                window.remove_window();
            })
            .on_action(|_: &MinimizeWindow, window, _| {
                window.minimize_window();
            })
            .on_action(|_: &ZoomWindow, window, _| {
                window.zoom_window();
            })
            .on_action(|_: &ToggleFullscreen, window, _| {
                window.toggle_fullscreen();
            })
            .child(base);

        // KeePassXC-Browser prompt above every screen (workspace or settings)
        if let Some(active) = &self.browser_prompt {
            root = root.child(
                div()
                    .id("browser-prompt-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_4()
                    .bg(crate::palette::palette(cx.theme().is_dark()).scrim)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(active.view.clone()),
            );
        }
        // The lock screen's content (its real `UnlockView`, opened padlock and all) zooms out
        // past the viewer around the padlock, fading as it goes.
        if let Some((lock_view, frame, origin)) = reveal {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(frame.lock_opacity)
                    .child(paint_scale(
                        lock_view,
                        frame.lock_scale,
                        ScaleOrigin::Window(origin),
                    )),
            );
        }

        let controls = window_chrome::render_window_controls(window, cx);
        if !controls.is_empty() {
            root = root.children(controls);
        }

        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::point;

    #[test]
    fn unlock_reveal_starts_on_the_lock_screen_and_ends_on_the_workspace() {
        let start = unlock_reveal_frame(0.0);
        assert_eq!((start.lock_scale, start.hero_scale), (1.0, 1.0));
        assert_eq!((start.lock_opacity, start.workspace_opacity), (1.0, 0.0));
        assert_eq!(start.workspace_scale, REVEAL_WORKSPACE_FROM);

        let end = unlock_reveal_frame(1.0);
        assert_eq!((end.lock_opacity, end.workspace_opacity), (0.0, 1.0));
        assert_eq!(end.workspace_scale, 1.0);

        // The lock screen is gone shortly after the workspace starts arriving.
        let gone = unlock_reveal_frame(REVEAL_LOCK_END);
        assert_eq!(gone.lock_opacity, 0.0);
        assert!(gone.workspace_opacity < 0.5);
        assert_eq!(
            unlock_reveal_frame(REVEAL_WORKSPACE_START).workspace_opacity,
            0.0
        );
    }

    #[test]
    fn restored_minimum_scales_with_zoom_and_fits_display() {
        // 230 sidebar + 240 list + 300 detail at 100% (+ the Linux CSD shadow on both sides).
        let a = RESTORED_SHADOW_ALLOWANCE;
        assert_eq!(restored_window_minimum(1.0, None), (770.0 + a, 500.0 + a));
        assert_eq!(
            restored_window_minimum(1.5, None),
            ((1155.0 + 1.5 * a).round(), (750.0 + 1.5 * a).round())
        );
        // Never larger than 95% of the display.
        assert_eq!(
            restored_window_minimum(2.0, Some((1280.0, 720.0))),
            (1216.0, 684.0)
        );
    }

    #[test]
    fn visibility_check_rejects_disconnected_offscreen_monitors() {
        let primary = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let displays = [primary];

        let on_screen = Bounds::new(point(px(200.0), px(120.0)), size(px(1200.0), px(760.0)));
        assert!(rect_is_visible_on_displays(on_screen, &displays));

        // Window previously on a secondary monitor to the right that was unplugged.
        let off_screen = Bounds::new(point(px(2100.0), px(100.0)), size(px(1200.0), px(760.0)));
        assert!(!rect_is_visible_on_displays(off_screen, &displays));

        // Barely grazing the right edge (< 120px visible) should also re-center.
        let sliver = Bounds::new(point(px(1860.0), px(100.0)), size(px(1200.0), px(760.0)));
        assert!(!rect_is_visible_on_displays(sliver, &displays));
    }

    #[test]
    fn parses_minimized_flag_and_optional_vault_path() {
        let a = parse_launch_args(["keepassz", "--minimized"].into_iter().map(String::from));
        assert!(a.minimized);
        assert_eq!(a.vault_path, None);

        let b = parse_launch_args(
            ["keepassz", "--minimized", "/tmp/vault.kdbx"]
                .into_iter()
                .map(String::from),
        );
        assert!(b.minimized);
        assert_eq!(b.vault_path, Some(PathBuf::from("/tmp/vault.kdbx")));

        let c = parse_launch_args(
            ["keepassz", "/tmp/vault.kdbx", "--minimized"]
                .into_iter()
                .map(String::from),
        );
        assert!(c.minimized);
        assert_eq!(c.vault_path, Some(PathBuf::from("/tmp/vault.kdbx")));
    }

    #[test]
    fn decodes_macos_file_urls() {
        assert_eq!(
            decode_file_url("file:///Users/alice/My%20Vault/personal.kdbx"),
            Some(PathBuf::from("/Users/alice/My Vault/personal.kdbx"))
        );
        assert_eq!(
            decode_file_url("file://localhost/tmp/test.kdbx"),
            Some(PathBuf::from("/tmp/test.kdbx"))
        );
        assert_eq!(decode_file_url("https://example.com"), None);
    }

    #[test]
    fn app_key_bindings_parse_cleanly() {
        assert!(!app_key_bindings().is_empty());
    }
}
