#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app_icon;
mod brand_icon;
mod browser;
mod entry_icon;
mod generator;
mod os_auth;
mod settings_view;
mod theme;
mod ui_helpers;
mod unlock;
mod window_chrome;
mod workspace;

use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AppContext as _, AssetSource, Bounds, Context, Entity, Focusable as _, IntoElement, KeyBinding,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window,
    InteractiveElement as _, MouseButton, Task, WindowBounds, WindowOptions, div, hsla, px, size,
};
use keepassz_core::AppConfig;
use keepassz_core::browser::protocol::{ACTION_DATABASE_LOCKED, ACTION_DATABASE_UNLOCKED, broadcast};
use keepassz_core::browser::install;
use keepassz_core::browser::{BrowserServer, ErrorCode, HostResult};
use keepassz_core::passkey::PasskeyError;
use keepassz_auth::{AuthError, Availability, Purpose};

use crate::browser::{
    BrowserCall, BrowserPromptView, BrowserServerStatus, BrowserStep, PendingPasskey,
    PendingPrompt, PromptCancel, PromptConfirm, PromptDecision, PromptKind, PromptSelectNext,
    PromptSelectPrev, passkey_error,
};

use crate::settings_view::{SettingsEvent, SettingsSection, SettingsView};
use crate::theme::{apply_keepassz_theme, register_bundled_fonts};
use crate::unlock::{QuickUnlockTicket, UnlockEvent, UnlockView, UnlockedVault};
use crate::workspace::{
    CancelEdit, CloseSettings, FocusSearch, LockVault, NewItem, OpenSettings, SaveItem, SelectNext,
    SelectPrev, SyncNow, ToggleGenerator, VaultWorkspace, WorkspaceEvent,
};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Archive,
        ArrowDownAZ,
        ArrowDownWideNarrow,
        ArrowDownZA,
        ArrowUpDown,
        ArrowUpNarrowWide,
        Check,
        Clock,
        Cloud,
        CloudCheck,
        FingerprintPattern,
        CloudOff,
        Image,
        KeyRound,
        Lock,
        Pencil,
        Plug,
        Puzzle,
        RotateCcw,
        Sparkles,
        Tag,
        Trash,
        Unlink,
        X,
    ]
);

/// Optically centered Lucide folder icon (`y: 3.5..20.5`, center `12.0` in `24x24`).
const CENTERED_FOLDER_SVG: &[u8] = include_bytes!("../assets/icons/folder.svg");

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        if path == "icons/folder.svg" {
            return Ok(Some(Cow::Borrowed(CENTERED_FOLDER_SVG)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

fn main() {
    let initial_vault_path = std::env::args().nth(1).map(PathBuf::from);

    gpui_kit::application()
        .with_assets(AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            register_bundled_fonts(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-f", FocusSearch, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-k", FocusSearch, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-n", NewItem, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-g", ToggleGenerator, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-,", OpenSettings, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-l", LockVault, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-s", SaveItem, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-shift-s", SyncNow, Some("KeePassZWorkspace")),
                KeyBinding::new("up", SelectPrev, Some("KeePassZWorkspace")),
                KeyBinding::new("down", SelectNext, Some("KeePassZWorkspace")),
                KeyBinding::new("escape", CancelEdit, Some("KeePassZWorkspace")),
                KeyBinding::new("escape", CloseSettings, Some("KeePassZSettings")),
                KeyBinding::new("enter", PromptConfirm, Some("KeePassZBrowserPrompt")),
                KeyBinding::new("escape", PromptCancel, Some("KeePassZBrowserPrompt")),
                KeyBinding::new("up", PromptSelectPrev, Some("KeePassZBrowserPrompt")),
                KeyBinding::new("down", PromptSelectNext, Some("KeePassZBrowserPrompt")),
            ]);

            let config = AppConfig::load();
            apply_keepassz_theme(config.dark_mode, None, cx);

            let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
            let initial_path = initial_vault_path.clone();
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(window_chrome::titlebar_options()),
                    window_decorations: window_chrome::window_decorations(),
                    app_id: Some("org.keepassz.KeePassZ".into()),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| KeePassZRoot::new(initial_path, config, window, cx)),
            )
            .expect("failed to open KeePassZ window");
        });
}

struct ActivePrompt {
    view: Entity<BrowserPromptView>,
    pending: PendingPrompt,
    _sub: Subscription,
}

enum Screen {
    Locked(Entity<UnlockView>),
    Unlocked(Entity<VaultWorkspace>),
}

struct KeePassZRoot {
    config: AppConfig,
    last_vault_path: Option<PathBuf>,
    screen: Screen,
    _screen_sub: Subscription,
    settings: Option<Entity<SettingsView>>,
    _settings_sub: Option<Subscription>,
    /// Active unlock reveal animation: `(lock_view, started_at, sweep_duration_secs)`.
    unlock_reveal: Option<(Entity<UnlockView>, Instant, f32)>,

    // KeePassXC-Browser integration (IPC server + prompts shown above every screen)
    browser_server: Option<BrowserServer>,
    browser_status: BrowserServerStatus,
    browser_prompt: Option<ActivePrompt>,
    browser_queue: VecDeque<PendingPrompt>,
    _browser_task: Option<Task<()>>,

    /// OS authentication (polkit / Touch ID / Windows Hello); `None` until probed.
    auth_availability: Option<Availability>,
    /// Sealed credentials of the vault locked last, for Quick Unlock (memory only).
    quick_unlock: Option<QuickUnlockTicket>,
    /// Window activation / bounds subscriptions for integrated window chrome state.
    _window_subs: Vec<Subscription>,
}

impl KeePassZRoot {
    fn new(
        initial_path: Option<PathBuf>,
        config: AppConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let last_vault_path = initial_path
            .clone()
            .or_else(|| config.recent_vaults.first().cloned());
        let (screen, sub) = Self::build_unlock_screen(initial_path, true, &config, window, cx);
        let browser_enabled = config.browser_integration;
        app_icon::sync_window_icon(window);
        let mut _window_subs = vec![window.observe_window_appearance(|window, _| {
            app_icon::sync_window_icon(window);
        })];
        if window_chrome::INTEGRATED_CHROME {
            _window_subs.push(cx.observe_window_activation(window, |_, _, cx| cx.notify()));
            _window_subs.push(cx.observe_window_bounds(window, |_, _, cx| cx.notify()));
            #[cfg(target_os = "linux")]
            _window_subs.push(cx.observe_button_layout_changed(window, |_, _, cx| cx.notify()));
        }
        let mut this = Self {
            config,
            last_vault_path,
            screen,
            _screen_sub: sub,
            settings: None,
            _settings_sub: None,
            unlock_reveal: None,
            browser_server: None,
            browser_status: BrowserServerStatus::Disabled,
            browser_prompt: None,
            browser_queue: VecDeque::new(),
            _browser_task: None,
            auth_availability: None,
            quick_unlock: None,
            _window_subs,
        };
        if browser_enabled {
            this.start_browser(window, cx);
        }
        this.probe_os_auth(window, cx);
        this
    }

    // ----------------------------------------------------------------- OS authentication

    /// (Re-)check whether system authentication can be used (polkit policy installed, Touch ID
    /// enrolled, ...). Cheap; done at startup and when Settings → Security opens.
    fn probe_os_auth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let availability = os_auth::availability().await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.auth_availability = Some(availability);
                this.push_auth_state(cx);
            });
        })
        .detach();
    }

    fn os_auth_method(&self) -> Option<keepassz_auth::Method> {
        self.auth_availability.as_ref().and_then(Availability::method)
    }

    fn push_auth_state(&mut self, cx: &mut Context<Self>) {
        let availability = self.auth_availability.clone();
        if let Some(settings) = &self.settings {
            let a = availability.clone();
            settings.update(cx, |s, cx| s.set_auth_availability(a, cx));
        }
        self.offer_quick_unlock(cx);
        cx.notify();
    }

    /// Hand the Quick Unlock ticket to the lock screen when it can be used.
    fn offer_quick_unlock(&mut self, cx: &mut Context<Self>) {
        let offer = match (self.config.quick_unlock, self.os_auth_method()) {
            (true, Some(method)) => self.quick_unlock.clone().map(|t| (t, method)),
            _ => None,
        };
        if let Screen::Locked(view) = &self.screen {
            view.update(cx, |v, cx| v.set_quick_unlock(offer, cx));
        }
    }

    // ----------------------------------------------------------------- browser integration

    fn start_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.browser_server.is_some() {
            return;
        }
        match browser::start_server() {
            Ok((server, rx)) => {
                // Keep every detected browser pointed at this build's keepassz-proxy.
                if let Some(proxy) = install::default_proxy_path() {
                    for (browser, outcome) in install::ensure_manifests(&proxy) {
                        if let install::EnsureOutcome::Failed(err) = outcome {
                            eprintln!("keepassz: could not set up {}: {err}", browser.label());
                        }
                    }
                }
                self.browser_status = BrowserServerStatus::Listening(server.path().to_path_buf());
                self.browser_server = Some(server);
                self._browser_task = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Ok(call) = rx.recv().await {
                        let handled = this.update_in(cx, |this, window, cx| {
                            this.on_browser_call(call, window, cx);
                        });
                        if handled.is_err() {
                            break;
                        }
                    }
                }));
            }
            Err(msg) => {
                self.browser_status = BrowserServerStatus::Error(msg);
            }
        }
        self.push_browser_status(cx);
    }

    fn stop_browser(&mut self, cx: &mut Context<Self>) {
        if let Some(server) = self.browser_server.take() {
            server.stop();
        }
        self._browser_task = None;
        self.browser_prompt = None;
        self.browser_queue.clear();
        self.browser_status = BrowserServerStatus::Disabled;
        self.push_browser_status(cx);
        cx.notify();
    }

    fn push_browser_status(&self, cx: &mut Context<Self>) {
        if let Some(settings) = &self.settings {
            let status = self.browser_status.clone();
            settings.update(cx, |s, cx| s.set_browser_status(status, cx));
        }
    }

    fn browser_broadcast(&self, action: &str) {
        if let Some(server) = &self.browser_server {
            server.broadcast(&broadcast(action));
        }
    }

    fn on_browser_call(&mut self, call: BrowserCall, window: &mut Window, cx: &mut Context<Self>) {
        let BrowserCall {
            request,
            ctx,
            reply,
        } = call;
        let Screen::Unlocked(ws) = &self.screen else {
            if ctx.trigger_unlock {
                window.activate_window();
            }
            let _ = reply.send(Err(ErrorCode::DatabaseNotOpened));
            return;
        };
        let ws = ws.clone();
        let step = ws.update(cx, |w, cx| w.browser_request(request, &ctx, cx));
        self.handle_step(step, vec![reply], window, cx);
    }

    /// Route the next step of a browser request: reply, queue a prompt, or verify the user.
    fn handle_step(
        &mut self,
        step: BrowserStep,
        replies: Vec<std::sync::mpsc::Sender<HostResult>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match step {
            BrowserStep::Done(result) => {
                for reply in replies {
                    let _ = reply.send(result.clone());
                }
            }
            BrowserStep::Prompt(kind) => self.enqueue_prompt(kind, replies, window, cx),
            BrowserStep::Verify(pending) => self.verify_user(pending, replies, window, cx),
        }
    }

    fn enqueue_prompt(
        &mut self,
        kind: PromptKind,
        replies: Vec<std::sync::mpsc::Sender<HostResult>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.browser_queue.push_back(PendingPrompt { kind, replies });
        if self.browser_prompt.is_none() {
            self.show_next_prompt(window, cx);
        }
    }

    /// Passkey user verification: OS authentication when available (fingerprint, Touch ID,
    /// Windows Hello), otherwise — or if the OS authenticator turns out to be unusable — the
    /// master password in an in-app prompt.
    fn verify_user(
        &mut self,
        pending: PendingPasskey,
        replies: Vec<std::sync::mpsc::Sender<HostResult>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(ws) = &self.screen else {
            for reply in replies {
                let _ = reply.send(Err(ErrorCode::DatabaseNotOpened));
            }
            return;
        };
        let Some(method) = self.os_auth_method() else {
            self.enqueue_prompt(PromptKind::VerifyPassword { pending }, replies, window, cx);
            return;
        };
        let ws_id = ws.entity_id();
        ws.update(cx, |w, cx| {
            w.show_toast(format!("Verify with {} to continue", method.label()), cx);
        });
        let reason = pending.reason();
        cx.spawn_in(window, async move |this, cx| {
            let result = os_auth::authenticate(Purpose::VerifyUser, reason).await;
            let _ = this.update_in(cx, |this, window, cx| {
                // The vault may have been locked while the OS dialog was open.
                let ws = match &this.screen {
                    Screen::Unlocked(ws) if ws.entity_id() == ws_id => ws.clone(),
                    _ => {
                        for reply in &replies {
                            let _ = reply.send(passkey_error(PasskeyError::RequestCanceled));
                        }
                        return;
                    }
                };
                match result {
                    Ok(()) => {
                        let step = ws.update(cx, |w, cx| {
                            BrowserStep::Done(w.browser_passkey_finish(pending, true, cx))
                        });
                        this.handle_step(step, replies, window, cx);
                    }
                    Err(AuthError::Cancelled | AuthError::Denied) => {
                        ws.update(cx, |w, cx| w.show_toast("Passkey request cancelled", cx));
                        for reply in &replies {
                            let _ = reply.send(passkey_error(PasskeyError::RequestCanceled));
                        }
                    }
                    Err(err) => {
                        eprintln!("keepassz: system authentication unavailable: {err}");
                        this.enqueue_prompt(
                            PromptKind::VerifyPassword { pending },
                            replies,
                            window,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    fn show_next_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.browser_queue.pop_front() else {
            return;
        };
        let vault_name = match &self.screen {
            Screen::Unlocked(ws) => ws.read(cx).vault_name(),
            Screen::Locked(_) => {
                pending.answer(Err(ErrorCode::DatabaseNotOpened));
                return;
            }
        };
        let kind = pending.kind.clone();
        let view = cx.new(|cx| BrowserPromptView::new(kind, vault_name, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, _, decision: &PromptDecision, window, cx| {
            this.resolve_prompt(decision.clone(), window, cx);
        });
        self.browser_prompt = Some(ActivePrompt {
            view,
            pending,
            _sub: sub,
        });
        window.activate_window();
        cx.notify();
    }

    fn resolve_prompt(&mut self, decision: PromptDecision, window: &mut Window, cx: &mut Context<Self>) {
        // A wrong master password keeps the verification prompt open.
        if let (Some(active), PromptDecision::Password(pw), Screen::Unlocked(ws)) =
            (&self.browser_prompt, &decision, &self.screen)
            && !ws.read(cx).verify_master_password(pw)
        {
            active
                .view
                .update(cx, |v, cx| v.show_error("Incorrect master password.", window, cx));
            return;
        }
        let Some(active) = self.browser_prompt.take() else {
            return;
        };
        let PendingPrompt { kind, replies } = active.pending;
        let step = match &self.screen {
            Screen::Unlocked(ws) => ws.update(cx, |w, cx| w.browser_resolve(kind, decision, cx)),
            Screen::Locked(_) => BrowserStep::Done(Err(ErrorCode::DatabaseNotOpened)),
        };
        self.handle_step(step, replies, window, cx);
        if self.browser_prompt.is_some() {
            // handle_step queued and showed a follow-up prompt.
        } else if self.browser_queue.is_empty() {
            match (&self.settings, &self.screen) {
                (Some(settings), _) => {
                    let fh = settings.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
                (None, Screen::Unlocked(ws)) => {
                    let fh = ws.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
                _ => {}
            }
        } else {
            self.show_next_prompt(window, cx);
        }
        cx.notify();
    }

    fn build_unlock_screen(
        initial_path: Option<PathBuf>,
        cold_launch: bool,
        config: &AppConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let view = cx.new(|cx| UnlockView::new(initial_path, cold_launch, config, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, view, ev, window, cx| match ev {
            UnlockEvent::Unlocked => {
                let unlocked = view.update(cx, |v, _| v.take_unlocked());
                if let Some(unlocked) = unlocked {
                    this.enter_workspace(unlocked, window, cx);
                }
            }
            UnlockEvent::QuickUnlockInvalid => {
                // The master password changed (or the keyfile moved): require it again.
                this.quick_unlock = None;
                this.offer_quick_unlock(cx);
            }
            UnlockEvent::OAuthAppUpdated {
                dropbox_app_key,
                google_client_id,
                google_client_secret,
            } => {
                this.save_oauth_app_settings(
                    dropbox_app_key,
                    google_client_id,
                    google_client_secret,
                );
            }
        });
        (Screen::Locked(view), sub)
    }

    fn save_oauth_app_settings(
        &mut self,
        dropbox_app_key: &str,
        google_client_id: &str,
        google_client_secret: &str,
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
        let _ = self.config.save();
    }

    fn set_dark_mode(&mut self, dark: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.config.dark_mode = dark;
        apply_keepassz_theme(dark, Some(window), cx);
        if let Some(settings) = &self.settings {
            settings.update(cx, |s, cx| s.set_dark_mode_indicator(dark, cx));
        }
        let _ = self.config.save();
        cx.notify();
    }

    fn open_settings(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Unlocked(ws) = &self.screen else {
            return;
        };
        let ws = ws.clone();
        let (_, profile) = ws.read(cx).sync_profile_snapshot();
        let default_file_name = ws.read(cx).default_file_name();
        let (configured, syncing, state, err) = ws.read(cx).sync_status_snapshot();

        let associations = ws.read(cx).browser_associations();
        let browser_status = self.browser_status.clone();
        let view = cx.new(|cx| {
            let mut sv = SettingsView::new(
                section,
                profile.as_ref(),
                &self.config,
                &default_file_name,
                window,
                cx,
            );
            sv.set_sync_status(configured, syncing, state, err, cx);
            sv.set_browser_status(browser_status, cx);
            sv.set_browser_associations(associations, cx);
            sv.set_auth_availability(self.auth_availability.clone(), cx);
            sv
        });
        if section == SettingsSection::Security || self.os_auth_method().is_none() {
            self.probe_os_auth(window, cx);
        }

        let sub = cx.subscribe_in(&view, window, move |this, sv, ev, window, cx| match ev {
            SettingsEvent::Close => {
                this.settings = None;
                this._settings_sub = None;
                if let Screen::Unlocked(w) = &this.screen {
                    let fh = w.read(cx).focus_handle(cx);
                    window.focus(&fh, cx);
                }
                cx.notify();
            }
            SettingsEvent::SetDarkMode(dark) => {
                this.set_dark_mode(*dark, window, cx);
            }
            SettingsEvent::SetCompactDensity(compact) => {
                this.config.compact_density = *compact;
                let _ = this.config.save();
                let clip = this.config.clipboard_clear_secs;
                let lock = this.config.auto_lock_minutes;
                ws.update(cx, |w, cx| w.apply_preferences(*compact, clip, lock, cx));
            }
            SettingsEvent::SetSecurity {
                clipboard_clear_secs,
                auto_lock_minutes,
            } => {
                this.config.clipboard_clear_secs = *clipboard_clear_secs;
                this.config.auto_lock_minutes = *auto_lock_minutes;
                let _ = this.config.save();
                let compact = this.config.compact_density;
                ws.update(cx, |w, cx| {
                    w.apply_preferences(compact, *clipboard_clear_secs, *auto_lock_minutes, cx);
                });
            }
            SettingsEvent::SaveSync { sync_now } => {
                if let Some(profile) = sv.update(cx, |s, _| s.take_profile()) {
                    ws.update(cx, |w, cx| w.apply_sync_profile(profile, *sync_now, cx));
                }
            }
            SettingsEvent::DisconnectSync => {
                ws.update(cx, |w, cx| w.disconnect_sync(cx));
            }
            SettingsEvent::OAuthAppUpdated {
                dropbox_app_key,
                google_client_id,
                google_client_secret,
            } => {
                this.save_oauth_app_settings(
                    dropbox_app_key,
                    google_client_id,
                    google_client_secret,
                );
            }
            SettingsEvent::SetBrowserIntegration(enabled) => {
                this.config.browser_integration = *enabled;
                let _ = this.config.save();
                if *enabled {
                    this.start_browser(window, cx);
                } else {
                    this.stop_browser(cx);
                }
            }
            SettingsEvent::SetQuickUnlock(enabled) => {
                this.config.quick_unlock = *enabled;
                let _ = this.config.save();
                if !*enabled {
                    this.quick_unlock = None;
                }
            }
            SettingsEvent::RefreshOsAuth => {
                this.probe_os_auth(window, cx);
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

    fn enter_workspace(
        &mut self,
        mut unlocked: UnlockedVault,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_vault_path = Some(unlocked.path.clone());
        self.config.remember_vault(unlocked.path.clone());
        if let Some(initial_profile) = unlocked.initial_sync_profile.take() {
            self.config.set_sync_profile(&unlocked.path, initial_profile);
        }
        let _ = self.config.save();

        let reveal_sweep_ms = unlocked.reveal_sweep_ms.take();
        let sync_profile = self.config.get_sync_profile(&unlocked.path).cloned();
        let ws = cx.new(|cx| VaultWorkspace::new(unlocked, &self.config, sync_profile, window, cx));
        let sub = cx.subscribe_in(&ws, window, |this, ws, ev, window, cx| match ev {
            WorkspaceEvent::Lock => {
                this.lock_vault(window, cx);
            }
            WorkspaceEvent::ToggleTheme => {
                this.set_dark_mode(!this.config.dark_mode, window, cx);
            }
            WorkspaceEvent::OpenSettings(section) => {
                this.open_settings(*section, window, cx);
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
                if let Some(settings) = &this.settings {
                    let assoc = ws.read(cx).browser_associations();
                    settings.update(cx, |s, cx| s.set_browser_associations(assoc, cx));
                }
            }
            WorkspaceEvent::SyncStatusChanged => {
                if let Some(settings) = &this.settings {
                    let (configured, syncing, state, err) = ws.read(cx).sync_status_snapshot();
                    settings.update(cx, |s, cx| {
                        s.set_sync_status(configured, syncing, state, err, cx);
                    });
                }
            }
            WorkspaceEvent::SortChanged(sort) => {
                this.config.sort = *sort;
                let _ = this.config.save();
            }
        });
        let prev_lock = match (&self.screen, reveal_sweep_ms) {
            (Screen::Locked(view), Some(ms)) => Some((view.clone(), ms)),
            _ => None,
        };
        self.settings = None;
        self._settings_sub = None;
        self.screen = Screen::Unlocked(ws.clone());
        self._screen_sub = sub;
        self.unlock_reveal = prev_lock.map(|(v, ms)| (v, Instant::now(), ms as f32 / 1000.0));
        self.browser_broadcast(ACTION_DATABASE_UNLOCKED);
        let reveal_ms = reveal_sweep_ms.map(|ms| ms + 15).unwrap_or(0);
        cx.spawn_in(window, async move |this, cx| {
            if reveal_ms > 0 {
                cx.background_executor()
                    .timer(Duration::from_millis(reveal_ms))
                    .await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.unlock_reveal = None;
                let fh = ws.read(cx).focus_handle(cx);
                window.focus(&fh, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn lock_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Flush deferred KDBX usage_count/last_access updates locally in the background without
        // blocking the lock transition or triggering cloud sync.
        if let Screen::Unlocked(ws) = &self.screen {
            ws.update(cx, |w, cx| w.flush_usage_in_background(cx));
        }
        // Keep the master password sealed in memory for Quick Unlock (never written to disk).
        self.quick_unlock = match (&self.screen, self.config.quick_unlock, self.os_auth_method()) {
            (Screen::Unlocked(ws), true, Some(_)) => ws.read(cx).quick_unlock_ticket(),
            (Screen::Unlocked(_), _, _) => None,
            (Screen::Locked(_), _, _) => self.quick_unlock.take(),
        };
        self.settings = None;
        self._settings_sub = None;
        self.unlock_reveal = None;
        // Dropping pending prompts answers their browser requests with "cancelled".
        self.browser_prompt = None;
        self.browser_queue.clear();
        let (screen, sub) = Self::build_unlock_screen(
            self.last_vault_path.clone(),
            false,
            &self.config,
            window,
            cx,
        );
        // Replacing `self.screen` drops the `VaultWorkspace` entity and releases the decrypted Vault.
        self.screen = screen;
        self._screen_sub = sub;
        self.offer_quick_unlock(cx);
        self.browser_broadcast(ACTION_DATABASE_LOCKED);
        cx.notify();
    }
}

/// Crisp asymmetric sweep curve: brief weighted launch followed by rapid acceleration out.
fn sweep_out_curve(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.24 {
        let u = t / 0.24;
        0.07 * u * u
    } else {
        let u = (t - 0.24) / 0.76;
        0.07 + 0.93 * (1.0 - (1.0 - u).powf(3.2))
    }
}

impl Render for KeePassZRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let base = match (&self.settings, &self.screen) {
            (Some(settings), _) => settings.clone().into_any_element(),
            (None, Screen::Locked(view)) => view.clone().into_any_element(),
            (None, Screen::Unlocked(ws)) => ws.clone().into_any_element(),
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
                    .bg(hsla(0.0, 0.0, 0.0, 0.48))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(active.view.clone()),
            );
        }
        // Crisp post-open sweep: keeps the real `UnlockView` (with its opened padlock, vault name,
        // and controls intact — zero pop-out flicker) and lifts it cleanly upward over the live
        // workspace once the mechanical shackle rotation has settled.
        if self.settings.is_none()
            && let Some((lock_view, started_at, total_secs)) = self.unlock_reveal.clone()
        {
            let t = (started_at.elapsed().as_secs_f32() / total_secs).clamp(0.0, 1.0);
            if t < 1.0 {
                window.request_animation_frame();

                let p = sweep_out_curve(t);
                let vp_h = f32::from(window.viewport_size().height);
                let sheet_y = -p * (vp_h + 20.0);

                let theme = cx.theme();
                let is_dark = theme.is_dark();
                let border = theme.border;

                // Depth scrim over the live workspace that clears briskly as the sheet exits
                let scrim_alpha = (1.0 - p) * if is_dark { 0.34 } else { 0.16 };
                if scrim_alpha > 0.005 {
                    root = root.child(
                        div()
                            .absolute()
                            .inset_0()
                            .bg(hsla(0.0, 0.0, 0.0, scrim_alpha)),
                    );
                }

                root = root.child(
                    div()
                        .absolute()
                        .top(px(sheet_y))
                        .left_0()
                        .right_0()
                        .h(px(vp_h))
                        .overflow_hidden()
                        .border_b_1()
                        .border_color(border)
                        .shadow_2xl()
                        .child(lock_view),
                );
            }
        }

        let controls = window_chrome::render_window_controls(window, cx);
        if !controls.is_empty() {
            root = root.children(controls);
        }

        root
    }
}
