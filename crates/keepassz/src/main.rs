mod generator;
mod sync_drawer;
mod ui_helpers;
mod unlock;
mod workspace;

use std::borrow::Cow;
use std::path::PathBuf;

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{
    AppContext as _, AssetSource, Bounds, Context, Entity, IntoElement, KeyBinding,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, px, size,
};
use keepassz_core::AppConfig;

use crate::unlock::{UnlockEvent, UnlockView, UnlockedVault};
use crate::workspace::{
    CancelEdit, FocusSearch, LockVault, NewItem, SaveItem, SyncNow, ToggleGenerator,
    VaultWorkspace, WorkspaceEvent,
};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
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
                KeyBinding::new("ctrl-l", LockVault, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-s", SaveItem, Some("KeePassZWorkspace")),
                KeyBinding::new("ctrl-shift-s", SyncNow, Some("KeePassZWorkspace")),
                KeyBinding::new("escape", CancelEdit, Some("KeePassZWorkspace")),
            ]);

            let config = AppConfig::load();
            if config.dark_mode {
                Theme::change(ThemeMode::Dark, None, cx);
            }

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
                this.toggle_theme(window, cx);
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

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.config.dark_mode = !self.config.dark_mode;
        let mode = if self.config.dark_mode {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        Theme::change(mode, Some(window), cx);
        let _ = self.config.save();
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
                this.toggle_theme(window, cx);
            }
            WorkspaceEvent::SyncProfileChanged => {
                let (path, profile) = ws.read(cx).sync_profile_snapshot();
                match profile {
                    Some(p) => this.config.set_sync_profile(&path, p),
                    None => this.config.remove_sync_profile(&path),
                }
                let _ = this.config.save();
            }
            WorkspaceEvent::OAuthAppUpdated {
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
        self.screen = Screen::Unlocked(ws);
        self._screen_sub = sub;
        cx.notify();
    }

    fn lock_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        div().size_full().child(match &self.screen {
            Screen::Locked(view) => view.clone().into_any_element(),
            Screen::Unlocked(ws) => ws.clone().into_any_element(),
        })
    }
}
