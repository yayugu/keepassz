use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::{Input, InputState},
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, hsla, prelude::FluentBuilder as _, px,
};
use keepassz_core::{
    AppConfig, DROPBOX_REDIRECT_URI, DropboxBackend, GoogleDriveBackend, RemoteVaultFile,
    SyncBackendConfig, SyncBackendKind, SyncProfile, SyncState, default_dropbox_app_key,
    default_google_client_id, default_google_client_secret, run_dropbox_oauth, run_google_oauth,
};

pub enum SyncDrawerEvent {
    Close,
    Save { sync_now: bool },
    Disconnect,
    OAuthAppUpdated {
        dropbox_app_key: String,
        google_client_id: String,
        google_client_secret: String,
    },
}

pub struct SyncDrawer {
    kind: SyncBackendKind,
    auto_sync: bool,
    configured: bool,
    syncing: bool,
    oauth_in_progress: bool,
    listing_files: bool,
    show_manual_tokens: bool,
    last_state: SyncState,
    last_error: Option<String>,
    pending_profile: Option<SyncProfile>,
    dropbox_account: String,
    google_account: String,
    remote_files: Vec<RemoteVaultFile>,

    // Local Folder
    local_path: Entity<InputState>,

    // WebDAV
    webdav_url: Entity<InputState>,
    webdav_user: Entity<InputState>,
    webdav_pass: Entity<InputState>,

    // SFTP
    sftp_host: Entity<InputState>,
    sftp_port: Entity<InputState>,
    sftp_user: Entity<InputState>,
    sftp_path: Entity<InputState>,
    sftp_pass: Entity<InputState>,
    sftp_key_path: Entity<InputState>,
    sftp_passphrase: Entity<InputState>,

    // Dropbox
    dbx_path: Entity<InputState>,
    dbx_token: Entity<InputState>,
    dbx_refresh: Entity<InputState>,
    dbx_app_key: Entity<InputState>,

    // Google Drive
    gd_file_name: Entity<InputState>,
    gd_file_id: Entity<InputState>,
    gd_token: Entity<InputState>,
    gd_refresh: Entity<InputState>,
    gd_client_id: Entity<InputState>,
    gd_client_secret: Entity<InputState>,
}

impl EventEmitter<SyncDrawerEvent> for SyncDrawer {}

impl SyncDrawer {
    pub fn new(
        existing: Option<&SyncProfile>,
        app_config: &AppConfig,
        default_filename: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let configured = existing.is_some();
        let auto_sync = existing.map(|p| p.auto_sync).unwrap_or(true);
        let last_state = existing.map(|p| p.state.clone()).unwrap_or_default();
        let kind = existing
            .map(|p| p.backend.kind())
            .unwrap_or(SyncBackendKind::Dropbox);

        let mut local_val = String::new();
        let mut wd_url = String::new();
        let mut wd_user = String::new();
        let mut wd_pass = String::new();
        let mut sftp_host = String::new();
        let mut sftp_port = "22".to_string();
        let mut sftp_user = String::new();
        let mut sftp_path = format!("/home/user/{default_filename}");
        let mut sftp_pass = String::new();
        let mut sftp_key = String::new();
        let mut sftp_phrase = String::new();
        let mut dbx_path = format!("/Apps/KeePassZ/{default_filename}");
        let mut dbx_tok = String::new();
        let mut dbx_ref = String::new();
        let mut dbx_key = if !app_config.oauth_dropbox_app_key.is_empty() {
            app_config.oauth_dropbox_app_key.clone()
        } else {
            default_dropbox_app_key()
        };
        let mut dbx_acc = String::new();

        let mut gd_name = default_filename.to_string();
        let mut gd_id = String::new();
        let mut gd_tok = String::new();
        let mut gd_ref = String::new();
        let mut gd_cid = if !app_config.oauth_google_client_id.is_empty() {
            app_config.oauth_google_client_id.clone()
        } else {
            default_google_client_id()
        };
        let mut gd_csec = if !app_config.oauth_google_client_secret.is_empty() {
            app_config.oauth_google_client_secret.clone()
        } else {
            default_google_client_secret()
        };
        let mut gd_acc = String::new();

        if let Some(profile) = existing {
            match &profile.backend {
                SyncBackendConfig::LocalFolder { remote_path } => {
                    local_val = remote_path.display().to_string();
                }
                SyncBackendConfig::WebDav {
                    url,
                    username,
                    password,
                } => {
                    wd_url = url.clone();
                    wd_user = username.clone();
                    wd_pass = password.clone();
                }
                SyncBackendConfig::Sftp {
                    host,
                    port,
                    username,
                    remote_path,
                    password,
                    private_key_path,
                    passphrase,
                } => {
                    sftp_host = host.clone();
                    sftp_port = port.to_string();
                    sftp_user = username.clone();
                    sftp_path = remote_path.clone();
                    sftp_pass = password.clone();
                    sftp_key = private_key_path.clone();
                    sftp_phrase = passphrase.clone();
                }
                SyncBackendConfig::Dropbox {
                    remote_path,
                    access_token,
                    refresh_token,
                    app_key,
                    account_label,
                } => {
                    dbx_path = remote_path.clone();
                    dbx_tok = access_token.clone();
                    dbx_ref = refresh_token.clone();
                    if !app_key.is_empty() {
                        dbx_key = app_key.clone();
                    }
                    dbx_acc = account_label.clone();
                }
                SyncBackendConfig::GoogleDrive {
                    file_name,
                    file_id,
                    access_token,
                    refresh_token,
                    client_id,
                    client_secret,
                    account_label,
                } => {
                    gd_name = file_name.clone();
                    gd_id = file_id.clone();
                    gd_tok = access_token.clone();
                    gd_ref = refresh_token.clone();
                    if !client_id.is_empty() {
                        gd_cid = client_id.clone();
                    }
                    if !client_secret.is_empty() {
                        gd_csec = client_secret.clone();
                    }
                    gd_acc = account_label.clone();
                }
            }
        }

        Self {
            kind,
            auto_sync,
            configured,
            syncing: false,
            oauth_in_progress: false,
            listing_files: false,
            show_manual_tokens: false,
            last_state,
            last_error: None,
            pending_profile: None,
            dropbox_account: dbx_acc,
            google_account: gd_acc,
            remote_files: Vec::new(),
            local_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("/path/to/cloud-folder/Vault.kdbx")
                    .default_value(local_val)
            }),
            webdav_url: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("https://cloud.example.com/dav/Vault.kdbx")
                    .default_value(wd_url)
            }),
            webdav_user: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Username")
                    .default_value(wd_user)
            }),
            webdav_pass: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Password or app password")
                    .default_value(wd_pass)
            }),
            sftp_host: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("server.example.com")
                    .default_value(sftp_host)
            }),
            sftp_port: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("22")
                    .default_value(sftp_port)
            }),
            sftp_user: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Username")
                    .default_value(sftp_user)
            }),
            sftp_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("/home/user/Vault.kdbx")
                    .default_value(sftp_path)
            }),
            sftp_pass: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Password (leave empty for SSH key/agent)")
                    .default_value(sftp_pass)
            }),
            sftp_key_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Optional ~/.ssh/id_ed25519")
                    .default_value(sftp_key)
            }),
            sftp_passphrase: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Optional key passphrase")
                    .default_value(sftp_phrase)
            }),
            dbx_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("/Apps/KeePassZ/Personal.kdbx")
                    .default_value(dbx_path)
            }),
            dbx_token: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated automatically via Sign in")
                    .default_value(dbx_tok)
            }),
            dbx_refresh: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated automatically via Sign in")
                    .default_value(dbx_ref)
            }),
            dbx_app_key: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Dropbox App Key")
                    .default_value(dbx_key)
            }),
            gd_file_name: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Personal.kdbx")
                    .default_value(gd_name)
            }),
            gd_file_id: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Optional Google Drive File ID")
                    .default_value(gd_id)
            }),
            gd_token: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated automatically via Sign in")
                    .default_value(gd_tok)
            }),
            gd_refresh: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated automatically via Sign in")
                    .default_value(gd_ref)
            }),
            gd_client_id: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Google OAuth Desktop Client ID")
                    .default_value(gd_cid)
            }),
            gd_client_secret: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Optional Google OAuth Client Secret")
                    .default_value(gd_csec)
            }),
        }
    }

    pub fn set_status(
        &mut self,
        configured: bool,
        syncing: bool,
        state: Option<SyncState>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.configured = configured;
        self.syncing = syncing;
        if let Some(st) = state {
            self.last_state = st;
        }
        self.last_error = error;
        cx.notify();
    }

    pub fn take_profile(&mut self) -> Option<SyncProfile> {
        self.pending_profile.take()
    }

    fn emit_oauth_app_settings(&self, cx: &mut Context<Self>) {
        cx.emit(SyncDrawerEvent::OAuthAppUpdated {
            dropbox_app_key: self.dbx_app_key.read(cx).value().trim().to_string(),
            google_client_id: self.gd_client_id.read(cx).value().trim().to_string(),
            google_client_secret: self.gd_client_secret.read(cx).value().trim().to_string(),
        });
    }

    fn start_dropbox_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.oauth_in_progress {
            return;
        }
        let app_key = self.dbx_app_key.read(cx).value().trim().to_string();
        self.emit_oauth_app_settings(cx);
        self.oauth_in_progress = true;
        self.last_error = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { run_dropbox_oauth(&app_key) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.oauth_in_progress = false;
                match res {
                    Ok(tokens) => {
                        this.dbx_token.update(cx, |s, cx| {
                            s.set_value(tokens.access_token.clone(), window, cx);
                        });
                        if !tokens.refresh_token.is_empty() {
                            this.dbx_refresh.update(cx, |s, cx| {
                                s.set_value(tokens.refresh_token.clone(), window, cx);
                            });
                        }
                        this.dropbox_account = if tokens.account_label.is_empty() {
                            "Connected".into()
                        } else {
                            tokens.account_label
                        };
                        this.last_error = None;
                        this.fetch_dropbox_files(window, cx);
                    }
                    Err(err) => {
                        this.last_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fetch_dropbox_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listing_files {
            return;
        }
        let token = self.dbx_token.read(cx).value().trim().to_string();
        let refresh = self.dbx_refresh.read(cx).value().trim().to_string();
        let app_key = self.dbx_app_key.read(cx).value().trim().to_string();
        if token.is_empty() && refresh.is_empty() {
            self.last_error = Some("Sign in with Dropbox first to browse files.".into());
            cx.notify();
            return;
        }
        self.listing_files = true;
        self.last_error = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let backend = DropboxBackend::new("/placeholder.kdbx", &token, &refresh, &app_key)?;
                    backend.list_kdbx_files()
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.listing_files = false;
                match res {
                    Ok(files) => {
                        this.remote_files = files;
                        this.last_error = None;
                    }
                    Err(err) => {
                        this.last_error = Some(format!("Failed to list Dropbox files: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_google_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.oauth_in_progress {
            return;
        }
        let client_id = self.gd_client_id.read(cx).value().trim().to_string();
        let client_secret = self.gd_client_secret.read(cx).value().trim().to_string();
        self.emit_oauth_app_settings(cx);
        self.oauth_in_progress = true;
        self.last_error = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { run_google_oauth(&client_id, &client_secret) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.oauth_in_progress = false;
                match res {
                    Ok(tokens) => {
                        this.gd_token.update(cx, |s, cx| {
                            s.set_value(tokens.access_token.clone(), window, cx);
                        });
                        if !tokens.refresh_token.is_empty() {
                            this.gd_refresh.update(cx, |s, cx| {
                                s.set_value(tokens.refresh_token.clone(), window, cx);
                            });
                        }
                        this.google_account = if tokens.account_label.is_empty() {
                            "Connected".into()
                        } else {
                            tokens.account_label
                        };
                        this.last_error = None;
                        this.fetch_google_files(window, cx);
                    }
                    Err(err) => {
                        this.last_error = Some(err.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fetch_google_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listing_files {
            return;
        }
        let token = self.gd_token.read(cx).value().trim().to_string();
        let refresh = self.gd_refresh.read(cx).value().trim().to_string();
        let client_id = self.gd_client_id.read(cx).value().trim().to_string();
        let client_secret = self.gd_client_secret.read(cx).value().trim().to_string();
        if token.is_empty() && refresh.is_empty() {
            self.last_error = Some("Sign in with Google first to browse files.".into());
            cx.notify();
            return;
        }
        self.listing_files = true;
        self.last_error = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let backend = GoogleDriveBackend::new(
                        "placeholder.kdbx",
                        "",
                        &token,
                        &refresh,
                        &client_id,
                        &client_secret,
                    )?;
                    backend.list_kdbx_files()
                })
                .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.listing_files = false;
                match res {
                    Ok(files) => {
                        this.remote_files = files;
                        this.last_error = None;
                    }
                    Err(err) => {
                        this.last_error = Some(format!("Failed to list Google Drive files: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn build_profile(&self, cx: &Context<Self>) -> Result<SyncProfile, String> {
        let backend = match self.kind {
            SyncBackendKind::LocalFolder => {
                let p = self.local_path.read(cx).value().trim().to_string();
                if p.is_empty() {
                    return Err("Remote folder file path is required.".into());
                }
                SyncBackendConfig::LocalFolder {
                    remote_path: PathBuf::from(p),
                }
            }
            SyncBackendKind::WebDav => {
                let url = self.webdav_url.read(cx).value().trim().to_string();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err("WebDAV URL must start with https:// or http://".into());
                }
                SyncBackendConfig::WebDav {
                    url,
                    username: self.webdav_user.read(cx).value().trim().to_string(),
                    password: self.webdav_pass.read(cx).value().to_string(),
                }
            }
            SyncBackendKind::Sftp => {
                let host = self.sftp_host.read(cx).value().trim().to_string();
                let username = self.sftp_user.read(cx).value().trim().to_string();
                let remote_path = self.sftp_path.read(cx).value().trim().to_string();
                if host.is_empty() || username.is_empty() || remote_path.is_empty() {
                    return Err("SFTP host, username, and remote path are required.".into());
                }
                let port = self
                    .sftp_port
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u16>()
                    .unwrap_or(22);
                SyncBackendConfig::Sftp {
                    host,
                    port,
                    username,
                    remote_path,
                    password: self.sftp_pass.read(cx).value().to_string(),
                    private_key_path: self.sftp_key_path.read(cx).value().trim().to_string(),
                    passphrase: self.sftp_passphrase.read(cx).value().to_string(),
                }
            }
            SyncBackendKind::Dropbox => {
                let remote_path = self.dbx_path.read(cx).value().trim().to_string();
                let access_token = self.dbx_token.read(cx).value().trim().to_string();
                let refresh_token = self.dbx_refresh.read(cx).value().trim().to_string();
                if remote_path.is_empty() {
                    return Err("Dropbox remote path is required.".into());
                }
                if access_token.is_empty() && refresh_token.is_empty() {
                    return Err("Sign in with Dropbox first (or enter an access token).".into());
                }
                SyncBackendConfig::Dropbox {
                    remote_path,
                    access_token,
                    refresh_token,
                    app_key: self.dbx_app_key.read(cx).value().trim().to_string(),
                    account_label: self.dropbox_account.clone(),
                }
            }
            SyncBackendKind::GoogleDrive => {
                let file_name = self.gd_file_name.read(cx).value().trim().to_string();
                let file_id = self.gd_file_id.read(cx).value().trim().to_string();
                let access_token = self.gd_token.read(cx).value().trim().to_string();
                let refresh_token = self.gd_refresh.read(cx).value().trim().to_string();
                if file_name.is_empty() && file_id.is_empty() {
                    return Err("Google Drive file name or file ID is required.".into());
                }
                if access_token.is_empty() && refresh_token.is_empty() {
                    return Err("Sign in with Google first (or enter an access token).".into());
                }
                SyncBackendConfig::GoogleDrive {
                    file_name,
                    file_id,
                    access_token,
                    refresh_token,
                    client_id: self.gd_client_id.read(cx).value().trim().to_string(),
                    client_secret: self.gd_client_secret.read(cx).value().trim().to_string(),
                    account_label: self.google_account.clone(),
                }
            }
        };

        Ok(SyncProfile {
            backend,
            auto_sync: self.auto_sync,
            state: self.last_state.clone(),
        })
    }

    fn save_clicked(&mut self, sync_now: bool, cx: &mut Context<Self>) {
        self.emit_oauth_app_settings(cx);
        match self.build_profile(cx) {
            Ok(profile) => {
                self.last_error = None;
                self.pending_profile = Some(profile);
                cx.emit(SyncDrawerEvent::Save { sync_now });
            }
            Err(msg) => {
                self.last_error = Some(msg);
                cx.notify();
            }
        }
    }

    fn choose_local_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start_dir = std::env::var("HOME")
            .ok()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&start_dir, Some("Vault.kdbx"));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = rx.await {
                if path.extension().is_none() {
                    path.set_extension("kdbx");
                }
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.local_path
                        .update(cx, |s, cx| s.set_value(path_str, window, cx));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

fn sync_field(label: &str, input: impl IntoElement, muted_fg: gpui_kit::Hsla) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_medium()
                .text_color(muted_fg)
                .child(SharedString::from(label.to_string())),
        )
        .child(input)
}

impl Render for SyncDrawer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let secondary = cx.theme().secondary;
        let muted_fg = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let list_hover = cx.theme().list_hover;
        let current_kind = self.kind;

        let provider_buttons: Vec<_> = [
            SyncBackendKind::Dropbox,
            SyncBackendKind::GoogleDrive,
            SyncBackendKind::WebDav,
            SyncBackendKind::Sftp,
            SyncBackendKind::LocalFolder,
        ]
        .into_iter()
        .map(|k| {
            let active = k == current_kind;
            Button::new(SharedString::from(format!("sync-kind-{}", k.label())))
                .xsmall()
                .when(active, |b| b.primary())
                .when(!active, |b| b.outline())
                .label(k.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.kind = k;
                    this.last_error = None;
                    this.remote_files.clear();
                    cx.notify();
                }))
        })
        .collect();

        let dbx_connected = !self.dbx_token.read(cx).value().trim().is_empty()
            || !self.dbx_refresh.read(cx).value().trim().is_empty();
        let gd_connected = !self.gd_token.read(cx).value().trim().is_empty()
            || !self.gd_refresh.read(cx).value().trim().is_empty();

        let dbx_file_rows: Vec<_> = if current_kind == SyncBackendKind::Dropbox {
            self.remote_files
                .iter()
                .enumerate()
                .map(|(idx, f)| {
                    let path = f.path_or_id.clone();
                    div()
                        .id(SharedString::from(format!("dbx-file-{idx}")))
                        .flex()
                        .flex_col()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |s| s.bg(list_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.dbx_path
                                .update(cx, |s, cx| s.set_value(path.clone(), window, cx));
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(fg)
                                .child(SharedString::from(f.name.clone())),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(SharedString::from(f.path_or_id.clone())),
                        )
                })
                .collect()
        } else {
            Vec::new()
        };

        let gd_file_rows: Vec<_> = if current_kind == SyncBackendKind::GoogleDrive {
            self.remote_files
                .iter()
                .enumerate()
                .map(|(idx, f)| {
                    let name = f.name.clone();
                    let id = f.path_or_id.clone();
                    div()
                        .id(SharedString::from(format!("gd-file-{idx}")))
                        .flex()
                        .flex_col()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |s| s.bg(list_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.gd_file_name
                                .update(cx, |s, cx| s.set_value(name.clone(), window, cx));
                            this.gd_file_id
                                .update(cx, |s, cx| s.set_value(id.clone(), window, cx));
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(fg)
                                .child(SharedString::from(f.name.clone())),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(SharedString::from(format!("ID: {}", f.path_or_id))),
                        )
                })
                .collect()
        } else {
            Vec::new()
        };

        div()
            .id("sync-drawer-scroll")
            .flex()
            .flex_col()
            .w(px(400.0))
            .h_full()
            .overflow_y_scroll()
            .bg(bg)
            .border_l_1()
            .border_color(border)
            .shadow_lg()
            .p_4()
            .gap_4()
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_base()
                            .font_semibold()
                            .child(Icon::new(IconName::Cloud).size_4())
                            .child("Sync Settings"),
                    )
                    .child(
                        Button::new("sync-drawer-close")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(SyncDrawerEvent::Close);
                            })),
                    ),
            )
            // Current sync status card
            .when(self.configured || self.last_state.last_synced_at.is_some(), |el| {
                let ts_text = self
                    .last_state
                    .last_synced_at
                    .map(|t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string())
                    .unwrap_or_else(|| "Not synced yet".into());
                let summary = if self.syncing {
                    "Syncing...".to_string()
                } else {
                    self.last_state
                        .last_summary
                        .clone()
                        .unwrap_or_else(|| "Configured".into())
                };
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_3()
                        .rounded_lg()
                        .bg(secondary)
                        .border_1()
                        .border_color(border)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(fg)
                                        .child(SharedString::from(summary)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(SharedString::from(self.kind.label())),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(SharedString::from(format!("Last sync: {ts_text}"))),
                        ),
                )
            })
            // Provider tabs
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(muted_fg)
                            .child("Sync Provider"),
                    )
                    .child(div().flex().flex_wrap().gap_1p5().children(provider_buttons)),
            )
            // Dropbox panel
            .when(current_kind == SyncBackendKind::Dropbox, |el| {
                let acc_text = if self.dropbox_account.is_empty() {
                    "Connected to Dropbox".to_string()
                } else {
                    format!("Connected as {}", self.dropbox_account)
                };
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .when(dbx_connected, |col| {
                            col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .bg(hsla(0.41, 0.65, 0.45, 0.14))
                                    .border_1()
                                    .border_color(hsla(0.41, 0.65, 0.45, 0.35))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(hsla(0.41, 0.72, 0.44, 1.0))
                                            .child(Icon::new(IconName::Check).size_3p5())
                                            .child(SharedString::from(acc_text)),
                                    ),
                            )
                        })
                        .child(sync_field("Dropbox App Key", Input::new(&self.dbx_app_key), muted_fg))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(SharedString::from(format!(
                                    "Redirect URI: {DROPBOX_REDIRECT_URI}"
                                ))),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("dbx-oauth-btn")
                                        .primary()
                                        .small()
                                        .icon(IconName::ExternalLink)
                                        .label(if self.oauth_in_progress {
                                            "Waiting for browser..."
                                        } else if dbx_connected {
                                            "Re-authorize Dropbox"
                                        } else {
                                            "Sign in with Dropbox"
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_dropbox_oauth(window, cx);
                                        })),
                                )
                                .when(dbx_connected, |row| {
                                    row.child(
                                        Button::new("dbx-browse-btn")
                                            .outline()
                                            .small()
                                            .icon(IconName::FolderOpen)
                                            .label(if self.listing_files {
                                                "Loading..."
                                            } else {
                                                "Browse .kdbx"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.fetch_dropbox_files(window, cx);
                                            })),
                                    )
                                }),
                        )
                        .when(!dbx_file_rows.is_empty(), |col| {
                            col.child(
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
                                            .child("Found .kdbx files (click to select)"),
                                    )
                                    .children(dbx_file_rows),
                            )
                        })
                        .child(sync_field("Dropbox Path", Input::new(&self.dbx_path), muted_fg))
                        .child(
                            Button::new("dbx-toggle-manual")
                                .ghost()
                                .xsmall()
                                .label(if self.show_manual_tokens {
                                    "Hide manual tokens"
                                } else {
                                    "Advanced / manual tokens"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_manual_tokens = !this.show_manual_tokens;
                                    cx.notify();
                                })),
                        )
                        .when(self.show_manual_tokens, |col| {
                            col.child(sync_field(
                                "Access Token",
                                Input::new(&self.dbx_token).mask_toggle(),
                                muted_fg,
                            ))
                            .child(sync_field(
                                "Refresh Token",
                                Input::new(&self.dbx_refresh).mask_toggle(),
                                muted_fg,
                            ))
                        }),
                )
            })
            // Google Drive panel
            .when(current_kind == SyncBackendKind::GoogleDrive, |el| {
                let acc_text = if self.google_account.is_empty() {
                    "Connected to Google Drive".to_string()
                } else {
                    format!("Connected as {}", self.google_account)
                };
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .when(gd_connected, |col| {
                            col.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_3()
                                    .py_2()
                                    .rounded_md()
                                    .bg(hsla(0.41, 0.65, 0.45, 0.14))
                                    .border_1()
                                    .border_color(hsla(0.41, 0.65, 0.45, 0.35))
                                    .text_xs()
                                    .font_medium()
                                    .text_color(hsla(0.41, 0.72, 0.44, 1.0))
                                    .child(Icon::new(IconName::Check).size_3p5())
                                    .child(SharedString::from(acc_text)),
                            )
                        })
                        .child(sync_field(
                            "Google OAuth Client ID",
                            Input::new(&self.gd_client_id),
                            muted_fg,
                        ))
                        .child(sync_field(
                            "Client Secret (if Desktop OAuth requires it)",
                            Input::new(&self.gd_client_secret).mask_toggle(),
                            muted_fg,
                        ))
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("gd-oauth-btn")
                                        .primary()
                                        .small()
                                        .icon(IconName::ExternalLink)
                                        .label(if self.oauth_in_progress {
                                            "Waiting for browser..."
                                        } else if gd_connected {
                                            "Re-authorize Google"
                                        } else {
                                            "Sign in with Google"
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_google_oauth(window, cx);
                                        })),
                                )
                                .when(gd_connected, |row| {
                                    row.child(
                                        Button::new("gd-browse-btn")
                                            .outline()
                                            .small()
                                            .icon(IconName::FolderOpen)
                                            .label(if self.listing_files {
                                                "Loading..."
                                            } else {
                                                "Browse .kdbx"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.fetch_google_files(window, cx);
                                            })),
                                    )
                                }),
                        )
                        .when(!gd_file_rows.is_empty(), |col| {
                            col.child(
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
                                            .child("Found .kdbx files (click to select)"),
                                    )
                                    .children(gd_file_rows),
                            )
                        })
                        .child(sync_field("File Name", Input::new(&self.gd_file_name), muted_fg))
                        .child(sync_field("File ID (optional)", Input::new(&self.gd_file_id), muted_fg))
                        .child(
                            Button::new("gd-toggle-manual")
                                .ghost()
                                .xsmall()
                                .label(if self.show_manual_tokens {
                                    "Hide manual tokens"
                                } else {
                                    "Advanced / manual tokens"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_manual_tokens = !this.show_manual_tokens;
                                    cx.notify();
                                })),
                        )
                        .when(self.show_manual_tokens, |col| {
                            col.child(sync_field(
                                "Access Token",
                                Input::new(&self.gd_token).mask_toggle(),
                                muted_fg,
                            ))
                            .child(sync_field(
                                "Refresh Token",
                                Input::new(&self.gd_refresh).mask_toggle(),
                                muted_fg,
                            ))
                        }),
                )
            })
            // Local Folder panel
            .when(current_kind == SyncBackendKind::LocalFolder, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child("Syncs with a .kdbx in a Dropbox/iCloud/Syncthing/NAS folder using conflict-safe KDBX merging and automatic backups."),
                        )
                        .child(sync_field(
                            "Target .kdbx Path",
                            div()
                                .flex()
                                .gap_2()
                                .child(div().flex_1().child(Input::new(&self.local_path)))
                                .child(
                                    Button::new("sync-browse-local")
                                        .outline()
                                        .small()
                                        .label("Choose")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.choose_local_target(window, cx);
                                        })),
                                ),
                            muted_fg,
                        )),
                )
            })
            // WebDAV panel
            .when(current_kind == SyncBackendKind::WebDav, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child("Works with Nextcloud, ownCloud, Koofr, Box, pCloud, InfiniCLOUD, and Synology NAS."),
                        )
                        .child(sync_field("WebDAV File URL", Input::new(&self.webdav_url), muted_fg))
                        .child(sync_field("Username", Input::new(&self.webdav_user), muted_fg))
                        .child(sync_field(
                            "Password",
                            Input::new(&self.webdav_pass).mask_toggle(),
                            muted_fg,
                        )),
                )
            })
            // SFTP panel
            .when(current_kind == SyncBackendKind::Sftp, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2p5()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(div().flex_1().child(sync_field(
                                    "Host",
                                    Input::new(&self.sftp_host),
                                    muted_fg,
                                )))
                                .child(div().w(px(80.0)).child(sync_field(
                                    "Port",
                                    Input::new(&self.sftp_port),
                                    muted_fg,
                                ))),
                        )
                        .child(sync_field("Username", Input::new(&self.sftp_user), muted_fg))
                        .child(sync_field("Remote .kdbx Path", Input::new(&self.sftp_path), muted_fg))
                        .child(sync_field(
                            "Password (optional if using SSH key)",
                            Input::new(&self.sftp_pass).mask_toggle(),
                            muted_fg,
                        ))
                        .child(sync_field(
                            "Private Key Path (optional)",
                            Input::new(&self.sftp_key_path),
                            muted_fg,
                        ))
                        .child(sync_field(
                            "Key Passphrase (optional)",
                            Input::new(&self.sftp_passphrase).mask_toggle(),
                            muted_fg,
                        )),
                )
            })
            // Auto-sync checkbox
            .child(
                Checkbox::new("sync-auto-checkbox")
                    .label("Auto-sync on unlock and save")
                    .checked(self.auto_sync)
                    .on_change(cx.listener(|this, v, _, cx| {
                        this.auto_sync = *v;
                        cx.notify();
                    })),
            )
            // Error banner
            .when_some(self.last_error.clone(), |el, err| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(hsla(0.0, 0.78, 0.50, 0.14))
                        .border_1()
                        .border_color(hsla(0.0, 0.72, 0.50, 0.40))
                        .text_xs()
                        .text_color(hsla(0.0, 0.80, 0.56, 1.0))
                        .child(SharedString::from(err)),
                )
            })
            // Action buttons
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("sync-save-now")
                            .primary()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label(if self.syncing {
                                "Syncing..."
                            } else {
                                "Save & Sync"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.syncing {
                                    this.save_clicked(true, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("sync-save-only")
                            .outline()
                            .small()
                            .label("Save")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_clicked(false, cx);
                            })),
                    )
                    .when(self.configured, |el| {
                        el.child(
                            Button::new("sync-disconnect")
                                .ghost()
                                .small()
                                .icon(IconName::Unlink)
                                .label("Disconnect")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(SyncDrawerEvent::Disconnect);
                                })),
                        )
                    }),
            )
    }
}
