use std::path::PathBuf;
use std::time::Duration;

use crate::brand_icon::{HeroPadlockState, render_hero_padlock};
use crate::browser::BrowserServerStatus;
use crate::theme::{MONO_FONT_FAMILY, MONO_FONT_WEIGHT};
use crate::ui_helpers::strength_badge;
use crate::window_chrome::{self, TOP_BAR_HEIGHT};
use crate::workspace::CloseSettings;
use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    switch::Switch,
};
use gpui_kit::{
    Animation, AnimationExt as _, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, hsla,
    prelude::FluentBuilder as _, px,
};
use keepassz_auth::Availability;
use keepassz_core::browser::install::{self, default_proxy_path};
use keepassz_core::browser::{BrowserAssociation, ManifestStatus, SupportedBrowser};
use keepassz_core::{
    AppConfig, DROPBOX_REDIRECT_URI, DropboxBackend, GoogleDriveBackend, RemoteVaultFile,
    SyncBackendConfig, SyncBackendKind, SyncProfile, SyncState, TrayIconStyle, TrayIconTheme,
    default_dropbox_app_key, default_google_client_id, default_google_client_secret,
    estimate_strength, run_dropbox_oauth, run_google_oauth,
};
use keepassz_core::{DEFAULT_UI_ZOOM_PERCENT, UI_ZOOM_STEPS};
use secrecy::SecretString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Vault,
    Sync,
    Browser,
    Security,
    About,
}

pub enum SettingsEvent {
    Close,
    SetDarkMode(bool),
    /// UI zoom in percent (one of `UI_ZOOM_STEPS`).
    SetUiZoom(u32),
    SetCompactDensity(bool),
    SetCloseToTray(bool),
    SetTrayIconAppearance {
        style: TrayIconStyle,
        theme: TrayIconTheme,
    },
    SetSecurity {
        clipboard_clear_secs: u64,
        auto_lock_minutes: u64,
    },
    RenameVault(String),
    ChangeMasterPassword,
    SaveSync {
        sync_now: bool,
    },
    DisconnectSync,
    OAuthAppUpdated {
        dropbox_app_key: String,
        google_client_id: String,
        google_client_secret: String,
    },
    SetBrowserIntegration(bool),
    RemoveBrowserAssociation(String),
    SetQuickUnlock(bool),
    /// Probe system authentication again (e.g. after installing the polkit policy).
    RefreshOsAuth,
}

/// Dedicated full-window Settings screen (modeled after 1Password / Enpass settings).
pub struct SettingsView {
    focus_handle: FocusHandle,
    section: SettingsSection,
    dark_mode: bool,
    ui_zoom_percent: u32,
    compact_density: bool,
    close_to_tray: bool,
    tray_icon_style: TrayIconStyle,
    tray_icon_theme: TrayIconTheme,
    tray_available: bool,
    clipboard_clear_secs: u64,
    auto_lock_minutes: u64,

    // Sync state & fields
    sync_kind: SyncBackendKind,
    auto_sync: bool,
    sync_configured: bool,
    syncing: bool,
    oauth_in_progress: bool,
    listing_files: bool,
    show_dropbox_advanced: bool,
    show_google_manual: bool,
    last_state: SyncState,
    last_error: Option<String>,
    pending_profile: Option<SyncProfile>,
    dropbox_account: String,
    google_account: String,
    remote_files: Vec<RemoteVaultFile>,

    local_path: Entity<InputState>,
    webdav_url: Entity<InputState>,
    webdav_user: Entity<InputState>,
    webdav_pass: Entity<InputState>,
    sftp_host: Entity<InputState>,
    sftp_port: Entity<InputState>,
    sftp_user: Entity<InputState>,
    sftp_path: Entity<InputState>,
    sftp_pass: Entity<InputState>,
    sftp_key_path: Entity<InputState>,
    sftp_passphrase: Entity<InputState>,
    dbx_path: Entity<InputState>,
    dbx_token: Entity<InputState>,
    dbx_refresh: Entity<InputState>,
    dbx_app_key: Entity<InputState>,
    gd_file_name: Entity<InputState>,
    gd_file_id: Entity<InputState>,
    gd_token: Entity<InputState>,
    gd_refresh: Entity<InputState>,
    gd_client_id: Entity<InputState>,
    gd_client_secret: Entity<InputState>,

    // Vault settings
    vault_name: String,
    vault_path: PathBuf,
    has_keyfile: bool,
    vault_name_input: Entity<InputState>,
    rename_error: Option<String>,
    rename_saved: bool,
    current_pw_input: Entity<InputState>,
    new_pw_input: Entity<InputState>,
    confirm_pw_input: Entity<InputState>,
    changing_password: bool,
    password_error: Option<String>,
    password_saved: bool,
    pending_password_change: Option<(SecretString, SecretString)>,
    _input_subs: Vec<Subscription>,

    // Browser integration
    browser_enabled: bool,
    browser_status: BrowserServerStatus,
    quick_unlock: bool,
    /// `None` while being probed.
    auth_availability: Option<Availability>,
    browser_rows: Vec<(SupportedBrowser, ManifestStatus)>,
    browser_associations: Vec<BrowserAssociation>,
    browser_error: Option<String>,
    proxy_path: Option<PathBuf>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        initial_section: SettingsSection,
        existing_sync: Option<&SyncProfile>,
        app_config: &AppConfig,
        default_filename: &str,
        vault_name: &str,
        vault_path: PathBuf,
        has_keyfile: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sync_configured = existing_sync.is_some();
        let auto_sync = existing_sync.map(|p| p.auto_sync).unwrap_or(true);
        let last_state = existing_sync.map(|p| p.state.clone()).unwrap_or_default();
        let sync_kind = existing_sync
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

        if let Some(profile) = existing_sync {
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

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let vault_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Vault name")
                .default_value(vault_name.to_string())
        });
        let current_pw_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Current master password")
        });
        let new_pw_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("New master password")
        });
        let confirm_pw_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Re-enter new master password")
        });

        let sub_name = cx.subscribe_in(&vault_name_input, window, |this, _, ev, _, cx| match ev {
            InputEvent::Change => {
                this.rename_error = None;
                this.rename_saved = false;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                this.submit_rename(cx);
            }
            _ => {}
        });
        let sub_cur = cx.subscribe_in(&current_pw_input, window, |this, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.password_error = None;
                this.password_saved = false;
                cx.notify();
            }
        });
        let sub_new = cx.subscribe_in(&new_pw_input, window, |this, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.password_error = None;
                this.password_saved = false;
                cx.notify();
            }
        });
        let sub_confirm =
            cx.subscribe_in(&confirm_pw_input, window, |this, _, ev, _, cx| match ev {
                InputEvent::Change => {
                    this.password_error = None;
                    this.password_saved = false;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.submit_password_change(cx);
                }
                _ => {}
            });

        Self {
            focus_handle,
            section: initial_section,
            dark_mode: app_config.dark_mode,
            ui_zoom_percent: keepassz_core::normalize_ui_zoom_percent(app_config.ui_zoom_percent),
            compact_density: app_config.compact_density,
            close_to_tray: app_config.close_to_tray,
            tray_icon_style: app_config.tray_icon_style,
            tray_icon_theme: app_config.tray_icon_theme,
            tray_available: false,
            clipboard_clear_secs: app_config.clipboard_clear_secs,
            auto_lock_minutes: app_config.auto_lock_minutes,
            sync_kind,
            auto_sync,
            sync_configured,
            syncing: false,
            oauth_in_progress: false,
            listing_files: false,
            show_dropbox_advanced: false,
            show_google_manual: false,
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
                    .placeholder("Password (optional if using SSH key)")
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
                    .placeholder("Populated via Sign in with Dropbox")
                    .default_value(dbx_tok)
            }),
            dbx_refresh: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated via Sign in with Dropbox")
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
                    .placeholder("Populated via Sign in with Google")
                    .default_value(gd_tok)
            }),
            gd_refresh: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated via Sign in with Google")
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
            vault_name: vault_name.to_string(),
            vault_path,
            has_keyfile,
            vault_name_input,
            rename_error: None,
            rename_saved: false,
            current_pw_input,
            new_pw_input,
            confirm_pw_input,
            changing_password: false,
            password_error: None,
            password_saved: false,
            pending_password_change: None,
            _input_subs: vec![sub_name, sub_cur, sub_new, sub_confirm],
            browser_enabled: app_config.browser_integration,
            browser_status: BrowserServerStatus::Disabled,
            quick_unlock: app_config.quick_unlock,
            auth_availability: None,
            browser_rows: browser_manifest_rows(),
            browser_associations: Vec::new(),
            browser_error: None,
            proxy_path: default_proxy_path(),
        }
    }

    pub fn set_browser_status(&mut self, status: BrowserServerStatus, cx: &mut Context<Self>) {
        self.browser_status = status;
        // Starting the server (re)installs manifests for detected browsers.
        self.browser_rows = browser_manifest_rows();
        cx.notify();
    }

    pub fn set_tray_available(&mut self, available: bool, cx: &mut Context<Self>) {
        if self.tray_available != available {
            self.tray_available = available;
            cx.notify();
        }
    }

    pub fn set_browser_associations(
        &mut self,
        associations: Vec<BrowserAssociation>,
        cx: &mut Context<Self>,
    ) {
        self.browser_associations = associations;
        cx.notify();
    }

    fn set_up_browser(&mut self, browser: SupportedBrowser) -> bool {
        let Some(proxy) = self.proxy_path.clone() else {
            self.browser_error =
                Some("keepassz-proxy was not found next to the KeePassZ executable.".into());
            return false;
        };
        match install::install(browser, &proxy) {
            Ok(_) => true,
            Err(e) => {
                self.browser_error = Some(format!("Could not set up {}: {e}", browser.label()));
                false
            }
        }
    }

    pub fn set_auth_availability(
        &mut self,
        availability: Option<Availability>,
        cx: &mut Context<Self>,
    ) {
        self.auth_availability = availability;
        cx.notify();
    }

    pub fn set_rename_result(
        &mut self,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(name) => {
                self.vault_name = name.clone();
                self.vault_name_input
                    .update(cx, |s, cx| s.set_value(name, window, cx));
                self.rename_error = None;
                self.rename_saved = true;
            }
            Err(err) => {
                self.rename_error = Some(err);
                self.rename_saved = false;
            }
        }
        cx.notify();
    }

    pub fn take_pending_password_change(&mut self) -> Option<(SecretString, SecretString)> {
        self.pending_password_change.take()
    }

    pub fn finish_master_password_change(
        &mut self,
        result: Result<(), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.changing_password = false;
        match result {
            Ok(()) => {
                self.current_pw_input
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                self.new_pw_input
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                self.confirm_pw_input
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                self.password_error = None;
                self.password_saved = true;
            }
            Err(err) => {
                self.password_error = Some(err);
                self.password_saved = false;
            }
        }
        cx.notify();
    }

    fn submit_rename(&mut self, cx: &mut Context<Self>) {
        let trimmed = self.vault_name_input.read(cx).value().trim().to_string();
        if trimmed.is_empty() {
            self.rename_error = Some("Vault name cannot be empty.".into());
            self.rename_saved = false;
            cx.notify();
            return;
        }
        if trimmed == self.vault_name {
            return;
        }
        self.rename_error = None;
        cx.emit(SettingsEvent::RenameVault(trimmed));
    }

    fn submit_password_change(&mut self, cx: &mut Context<Self>) {
        if self.changing_password {
            return;
        }
        let current = self.current_pw_input.read(cx).value().to_string();
        let new_pw = self.new_pw_input.read(cx).value().to_string();
        let confirm = self.confirm_pw_input.read(cx).value().to_string();

        if current.is_empty() {
            self.password_error = Some("Enter your current master password.".into());
            self.password_saved = false;
            cx.notify();
            return;
        }
        if new_pw.is_empty() {
            self.password_error = Some("Enter a new master password.".into());
            self.password_saved = false;
            cx.notify();
            return;
        }
        if new_pw != confirm {
            self.password_error = Some("New passwords do not match.".into());
            self.password_saved = false;
            cx.notify();
            return;
        }
        if new_pw == current {
            self.password_error =
                Some("New master password must be different from the current password.".into());
            self.password_saved = false;
            cx.notify();
            return;
        }

        self.changing_password = true;
        self.password_error = None;
        self.password_saved = false;
        self.pending_password_change =
            Some((SecretString::from(current), SecretString::from(new_pw)));
        cx.emit(SettingsEvent::ChangeMasterPassword);
        cx.notify();
    }

    fn render_vault_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let bg = theme.background;
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;

        let card = || {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded_xl()
                .bg(secondary)
                .border_1()
                .border_color(border)
        };

        let name_val = self.vault_name_input.read(cx).value().trim().to_string();
        let can_rename = !name_val.is_empty() && name_val != self.vault_name;

        let current_val = self.current_pw_input.read(cx).value().to_string();
        let new_val = self.new_pw_input.read(cx).value().to_string();
        let confirm_val = self.confirm_pw_input.read(cx).value().to_string();
        let new_strength = (!new_val.is_empty()).then(|| estimate_strength(&new_val));
        let can_change_pw = !self.changing_password
            && !current_val.is_empty()
            && !new_val.is_empty()
            && !confirm_val.is_empty();

        let path_display = self.vault_path.display().to_string();
        let path_to_reveal = self.vault_path.clone();

        let rename_card = card()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(div().text_sm().font_medium().child("Vault Name"))
                            .when(self.rename_saved, |row| {
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(hsla(0.41, 0.72, 0.46, 1.0))
                                        .child(Icon::new(IconName::Check).size_3p5())
                                        .child("Saved"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("Shown in the sidebar and browser connection prompts."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.vault_name_input)),
                    )
                    .child(
                        Button::new("vault-rename-save")
                            .primary()
                            .small()
                            .label("Save")
                            .disabled(!can_rename)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_rename(cx);
                            })),
                    ),
            )
            .when_some(self.rename_error.clone(), |c, err| {
                c.child(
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
            });

        let location_card = card()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child("Vault Location"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("Your encrypted .kdbx database file on disk."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(bg)
                            .border_1()
                            .border_color(border)
                            .text_xs()
                            .font_family(MONO_FONT_FAMILY)
                            .font_weight(MONO_FONT_WEIGHT)
                            .text_color(fg)
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(SharedString::from(path_display)),
                    )
                    .child(
                        Button::new("vault-open-folder")
                            .outline()
                            .small()
                            .icon(IconName::FolderOpen)
                            .label("Open Folder")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                let target = std::fs::canonicalize(&path_to_reveal)
                                    .unwrap_or_else(|_| path_to_reveal.clone());
                                cx.reveal_path(&target);
                            })),
                    ),
            );

        let password_card = card()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child("Master Password"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("Re-encrypts this vault with a new password. A backup of the previous file is saved automatically."),
                    ),
            )
            .when(self.has_keyfile, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("Your current keyfile will remain attached to this vault."),
                )
            })
            .when(self.sync_configured, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("Sync is enabled — make sure other devices are synced first so remote changes aren't left under the old password."),
                )
            })
            .child(field_group(
                "Current Password",
                Input::new(&self.current_pw_input).mask_toggle(),
                muted_fg,
            ))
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
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(muted_fg)
                                    .child("New Password"),
                            )
                            .when_some(new_strength, |row, s| row.child(strength_badge(s))),
                    )
                    .child(Input::new(&self.new_pw_input).mask_toggle()),
            )
            .child(field_group(
                "Confirm New Password",
                Input::new(&self.confirm_pw_input).mask_toggle(),
                muted_fg,
            ))
            .when_some(self.password_error.clone(), |c, err| {
                c.child(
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
            .when(self.password_saved, |c| {
                c.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(hsla(0.41, 0.65, 0.45, 0.16))
                        .border_1()
                        .border_color(hsla(0.41, 0.65, 0.45, 0.36))
                        .text_xs()
                        .font_medium()
                        .text_color(hsla(0.41, 0.72, 0.46, 1.0))
                        .child(Icon::new(IconName::Check).size_3p5())
                        .child("Master password updated. Previous file backed up."),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .pt_1()
                    .child(
                        Button::new("vault-pw-save")
                            .primary()
                            .small()
                            .icon(IconName::KeyRound)
                            .label(if self.changing_password {
                                "Updating..."
                            } else {
                                "Change Master Password"
                            })
                            .disabled(!can_change_pw)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.submit_password_change(cx);
                            })),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().font_semibold().child("Vault"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("Manage your vault name, file location, and master password."),
                    ),
            )
            .child(rename_card)
            .child(location_card)
            .child(password_card)
    }

    /// Settings → Security: Quick Unlock / passkey verification through the OS.
    fn render_os_auth_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let border = theme.border;
        let muted_fg = theme.muted_foreground;
        let ok = hsla(0.40, 0.62, 0.45, 1.0);
        let warn = hsla(0.09, 0.85, 0.52, 1.0);

        let method = self
            .auth_availability
            .as_ref()
            .and_then(Availability::method);
        let label = method.map_or("System Authentication", |m| m.label());
        let (status_color, status): (Hsla, String) = match &self.auth_availability {
            None => (muted_fg, "Checking system authentication…".into()),
            Some(Availability::Available(m)) => (
                ok,
                format!(
                    "{} is ready. Websites that require passkey verification also ask for it.",
                    m.label()
                ),
            ),
            Some(Availability::Unavailable(reason)) => (warn, reason.clone()),
        };
        let enabled = self.quick_unlock;
        let available = method.is_some();

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_xl()
            .bg(secondary)
            .border_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .w(px(32.0))
                                    .h(px(32.0))
                                    .rounded_lg()
                                    .bg(hsla(0.42, 0.62, 0.45, 0.14))
                                    .text_color(hsla(0.42, 0.66, 0.48, 1.0))
                                    .child(
                                        Icon::new(if method.is_none_or(|m| m.is_biometric()) {
                                            IconName::FingerprintPattern
                                        } else {
                                            IconName::KeyRound
                                        })
                                        .size_4(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_medium()
                                            .child(SharedString::from(format!("Unlock with {label}"))),
                                    )
                                    .child(
                                        div().text_xs().text_color(muted_fg).child(
                                            "After you unlock with your master password, unlock again without typing it until KeePassZ quits. The password stays encrypted in memory and is never saved to disk.",
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        Switch::new("quick-unlock-enable")
                            .checked(enabled && available)
                            .disabled(!available)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.quick_unlock = *v;
                                cx.emit(SettingsEvent::SetQuickUnlock(*v));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .text_xs()
                            .text_color(status_color)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded_full()
                                    .bg(status_color),
                            )
                            .child(SharedString::from(status)),
                    )
                    .when(!available && self.auth_availability.is_some(), |row| {
                        row.child(
                            Button::new("os-auth-recheck")
                                .outline()
                                .small()
                                .label("Check Again")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.auth_availability = None;
                                    cx.emit(SettingsEvent::RefreshOsAuth);
                                    cx.notify();
                                })),
                        )
                    }),
            )
    }

    fn toggle_browser_integration(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.browser_enabled = enabled;
        self.browser_error = None;
        if !enabled {
            for (browser, status) in browser_manifest_rows() {
                if matches!(status, ManifestStatus::KeePassZ { .. })
                    && let Err(e) = install::uninstall(browser)
                {
                    self.browser_error = Some(format!("Could not remove {}: {e}", browser.label()));
                }
            }
        }
        self.browser_rows = browser_manifest_rows();
        cx.emit(SettingsEvent::SetBrowserIntegration(enabled));
        cx.notify();
    }

    fn render_browser_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let border = theme.border;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let ok = hsla(0.40, 0.62, 0.45, 1.0);
        let warn = hsla(0.09, 0.85, 0.52, 1.0);
        let err = hsla(0.0, 0.80, 0.58, 1.0);

        let card = || {
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .rounded_xl()
                .bg(secondary)
                .border_1()
                .border_color(border)
        };

        let (status_text, is_error) = self.browser_status.describe();
        let status_color = match (&self.browser_status, is_error) {
            (_, true) => err,
            (BrowserServerStatus::Listening(_), _) => ok,
            _ => muted_fg,
        };

        let enabled = self.browser_enabled;
        let integration =
            card()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(div().text_sm().font_medium().child("Browser integration"))
                                .child(div().text_xs().text_color(muted_fg).child(
                                    "Fill and save logins through the KeePassXC-Browser extension.",
                                )),
                        )
                        .child(Switch::new("browser-enable").checked(enabled).on_click(
                            cx.listener(|this, v: &bool, _, cx| {
                                this.toggle_browser_integration(*v, cx);
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(status_color)
                        .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(status_color))
                        .child(SharedString::from(status_text)),
                )
                .when(enabled, |c| {
                    c.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pt_1()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(
                            "1. Install “KeePassXC-Browser” from your browser’s extension store.",
                        )
                        .child("2. Open the extension and click Connect.")
                        .child("3. Approve the connection here in KeePassZ.")
                        .child("Passkeys: turn on “Enable Passkeys” in the extension’s settings."),
                )
                });

        let rows: Vec<_> = self
            .browser_rows
            .iter()
            .filter(|(b, st)| b.is_detected() || *st != ManifestStatus::NotInstalled)
            .map(|(browser, status)| {
                let browser = *browser;
                let (sub, sub_color, button) = match status {
                    ManifestStatus::KeePassZ { .. } => (
                        "Ready".to_string(),
                        ok,
                        Button::new(SharedString::from(format!("browser-rm-{}", browser.key())))
                            .small()
                            .outline()
                            .label("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.browser_error = None;
                                if let Err(e) = install::uninstall(browser) {
                                    this.browser_error =
                                        Some(format!("Could not remove {}: {e}", browser.label()));
                                }
                                this.browser_rows = browser_manifest_rows();
                                cx.notify();
                            })),
                    ),
                    ManifestStatus::Other { path } => (
                        if path.contains("keepassxc") {
                            "Currently connected to KeePassXC".to_string()
                        } else {
                            "Currently used by another app".to_string()
                        },
                        warn,
                        Button::new(SharedString::from(format!("browser-use-{}", browser.key())))
                            .small()
                            .primary()
                            .label("Use KeePassZ")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.browser_error = None;
                                this.set_up_browser(browser);
                                this.browser_rows = browser_manifest_rows();
                                cx.notify();
                            })),
                    ),
                    ManifestStatus::NotInstalled => (
                        "Not set up".to_string(),
                        muted_fg,
                        Button::new(SharedString::from(format!("browser-add-{}", browser.key())))
                            .small()
                            .primary()
                            .label("Set Up")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.browser_error = None;
                                this.set_up_browser(browser);
                                this.browser_rows = browser_manifest_rows();
                                cx.notify();
                            })),
                    ),
                };
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded_md()
                                    .bg(hsla(0.58, 0.70, 0.55, 0.14))
                                    .text_color(hsla(0.58, 0.75, 0.58, 1.0))
                                    .child(Icon::new(IconName::Globe).size_4()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(fg)
                                            .child(SharedString::from(browser.label())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(sub_color)
                                            .child(SharedString::from(sub)),
                                    ),
                            ),
                    )
                    .child(button)
            })
            .collect();
        let no_browsers = rows.is_empty();
        let browsers = card()
            .child(div().text_sm().font_medium().child("Browsers"))
            .when(no_browsers, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("No supported browsers found. Chrome, Chromium, Brave, Vivaldi, Edge, Firefox and LibreWolf are supported."),
                )
            })
            .children(rows)
            .when(self.proxy_path.is_none(), |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(warn)
                        .child("keepassz-proxy was not found next to the KeePassZ executable; browsers cannot reach KeePassZ."),
                )
            })
            .when_some(self.browser_error.clone(), |c, e| {
                c.child(div().text_xs().text_color(err).child(SharedString::from(e)))
            });

        let assoc_rows: Vec<_> = self
            .browser_associations
            .iter()
            .enumerate()
            .map(|(idx, a)| {
                let id = a.id.clone();
                let created = a
                    .created
                    .clone()
                    .map(|c| format!("Connected {c}"))
                    .unwrap_or_else(|| "Connected".to_string());
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .py_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded_md()
                                    .bg(hsla(0.42, 0.62, 0.45, 0.14))
                                    .text_color(hsla(0.42, 0.66, 0.48, 1.0))
                                    .child(Icon::new(IconName::Plug).size_4()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(fg)
                                            .truncate()
                                            .child(SharedString::from(a.id.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(SharedString::from(created)),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("browser-assoc-rm-{idx}")))
                            .small()
                            .ghost()
                            .icon(IconName::Unlink)
                            .label("Disconnect")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(SettingsEvent::RemoveBrowserAssociation(id.clone()));
                            })),
                    )
            })
            .collect();
        let no_assoc = assoc_rows.is_empty();
        let connections = card()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(div().text_sm().font_medium().child("Connected browsers"))
                    .child(div().text_xs().text_color(muted_fg).child(
                        "Stored in this vault, so they also work with KeePassXC on the same file.",
                    )),
            )
            .when(no_assoc, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("No browsers are connected to this vault yet."),
                )
            })
            .children(assoc_rows);

        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_lg().font_semibold().child("Browser"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .child("Autofill in Chrome, Firefox and other browsers using the KeePassXC-Browser extension."),
                    ),
            )
            .child(integration)
            .when(enabled, |c| c.child(browsers))
            .child(connections)
    }

    pub fn set_sync_status(
        &mut self,
        configured: bool,
        syncing: bool,
        state: Option<SyncState>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.sync_configured = configured;
        self.syncing = syncing;
        if let Some(st) = state {
            self.last_state = st;
        }
        self.last_error = error;
        cx.notify();
    }

    pub fn set_dark_mode_indicator(&mut self, dark: bool, cx: &mut Context<Self>) {
        self.dark_mode = dark;
        cx.notify();
    }

    pub fn set_ui_zoom_indicator(&mut self, percent: u32, cx: &mut Context<Self>) {
        self.ui_zoom_percent = percent;
        cx.notify();
    }

    fn step_ui_zoom(&mut self, zoom_in: bool, cx: &mut Context<Self>) {
        let next = keepassz_core::step_ui_zoom_percent(self.ui_zoom_percent, zoom_in);
        self.set_ui_zoom(next, cx);
    }

    fn set_ui_zoom(&mut self, percent: u32, cx: &mut Context<Self>) {
        if percent != self.ui_zoom_percent {
            self.ui_zoom_percent = percent;
            cx.emit(SettingsEvent::SetUiZoom(percent));
            cx.notify();
        }
    }

    pub fn take_profile(&mut self) -> Option<SyncProfile> {
        self.pending_profile.take()
    }

    fn emit_oauth_app_settings(&self, cx: &mut Context<Self>) {
        cx.emit(SettingsEvent::OAuthAppUpdated {
            dropbox_app_key: self.dbx_app_key.read(cx).value().trim().to_string(),
            google_client_id: self.gd_client_id.read(cx).value().trim().to_string(),
            google_client_secret: self.gd_client_secret.read(cx).value().trim().to_string(),
        });
    }

    fn start_dropbox_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.oauth_in_progress {
            return;
        }
        let app_key = {
            let v = self.dbx_app_key.read(cx).value().trim().to_string();
            if v.is_empty() {
                default_dropbox_app_key()
            } else {
                v
            }
        };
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
                    let backend =
                        DropboxBackend::new("/placeholder.kdbx", &token, &refresh, &app_key)?;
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

    fn choose_local_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let start_dir = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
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

    fn build_profile(&self, cx: &Context<Self>) -> Result<SyncProfile, String> {
        let backend = match self.sync_kind {
            SyncBackendKind::LocalFolder => {
                let p = self.local_path.read(cx).value().trim().to_string();
                if p.is_empty() {
                    return Err("Target .kdbx path is required.".into());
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
                    return Err("Click 'Sign in with Dropbox' first.".into());
                }
                let app_key = {
                    let v = self.dbx_app_key.read(cx).value().trim().to_string();
                    if v.is_empty() {
                        default_dropbox_app_key()
                    } else {
                        v
                    }
                };
                SyncBackendConfig::Dropbox {
                    remote_path,
                    access_token,
                    refresh_token,
                    app_key,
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
                    return Err("Click 'Sign in with Google' first.".into());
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

    fn save_sync_clicked(&mut self, sync_now: bool, cx: &mut Context<Self>) {
        self.emit_oauth_app_settings(cx);
        match self.build_profile(cx) {
            Ok(profile) => {
                self.last_error = None;
                self.pending_profile = Some(profile);
                cx.emit(SettingsEvent::SaveSync { sync_now });
            }
            Err(msg) => {
                self.last_error = Some(msg);
                cx.notify();
            }
        }
    }

    fn nav_item(
        &self,
        id: &str,
        section: SettingsSection,
        label: &str,
        icon: IconName,
        badge_bg: Hsla,
        badge_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.section == section;
        let sidebar_accent = cx.theme().sidebar_accent;
        let list_hover = cx.theme().list_hover;
        let fg = cx.theme().foreground;

        div()
            .id(SharedString::from(id.to_string()))
            .flex()
            .items_center()
            .gap_2p5()
            .px_2p5()
            .py_2()
            .rounded_lg()
            .cursor_pointer()
            .when(active, |el| el.bg(sidebar_accent))
            .when(!active, |el| el.hover(move |s| s.bg(list_hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.section = section;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded_md()
                    .bg(badge_bg)
                    .text_color(badge_fg)
                    .child(Icon::new(icon).size_4()),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(fg)
                    .child(SharedString::from(label.to_string())),
            )
    }
}

fn browser_manifest_rows() -> Vec<(SupportedBrowser, ManifestStatus)> {
    SupportedBrowser::ALL
        .iter()
        .map(|b| (*b, install::manifest_status(*b)))
        .collect()
}

fn field_group(label: &str, input: impl IntoElement, muted_fg: Hsla) -> impl IntoElement {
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

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let sidebar_bg = cx.theme().sidebar;
        let sidebar_border = cx.theme().sidebar_border;
        let border = cx.theme().border;
        let secondary = cx.theme().secondary;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let list_hover = cx.theme().list_hover;
        let is_dark = cx.theme().is_dark();
        let narrow = window.viewport_size().width < px(760.0);

        let nav_general = self.nav_item(
            "set-nav-general",
            SettingsSection::General,
            "General",
            IconName::Settings,
            hsla(0.92, 0.72, 0.56, 0.18),
            hsla(0.92, 0.78, 0.62, 1.0),
            cx,
        );
        let nav_vault = self.nav_item(
            "set-nav-vault",
            SettingsSection::Vault,
            "Vault",
            IconName::KeyRound,
            hsla(0.48, 0.65, 0.45, 0.18),
            hsla(0.48, 0.72, 0.48, 1.0),
            cx,
        );
        let vault_section = (self.section == SettingsSection::Vault)
            .then(|| self.render_vault_section(cx).into_any_element());
        let nav_sync = self.nav_item(
            "set-nav-sync",
            SettingsSection::Sync,
            "Sync",
            IconName::Cloud,
            hsla(0.58, 0.78, 0.54, 0.18),
            hsla(0.58, 0.82, 0.60, 1.0),
            cx,
        );
        let nav_browser = self.nav_item(
            "set-nav-browser",
            SettingsSection::Browser,
            "Browser",
            IconName::Puzzle,
            hsla(0.75, 0.60, 0.58, 0.18),
            hsla(0.75, 0.66, 0.66, 1.0),
            cx,
        );
        let browser_section = (self.section == SettingsSection::Browser)
            .then(|| self.render_browser_section(cx).into_any_element());
        let nav_security = self.nav_item(
            "set-nav-security",
            SettingsSection::Security,
            "Security",
            IconName::Lock,
            hsla(0.10, 0.82, 0.52, 0.18),
            hsla(0.10, 0.85, 0.56, 1.0),
            cx,
        );
        let nav_about = self.nav_item(
            "set-nav-about",
            SettingsSection::About,
            "About",
            IconName::Info,
            hsla(0.42, 0.65, 0.46, 0.18),
            hsla(0.42, 0.70, 0.50, 1.0),
            cx,
        );

        let current_kind = self.sync_kind;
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
            Button::new(SharedString::from(format!("set-sync-kind-{}", k.label())))
                .small()
                .when(active, |b| b.primary())
                .when(!active, |b| b.outline())
                .label(k.label())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sync_kind = k;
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
                        .id(SharedString::from(format!("set-dbx-file-{idx}")))
                        .flex()
                        .flex_col()
                        .px_3()
                        .py_2()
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
                                .text_sm()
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
                        .id(SharedString::from(format!("set-gd-file-{idx}")))
                        .flex()
                        .flex_col()
                        .px_3()
                        .py_2()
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
                                .text_sm()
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

        let os_auth_card = self.render_os_auth_card(cx);
        let clip_secs = self.clipboard_clear_secs;
        let clip_buttons: Vec<_> = [(15u64, "15s"), (30, "30s"), (60, "60s"), (0, "Never")]
            .into_iter()
            .map(|(val, label)| {
                Button::new(SharedString::from(format!("sec-clip-{val}")))
                    .small()
                    .when(clip_secs == val, |b| b.primary())
                    .when(clip_secs != val, |b| b.outline())
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.clipboard_clear_secs = val;
                        cx.emit(SettingsEvent::SetSecurity {
                            clipboard_clear_secs: this.clipboard_clear_secs,
                            auto_lock_minutes: this.auto_lock_minutes,
                        });
                        cx.notify();
                    }))
            })
            .collect();

        let lock_mins = self.auto_lock_minutes;
        let lock_buttons: Vec<_> = [
            (5u64, "5 min"),
            (15, "15 min"),
            (30, "30 min"),
            (60, "60 min"),
            (0, "Never"),
        ]
        .into_iter()
        .map(|(val, label)| {
            Button::new(SharedString::from(format!("sec-lock-{val}")))
                .small()
                .when(lock_mins == val, |b| b.primary())
                .when(lock_mins != val, |b| b.outline())
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.auto_lock_minutes = val;
                    cx.emit(SettingsEvent::SetSecurity {
                        clipboard_clear_secs: this.clipboard_clear_secs,
                        auto_lock_minutes: this.auto_lock_minutes,
                    });
                    cx.notify();
                }))
        })
        .collect();

        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .key_context("KeePassZSettings")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|_, _: &CloseSettings, _, cx| {
                cx.emit(SettingsEvent::Close);
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .text_color(fg)
            // Integrated top bar with Back to Vault + drag region + window controls reserve
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(TOP_BAR_HEIGHT))
                    .flex_shrink_0()
                    .when(!window_chrome::has_leading_controls(window, cx), |el| {
                        el.pl_4()
                    })
                    .when(!window_chrome::has_trailing_controls(window, cx), |el| {
                        el.pr_4()
                    })
                    .bg(sidebar_bg)
                    .rounded_tl(radii.top_left)
                    .rounded_tr(radii.top_right)
                    .border_b_1()
                    .border_color(sidebar_border)
                    .children(window_chrome::leading_controls_reserve(window, cx))
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("settings-back-btn")
                                .ghost()
                                .small()
                                .icon(IconName::ArrowLeft)
                                .label("Back to Vault")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(SettingsEvent::Close);
                                })),
                        ),
                    )
                    .child(window_chrome::with_window_drag(
                        div()
                            .flex()
                            .items_center()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .pl_3()
                            .child(div().text_base().font_semibold().child("Settings")),
                    ))
                    .children(window_chrome::trailing_controls_reserve(window, cx)),
            )
            // Body: left rail + right content (stacks neatly on narrow screens)
            .child(
                div()
                    .flex()
                    .when(narrow, |el| el.flex_col())
                    .when(!narrow, |el| el.flex_row())
                    .flex_1()
                    .min_h_0()
                    // Left category sidebar
                    .child(
                        div()
                            .flex()
                            .when(narrow, |el| {
                                el.flex_row()
                                    .flex_wrap()
                                    .w_full()
                                    .border_b_1()
                                    .border_color(sidebar_border)
                                    .p_2()
                                    .gap_1()
                            })
                            .when(!narrow, |el| {
                                el.flex_col()
                                    .w(px(230.0))
                                    .h_full()
                                    .border_r_1()
                                    .border_color(sidebar_border)
                                    .p_3()
                                    .gap_1()
                                    .rounded_bl(radii.bottom_left)
                            })
                            .bg(sidebar_bg)
                            .child(nav_general)
                            .child(nav_vault)
                            .child(nav_sync)
                            .child(nav_browser)
                            .child(nav_security)
                            .child(nav_about),
                    )
                    // Right settings pane
                    .child(
                        div()
                            .id("settings-content-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scrollbar()
                            .p_6()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w_full()
                                    .max_w(px(640.0))
                                    .gap_5()
                                    // GENERAL SECTION
                                    .when(self.section == SettingsSection::General, |col| {
                                        let is_dark = self.dark_mode;
                                        let is_compact = self.compact_density;
                                        let zoom_percent = self.ui_zoom_percent;
                                        let zoom_hint = if cfg!(target_os = "macos") {
                                            "Scale the whole interface. Shortcuts: ⌘+ / ⌘− / ⌘0"
                                        } else {
                                            "Scale the whole interface. Shortcuts: Ctrl+ / Ctrl− / Ctrl+0"
                                        };
                                        let close_to_tray = self.close_to_tray;
                                        let tray_icon_style = self.tray_icon_style;
                                        let tray_icon_theme = self.tray_icon_theme;
                                        let tray_available = self.tray_available;
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_lg().font_semibold().child("General"))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .child("Customize appearance, list density, and system tray behavior."),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .p_4()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(div().text_sm().font_medium().child("Theme"))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            Button::new("theme-light-btn")
                                                                .small()
                                                                .icon(IconName::Sun)
                                                                .when(!is_dark, |b| b.primary())
                                                                .when(is_dark, |b| b.outline())
                                                                .label("Light")
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.dark_mode = false;
                                                                    cx.emit(SettingsEvent::SetDarkMode(false));
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            Button::new("theme-dark-btn")
                                                                .small()
                                                                .icon(IconName::Moon)
                                                                .when(is_dark, |b| b.primary())
                                                                .when(!is_dark, |b| b.outline())
                                                                .label("Dark")
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.dark_mode = true;
                                                                    cx.emit(SettingsEvent::SetDarkMode(true));
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .p_4()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_0p5()
                                                        .child(div().text_sm().font_medium().child("Zoom"))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(muted_fg)
                                                                .child(zoom_hint),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            Button::new("zoom-out-btn")
                                                                .small()
                                                                .outline()
                                                                .icon(IconName::Minus)
                                                                .tooltip("Zoom Out")
                                                                .disabled(zoom_percent <= UI_ZOOM_STEPS[0])
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.step_ui_zoom(false, cx);
                                                                })),
                                                        )
                                                        .child(
                                                            div()
                                                                .w(px(56.0))
                                                                .text_center()
                                                                .text_sm()
                                                                .font_medium()
                                                                .child(format!("{zoom_percent}%")),
                                                        )
                                                        .child(
                                                            Button::new("zoom-in-btn")
                                                                .small()
                                                                .outline()
                                                                .icon(IconName::Plus)
                                                                .tooltip("Zoom In")
                                                                .disabled(
                                                                    zoom_percent >= UI_ZOOM_STEPS[UI_ZOOM_STEPS.len() - 1],
                                                                )
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.step_ui_zoom(true, cx);
                                                                })),
                                                        )
                                                        .child(
                                                            Button::new("zoom-reset-btn")
                                                                .small()
                                                                .ghost()
                                                                .label("Reset")
                                                                .disabled(zoom_percent == DEFAULT_UI_ZOOM_PERCENT)
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.set_ui_zoom(DEFAULT_UI_ZOOM_PERCENT, cx);
                                                                })),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .p_4()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(div().text_sm().font_medium().child("List Density"))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .gap_2()
                                                        .child(
                                                            Button::new("density-comfort")
                                                                .small()
                                                                .when(!is_compact, |b| b.primary())
                                                                .when(is_compact, |b| b.outline())
                                                                .label("Comfortable")
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.compact_density = false;
                                                                    cx.emit(SettingsEvent::SetCompactDensity(false));
                                                                    cx.notify();
                                                                })),
                                                        )
                                                        .child(
                                                            Button::new("density-compact")
                                                                .small()
                                                                .when(is_compact, |b| b.primary())
                                                                .when(!is_compact, |b| b.outline())
                                                                .label("Compact")
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.compact_density = true;
                                                                    cx.emit(SettingsEvent::SetCompactDensity(true));
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .p_4()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .justify_between()
                                                        .gap_4()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap_0p5()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .text_sm()
                                                                        .font_medium()
                                                                        .child("Keep running in system tray"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(muted_fg)
                                                                        .child(
                                                                            "Closing the window leaves KeePassZ in the system tray so browser integration and sync stay active. Turn off to quit when the window closes.",
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            Switch::new("close-to-tray-toggle")
                                                                .checked(close_to_tray)
                                                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                                                    this.close_to_tray = *v;
                                                                    cx.emit(SettingsEvent::SetCloseToTray(*v));
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                )
                                                .child(div().h(px(1.0)).w_full().bg(border))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_2p5()
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap_0p5()
                                                                .child(
                                                                    div()
                                                                        .text_sm()
                                                                        .font_medium()
                                                                        .child("Tray icon"),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .text_color(muted_fg)
                                                                        .child(
                                                                            "Choose color or monochrome. System automatically follows your OS light and dark theme.",
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .items_center()
                                                                .gap_4()
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap_1p5()
                                                                        .child(
                                                                            Button::new("tray-style-color")
                                                                                .small()
                                                                                .when(tray_icon_style == TrayIconStyle::Color, |b| b.primary())
                                                                                .when(tray_icon_style != TrayIconStyle::Color, |b| b.outline())
                                                                                .label("Color")
                                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                                    this.tray_icon_style = TrayIconStyle::Color;
                                                                                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                                                                                        style: this.tray_icon_style,
                                                                                        theme: this.tray_icon_theme,
                                                                                    });
                                                                                    cx.notify();
                                                                                })),
                                                                        )
                                                                        .child(
                                                                            Button::new("tray-style-mono")
                                                                                .small()
                                                                                .when(tray_icon_style == TrayIconStyle::Monochrome, |b| b.primary())
                                                                                .when(tray_icon_style != TrayIconStyle::Monochrome, |b| b.outline())
                                                                                .label("Monochrome")
                                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                                    this.tray_icon_style = TrayIconStyle::Monochrome;
                                                                                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                                                                                        style: this.tray_icon_style,
                                                                                        theme: this.tray_icon_theme,
                                                                                    });
                                                                                    cx.notify();
                                                                                })),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_center()
                                                                        .gap_1p5()
                                                                        .child(
                                                                            Button::new("tray-theme-system")
                                                                                .small()
                                                                                .when(tray_icon_theme == TrayIconTheme::System, |b| b.primary())
                                                                                .when(tray_icon_theme != TrayIconTheme::System, |b| b.outline())
                                                                                .label("System")
                                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                                    this.tray_icon_theme = TrayIconTheme::System;
                                                                                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                                                                                        style: this.tray_icon_style,
                                                                                        theme: this.tray_icon_theme,
                                                                                    });
                                                                                    cx.notify();
                                                                                })),
                                                                        )
                                                                        .child(
                                                                            Button::new("tray-theme-light")
                                                                                .small()
                                                                                .icon(IconName::Sun)
                                                                                .when(tray_icon_theme == TrayIconTheme::Light, |b| b.primary())
                                                                                .when(tray_icon_theme != TrayIconTheme::Light, |b| b.outline())
                                                                                .label("Light")
                                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                                    this.tray_icon_theme = TrayIconTheme::Light;
                                                                                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                                                                                        style: this.tray_icon_style,
                                                                                        theme: this.tray_icon_theme,
                                                                                    });
                                                                                    cx.notify();
                                                                                })),
                                                                        )
                                                                        .child(
                                                                            Button::new("tray-theme-dark")
                                                                                .small()
                                                                                .icon(IconName::Moon)
                                                                                .when(tray_icon_theme == TrayIconTheme::Dark, |b| b.primary())
                                                                                .when(tray_icon_theme != TrayIconTheme::Dark, |b| b.outline())
                                                                                .label("Dark")
                                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                                    this.tray_icon_theme = TrayIconTheme::Dark;
                                                                                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                                                                                        style: this.tray_icon_style,
                                                                                        theme: this.tray_icon_theme,
                                                                                    });
                                                                                    cx.notify();
                                                                                })),
                                                                        ),
                                                                ),
                                                        ),
                                                )
                                                .when(!tray_available, |card| {
                                                    card.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted_fg)
                                                            .child(
                                                                "No system tray was detected on this desktop. Closing the window will quit KeePassZ until a system tray is available.",
                                                            ),
                                                    )
                                                }),
                                        )
                                    })
                                    // SYNC SECTION
                                    .when(self.section == SettingsSection::Sync, |col| {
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
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_lg().font_semibold().child("Cloud & Protocol Sync"))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .child("Keep your KDBX vault automatically merged across PCs, KeePassium, and KeePassDX."),
                                                ),
                                        )
                                        .when(self.sync_configured || self.last_state.last_synced_at.is_some(), |c| {
                                            c.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .p_3p5()
                                                    .rounded_xl()
                                                    .bg(secondary)
                                                    .border_1()
                                                    .border_color(border)
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_0p5()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_semibold()
                                                                    .child(SharedString::from(summary)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(muted_fg)
                                                                    .child(SharedString::from(format!(
                                                                        "Last sync: {ts_text}"
                                                                    ))),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_2p5()
                                                            .py_1()
                                                            .rounded_full()
                                                            .bg(hsla(0.58, 0.78, 0.54, 0.16))
                                                            .text_xs()
                                                            .font_medium()
                                                            .text_color(hsla(0.58, 0.85, 0.62, 1.0))
                                                            .child(SharedString::from(self.sync_kind.label())),
                                                    ),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_4()
                                                .p_4()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_medium()
                                                                .text_color(muted_fg)
                                                                .child("Provider"),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_wrap()
                                                                .gap_1p5()
                                                                .children(provider_buttons),
                                                        ),
                                                )
                                                // Dropbox
                                                .when(current_kind == SyncBackendKind::Dropbox, |card| {
                                                    let acc_text = if self.dropbox_account.is_empty() {
                                                        "Connected to Dropbox".to_string()
                                                    } else {
                                                        format!("Connected as {}", self.dropbox_account)
                                                    };
                                                    card.when(dbx_connected, |c| {
                                                        c.child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_2()
                                                                .px_3()
                                                                .py_2()
                                                                .rounded_lg()
                                                                .bg(hsla(0.41, 0.65, 0.45, 0.16))
                                                                .border_1()
                                                                .border_color(hsla(0.41, 0.65, 0.45, 0.36))
                                                                .text_xs()
                                                                .font_medium()
                                                                .text_color(hsla(0.41, 0.72, 0.50, 1.0))
                                                                .child(Icon::new(IconName::Check).size_3p5())
                                                                .child(SharedString::from(acc_text)),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .gap_2()
                                                            .child(
                                                                Button::new("set-dbx-oauth")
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
                                                                    Button::new("set-dbx-browse")
                                                                        .outline()
                                                                        .small()
                                                                        .icon(IconName::FolderOpen)
                                                                        .label(if self.listing_files {
                                                                            "Loading..."
                                                                        } else {
                                                                            "Browse .kdbx Files"
                                                                        })
                                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                                            this.fetch_dropbox_files(window, cx);
                                                                        })),
                                                                )
                                                            }),
                                                    )
                                                    .when(!dbx_file_rows.is_empty(), |c| {
                                                        c.child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap_0p5()
                                                                .p_2()
                                                                .rounded_lg()
                                                                .bg(bg)
                                                                .border_1()
                                                                .border_color(border)
                                                                .child(
                                                                    div()
                                                                        .px_2()
                                                                        .pb_1()
                                                                        .text_xs()
                                                                        .font_medium()
                                                                        .text_color(muted_fg)
                                                                        .child("Select a .kdbx file from Dropbox"),
                                                                )
                                                                .children(dbx_file_rows),
                                                        )
                                                    })
                                                    .child(field_group(
                                                        "Dropbox File Path",
                                                        Input::new(&self.dbx_path),
                                                        muted_fg,
                                                    ))
                                                    .child(
                                                        div().flex().child(
                                                            Button::new("set-dbx-adv")
                                                                .ghost()
                                                                .xsmall()
                                                                .label(if self.show_dropbox_advanced {
                                                                    "Hide advanced OAuth settings"
                                                                } else {
                                                                    "Advanced (Custom App Key / Manual Tokens)"
                                                                })
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.show_dropbox_advanced = !this.show_dropbox_advanced;
                                                                    cx.notify();
                                                                })),
                                                        ),
                                                    )
                                                    .when(self.show_dropbox_advanced, |c| {
                                                        c.child(field_group(
                                                            "Dropbox App Key",
                                                            Input::new(&self.dbx_app_key),
                                                            muted_fg,
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(muted_fg)
                                                                .child(SharedString::from(format!(
                                                                    "Redirect URI: {DROPBOX_REDIRECT_URI}"
                                                                ))),
                                                        )
                                                        .child(field_group(
                                                            "Access Token",
                                                            Input::new(&self.dbx_token).mask_toggle(),
                                                            muted_fg,
                                                        ))
                                                        .child(field_group(
                                                            "Refresh Token",
                                                            Input::new(&self.dbx_refresh).mask_toggle(),
                                                            muted_fg,
                                                        ))
                                                    })
                                                })
                                                // Google Drive
                                                .when(current_kind == SyncBackendKind::GoogleDrive, |card| {
                                                    let acc_text = if self.google_account.is_empty() {
                                                        "Connected to Google Drive".to_string()
                                                    } else {
                                                        format!("Connected as {}", self.google_account)
                                                    };
                                                    card.when(gd_connected, |c| {
                                                        c.child(
                                                            div()
                                                                .flex()
                                                                .items_center()
                                                                .gap_2()
                                                                .px_3()
                                                                .py_2()
                                                                .rounded_lg()
                                                                .bg(hsla(0.41, 0.65, 0.45, 0.16))
                                                                .text_xs()
                                                                .font_medium()
                                                                .text_color(hsla(0.41, 0.72, 0.50, 1.0))
                                                                .child(Icon::new(IconName::Check).size_3p5())
                                                                .child(SharedString::from(acc_text)),
                                                        )
                                                    })
                                                    .child(field_group(
                                                        "Google OAuth Client ID",
                                                        Input::new(&self.gd_client_id),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "Client Secret (if required)",
                                                        Input::new(&self.gd_client_secret).mask_toggle(),
                                                        muted_fg,
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_wrap()
                                                            .gap_2()
                                                            .child(
                                                                Button::new("set-gd-oauth")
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
                                                                    Button::new("set-gd-browse")
                                                                        .outline()
                                                                        .small()
                                                                        .icon(IconName::FolderOpen)
                                                                        .label(if self.listing_files {
                                                                            "Loading..."
                                                                        } else {
                                                                            "Browse .kdbx Files"
                                                                        })
                                                                        .on_click(cx.listener(|this, _, window, cx| {
                                                                            this.fetch_google_files(window, cx);
                                                                        })),
                                                                )
                                                            }),
                                                    )
                                                    .when(!gd_file_rows.is_empty(), |c| {
                                                        c.child(
                                                            div()
                                                                .flex()
                                                                .flex_col()
                                                                .gap_0p5()
                                                                .p_2()
                                                                .rounded_lg()
                                                                .bg(bg)
                                                                .border_1()
                                                                .border_color(border)
                                                                .children(gd_file_rows),
                                                        )
                                                    })
                                                    .child(field_group(
                                                        "File Name",
                                                        Input::new(&self.gd_file_name),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "File ID (optional)",
                                                        Input::new(&self.gd_file_id),
                                                        muted_fg,
                                                    ))
                                                    .child(
                                                        Button::new("set-gd-adv")
                                                            .ghost()
                                                            .xsmall()
                                                            .label(if self.show_google_manual {
                                                                "Hide manual tokens"
                                                            } else {
                                                                "Manual tokens"
                                                            })
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.show_google_manual = !this.show_google_manual;
                                                                cx.notify();
                                                            })),
                                                    )
                                                    .when(self.show_google_manual, |c| {
                                                        c.child(field_group(
                                                            "Access Token",
                                                            Input::new(&self.gd_token).mask_toggle(),
                                                            muted_fg,
                                                        ))
                                                        .child(field_group(
                                                            "Refresh Token",
                                                            Input::new(&self.gd_refresh).mask_toggle(),
                                                            muted_fg,
                                                        ))
                                                    })
                                                })
                                                // WebDAV
                                                .when(current_kind == SyncBackendKind::WebDav, |card| {
                                                    card.child(field_group(
                                                        "WebDAV File URL",
                                                        Input::new(&self.webdav_url),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "Username",
                                                        Input::new(&self.webdav_user),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "Password",
                                                        Input::new(&self.webdav_pass).mask_toggle(),
                                                        muted_fg,
                                                    ))
                                                })
                                                // SFTP
                                                .when(current_kind == SyncBackendKind::Sftp, |card| {
                                                    card.child(
                                                        div()
                                                            .flex()
                                                            .gap_2()
                                                            .child(div().flex_1().child(field_group(
                                                                "Host",
                                                                Input::new(&self.sftp_host),
                                                                muted_fg,
                                                            )))
                                                            .child(div().w(px(90.0)).child(field_group(
                                                                "Port",
                                                                Input::new(&self.sftp_port),
                                                                muted_fg,
                                                            ))),
                                                    )
                                                    .child(field_group(
                                                        "Username",
                                                        Input::new(&self.sftp_user),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "Remote .kdbx Path",
                                                        Input::new(&self.sftp_path),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "Password (optional with SSH key)",
                                                        Input::new(&self.sftp_pass).mask_toggle(),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "Private Key Path (optional)",
                                                        Input::new(&self.sftp_key_path),
                                                        muted_fg,
                                                    ))
                                                    .child(field_group(
                                                        "Key Passphrase (optional)",
                                                        Input::new(&self.sftp_passphrase).mask_toggle(),
                                                        muted_fg,
                                                    ))
                                                })
                                                // Local Folder
                                                .when(current_kind == SyncBackendKind::LocalFolder, |card| {
                                                    card.child(field_group(
                                                        "Target .kdbx Path (Dropbox/iCloud/Syncthing/NAS folder)",
                                                        div()
                                                            .flex()
                                                            .gap_2()
                                                            .child(div().flex_1().child(Input::new(&self.local_path)))
                                                            .child(
                                                                Button::new("set-local-choose")
                                                                    .outline()
                                                                    .small()
                                                                    .label("Choose")
                                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                                        this.choose_local_target(window, cx);
                                                                    })),
                                                            ),
                                                        muted_fg,
                                                    ))
                                                })
                                                .child(
                                                    Checkbox::new("set-auto-sync")
                                                        .label("Automatically sync in the background (on unlock, on focus, every few minutes, and after saving)")
                                                        .checked(self.auto_sync)
                                                        .on_change(cx.listener(|this, v, _, cx| {
                                                            this.auto_sync = *v;
                                                            cx.notify();
                                                        })),
                                                )
                                                .when_some(self.last_error.clone(), |c, err| {
                                                    c.child(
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
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_wrap()
                                                        .items_center()
                                                        .gap_2()
                                                        .pt_1()
                                                        .child(
                                                            Button::new("set-sync-save-now")
                                                                .primary()
                                                                .small()
                                                                .icon(IconName::RefreshCw)
                                                                .label(if self.syncing {
                                                                    "Syncing..."
                                                                } else {
                                                                    "Save & Sync Now"
                                                                })
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    if !this.syncing {
                                                                        this.save_sync_clicked(true, cx);
                                                                    }
                                                                })),
                                                        )
                                                        .child(
                                                            Button::new("set-sync-save")
                                                                .outline()
                                                                .small()
                                                                .label("Save")
                                                                .on_click(cx.listener(|this, _, _, cx| {
                                                                    this.save_sync_clicked(false, cx);
                                                                })),
                                                        )
                                                        .when(self.sync_configured, |row| {
                                                            row.child(
                                                                Button::new("set-sync-disconnect")
                                                                    .ghost()
                                                                    .small()
                                                                    .icon(IconName::Unlink)
                                                                    .label("Disconnect")
                                                                    .on_click(cx.listener(|_, _, _, cx| {
                                                                        cx.emit(SettingsEvent::DisconnectSync);
                                                                    })),
                                                            )
                                                        }),
                                                ),
                                        )
                                    })
                                    // SECURITY SECTION
                                    .when(self.section == SettingsSection::Security, |col| {
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_1()
                                                .child(div().text_lg().font_semibold().child("Security"))
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .child("Protect sensitive secrets in memory and on your clipboard."),
                                                ),
                                        )
                                        .child(os_auth_card)
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .p_4()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(div().text_sm().font_medium().child("Clear Copied Passwords After"))
                                                .child(div().flex().flex_wrap().gap_2().children(clip_buttons)),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .gap_3()
                                                .p_4()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(div().text_sm().font_medium().child("Auto-Lock Vault After Inactivity"))
                                                .child(div().flex().flex_wrap().gap_2().children(lock_buttons)),
                                        )
                                    })
                                    // ABOUT SECTION
                                    .children(vault_section)
                                    .children(browser_section)
                                    .when(self.section == SettingsSection::About, |col| {
                                        col.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_3()
                                                .p_5()
                                                .rounded_xl()
                                                .bg(secondary)
                                                .border_1()
                                                .border_color(border)
                                                .child(render_hero_padlock(
                                                    44.0,
                                                    false,
                                                    secondary,
                                                    is_dark,
                                                    HeroPadlockState::Static,
                                                ))
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_col()
                                                        .child(div().text_lg().font_semibold().child("KeePassZ"))
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(muted_fg)
                                                                .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
                                                        ),
                                                ),
                                        )
                                    }),
                            ),
                    ),
            )
            .with_animation(
                "settings-screen-enter",
                Animation::new(Duration::from_millis(160))
                    .with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |el, delta| el.opacity(delta).top(px(8.0 * (1.0 - delta))),
            )
    }
}
