mod generator;
mod settings_view;
mod theme;
mod ui_helpers;
mod unlock;
mod workspace;

use std::borrow::Cow;
use std::path::PathBuf;

use gpui_kit::{
    AppContext as _, AssetSource, Bounds, Context, Entity, Focusable as _, IntoElement, KeyBinding,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, px, size,
};
use keepassz_core::AppConfig;

use crate::settings_view::{SettingsEvent, SettingsSection, SettingsView};
use crate::theme::apply_keepassz_theme;
use crate::unlock::{UnlockEvent, UnlockView, UnlockedVault};
use crate::workspace::{
    CancelEdit, CloseSettings, FocusSearch, LockVault, NewItem, OpenSettings, SaveItem, SelectNext,
    SelectPrev, SyncNow, ToggleGenerator, VaultWorkspace, WorkspaceEvent,
};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Archive,
        ArrowDownAZ,
        ArrowDownZA,
        ArrowUpDown,
        Clock,
        Cloud,
        CloudCheck,
        CloudOff,
        KeyRound,
        Lock,
        Pencil,
        RotateCcw,
        Shield,
        Sparkles,
        Tag,
        Trash,
        Unlink,
        X,
    ]
);

struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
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
            ]);

            let config = AppConfig::load();
            apply_keepassz_theme(config.dark_mode, None, cx);

            let bounds = Bounds::centered(None, size(px(1200.0), px(760.0)), cx);
            let initial_path = initial_vault_path.clone();
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("KeePassZ".into()),
                        ..Default::default()
                    }),
                    app_id: Some("keepassz".into()),
                    ..Default::default()
                },
                cx,
                move |window, cx| cx.new(|cx| KeePassZRoot::new(initial_path, config, window, cx)),
            )
            .expect("failed to open KeePassZ window");
        });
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
        let (screen, sub) = Self::build_unlock_screen(initial_path, &config, window, cx);
        Self {
            config,
            last_vault_path,
            screen,
            _screen_sub: sub,
            settings: None,
            _settings_sub: None,
        }
    }

    fn build_unlock_screen(
        initial_path: Option<PathBuf>,
        config: &AppConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let view = cx.new(|cx| UnlockView::new(initial_path, config, window, cx));
        let sub = cx.subscribe_in(&view, window, |this, view, ev, window, cx| match ev {
            UnlockEvent::Unlocked => {
                let unlocked = view.update(cx, |v, _| v.take_unlocked());
                if let Some(unlocked) = unlocked {
                    this.enter_workspace(unlocked, window, cx);
                }
            }
            UnlockEvent::ToggleTheme => {
                this.set_dark_mode(!this.config.dark_mode, window, cx);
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
            sv
        });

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
            WorkspaceEvent::SyncStatusChanged => {
                if let Some(settings) = &this.settings {
                    let (configured, syncing, state, err) = ws.read(cx).sync_status_snapshot();
                    settings.update(cx, |s, cx| {
                        s.set_sync_status(configured, syncing, state, err, cx);
                    });
                }
            }
        });
        self.settings = None;
        self._settings_sub = None;
        self.screen = Screen::Unlocked(ws);
        self._screen_sub = sub;
        cx.notify();
    }

    fn lock_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings = None;
        self._settings_sub = None;
        let (screen, sub) =
            Self::build_unlock_screen(self.last_vault_path.clone(), &self.config, window, cx);
        // Replacing `self.screen` drops the `VaultWorkspace` entity and releases the decrypted Vault.
        self.screen = screen;
        self._screen_sub = sub;
        cx.notify();
    }
}

impl Render for KeePassZRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if let Some(settings) = &self.settings {
            return div()
                .size_full()
                .child(settings.clone().into_any_element());
        }
        div().size_full().child(match &self.screen {
            Screen::Locked(view) => view.clone().into_any_element(),
            Screen::Unlocked(ws) => ws.clone().into_any_element(),
        })
    }
}
