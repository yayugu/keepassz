use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::Utc;
use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    Animation, AnimationExt as _, AppContext as _, Context, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, hsla,
    prelude::FluentBuilder as _, px, relative,
};
use keepassz_core::{
    AppConfig, DROPBOX_REDIRECT_URI, DropboxBackend, GoogleDriveBackend, RemoteVaultFile,
    SyncBackendConfig, SyncBackendKind, SyncProfile, SyncState, Vault, build_backend,
    default_dropbox_app_key, default_google_client_id, default_google_client_secret,
    estimate_strength, run_dropbox_oauth, run_google_oauth, sync::sha256_hex,
};
use secrecy::SecretString;

use crate::ui_helpers::strength_badge;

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

pub enum UnlockEvent {
    Unlocked,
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
            _subscriptions: vec![sub_open, sub_create_pw, sub_create_confirm, sub_cloud_pw],
        }
    }

    pub fn take_unlocked(&mut self) -> Option<UnlockedVault> {
        self.pending_unlocked.take()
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
        if self.unlocking || self.cloud_busy {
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
            self.error_message = Some("Enter your master password.".into());
            self.error_shake_gen += 1;
            cx.notify();
            return;
        }
        let password = SecretString::from(pw_raw);

        self.unlocking = true;
        self.unlock_status = "Unlocking vault...".into();
        self.error_message = None;
        cx.notify();

        // Run Argon2 KDF + XML decryption off the main UI thread so animations stay smooth.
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

            let _ = this.update_in(cx, |this, window, cx| {
                this.unlocking = false;
                this.unlock_status.clear();
                match res {
                    Ok(unlocked) => {
                        this.error_message = None;
                        this.pending_unlocked = Some(unlocked);
                        cx.emit(UnlockEvent::Unlocked);
                    }
                    Err(err) => {
                        this.error_shake_gen += 1;
                        let msg = err.to_string();
                        if msg.to_lowercase().contains("invalid")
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
                    }
                }
            });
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

    /// Dimensional animated lock emblem (inspired by 1Password's iconic circular lock badge).
    fn render_lock_emblem(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let unlocking = self.unlocking;

        div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(px(120.0))
            .h(px(120.0))
            .flex_shrink_0()
            // Soft ambient halo
            .child(
                div()
                    .absolute()
                    .w(px(120.0))
                    .h(px(120.0))
                    .rounded_full()
                    .bg(hsla(0.60, 0.85, 0.56, if unlocking { 0.16 } else { 0.08 })),
            )
            // Expanding concentric pulse ring 1 while decrypting
            .when(unlocking, |el| {
                el.child(
                    div()
                        .absolute()
                        .w(px(88.0))
                        .h(px(88.0))
                        .rounded_full()
                        .border_2()
                        .border_color(hsla(0.60, 0.88, 0.62, 0.75))
                        .with_animation(
                            "unlock-pulse-ring-1",
                            Animation::new(Duration::from_millis(1400))
                                .repeat()
                                .with_easing(ease_out_cubic),
                            |ring, delta| {
                                let sz = 84.0 + 48.0 * delta;
                                ring.w(px(sz)).h(px(sz)).opacity((1.0 - delta).max(0.0))
                            },
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .w(px(88.0))
                        .h(px(88.0))
                        .rounded_full()
                        .border_1()
                        .border_color(hsla(0.60, 0.85, 0.60, 0.55))
                        .with_animation(
                            "unlock-pulse-ring-2",
                            Animation::new(Duration::from_millis(1400))
                                .repeat()
                                .with_easing(|t| ease_out_cubic((t + 0.5) % 1.0)),
                            |ring, delta| {
                                let sz = 84.0 + 48.0 * delta;
                                ring.w(px(sz)).h(px(sz)).opacity((1.0 - delta).max(0.0))
                            },
                        ),
                )
            })
            // Outer architectural bezel
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(88.0))
                    .h(px(88.0))
                    .rounded_full()
                    .bg(bg)
                    .border_2()
                    .border_color(border)
                    .shadow_lg()
                    // Middle luminous blue ring
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(72.0))
                            .h(px(72.0))
                            .rounded_full()
                            .bg(hsla(0.60, 0.84, 0.55, 0.18))
                            // Core blue badge
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(54.0))
                                    .h(px(54.0))
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .shadow_md()
                                    .child(
                                        Icon::new(if unlocking {
                                            IconName::KeyRound
                                        } else {
                                            IconName::Shield
                                        })
                                        .size_6(),
                                    ),
                            ),
                    ),
            )
    }

    /// Focused, serene password-first Lock / Unlock screen (1Password-inspired).
    fn render_quick_unlock(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let sidebar_bg = cx.theme().sidebar;
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let primary = cx.theme().primary;
        let is_dark = cx.theme().is_dark();
        let narrow = window.viewport_size().width < px(700.0);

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
            (None, false) => file_name,
            (None, true) => String::new(),
        };

        let other_recents: Vec<PathBuf> = self
            .recent_vaults
            .iter()
            .filter(|p| p.display().to_string() != current_path_str)
            .cloned()
            .collect();

        let shake_gen = self.error_shake_gen;

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg)
            // Subtle architectural left backdrop panel (1Password lock-screen aesthetic)
            .when(!narrow, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(relative(0.28))
                        .bg(sidebar_bg)
                        .border_r_1()
                        .border_color(border),
                )
            })
            // Top bar: discreet Switch Vault + Theme toggle
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(52.0))
                    .px_4()
                    .child(
                        div()
                            .text_sm()
                            .font_semibold()
                            .text_color(muted_fg)
                            .child("KeePassZ"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("quick-switch-vault")
                                    .ghost()
                                    .small()
                                    .icon(IconName::FolderOpen)
                                    .label("Other Vault...")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.unlocking {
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
                    ),
            )
            // Main centered hero composition
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .child(
                        div()
                            .flex()
                            .when(narrow, |el| el.flex_col().items_center().gap_6())
                            .when(!narrow, |el| el.flex_row().items_center().gap_8())
                            .w_full()
                            .max_w(px(560.0))
                            // Left: Dimensional Animated Emblem
                            .child(self.render_lock_emblem(cx))
                            // Right: Focused Vault Identity + Password Input
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .w_full()
                                    .min_w_0()
                                    .gap_3p5()
                                    // Vault name & location
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .when(narrow, |el| el.items_center())
                                            .child(
                                                div()
                                                    .text_2xl()
                                                    .font_semibold()
                                                    .text_color(fg)
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .child(SharedString::from(vault_title)),
                                            )
                                            .when(!subtitle.is_empty(), |el| {
                                                el.child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .child(SharedString::from(subtitle)),
                                                )
                                            }),
                                    )
                                    // Focused Password Input + Unlock Arrow Button (with shake on error)
                                    .child({
                                        let row = div()
                                            .relative()
                                            .flex()
                                            .items_center()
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
                                                    .icon(if self.unlocking {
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
                                                SharedString::from(format!(
                                                    "pw-shake-{shake_gen}"
                                                )),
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
                                    // Animated progress bar & status while decrypting
                                    .when(self.unlocking, |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .relative()
                                                        .w_full()
                                                        .h(px(3.0))
                                                        .rounded_full()
                                                        .bg(border)
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .top_0()
                                                                .bottom_0()
                                                                .w(relative(0.38))
                                                                .rounded_full()
                                                                .bg(primary)
                                                                .with_animation(
                                                                    "unlock-shimmer-bar",
                                                                    Animation::new(
                                                                        Duration::from_millis(1050),
                                                                    )
                                                                    .repeat(),
                                                                    |bar, delta| {
                                                                        bar.left(relative(
                                                                            -0.38 + 1.38 * delta,
                                                                        ))
                                                                    },
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .child(SharedString::from(
                                                            self.unlock_status.clone(),
                                                        )),
                                                ),
                                        )
                                    })
                                    // Inline error message
                                    .when_some(self.error_message.clone(), |el, err| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(hsla(0.0, 0.80, 0.56, 1.0))
                                                .child(SharedString::from(err)),
                                        )
                                    })
                                    // Optional keyfile disclosure
                                    .when(self.show_quick_keyfile, |el| {
                                        el.child(
                                            div()
                                                .flex()
                                                .gap_2()
                                                .child(
                                                    div().flex_1().min_w_0().child(
                                                        Input::new(&self.open_keyfile_input)
                                                            .small(),
                                                    ),
                                                )
                                                .child(
                                                    Button::new("quick-browse-kf")
                                                        .outline()
                                                        .small()
                                                        .label("Browse")
                                                        .on_click(cx.listener(
                                                            |this, _, window, cx| {
                                                                this.browse_keyfile(window, cx);
                                                            },
                                                        )),
                                                ),
                                        )
                                    })
                                    // Discreet bottom utility row (keyfile toggle + quick recent switcher)
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .items_center()
                                            .gap_2()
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
                                                            this.select_recent_vault(
                                                                &path, window, cx,
                                                            );
                                                        },
                                                    ))
                                                },
                                            )),
                                    ),
                            )
                            .with_animation(
                                "quick-unlock-enter",
                                Animation::new(Duration::from_millis(220))
                                    .with_easing(ease_out_cubic),
                                |el, delta| el.opacity(delta).top(px(10.0 * (1.0 - delta))),
                            ),
                    ),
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
            .id("unlock-setup-scroll")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scrollbar()
            .bg(sidebar_bg)
            .text_color(fg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(52.0))
                    .px_4()
                    .child(div().when(has_existing_path, |el| {
                        el.child(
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
                        )
                    }))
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
            )
    }
}

fn default_vault_save_path(filename: &str) -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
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
