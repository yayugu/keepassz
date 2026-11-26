use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    Animation, AnimationExt as _, AppContext as _, Context, Entity, EventEmitter, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, PathPromptOptions,
    Pixels, Point, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, canvas, div, hsla, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder as _, px, relative,
};
use keepassz_core::{
    AppConfig, DROPBOX_REDIRECT_URI, DropboxBackend, GoogleDriveBackend, RemoteVaultFile,
    SyncBackendConfig, SyncBackendKind, SyncProfile, SyncState, Vault, build_backend,
    default_dropbox_app_key, default_google_client_id, default_google_client_secret,
    estimate_strength, run_dropbox_oauth, run_google_oauth, sync::sha256_hex,
};
use keepassz_auth::{AuthError, Method, Purpose, SealedSecret};
use secrecy::SecretString;

use crate::os_auth;
use crate::ui_helpers::strength_badge;
use crate::window_chrome::{self, TOP_BAR_HEIGHT};

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupTab {
    Open,
    Create,
    Cloud,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnlockScreen {
    QuickUnlock,
    Setup(SetupTab),
}

pub struct UnlockedVault {
    pub path: PathBuf,
    pub vault: Vault,
    pub master_password: SecretString,
    pub keyfile: Option<PathBuf>,
    /// Optional sync profile automatically attached (e.g., when opened via "Open from Cloud").
    pub initial_sync_profile: Option<SyncProfile>,
}

/// Credentials of a vault unlocked earlier in this session, sealed in memory so it can be
/// re-opened after OS authentication (Quick Unlock). Dropped when the app quits.
#[derive(Clone)]
pub struct QuickUnlockTicket {
    pub path: PathBuf,
    pub keyfile: Option<PathBuf>,
    secret: Arc<SealedSecret>,
}

impl QuickUnlockTicket {
    pub fn seal(path: PathBuf, password: &SecretString, keyfile: Option<PathBuf>) -> Option<Self> {
        Some(Self {
            path,
            keyfile,
            secret: Arc::new(SealedSecret::seal(password)?),
        })
    }
}

pub enum UnlockEvent {
    Unlocked,
    /// Quick Unlock credentials no longer open the vault (password changed / keyfile moved).
    QuickUnlockInvalid,
    ToggleTheme,
    OAuthAppUpdated {
        dropbox_app_key: String,
        google_client_id: String,
        google_client_secret: String,
    },
}

pub struct UnlockView {
    screen: UnlockScreen,
    recent_vaults: Vec<PathBuf>,
    sync_label_hint: Option<String>,
    show_quick_keyfile: bool,

    open_path_input: Entity<InputState>,
    open_password_input: Entity<InputState>,
    open_keyfile_input: Entity<InputState>,
    create_name_input: Entity<InputState>,
    create_path_input: Entity<InputState>,
    create_password_input: Entity<InputState>,
    create_confirm_input: Entity<InputState>,

    // Background unlock / create state (prevents Argon2 from freezing the UI thread)
    unlocking: bool,
    unlock_started_at: Option<Instant>,
    unlock_success_at: Option<Instant>,
    unlock_status: String,
    error_shake_gen: u64,

    // Open from Cloud state
    cloud_kind: SyncBackendKind,
    cloud_busy: bool,
    show_cloud_advanced: bool,
    cloud_account: String,
    cloud_access_token: String,
    cloud_refresh_token: String,
    cloud_files: Vec<RemoteVaultFile>,
    cloud_app_key: Entity<InputState>,
    cloud_client_secret: Entity<InputState>,
    cloud_remote_path: Entity<InputState>,
    cloud_file_id: Entity<InputState>,
    cloud_webdav_url: Entity<InputState>,
    cloud_webdav_user: Entity<InputState>,
    cloud_webdav_pass: Entity<InputState>,
    cloud_local_cache: Entity<InputState>,
    cloud_password: Entity<InputState>,

    error_message: Option<String>,
    pending_unlocked: Option<UnlockedVault>,
    /// Quick Unlock offered by the app (sealed credentials + how the OS will verify).
    quick_unlock: Option<(QuickUnlockTicket, Method)>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<UnlockEvent> for UnlockView {}

impl UnlockView {
    pub fn new(
        initial_path: Option<PathBuf>,
        app_config: &AppConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let recent_vaults = app_config.recent_vaults.clone();
        let active_path = initial_path.or_else(|| recent_vaults.first().cloned());
        let sync_label_hint = active_path
            .as_deref()
            .and_then(|p| app_config.get_sync_profile(p))
            .map(|prof| prof.backend.kind().label().to_string());
        let default_open = active_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let default_new_path = default_vault_save_path("Personal.kdbx")
            .display()
            .to_string();

        // Once a vault is configured, launch directly into focused password-only QuickUnlock.
        let screen = if default_open.is_empty() {
            UnlockScreen::Setup(SetupTab::Create)
        } else {
            UnlockScreen::QuickUnlock
        };

        let dbx_app_key = if !app_config.oauth_dropbox_app_key.is_empty() {
            app_config.oauth_dropbox_app_key.clone()
        } else {
            default_dropbox_app_key()
        };
        let gd_csec = if !app_config.oauth_google_client_secret.is_empty() {
            app_config.oauth_google_client_secret.clone()
        } else {
            default_google_client_secret()
        };

        let open_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/path/to/vault.kdbx")
                .default_value(default_open)
        });
        let open_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Enter your master password")
        });
        let open_keyfile_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Optional keyfile path")
        });

        let create_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Personal")
                .default_value("Personal")
        });
        let create_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/path/to/new-vault.kdbx")
                .default_value(default_new_path.clone())
        });
        let create_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Choose a strong master password")
        });
        let create_confirm_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Confirm master password")
        });

        let cloud_app_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Dropbox App Key")
                .default_value(dbx_app_key)
        });
        let cloud_client_secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Optional Google Client Secret")
                .default_value(gd_csec)
        });
        let cloud_remote_path = cx.new(|cx| {
            InputState::new(window, cx).placeholder("/Apps/KeePassZ/Personal.kdbx")
        });
        let cloud_file_id = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Optional Google Drive File ID")
        });
        let cloud_webdav_url = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://cloud.example.com/dav/Vault.kdbx")
        });
        let cloud_webdav_user = cx.new(|cx| InputState::new(window, cx).placeholder("Username"));
        let cloud_webdav_pass = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("WebDAV password")
        });
        let cloud_local_cache = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Local cache .kdbx path")
                .default_value(
                    default_vault_save_path("CloudVault.kdbx")
                        .display()
                        .to_string(),
                )
        });
        let cloud_password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Vault master password")
        });

        let sub_open = cx.subscribe_in(&open_password_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.submit_open(window, cx);
            }
        });
        let sub_create_pw =
            cx.subscribe_in(&create_password_input, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            });
        let sub_create_confirm =
            cx.subscribe_in(&create_confirm_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_create(window, cx);
                }
            });
        let sub_cloud_pw = cx.subscribe_in(&cloud_password, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.submit_cloud_open(window, cx);
            }
        });

        if matches!(screen, UnlockScreen::QuickUnlock) {
            open_password_input.update(cx, |state, cx| state.focus(window, cx));
        }

        Self {
            screen,
            recent_vaults,
            sync_label_hint,
            show_quick_keyfile: false,
            open_path_input,
            open_password_input,
            open_keyfile_input,
            create_name_input,
            create_path_input,
            create_password_input,
            create_confirm_input,
            unlocking: false,
            unlock_started_at: None,
            unlock_success_at: None,
            unlock_status: String::new(),
            error_shake_gen: 0,
            cloud_kind: SyncBackendKind::Dropbox,
            cloud_busy: false,
            show_cloud_advanced: false,
            cloud_account: String::new(),
            cloud_access_token: String::new(),
            cloud_refresh_token: String::new(),
            cloud_files: Vec::new(),
            cloud_app_key,
            cloud_client_secret,
            cloud_remote_path,
            cloud_file_id,
            cloud_webdav_url,
            cloud_webdav_user,
            cloud_webdav_pass,
            cloud_local_cache,
            cloud_password,
            error_message: None,
            pending_unlocked: None,
            quick_unlock: None,
            _subscriptions: vec![sub_open, sub_create_pw, sub_create_confirm, sub_cloud_pw],
        }
    }

    pub fn take_unlocked(&mut self) -> Option<UnlockedVault> {
        self.pending_unlocked.take()
    }

    pub fn set_quick_unlock(
        &mut self,
        offer: Option<(QuickUnlockTicket, Method)>,
        cx: &mut Context<Self>,
    ) {
        self.quick_unlock = offer;
        cx.notify();
    }

    /// Quick Unlock applies to the vault currently shown on the lock screen.
    fn quick_offer(&self, cx: &Context<Self>) -> Option<(QuickUnlockTicket, Method)> {
        let (ticket, method) = self.quick_unlock.as_ref()?;
        let current = self.open_path_input.read(cx).value().trim().to_string();
        (matches!(self.screen, UnlockScreen::QuickUnlock) && Path::new(&current) == ticket.path)
            .then(|| (ticket.clone(), *method))
    }

    /// Unlock with OS authentication (fingerprint / Touch ID / Windows Hello) using the
    /// sealed credentials from the previous unlock.
    fn start_quick_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking || self.unlock_success_at.is_some() || self.cloud_busy {
            return;
        }
        let Some((ticket, method)) = self.quick_offer(cx) else {
            return;
        };
        self.unlocking = true;
        self.unlock_started_at = Some(Instant::now());
        self.unlock_status = match method {
            Method::Fingerprint => "Touch the fingerprint sensor…".into(),
            m => format!("Waiting for {}…", m.label()),
        };
        self.error_message = None;
        cx.notify();

        let vault_name = ticket
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("your vault")
            .to_string();
        cx.spawn_in(window, async move |this, cx| {
            let result =
                os_auth::authenticate(Purpose::Unlock, format!("unlock “{vault_name}”")).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let password = match result {
                    Ok(()) => ticket.secret.unseal(),
                    Err(err) => {
                        this.unlocking = false;
                        this.unlock_started_at = None;
                        this.unlock_status.clear();
                        this.error_message = match err {
                            AuthError::Cancelled => None,
                            AuthError::Denied => {
                                this.error_shake_gen += 1;
                                Some(format!("{} didn’t match. Try again or enter your master password.", method.label()))
                            }
                            other => Some(other.to_string()),
                        };
                        this.open_password_input
                            .update(cx, |s, cx| s.focus(window, cx));
                        cx.notify();
                        return;
                    }
                };
                let Some(password) = password else {
                    this.unlocking = false;
                    this.unlock_started_at = None;
                    this.unlock_status.clear();
                    cx.emit(UnlockEvent::QuickUnlockInvalid);
                    cx.notify();
                    return;
                };
                this.unlock_status = "Unlocking...".into();
                this.begin_unlock(ticket.path.clone(), password, ticket.keyfile.clone(), true, window, cx);
            });
        })
        .detach();
    }

    fn select_recent_vault(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let full = path.display().to_string();
        let cfg = AppConfig::load();
        self.sync_label_hint = cfg
            .get_sync_profile(path)
            .map(|prof| prof.backend.kind().label().to_string());
        self.open_path_input
            .update(cx, |s, cx| s.set_value(full, window, cx));
        self.open_password_input
            .update(cx, |s, cx| s.focus(window, cx));
        self.error_message = None;
        cx.notify();
    }

    fn switch_cloud_provider(
        &mut self,
        kind: SyncBackendKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_kind = kind;
        self.show_cloud_advanced = false;
        self.cloud_account.clear();
        self.cloud_access_token.clear();
        self.cloud_refresh_token.clear();
        self.cloud_files.clear();
        self.error_message = None;

        let cfg = AppConfig::load();
        match kind {
            SyncBackendKind::Dropbox => {
                let key = if !cfg.oauth_dropbox_app_key.is_empty() {
                    cfg.oauth_dropbox_app_key
                } else {
                    default_dropbox_app_key()
                };
                self.cloud_app_key.update(cx, |s, cx| {
                    s.set_placeholder("Dropbox App Key", window, cx);
                    s.set_value(key, window, cx);
                });
                self.cloud_remote_path.update(cx, |s, cx| {
                    s.set_placeholder("/Apps/KeePassZ/Personal.kdbx", window, cx);
                });
            }
            SyncBackendKind::GoogleDrive => {
                let cid = if !cfg.oauth_google_client_id.is_empty() {
                    cfg.oauth_google_client_id
                } else {
                    default_google_client_id()
                };
                self.cloud_app_key.update(cx, |s, cx| {
                    s.set_placeholder("Google OAuth Client ID", window, cx);
                    s.set_value(cid, window, cx);
                });
                self.cloud_remote_path.update(cx, |s, cx| {
                    s.set_placeholder("Personal.kdbx", window, cx);
                });
            }
            _ => {}
        }
        cx.notify();
    }

    fn start_cloud_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_busy || self.unlocking {
            return;
        }
        let kind = self.cloud_kind;
        let app_key_or_cid = {
            let v = self.cloud_app_key.read(cx).value().trim().to_string();
            if v.is_empty() && kind == SyncBackendKind::Dropbox {
                default_dropbox_app_key()
            } else {
                v
            }
        };
        let client_secret = self.cloud_client_secret.read(cx).value().trim().to_string();

        if kind == SyncBackendKind::Dropbox {
            cx.emit(UnlockEvent::OAuthAppUpdated {
                dropbox_app_key: app_key_or_cid.clone(),
                google_client_id: String::new(),
                google_client_secret: String::new(),
            });
        } else if kind == SyncBackendKind::GoogleDrive {
            cx.emit(UnlockEvent::OAuthAppUpdated {
                dropbox_app_key: String::new(),
                google_client_id: app_key_or_cid.clone(),
                google_client_secret: client_secret.clone(),
            });
        }

        self.cloud_busy = true;
        self.error_message = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    match kind {
                        SyncBackendKind::Dropbox => {
                            let tokens = run_dropbox_oauth(&app_key_or_cid)?;
                            let backend = DropboxBackend::new(
                                "/placeholder.kdbx",
                                &tokens.access_token,
                                &tokens.refresh_token,
                                &app_key_or_cid,
                            )?;
                            let files = backend.list_kdbx_files().unwrap_or_default();
                            Ok((tokens, files))
                        }
                        SyncBackendKind::GoogleDrive => {
                            let tokens = run_google_oauth(&app_key_or_cid, &client_secret)?;
                            let backend = GoogleDriveBackend::new(
                                "placeholder.kdbx",
                                "",
                                &tokens.access_token,
                                &tokens.refresh_token,
                                &app_key_or_cid,
                                &client_secret,
                            )?;
                            let files = backend.list_kdbx_files().unwrap_or_default();
                            Ok((tokens, files))
                        }
                        _ => Err(keepassz_core::SyncError::InvalidConfig(
                            "OAuth only applies to Dropbox and Google Drive".into(),
                        )),
                    }
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.cloud_busy = false;
                match res {
                    Ok((tokens, files)) => {
                        this.cloud_access_token = tokens.access_token;
                        this.cloud_refresh_token = tokens.refresh_token;
                        this.cloud_account = if tokens.account_label.is_empty() {
                            "Connected".into()
                        } else {
                            tokens.account_label
                        };
                        if let Some(first) = files.first() {
                            let local_name = first.name.clone();
                            this.cloud_local_cache.update(cx, |s, cx| {
                                s.set_value(
                                    default_vault_save_path(&local_name).display().to_string(),
                                    window,
                                    cx,
                                );
                            });
                            if kind == SyncBackendKind::Dropbox {
                                this.cloud_remote_path.update(cx, |s, cx| {
                                    s.set_value(first.path_or_id.clone(), window, cx);
                                });
                            } else {
                                this.cloud_remote_path.update(cx, |s, cx| {
                                    s.set_value(first.name.clone(), window, cx);
                                });
                                this.cloud_file_id.update(cx, |s, cx| {
                                    s.set_value(first.path_or_id.clone(), window, cx);
                                });
                            }
                        }
                        this.cloud_files = files;
                        this.error_message = None;
                        this.cloud_password.update(cx, |s, cx| s.focus(window, cx));
                    }
                    Err(err) => {
                        this.error_message = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn submit_cloud_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_busy || self.unlocking {
            return;
        }
        let local_str = self.cloud_local_cache.read(cx).value().trim().to_string();
        let password_str = self.cloud_password.read(cx).value().to_string();
        if local_str.is_empty() {
            self.error_message = Some("Please enter a local cache .kdbx path.".into());
            cx.notify();
            return;
        }
        if password_str.is_empty() {
            self.error_message = Some("Please enter your vault master password.".into());
            cx.notify();
            return;
        }

        let backend_cfg = match self.cloud_kind {
            SyncBackendKind::Dropbox => {
                let remote_path = self.cloud_remote_path.read(cx).value().trim().to_string();
                if self.cloud_access_token.is_empty() && self.cloud_refresh_token.is_empty() {
                    self.error_message = Some("Sign in with Dropbox first.".into());
                    cx.notify();
                    return;
                }
                if remote_path.is_empty() {
                    self.error_message = Some("Select or enter a Dropbox .kdbx path.".into());
                    cx.notify();
                    return;
                }
                let app_key = {
                    let v = self.cloud_app_key.read(cx).value().trim().to_string();
                    if v.is_empty() {
                        default_dropbox_app_key()
                    } else {
                        v
                    }
                };
                SyncBackendConfig::Dropbox {
                    remote_path,
                    access_token: self.cloud_access_token.clone(),
                    refresh_token: self.cloud_refresh_token.clone(),
                    app_key,
                    account_label: self.cloud_account.clone(),
                }
            }
            SyncBackendKind::GoogleDrive => {
                let file_name = self.cloud_remote_path.read(cx).value().trim().to_string();
                let file_id = self.cloud_file_id.read(cx).value().trim().to_string();
                if self.cloud_access_token.is_empty() && self.cloud_refresh_token.is_empty() {
                    self.error_message = Some("Sign in with Google first.".into());
                    cx.notify();
                    return;
                }
                if file_name.is_empty() && file_id.is_empty() {
                    self.error_message =
                        Some("Select or enter a Google Drive .kdbx file.".into());
                    cx.notify();
                    return;
                }
                SyncBackendConfig::GoogleDrive {
                    file_name,
                    file_id,
                    access_token: self.cloud_access_token.clone(),
                    refresh_token: self.cloud_refresh_token.clone(),
                    client_id: self.cloud_app_key.read(cx).value().trim().to_string(),
                    client_secret: self.cloud_client_secret.read(cx).value().trim().to_string(),
                    account_label: self.cloud_account.clone(),
                }
            }
            SyncBackendKind::WebDav => {
                let url = self.cloud_webdav_url.read(cx).value().trim().to_string();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    self.error_message = Some("Enter a valid WebDAV URL.".into());
                    cx.notify();
                    return;
                }
                SyncBackendConfig::WebDav {
                    url,
                    username: self.cloud_webdav_user.read(cx).value().trim().to_string(),
                    password: self.cloud_webdav_pass.read(cx).value().to_string(),
                }
            }
            _ => return,
        };

        let mut local_path = PathBuf::from(local_str);
        if local_path.extension().is_none() {
            local_path.set_extension("kdbx");
        }
        let master = SecretString::from(password_str);

        self.cloud_busy = true;
        self.error_message = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let backend = build_backend(&backend_cfg)?;
                    let meta = backend.stat()?;
                    let bytes = backend.download()?;
                    let vault = Vault::open_bytes(&bytes, &master, None)?;

                    if let Some(parent) = local_path.parent()
                        && !parent.as_os_str().is_empty()
                    {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&local_path, &bytes)?;

                    let state = SyncState {
                        last_local_sha256: Some(sha256_hex(&bytes)),
                        last_remote_rev: meta.map(|m| m.revision),
                        last_synced_at: Some(Utc::now()),
                        last_summary: Some("Downloaded from cloud".into()),
                    };
                    let profile = SyncProfile {
                        backend: backend_cfg,
                        auto_sync: true,
                        state,
                    };
                    Ok::<UnlockedVault, keepassz_core::SyncError>(UnlockedVault {
                        path: local_path,
                        vault,
                        master_password: master,
                        keyfile: None,
                        initial_sync_profile: Some(profile),
                    })
                })
                .await;

            let _ = this.update_in(cx, |this, _, cx| {
                this.cloud_busy = false;
                match res {
                    Ok(unlocked) => {
                        this.error_message = None;
                        this.pending_unlocked = Some(unlocked);
                        cx.emit(UnlockEvent::Unlocked);
                    }
                    Err(err) => {
                        this.error_message = Some(format!("Cloud open failed: {err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn browse_open_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a KeePass (.kdbx) vault".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_path_input
                        .update(cx, |state, cx| state.set_value(path_str, window, cx));
                    this.error_message = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn browse_keyfile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a keyfile".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.open_keyfile_input
                        .update(cx, |state, cx| state.set_value(path_str, window, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn browse_create_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default_dir = default_vault_save_path("Personal.kdbx")
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&default_dir, Some("Personal.kdbx"));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = rx.await {
                if path.extension().is_none() {
                    path.set_extension("kdbx");
                }
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.create_path_input
                        .update(cx, |state, cx| state.set_value(path_str, window, cx));
                    this.error_message = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn submit_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking || self.unlock_success_at.is_some() || self.cloud_busy {
            return;
        }
        let path_str = self.open_path_input.read(cx).value().trim().to_string();
        if path_str.is_empty() {
            self.error_message = Some("Please select or enter a .kdbx vault path.".into());
            self.error_shake_gen += 1;
            cx.notify();
            return;
        }
        let path = PathBuf::from(&path_str);
        let pw_raw = self.open_password_input.read(cx).value().to_string();
        let keyfile_str = self.open_keyfile_input.read(cx).value().trim().to_string();
        let keyfile = if keyfile_str.is_empty() {
            None
        } else {
            Some(PathBuf::from(keyfile_str))
        };
        if pw_raw.is_empty() && keyfile.is_none() {
            if self.quick_offer(cx).is_some() {
                self.start_quick_unlock(window, cx);
                return;
            }
            self.error_message = Some("Enter your master password.".into());
            self.error_shake_gen += 1;
            cx.notify();
            return;
        }
        let password = SecretString::from(pw_raw);
        self.begin_unlock(path, password, keyfile, false, window, cx);
    }

    /// Decrypt the vault in the background. `via_quick`: the credentials came from Quick
    /// Unlock, so a failure means they are stale rather than mistyped.
    fn begin_unlock(
        &mut self,
        path: PathBuf,
        password: SecretString,
        keyfile: Option<PathBuf>,
        via_quick: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.unlocking = true;
        self.unlock_started_at = Some(Instant::now());
        self.unlock_success_at = None;
        self.unlock_status = "Unlocking...".into();
        self.error_message = None;
        cx.notify();

        // Run Argon2 KDF + XML decryption off the main UI thread so vector animations stay silky.
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let vault = Vault::open_file(&path, &password, keyfile.as_deref())?;
                    Ok::<UnlockedVault, keepassz_core::VaultError>(UnlockedVault {
                        path,
                        vault,
                        master_password: password,
                        keyfile,
                        initial_sync_profile: None,
                    })
                })
                .await;

            match res {
                Ok(unlocked) => {
                    let _ = this.update_in(cx, |this, _, cx| {
                        this.unlocking = false;
                        this.unlock_success_at = Some(Instant::now());
                        this.unlock_status = "Unlocked".into();
                        this.error_message = None;
                        this.pending_unlocked = Some(unlocked);
                        cx.notify();
                    });
                    // Crisp beat showing emerald unlock confirmation before twin vault doors split open.
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    let _ = this.update_in(cx, |_, _, cx| {
                        cx.emit(UnlockEvent::Unlocked);
                    });
                }
                Err(err) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.unlocking = false;
                        this.unlock_started_at = None;
                        this.unlock_success_at = None;
                        this.unlock_status.clear();
                        this.error_shake_gen += 1;
                        let msg = err.to_string();
                        if via_quick {
                            this.error_message = Some(
                                "Your master password is needed again. Enter it to unlock.".into(),
                            );
                            cx.emit(UnlockEvent::QuickUnlockInvalid);
                        } else if msg.to_lowercase().contains("invalid")
                            || msg.to_lowercase().contains("hmac")
                            || msg.to_lowercase().contains("incorrect")
                        {
                            this.error_message = Some("Incorrect master password.".into());
                        } else {
                            this.error_message = Some(format!("Unable to unlock vault: {err}"));
                        }
                        this.open_password_input.update(cx, |s, cx| {
                            s.set_value("", window, cx);
                            s.focus(window, cx);
                        });
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn submit_create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking || self.cloud_busy {
            return;
        }
        let name = self.create_name_input.read(cx).value().trim().to_string();
        let path_str = self.create_path_input.read(cx).value().trim().to_string();
        let pw = self.create_password_input.read(cx).value().to_string();
        let confirm = self.create_confirm_input.read(cx).value().to_string();

        if path_str.is_empty() {
            self.error_message =
                Some("Please specify where to save the new .kdbx vault.".into());
            cx.notify();
            return;
        }
        if pw.is_empty() {
            self.error_message = Some("Master password cannot be empty.".into());
            cx.notify();
            return;
        }
        if pw != confirm {
            self.error_message = Some("Master passwords do not match.".into());
            cx.notify();
            return;
        }

        let mut path = PathBuf::from(path_str);
        if path.extension().is_none() {
            path.set_extension("kdbx");
        }
        if path.exists() {
            self.error_message = Some(format!(
                "A file already exists at {}. Choose another path or open it instead.",
                path.display()
            ));
            cx.notify();
            return;
        }

        let vault_name = if name.is_empty() {
            "Personal".to_string()
        } else {
            name
        };
        let master = SecretString::from(pw);

        self.unlocking = true;
        self.unlock_status = "Creating encrypted vault...".into();
        self.error_message = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let vault = Vault::new(vault_name);
                    vault.save_file(&path, &master, None)?;
                    Ok::<UnlockedVault, keepassz_core::VaultError>(UnlockedVault {
                        path,
                        vault,
                        master_password: master,
                        keyfile: None,
                        initial_sync_profile: None,
                    })
                })
                .await;

            let _ = this.update_in(cx, |this, _, cx| {
                this.unlocking = false;
                this.unlock_status.clear();
                match res {
                    Ok(unlocked) => {
                        this.error_message = None;
                        this.pending_unlocked = Some(unlocked);
                        cx.emit(UnlockEvent::Unlocked);
                    }
                    Err(err) => {
                        this.error_message = Some(format!("Failed to create vault: {err}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// High-DPI vector vault-keyhole emblem rendered via shared `paint_keyhole_emblem`.
    fn render_lock_emblem(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let is_dark = cx.theme().is_dark();
        let unlocking = self.unlocking;
        let started_at = self.unlock_started_at;
        let success_at = self.unlock_success_at;
        render_keyhole_emblem_canvas(bg, is_dark, unlocking, started_at, success_at, None)
    }

    /// Focused, serene password-first Lock / Unlock screen (Enpass + 1Password fusion).
    fn render_quick_unlock(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sidebar_bg = cx.theme().sidebar;
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let is_dark = cx.theme().is_dark();

        let current_path_str = self.open_path_input.read(cx).value().trim().to_string();
        let current_path = PathBuf::from(&current_path_str);
        let vault_title = current_path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("KeePassZ Vault")
            .to_string();
        let file_name = current_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let subtitle = match (&self.sync_label_hint, file_name.is_empty()) {
            (Some(sync), false) => format!("{sync} • {file_name}"),
            (Some(sync), true) => sync.clone(),
            (None, _) => "Enter Master Password to unlock".into(),
        };

        let other_recents: Vec<PathBuf> = self
            .recent_vaults
            .iter()
            .filter(|p| p.display().to_string() != current_path_str)
            .cloned()
            .collect();

        let shake_gen = self.error_shake_gen;
        let is_success = self.unlock_success_at.is_some();

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg)
            // Architectural horizontal 2-tone split backdrop (horizon cuts right behind emblem)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .w_full()
                            .h(relative(0.42))
                            .bg(sidebar_bg)
                            .border_b_1()
                            .border_color(border),
                    )
                    .child(div().w_full().flex_1().bg(bg)),
            )
            // Centered hero anchored cleanly across the 42% horizon line
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .items_center()
                    .size_full()
                    .px_6()
                    // Spacer down to the exact 42% horizon line
                    .child(div().w_full().h(relative(0.42)).flex_shrink_0())
                    // Hero stack: emblem straddles the horizon (-72px = half of 144px canvas)
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .items_center()
                            .w_full()
                            .max_w(px(380.0))
                            .mt(px(-72.0))
                            // Large crisp vector keyhole emblem
                            .child(self.render_lock_emblem(cx))
                            // Vault identity
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .w_full()
                                    .mt_3()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_semibold()
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(vault_title)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(subtitle)),
                                    ),
                            )
                            // Focused Master Password Input + Unlock Arrow Button (with shake on error)
                            .child({
                                let row = div()
                                    .relative()
                                    .flex()
                                    .items_center()
                                    .w_full()
                                    .mt_5()
                                    .gap_2()
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(&self.open_password_input)
                                                .large()
                                                .mask_toggle(),
                                        ),
                                    )
                                    .child(
                                        Button::new("unlock-submit")
                                            .primary()
                                            .large()
                                            .icon(if is_success {
                                                IconName::Check
                                            } else if self.unlocking {
                                                IconName::LoaderCircle
                                            } else {
                                                IconName::ArrowRight
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.submit_open(window, cx);
                                            })),
                                    );
                                if shake_gen > 0 {
                                    row.with_animation(
                                        SharedString::from(format!("pw-shake-{shake_gen}")),
                                        Animation::new(Duration::from_millis(320)),
                                        |row, delta| {
                                            let decay = 1.0 - delta;
                                            let offset =
                                                (delta * std::f32::consts::TAU * 3.0).sin()
                                                    * 8.0
                                                    * decay;
                                            row.left(px(offset))
                                        },
                                    )
                                    .into_any_element()
                                } else {
                                    row.into_any_element()
                                }
                            })
                            // Fixed-height status / error line (prevents layout jitter)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .min_h(px(22.0))
                                    .mt_2p5()
                                    .when_some(self.error_message.clone(), |el, err| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(hsla(0.0, 0.80, 0.56, 1.0))
                                                .child(SharedString::from(err)),
                                        )
                                    })
                                    .when(
                                        self.error_message.is_none()
                                            && (self.unlocking || is_success),
                                        |el| {
                                            el.child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(if is_success {
                                                        hsla(0.44, 0.78, 0.42, 1.0)
                                                    } else {
                                                        muted_fg
                                                    })
                                                    .child(SharedString::from(
                                                        self.unlock_status.clone(),
                                                    )),
                                            )
                                        },
                                    ),
                            )
                            // Quick Unlock with OS authentication (after a password unlock)
                            .when_some(self.quick_offer(cx), |el, (_, method)| {
                                let icon = if method.is_biometric() {
                                    IconName::FingerprintPattern
                                } else {
                                    IconName::KeyRound
                                };
                                el.child(
                                    div().w_full().mt_1().child(
                                        Button::new("quick-unlock-os")
                                            .outline()
                                            .w_full()
                                            .icon(icon)
                                            .label(SharedString::from(format!(
                                                "Unlock with {}",
                                                method.label()
                                            )))
                                            .disabled(self.unlocking || is_success)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.start_quick_unlock(window, cx);
                                            })),
                                    ),
                                )
                            })
                            // Optional keyfile disclosure
                            .when(self.show_quick_keyfile, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .w_full()
                                        .mt_1p5()
                                        .gap_2()
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Input::new(&self.open_keyfile_input).small(),
                                            ),
                                        )
                                        .child(
                                            Button::new("quick-browse-kf")
                                                .outline()
                                                .small()
                                                .label("Browse")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.browse_keyfile(window, cx);
                                                })),
                                        ),
                                )
                            })
                            // Discreet bottom utility row (keyfile toggle + quick recent switcher)
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_center()
                                    .mt_2()
                                    .gap_1p5()
                                    .child(
                                        Button::new("quick-toggle-kf")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::KeyRound)
                                            .label(if self.show_quick_keyfile {
                                                "Hide keyfile"
                                            } else {
                                                "Use keyfile"
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_quick_keyfile =
                                                    !this.show_quick_keyfile;
                                                cx.notify();
                                            })),
                                    )
                                    .children(other_recents.into_iter().enumerate().map(
                                        |(idx, path)| {
                                            let label = path
                                                .file_stem()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("Vault")
                                                .to_string();
                                            Button::new(SharedString::from(format!(
                                                "quick-recent-{idx}"
                                            )))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::FolderOpen)
                                            .label(label)
                                            .on_click(cx.listener(
                                                move |this, _, window, cx| {
                                                    this.select_recent_vault(&path, window, cx);
                                                },
                                            ))
                                        },
                                    )),
                            )
                            .with_animation(
                                "quick-unlock-enter",
                                Animation::new(Duration::from_millis(220))
                                    .with_easing(ease_out_cubic),
                                |el, delta| el.opacity(delta).top(px(8.0 * (1.0 - delta))),
                            ),
                    ),
            )
            // Floating integrated top bar: brand drag region on left, actions + window controls reserve on right
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .flex()
                    .items_center()
                    .h(px(TOP_BAR_HEIGHT))
                    .pl_4()
                    .when(!window_chrome::INTEGRATED_CHROME, |el| el.pr_4())
                    .child(window_chrome::with_window_drag(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(22.0))
                                    .h(px(22.0))
                                    .rounded_md()
                                    .flex_shrink_0()
                                    .bg(hsla(0.60, 0.80, 0.56, 0.16))
                                    .text_color(hsla(0.60, 0.85, 0.62, 1.0))
                                    .child(Icon::new(IconName::Shield).size_3p5()),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(muted_fg)
                                    .child("KeePassZ"),
                            ),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .gap_1p5()
                            .child(
                                Button::new("quick-switch-vault")
                                    .ghost()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label("Other Vault...")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.unlocking || this.unlock_success_at.is_some() {
                                            return;
                                        }
                                        this.screen = UnlockScreen::Setup(SetupTab::Open);
                                        this.error_message = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("unlock-theme-toggle")
                                    .ghost()
                                    .small()
                                    .icon(if is_dark { IconName::Sun } else { IconName::Moon })
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(UnlockEvent::ToggleTheme);
                                    })),
                            ),
                    )
                    .child(window_chrome::trailing_controls_reserve()),
            )
    }

    /// Setup / Vault Switcher screen (Open Local / Create New / From Cloud).
    fn render_setup(
        &self,
        tab: SetupTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sidebar_bg = cx.theme().sidebar;
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let secondary = cx.theme().secondary;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let list_hover = cx.theme().list_hover;
        let is_dark = cx.theme().is_dark();
        let compact = window.viewport_size().width < px(600.0);

        let has_existing_path = !self.open_path_input.read(cx).value().trim().is_empty();
        let create_pw_strength =
            estimate_strength(self.create_password_input.read(cx).value().as_ref());
        let cloud_kind = self.cloud_kind;
        let cloud_connected =
            !self.cloud_access_token.is_empty() || !self.cloud_refresh_token.is_empty();

        let cloud_file_rows: Vec<_> = self
            .cloud_files
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                let name = f.name.clone();
                let path_or_id = f.path_or_id.clone();
                let is_dbx = cloud_kind == SyncBackendKind::Dropbox;
                div()
                    .id(SharedString::from(format!("cloud-pick-{idx}")))
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.cloud_local_cache.update(cx, |s, cx| {
                            s.set_value(
                                default_vault_save_path(&name).display().to_string(),
                                window,
                                cx,
                            );
                        });
                        if is_dbx {
                            this.cloud_remote_path
                                .update(cx, |s, cx| s.set_value(path_or_id.clone(), window, cx));
                        } else {
                            this.cloud_remote_path
                                .update(cx, |s, cx| s.set_value(name.clone(), window, cx));
                            this.cloud_file_id
                                .update(cx, |s, cx| s.set_value(path_or_id.clone(), window, cx));
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(f.name.clone())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(f.path_or_id.clone())),
                    )
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(sidebar_bg)
            .text_color(fg)
            // Pinned integrated top bar
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(TOP_BAR_HEIGHT))
                    .flex_shrink_0()
                    .pl_4()
                    .when(!window_chrome::INTEGRATED_CHROME, |el| el.pr_4())
                    .when(has_existing_path, |el| {
                        el.child(
                            div().flex_shrink_0().child(
                                Button::new("setup-back-quick")
                                    .ghost()
                                    .small()
                                    .icon(IconName::ArrowLeft)
                                    .label("Back to Unlock")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.screen = UnlockScreen::QuickUnlock;
                                        this.error_message = None;
                                        this.open_password_input
                                            .update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
                    .when(!has_existing_path, |el| {
                        el.child(window_chrome::with_window_drag(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .h_full()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .w(px(22.0))
                                        .h(px(22.0))
                                        .rounded_md()
                                        .bg(hsla(0.60, 0.80, 0.56, 0.16))
                                        .text_color(hsla(0.60, 0.85, 0.62, 1.0))
                                        .child(Icon::new(IconName::Shield).size_3p5()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(muted_fg)
                                        .child("KeePassZ"),
                                ),
                        ))
                    })
                    .child(window_chrome::with_window_drag(
                        div().flex_1().min_w(px(16.0)).h_full(),
                    ))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("unlock-theme-toggle")
                                .ghost()
                                .small()
                                .icon(if is_dark { IconName::Sun } else { IconName::Moon })
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(UnlockEvent::ToggleTheme);
                                })),
                        ),
                    )
                    .child(window_chrome::trailing_controls_reserve()),
            )
            .child(
                div()
                    .id("unlock-setup-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .when(compact, |el| el.p_3())
                            .when(!compact, |el| el.p_6())
                            .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .max_w(px(500.0))
                            .when(compact, |el| el.p_4())
                            .when(!compact, |el| el.p_6())
                            .gap_4()
                            .rounded_xl()
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .shadow_md()
                            // Header
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(48.0))
                                            .h(px(48.0))
                                            .rounded_xl()
                                            .bg(hsla(0.60, 0.80, 0.56, 0.16))
                                            .text_color(hsla(0.60, 0.85, 0.62, 1.0))
                                            .child(Icon::new(IconName::Shield).size_6()),
                                    )
                                    .child(div().text_xl().font_semibold().child("KeePassZ")),
                            )
                            // 3-Mode tabs
                            .child(
                                div()
                                    .flex()
                                    .gap_1()
                                    .p_1()
                                    .rounded_lg()
                                    .bg(secondary)
                                    .child(
                                        div().flex_1().child(
                                            Button::new("mode-open")
                                                .w_full()
                                                .small()
                                                .when(tab == SetupTab::Open, |b| b.primary())
                                                .when(tab != SetupTab::Open, |b| b.ghost())
                                                .label("Open Local")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    if this.unlocking {
                                                        return;
                                                    }
                                                    this.screen =
                                                        UnlockScreen::Setup(SetupTab::Open);
                                                    this.error_message = None;
                                                    this.open_password_input.update(cx, |s, cx| {
                                                        s.focus(window, cx);
                                                    });
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("mode-create")
                                                .w_full()
                                                .small()
                                                .when(tab == SetupTab::Create, |b| b.primary())
                                                .when(tab != SetupTab::Create, |b| b.ghost())
                                                .label("Create New")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.unlocking {
                                                        return;
                                                    }
                                                    this.screen =
                                                        UnlockScreen::Setup(SetupTab::Create);
                                                    this.error_message = None;
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            Button::new("mode-cloud")
                                                .w_full()
                                                .small()
                                                .icon(IconName::Cloud)
                                                .when(tab == SetupTab::Cloud, |b| b.primary())
                                                .when(tab != SetupTab::Cloud, |b| b.ghost())
                                                .label("From Cloud")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.unlocking {
                                                        return;
                                                    }
                                                    this.screen =
                                                        UnlockScreen::Setup(SetupTab::Cloud);
                                                    this.error_message = None;
                                                    cx.notify();
                                                })),
                                        ),
                                    ),
                            )
                            // Open Local Vault form
                            .when(tab == SetupTab::Open, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Vault File (.kdbx)"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&self.open_path_input),
                                                            ),
                                                        )
                                                        .child(
                                                            Button::new("browse-vault")
                                                                .outline()
                                                                .label("Browse")
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.browse_open_vault(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .when(!self.recent_vaults.is_empty(), |col| {
                                            let recents = self.recent_vaults.clone();
                                            col.child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1()
                                                    .children(recents.into_iter().enumerate().map(
                                                        |(idx, path)| {
                                                            let label = path
                                                                .file_name()
                                                                .and_then(|n| n.to_str())
                                                                .unwrap_or("vault.kdbx")
                                                                .to_string();
                                                            Button::new(SharedString::from(format!(
                                                                "recent-{idx}"
                                                            )))
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(IconName::FolderOpen)
                                                            .label(label)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.select_recent_vault(
                                                                        &path, window, cx,
                                                                    );
                                                                },
                                                            ))
                                                        },
                                                    )),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Master Password"),
                                                )
                                                .child(
                                                    Input::new(&self.open_password_input)
                                                        .mask_toggle(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Keyfile (Optional)"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(
                                                                    &self.open_keyfile_input,
                                                                ),
                                                            ),
                                                        )
                                                        .child(
                                                            Button::new("browse-keyfile")
                                                                .outline()
                                                                .label("Browse")
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.browse_keyfile(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            Button::new("unlock-submit")
                                                .w_full()
                                                .primary()
                                                .icon(if self.unlocking {
                                                    IconName::LoaderCircle
                                                } else {
                                                    IconName::KeyRound
                                                })
                                                .label(if self.unlocking {
                                                    self.unlock_status.clone()
                                                } else {
                                                    "Unlock Vault".into()
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_open(window, cx);
                                                })),
                                        ),
                                )
                            })
                            // Create New Vault form
                            .when(tab == SetupTab::Create, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Vault Name"),
                                                )
                                                .child(Input::new(&self.create_name_input)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Save Location (.kdbx)"),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&self.create_path_input),
                                                            ),
                                                        )
                                                        .child(
                                                            Button::new("choose-create-path")
                                                                .outline()
                                                                .label("Choose")
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.browse_create_path(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                )),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_medium()
                                                                .text_color(muted_fg)
                                                                .child("Master Password"),
                                                        )
                                                        .child(strength_badge(create_pw_strength)),
                                                )
                                                .child(
                                                    Input::new(&self.create_password_input)
                                                        .mask_toggle(),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Confirm Master Password"),
                                                )
                                                .child(
                                                    Input::new(&self.create_confirm_input)
                                                        .mask_toggle(),
                                                ),
                                        )
                                        .child(
                                            Button::new("create-submit")
                                                .w_full()
                                                .primary()
                                                .icon(if self.unlocking {
                                                    IconName::LoaderCircle
                                                } else {
                                                    IconName::Plus
                                                })
                                                .label(if self.unlocking {
                                                    self.unlock_status.clone()
                                                } else {
                                                    "Create & Unlock Vault".into()
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_create(window, cx);
                                                })),
                                        ),
                                )
                            })
                            // Open from Cloud form (Dropbox / Google Drive / WebDAV)
                            .when(tab == SetupTab::Cloud, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap_1p5()
                                                .child(
                                                    Button::new("cloud-prov-dbx")
                                                        .xsmall()
                                                        .when(
                                                            cloud_kind == SyncBackendKind::Dropbox,
                                                            |b| b.primary(),
                                                        )
                                                        .when(
                                                            cloud_kind != SyncBackendKind::Dropbox,
                                                            |b| b.outline(),
                                                        )
                                                        .label("Dropbox")
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.switch_cloud_provider(
                                                                    SyncBackendKind::Dropbox,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("cloud-prov-gd")
                                                        .xsmall()
                                                        .when(
                                                            cloud_kind
                                                                == SyncBackendKind::GoogleDrive,
                                                            |b| b.primary(),
                                                        )
                                                        .when(
                                                            cloud_kind
                                                                != SyncBackendKind::GoogleDrive,
                                                            |b| b.outline(),
                                                        )
                                                        .label("Google Drive")
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.switch_cloud_provider(
                                                                    SyncBackendKind::GoogleDrive,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new("cloud-prov-wd")
                                                        .xsmall()
                                                        .when(
                                                            cloud_kind == SyncBackendKind::WebDav,
                                                            |b| b.primary(),
                                                        )
                                                        .when(
                                                            cloud_kind != SyncBackendKind::WebDav,
                                                            |b| b.outline(),
                                                        )
                                                        .label("WebDAV")
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.switch_cloud_provider(
                                                                    SyncBackendKind::WebDav,
                                                                    window,
                                                                    cx,
                                                                );
                                                            },
                                                        )),
                                                ),
                                        )
                                        .when(
                                            cloud_kind == SyncBackendKind::Dropbox
                                                || cloud_kind == SyncBackendKind::GoogleDrive,
                                            |col| {
                                                let is_dbx = cloud_kind == SyncBackendKind::Dropbox;
                                                col.when(cloud_connected, |c| {
                                                    c.child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .px_3()
                                                            .py_1p5()
                                                            .rounded_md()
                                                            .bg(hsla(0.41, 0.65, 0.45, 0.14))
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(hsla(0.41, 0.72, 0.48, 1.0))
                                                            .child(
                                                                Icon::new(IconName::Check)
                                                                    .size_3p5(),
                                                            )
                                                            .child(SharedString::from(format!(
                                                                "Connected: {}",
                                                                self.cloud_account
                                                            ))),
                                                    )
                                                })
                                                .when(is_dbx, |c| {
                                                    c.child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap_2()
                                                            .child(
                                                                Button::new("cloud-oauth-signin")
                                                                    .outline()
                                                                    .small()
                                                                    .icon(IconName::ExternalLink)
                                                                    .label(if self.cloud_busy {
                                                                        "Waiting for browser..."
                                                                    } else if cloud_connected {
                                                                        "Reconnect Dropbox"
                                                                    } else {
                                                                        "Sign in with Dropbox"
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, window, cx| {
                                                                            this.start_cloud_oauth(
                                                                                window, cx,
                                                                            );
                                                                        },
                                                                    )),
                                                            )
                                                            .child(
                                                                Button::new("cloud-dbx-adv-toggle")
                                                                    .ghost()
                                                                    .xsmall()
                                                                    .label(
                                                                        if self.show_cloud_advanced
                                                                        {
                                                                            "Hide App Key"
                                                                        } else {
                                                                            "Custom App Key"
                                                                        },
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.show_cloud_advanced =
                                                                                !this.show_cloud_advanced;
                                                                            cx.notify();
                                                                        },
                                                                    )),
                                                            ),
                                                    )
                                                    .when(self.show_cloud_advanced, |adv| {
                                                        adv.child(Input::new(&self.cloud_app_key))
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(muted_fg)
                                                                    .child(SharedString::from(
                                                                        format!(
                                                                            "Redirect URI: {DROPBOX_REDIRECT_URI}"
                                                                        ),
                                                                    )),
                                                            )
                                                    })
                                                })
                                                .when(!is_dbx, |c| {
                                                    c.child(
                                                        div()
                                                            .flex()
                                                            .gap_2()
                                                            .child(
                                                                div().flex_1().min_w_0().child(
                                                                    Input::new(&self.cloud_app_key),
                                                                ),
                                                            )
                                                            .child(
                                                                Button::new("cloud-oauth-signin")
                                                                    .outline()
                                                                    .small()
                                                                    .icon(IconName::ExternalLink)
                                                                    .label(if self.cloud_busy {
                                                                        "Waiting..."
                                                                    } else {
                                                                        "Sign in Google"
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, window, cx| {
                                                                            this.start_cloud_oauth(
                                                                                window, cx,
                                                                            );
                                                                        },
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        Input::new(&self.cloud_client_secret)
                                                            .mask_toggle(),
                                                    )
                                                })
                                                .when(!cloud_file_rows.is_empty(), |c| {
                                                    c.child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_0p5()
                                                            .p_2()
                                                            .rounded_md()
                                                            .bg(secondary)
                                                            .border_1()
                                                            .border_color(border)
                                                            .child(
                                                                div()
                                                                    .px_2()
                                                                    .pb_1()
                                                                    .text_xs()
                                                                    .font_medium()
                                                                    .text_color(muted_fg)
                                                                    .child("Select a .kdbx vault"),
                                                            )
                                                            .children(cloud_file_rows),
                                                    )
                                                })
                                                .child(Input::new(&self.cloud_remote_path))
                                            },
                                        )
                                        .when(cloud_kind == SyncBackendKind::WebDav, |col| {
                                            col.child(Input::new(&self.cloud_webdav_url))
                                                .child(Input::new(&self.cloud_webdav_user))
                                                .child(
                                                    Input::new(&self.cloud_webdav_pass)
                                                        .mask_toggle(),
                                                )
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Local Cache Path (.kdbx)"),
                                                )
                                                .child(Input::new(&self.cloud_local_cache)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(muted_fg)
                                                        .child("Master Password"),
                                                )
                                                .child(
                                                    Input::new(&self.cloud_password).mask_toggle(),
                                                ),
                                        )
                                        .child(
                                            Button::new("cloud-download-unlock")
                                                .w_full()
                                                .primary()
                                                .icon(if self.cloud_busy {
                                                    IconName::LoaderCircle
                                                } else {
                                                    IconName::Cloud
                                                })
                                                .label(if self.cloud_busy {
                                                    "Downloading & Unlocking..."
                                                } else {
                                                    "Download, Unlock & Enable Sync"
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_cloud_open(window, cx);
                                                })),
                                        ),
                                )
                            })
                            // Error banner
                            .when_some(self.error_message.clone(), |el, err| {
                                el.child(
                                    div()
                                        .px_3()
                                        .py_2()
                                        .rounded_md()
                                        .bg(hsla(0.0, 0.78, 0.50, 0.14))
                                        .border_1()
                                        .border_color(hsla(0.0, 0.72, 0.50, 0.40))
                                        .text_xs()
                                        .text_color(hsla(0.0, 0.80, 0.58, 1.0))
                                        .child(SharedString::from(err)),
                                )
                            })
                            .with_animation(
                                "setup-card-enter",
                                Animation::new(Duration::from_millis(160))
                                    .with_easing(ease_out_cubic),
                                |el, delta| el.opacity(delta).top(px(8.0 * (1.0 - delta))),
                            ),
                    ),
                    ),
            )
    }
}

/// Shared high-DPI vector vault-keyhole emblem painted directly on a GPUI canvas.
///
/// Used both on the QuickUnlock screen and split cleanly across the twin parting
/// vault doors in `KeePassZRoot` (via `overflow_hidden()` on each door half).
///
/// - Idle: seamless indigo -> sky-blue gradient ring + tapered vault badge + upright keyhole.
/// - Unlocking: smooth 60/120fps rotating gradient comet sweep + subtle ambient pulse.
/// - Unlocked: crisp emerald confirmation ring & badge while the keyhole stays upright,
///   ready to cleave down its symmetry axis as the twin vault doors part open.
pub fn render_keyhole_emblem_canvas(
    bg: Hsla,
    is_dark: bool,
    unlocking: bool,
    started_at: Option<Instant>,
    success_at: Option<Instant>,
    forced_unlocked_p: Option<f32>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(144.0))
        .h(px(144.0))
        .flex_shrink_0()
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let cx_f = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                    let cy_f = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;

                    let elapsed = started_at
                        .map(|t| t.elapsed().as_secs_f32())
                        .unwrap_or(0.0);
                    let (is_success, success_t) = if let Some(p) = forced_unlocked_p {
                        (p > 0.0, p.clamp(0.0, 1.0))
                    } else if let Some(t) = success_at {
                        (true, (t.elapsed().as_secs_f32() / 0.11).clamp(0.0, 1.0))
                    } else {
                        (false, 0.0)
                    };
                    let success_p = ease_out_cubic(success_t);

                    if unlocking || (forced_unlocked_p.is_none() && is_success && success_t < 1.0) {
                        window.request_animation_frame();
                    }

                    let lerp_hsla = |a: Hsla, b: Hsla, t: f32| -> Hsla {
                        hsla(
                            a.h + (b.h - a.h) * t,
                            a.s + (b.s - a.s) * t,
                            a.l + (b.l - a.l) * t,
                            a.a + (b.a - a.a) * t,
                        )
                    };

                    let fill_circle = |cx: f32, cy: f32, r: f32, segs: usize| {
                        let mut pb = PathBuilder::fill();
                        for i in 0..segs {
                            let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
                            let p = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                            if i == 0 {
                                pb.move_to(p);
                            } else {
                                pb.line_to(p);
                            }
                        }
                        pb.close();
                        pb.build().ok()
                    };

                    let stroke_arc = |cx: f32,
                                      cy: f32,
                                      r: f32,
                                      a0: f32,
                                      a1: f32,
                                      width: f32,
                                      steps: usize| {
                        let mut pb = PathBuilder::stroke(px(width));
                        for i in 0..=steps {
                            let t = i as f32 / steps as f32;
                            let a = a0 + (a1 - a0) * t;
                            let p = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                            if i == 0 {
                                pb.move_to(p);
                            } else {
                                pb.line_to(p);
                            }
                        }
                        pb.build().ok()
                    };

                    let closed_ring = |cx: f32, cy: f32, r: f32, width: f32, steps: usize| {
                        let mut pb = PathBuilder::stroke(px(width));
                        for i in 0..=steps {
                            let a = (i as f32 / steps as f32) * std::f32::consts::TAU;
                            let p = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                            if i == 0 {
                                pb.move_to(p);
                            } else {
                                pb.line_to(p);
                            }
                        }
                        pb.close();
                        pb.build().ok()
                    };

                    let blue_deep = hsla(0.615, 0.88, 0.54, 1.0);
                    let blue_sky = hsla(0.585, 0.92, 0.58, 1.0);
                    let indigo = hsla(0.675, 0.82, 0.60, 1.0);
                    let emerald = hsla(0.44, 0.78, 0.44, 1.0);

                    // 1. Subtle ambient glow while decrypting
                    if unlocking {
                        let pulse = 0.5 + 0.5 * (elapsed * 4.5).sin();
                        let glow_r = 56.0 + 4.5 * pulse;
                        if let Some(p) = fill_circle(cx_f, cy_f, glow_r, 48) {
                            window.paint_path(
                                p,
                                hsla(
                                    0.61,
                                    0.88,
                                    if is_dark { 0.60 } else { 0.55 },
                                    0.06 + 0.05 * pulse,
                                ),
                            );
                        }
                    }

                    // 2. Clean inner disc (breaks the architectural horizon line cleanly)
                    let ring_r = 50.0;
                    if let Some(p) = fill_circle(cx_f, cy_f, ring_r, 64) {
                        window.paint_path(p, bg);
                    }

                    // 3. Outer luminous ring (5.5px seamless GPU linear-gradient stroke)
                    let ring_stroke = 5.5;
                    if unlocking {
                        let track_color = if is_dark {
                            hsla(0.61, 0.22, 0.36, 0.34)
                        } else {
                            hsla(0.61, 0.25, 0.74, 0.36)
                        };
                        if let Some(p) = closed_ring(cx_f, cy_f, ring_r, ring_stroke, 96) {
                            window.paint_path(p, track_color);
                        }

                        // Seamless rotating gradient comet arc (~235 deg)
                        let head = elapsed * std::f32::consts::TAU * 1.25
                            - std::f32::consts::FRAC_PI_2;
                        let sweep = 4.10_f32;
                        if let Some(p) =
                            stroke_arc(cx_f, cy_f, ring_r, head - sweep, head, ring_stroke, 64)
                        {
                            let grad_angle = (head.to_degrees() + 90.0).rem_euclid(360.0);
                            let tail_c = hsla(blue_sky.h, blue_sky.s, blue_sky.l, 0.08);
                            window.paint_path(
                                p,
                                linear_gradient(
                                    grad_angle,
                                    linear_color_stop(tail_c, 0.0),
                                    linear_color_stop(indigo, 1.0),
                                ),
                            );
                        }
                        let cap_x = cx_f + ring_r * head.cos();
                        let cap_y = cy_f + ring_r * head.sin();
                        if let Some(cap) = fill_circle(cap_x, cap_y, ring_stroke * 0.5, 16) {
                            window.paint_path(cap, indigo);
                        }
                    } else if let Some(p) = closed_ring(cx_f, cy_f, ring_r, ring_stroke, 96) {
                        let top_c = if is_success {
                            lerp_hsla(indigo, hsla(0.45, 0.78, 0.48, 1.0), success_p)
                        } else {
                            indigo
                        };
                        let bot_c = if is_success {
                            lerp_hsla(blue_sky, emerald, success_p)
                        } else {
                            blue_sky
                        };
                        window.paint_path(
                            p,
                            linear_gradient(
                                180.0,
                                linear_color_stop(top_c, 0.0),
                                linear_color_stop(bot_c, 1.0),
                            ),
                        );
                    }

                    // 4. Bold center vault-lock badge (rounded tapered shield/cylinder body)
                    let badge_top = if is_success {
                        lerp_hsla(
                            hsla(0.64, 0.86, 0.56, 1.0),
                            hsla(0.45, 0.78, 0.46, 1.0),
                            success_p,
                        )
                    } else {
                        hsla(0.64, 0.86, 0.56, 1.0)
                    };
                    let badge_bot = if is_success {
                        lerp_hsla(blue_deep, hsla(0.43, 0.80, 0.38, 1.0), success_p)
                    } else {
                        blue_deep
                    };
                    let mut badge = PathBuilder::fill();
                    badge.move_to(point(px(cx_f - 14.5), px(cy_f - 20.0)));
                    badge.line_to(point(px(cx_f + 14.5), px(cy_f - 20.0)));
                    badge.cubic_bezier_to(
                        point(px(cx_f + 22.8), px(cy_f - 11.5)),
                        point(px(cx_f + 20.5), px(cy_f - 20.0)),
                        point(px(cx_f + 23.6), px(cy_f - 16.5)),
                    );
                    badge.line_to(point(px(cx_f + 19.2), px(cy_f + 11.5)));
                    badge.cubic_bezier_to(
                        point(px(cx_f + 10.5), px(cy_f + 21.0)),
                        point(px(cx_f + 18.2), px(cy_f + 18.0)),
                        point(px(cx_f + 15.6), px(cy_f + 21.0)),
                    );
                    badge.line_to(point(px(cx_f - 10.5), px(cy_f + 21.0)));
                    badge.cubic_bezier_to(
                        point(px(cx_f - 19.2), px(cy_f + 11.5)),
                        point(px(cx_f - 15.6), px(cy_f + 21.0)),
                        point(px(cx_f - 18.2), px(cy_f + 18.0)),
                    );
                    badge.line_to(point(px(cx_f - 22.8), px(cy_f - 11.5)));
                    badge.cubic_bezier_to(
                        point(px(cx_f - 14.5), px(cy_f - 20.0)),
                        point(px(cx_f - 23.6), px(cy_f - 16.5)),
                        point(px(cx_f - 20.5), px(cy_f - 20.0)),
                    );
                    badge.close();
                    if let Ok(p) = badge.build() {
                        window.paint_path(
                            p,
                            linear_gradient(
                                180.0,
                                linear_color_stop(badge_top, 0.0),
                                linear_color_stop(badge_bot, 1.0),
                            ),
                        );
                    }

                    // 5. Crisp upright center keyhole cutout (symmetric along x = cx_f for clean door split)
                    let pivot_x = cx_f;
                    let pivot_y = cy_f - 0.5;
                    let pt = |dx: f32, dy: f32| -> Point<Pixels> {
                        point(px(pivot_x + dx), px(pivot_y + dy))
                    };

                    // Keyhole head circle centered at (0, -4.5), r = 6.5
                    let mut kh_head = PathBuilder::fill();
                    let kh_segs = 28usize;
                    for i in 0..kh_segs {
                        let a = (i as f32 / kh_segs as f32) * std::f32::consts::TAU;
                        let p = pt(6.5 * a.cos(), -4.5 + 6.5 * a.sin());
                        if i == 0 {
                            kh_head.move_to(p);
                        } else {
                            kh_head.line_to(p);
                        }
                    }
                    kh_head.close();
                    if let Ok(p) = kh_head.build() {
                        window.paint_path(p, bg);
                    }

                    // Keyhole lower stem
                    let mut kh_stem = PathBuilder::fill();
                    kh_stem.move_to(pt(-3.1, -1.5));
                    kh_stem.line_to(pt(3.1, -1.5));
                    kh_stem.line_to(pt(4.3, 10.6));
                    kh_stem.cubic_bezier_to(pt(2.0, 12.8), pt(4.3, 12.0), pt(3.4, 12.8));
                    kh_stem.line_to(pt(-2.0, 12.8));
                    kh_stem.cubic_bezier_to(pt(-4.3, 10.6), pt(-3.4, 12.8), pt(-4.3, 12.0));
                    kh_stem.close();
                    if let Ok(p) = kh_stem.build() {
                        window.paint_path(p, bg);
                    }
                },
            )
            .size_full(),
        )
}

fn default_vault_save_path(filename: &str) -> PathBuf {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
        .map(|h| PathBuf::from(h).join("Documents").join(filename))
        .unwrap_or_else(|| PathBuf::from(filename))
}

impl Render for UnlockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.screen {
            UnlockScreen::QuickUnlock => self.render_quick_unlock(window, cx).into_any_element(),
            UnlockScreen::Setup(tab) => self.render_setup(tab, window, cx).into_any_element(),
        }
    }
}
