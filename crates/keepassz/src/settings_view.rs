use std::path::PathBuf;
use std::time::Duration;

use crate::brand_icon::{HeroPadlockState, render_hero_padlock};
use crate::browser::BrowserServerStatus;
use crate::theme::{MONO_FONT_FAMILY, MONO_FONT_WEIGHT, detail_label_color, tabular_font_features};
use crate::ui_helpers::{
    grouped_card, grouped_divider, segmented_option, segmented_track, setting_row,
    settings_group_label, strength_indicator,
};
use crate::window_chrome::{self, TOP_BAR_HEIGHT};
use crate::workspace::CloseSettings;
use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    switch::Switch,
};
use gpui_kit::{
    Animation, AnimationExt as _, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, hsla,
    prelude::FluentBuilder as _, px,
};
use keepassz_auth::Availability;
use keepassz_core::browser::install::{self, default_proxy_path};
use keepassz_core::browser::{BrowserAssociation, BrowserSlotState, ManifestStatus};
use keepassz_core::{
    AppConfig, DROPBOX_REDIRECT_URI, DetectedSyncFolder, DropboxBackend, GoogleDriveBackend,
    ONEDRIVE_REDIRECT_URI, OneDriveBackend, RemoteVaultFile, SYNC_GUIDE_URL, SyncBackendConfig,
    SyncBackendKind, SyncProfile, SyncState, TrayIconStyle, TrayIconTheme, default_dropbox_app_key,
    default_google_client_id, default_google_client_secret, default_onedrive_client_id,
    estimate_strength, open_in_browser, run_dropbox_oauth, run_google_oauth, run_onedrive_oauth,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncViewMode {
    Overview,
    Setup,
    Connected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyncSetupIntent {
    LinkExisting,
    UploadNew,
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
    TriggerSyncNow,
    DisconnectSync,
    OAuthAppUpdated {
        dropbox_app_key: String,
        google_client_id: String,
        google_client_secret: String,
        onedrive_client_id: String,
    },
    SetBrowserIntegration(bool),
    SetBrowserAutoRestore(bool),
    SetBrowserSlotEnabled {
        slot_id: &'static str,
        enabled: bool,
    },
    ClaimAllConflictSlots,
    RefreshBrowserSlots,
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
    sync_mode: SyncViewMode,
    sync_intent: SyncSetupIntent,
    sync_kind: SyncBackendKind,
    auto_sync: bool,
    sync_configured: bool,
    syncing: bool,
    oauth_in_progress: bool,
    listing_files: bool,
    show_cloud_options_anyway: bool,
    show_dropbox_advanced: bool,
    show_google_advanced: bool,
    show_onedrive_advanced: bool,
    show_manual_tokens: bool,
    detected_sync_folder: Option<DetectedSyncFolder>,
    default_filename: String,
    last_state: SyncState,
    last_error: Option<String>,
    pending_profile: Option<SyncProfile>,
    dropbox_account: String,
    google_account: String,
    onedrive_account: String,
    remote_files: Vec<RemoteVaultFile>,

    webdav_url: Entity<InputState>,
    webdav_user: Entity<InputState>,
    webdav_pass: Entity<InputState>,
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
    od_path: Entity<InputState>,
    od_item_id: Entity<InputState>,
    od_token: Entity<InputState>,
    od_refresh: Entity<InputState>,
    od_client_id: Entity<InputState>,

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
    show_password_form: bool,
    password_error: Option<String>,
    password_saved: bool,
    pending_password_change: Option<(SecretString, SecretString)>,
    _input_subs: Vec<Subscription>,

    // Browser integration
    browser_enabled: bool,
    browser_auto_restore: bool,
    browser_status: BrowserServerStatus,
    quick_unlock: bool,
    /// `None` while being probed.
    auth_availability: Option<Availability>,
    browser_slots: Vec<BrowserSlotState>,
    browser_associations: Vec<BrowserAssociation>,
    browser_notice: Option<String>,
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
    pub fn new(
        initial_section: SettingsSection,
        existing_sync: Option<&SyncProfile>,
        detected_sync_folder: Option<DetectedSyncFolder>,
        app_config: &AppConfig,
        default_filename: &str,
        vault_name: &str,
        vault_path: PathBuf,
        has_keyfile: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let sync_configured = existing_sync.is_some();
        let sync_mode = if sync_configured {
            SyncViewMode::Connected
        } else {
            SyncViewMode::Overview
        };
        let auto_sync = existing_sync.map(|p| p.auto_sync).unwrap_or(true);
        let last_state = existing_sync.map(|p| p.state.clone()).unwrap_or_default();
        let sync_kind = existing_sync
            .map(|p| p.backend.kind())
            .unwrap_or(SyncBackendKind::Dropbox);

        let mut wd_url = String::new();
        let mut wd_user = String::new();
        let mut wd_pass = String::new();
        let mut dbx_path = format!("/KeePassZ/{default_filename}");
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

        let mut od_path = format!("/KeePassZ/{default_filename}");
        let mut od_id = String::new();
        let mut od_tok = String::new();
        let mut od_ref = String::new();
        let mut od_cid = if !app_config.oauth_onedrive_client_id.is_empty() {
            app_config.oauth_onedrive_client_id.clone()
        } else {
            default_onedrive_client_id()
        };
        let mut od_acc = String::new();

        if let Some(profile) = existing_sync {
            match &profile.backend {
                SyncBackendConfig::WebDav {
                    url,
                    username,
                    password,
                } => {
                    wd_url = url.clone();
                    wd_user = username.clone();
                    wd_pass = password.clone();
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
                SyncBackendConfig::OneDrive {
                    remote_path,
                    item_id,
                    access_token,
                    refresh_token,
                    client_id,
                    account_label,
                } => {
                    od_path = remote_path.clone();
                    od_id = item_id.clone();
                    od_tok = access_token.clone();
                    od_ref = refresh_token.clone();
                    if !client_id.is_empty() {
                        od_cid = client_id.clone();
                    }
                    od_acc = account_label.clone();
                }
            }
        }
        let show_google_advanced = gd_cid.is_empty();
        let show_onedrive_advanced = od_cid.is_empty();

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
            sync_mode,
            sync_intent: SyncSetupIntent::LinkExisting,
            sync_kind,
            auto_sync,
            sync_configured,
            syncing: false,
            oauth_in_progress: false,
            listing_files: false,
            show_cloud_options_anyway: false,
            show_dropbox_advanced: false,
            show_google_advanced,
            show_onedrive_advanced,
            show_manual_tokens: false,
            detected_sync_folder,
            default_filename: default_filename.to_string(),
            last_state,
            last_error: None,
            pending_profile: None,
            dropbox_account: dbx_acc,
            google_account: gd_acc,
            onedrive_account: od_acc,
            remote_files: Vec::new(),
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
            dbx_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("/KeePassZ/Personal.kdbx")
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
            od_path: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("/KeePassZ/Personal.kdbx")
                    .default_value(od_path)
            }),
            od_item_id: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Populated when selecting an existing file")
                    .default_value(od_id)
            }),
            od_token: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated via Sign in with Microsoft")
                    .default_value(od_tok)
            }),
            od_refresh: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Populated via Sign in with Microsoft")
                    .default_value(od_ref)
            }),
            od_client_id: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Microsoft Entra ID Application (Client) ID")
                    .default_value(od_cid)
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
            show_password_form: false,
            password_error: None,
            password_saved: false,
            pending_password_change: None,
            _input_subs: vec![sub_name, sub_cur, sub_new, sub_confirm],
            browser_enabled: app_config.browser_integration,
            browser_auto_restore: app_config.browser_auto_restore,
            browser_status: BrowserServerStatus::Disabled,
            quick_unlock: app_config.quick_unlock,
            auth_availability: None,
            browser_slots: install::browser_slot_states(),
            browser_associations: Vec::new(),
            browser_notice: None,
            browser_error: None,
            proxy_path: default_proxy_path(),
        }
    }

    pub fn set_browser_state(
        &mut self,
        status: BrowserServerStatus,
        slots: Vec<BrowserSlotState>,
        notice: Option<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.browser_status = status;
        self.browser_slots = slots;
        self.browser_notice = notice;
        self.browser_error = error;
        self.proxy_path = default_proxy_path();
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
                self.show_password_form = false;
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
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;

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
        let show_pw_form = self.show_password_form || self.password_error.is_some();

        let path_display = self.vault_path.display().to_string();
        let path_to_reveal = self.vault_path.clone();

        let details_card = grouped_card(secondary, border)
            // Row 1: Vault Name
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_4()
                    .py_3p5()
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
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_medium()
                                                    .text_color(fg)
                                                    .child("Vault Name"),
                                            )
                                            .when(self.rename_saved, |row| {
                                                row.child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(hsla(0.41, 0.72, 0.46, 1.0))
                                                        .child(Icon::new(IconName::Check).size_3())
                                                        .child("Saved"),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child("Shown in the sidebar and browser prompts."),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .w(px(210.0))
                                            .child(Input::new(&self.vault_name_input)),
                                    )
                                    .when(can_rename, |row| {
                                        row.child(
                                            Button::new("vault-rename-save")
                                                .primary()
                                                .small()
                                                .label("Save")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.submit_rename(cx);
                                                })),
                                        )
                                    }),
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
                    }),
            )
            .child(grouped_divider(border))
            // Row 2: Vault File Location
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .px_4()
                    .py_3p5()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("Database File"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(MONO_FONT_FAMILY)
                                    .font_weight(MONO_FONT_WEIGHT)
                                    .text_color(muted_fg)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(path_display)),
                            ),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Button::new("vault-open-folder")
                                .outline()
                                .small()
                                .icon(IconName::FolderOpen)
                                .label("Reveal File")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let target = std::fs::canonicalize(&path_to_reveal)
                                        .unwrap_or_else(|_| path_to_reveal.clone());
                                    cx.reveal_path(&target);
                                })),
                        ),
                    ),
            );

        let password_card = grouped_card(secondary, border)
            .child(setting_row(
                "Master Password",
                Some(SharedString::from(
                    "Re-encrypt this vault with a new password. A backup of the previous file is saved automatically.",
                )),
                Button::new("vault-pw-toggle")
                    .outline()
                    .small()
                    .label(if show_pw_form { "Cancel" } else { "Change…" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_password_form = !this.show_password_form;
                        this.password_error = None;
                        cx.notify();
                    })),
                fg,
                muted_fg,
            ))
            .when(self.password_saved && !show_pw_form, |c| {
                c.child(grouped_divider(border)).child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_4()
                        .py_2p5()
                        .text_xs()
                        .font_medium()
                        .text_color(hsla(0.41, 0.72, 0.46, 1.0))
                        .child(Icon::new(IconName::Check).size_3p5())
                        .child("Master password updated. Previous file backed up."),
                )
            })
            .when(show_pw_form, |c| {
                c.child(grouped_divider(border)).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .px_4()
                        .py_3p5()
                        .when(self.has_keyfile, |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child("Your current keyfile will remain attached to this vault."),
                            )
                        })
                        .when(self.sync_configured, |el| {
                            el.child(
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
                                        .when_some(new_strength, |row, s| {
                                            row.child(strength_indicator(s, muted_fg))
                                        }),
                                )
                                .child(Input::new(&self.new_pw_input).mask_toggle()),
                        )
                        .child(field_group(
                            "Confirm New Password",
                            Input::new(&self.confirm_pw_input).mask_toggle(),
                            muted_fg,
                        ))
                        .when_some(self.password_error.clone(), |el, err| {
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_end()
                                .pt_1()
                                .child(
                                    Button::new("vault-pw-save")
                                        .primary()
                                        .small()
                                        .icon(IconName::KeyRound)
                                        .label(if self.changing_password {
                                            "Updating..."
                                        } else {
                                            "Update Master Password"
                                        })
                                        .disabled(!can_change_pw)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.submit_password_change(cx);
                                        })),
                                ),
                        ),
                )
            });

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
                            .child("Manage your vault name, database file, and master password."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(settings_group_label("Vault Details", muted_fg))
                    .child(details_card),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(settings_group_label("Encryption", muted_fg))
                    .child(password_card),
            )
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
        cx.emit(SettingsEvent::SetBrowserIntegration(enabled));
        cx.notify();
    }

    fn toggle_browser_auto_restore(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.browser_auto_restore = enabled;
        cx.emit(SettingsEvent::SetBrowserAutoRestore(enabled));
        cx.notify();
    }

    fn render_browser_slot_row(
        &self,
        state: &BrowserSlotState,
        fg: Hsla,
        muted_fg: Hsla,
        ok: Hsla,
        warn: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let slot_id = state.slot.id;
        let label = state.display_label();

        let (badge_bg, badge_fg, status_text, status_color) = match &state.status {
            ManifestStatus::KeePassZ { .. } => (
                hsla(0.42, 0.62, 0.45, 0.14),
                ok,
                "Using KeePassZ".to_string(),
                ok,
            ),
            ManifestStatus::Other { .. } if state.is_keepassxc() => (
                hsla(0.09, 0.85, 0.52, 0.14),
                warn,
                "Set to KeePassXC Desktop app".to_string(),
                warn,
            ),
            ManifestStatus::Other { .. } => (
                hsla(0.09, 0.85, 0.52, 0.14),
                warn,
                "Set to another app".to_string(),
                warn,
            ),
            ManifestStatus::NotInstalled => (
                hsla(0.58, 0.18, 0.50, 0.12),
                muted_fg,
                "Off".to_string(),
                muted_fg,
            ),
        };

        let control = match &state.status {
            ManifestStatus::Other { .. } => {
                Button::new(SharedString::from(format!("browser-use-{slot_id}")))
                    .small()
                    .primary()
                    .label("Use KeePassZ")
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(SettingsEvent::SetBrowserSlotEnabled {
                            slot_id,
                            enabled: true,
                        });
                    }))
                    .into_any_element()
            }
            ManifestStatus::KeePassZ { .. } | ManifestStatus::NotInstalled => {
                let checked = state.is_keepassz();
                Switch::new(SharedString::from(format!("browser-slot-{slot_id}")))
                    .checked(checked)
                    .on_click(cx.listener(move |_, v: &bool, _, cx| {
                        cx.emit(SettingsEvent::SetBrowserSlotEnabled {
                            slot_id,
                            enabled: *v,
                        });
                    }))
                    .into_any_element()
            }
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
                    .flex_1()
                    .gap_3()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded_md()
                            .bg(badge_bg)
                            .text_color(badge_fg)
                            .child(Icon::new(IconName::Globe).size_4()),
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
                                    .child(SharedString::from(label)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(status_color)
                                    .child(SharedString::from(status_text)),
                            ),
                    ),
            )
            .child(div().flex_shrink_0().child(control))
    }

    fn render_browser_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let border = theme.border;
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let ok = hsla(0.42, 0.62, 0.44, 1.0);
        let warn = hsla(0.09, 0.85, 0.50, 1.0);
        let err = hsla(0.0, 0.80, 0.58, 1.0);
        let info = hsla(0.56, 0.72, 0.52, 1.0);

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

        let enabled = self.browser_enabled;
        let primary_slots: Vec<&BrowserSlotState> = self
            .browser_slots
            .iter()
            .filter(|s| s.is_detected() || s.is_keepassz())
            .collect();

        let active_names: Vec<String> = primary_slots
            .iter()
            .filter(|s| s.is_keepassz())
            .map(|s| s.display_label())
            .collect();
        let conflict_slots: Vec<&BrowserSlotState> = primary_slots
            .iter()
            .copied()
            .filter(|s| s.is_other())
            .collect();
        let conflict_names: Vec<String> =
            conflict_slots.iter().map(|s| s.display_label()).collect();
        let keepassxc_present = self
            .browser_slots
            .iter()
            .any(|s| s.is_keepassxc() || s.has_backup);

        // Honest overall status combining IPC server, proxy binary, and real browser routing.
        let (summary_text, summary_color, summary_bg, summary_border) = if !enabled {
            (
                "Off — KeePassZ is not accepting browser extension connections.".to_string(),
                muted_fg,
                hsla(0.0, 0.0, 0.5, 0.06),
                border,
            )
        } else if let BrowserServerStatus::Error(e) = &self.browser_status {
            (
                format!("Connection server error — {e}"),
                err,
                hsla(0.0, 0.80, 0.58, 0.10),
                hsla(0.0, 0.80, 0.58, 0.30),
            )
        } else if self.proxy_path.is_none() {
            (
                "keepassz-proxy was not found next to KeePassZ — browsers cannot connect."
                    .to_string(),
                err,
                hsla(0.0, 0.80, 0.58, 0.10),
                hsla(0.0, 0.80, 0.58, 0.30),
            )
        } else if active_names.is_empty() && !conflict_names.is_empty() {
            let names = join_names(&conflict_names);
            (
                format!("Action needed — {names} currently set to KeePassXC Desktop app."),
                warn,
                hsla(0.09, 0.85, 0.52, 0.10),
                hsla(0.09, 0.85, 0.52, 0.32),
            )
        } else if !active_names.is_empty() && !conflict_names.is_empty() {
            let active = join_names(&active_names);
            let conflicts = join_names(&conflict_names);
            (
                format!("Active in {active} · {conflicts} still set to KeePassXC Desktop app."),
                warn,
                hsla(0.09, 0.85, 0.52, 0.10),
                hsla(0.09, 0.85, 0.52, 0.30),
            )
        } else if !active_names.is_empty() {
            let active = join_names(&active_names);
            (
                format!("Ready — active in {active}."),
                ok,
                hsla(0.42, 0.62, 0.45, 0.10),
                hsla(0.42, 0.62, 0.45, 0.30),
            )
        } else {
            (
                "No browsers enabled yet — turn on a browser below to start autofilling."
                    .to_string(),
                muted_fg,
                hsla(0.0, 0.0, 0.5, 0.06),
                border,
            )
        };

        let integration = card()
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
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("Browser integration"))
                            .child(div().text_xs().text_color(muted_fg).child(
                                "Fill and save logins & passkeys through the KeePassXC-Browser extension.",
                            )),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Switch::new("browser-enable").checked(enabled).on_click(
                                cx.listener(|this, v: &bool, _, cx| {
                                    this.toggle_browser_integration(*v, cx);
                                }),
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(summary_bg)
                    .border_1()
                    .border_color(summary_border)
                    .text_xs()
                    .text_color(summary_color)
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded_full()
                            .bg(summary_color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(SharedString::from(summary_text)),
                    ),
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
                        .child("1. Install the “KeePassXC-Browser” extension in your browser.")
                        .child("2. Make sure your browser is switched to KeePassZ below.")
                        .child("3. Open the extension popup, click Connect (or Reload), and approve it here.")
                        .child("Passkeys: turn on “Enable Passkeys” in the extension’s settings."),
                )
            });

        let primary_rows: Vec<_> = primary_slots
            .iter()
            .map(|s| self.render_browser_slot_row(s, fg, muted_fg, ok, warn, cx))
            .collect();
        let no_detected_browsers = primary_rows.is_empty();
        let multiple_conflicts = conflict_slots.len() >= 2;

        let browsers = card()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_medium().child("Browser setup"))
                            .child(div().text_xs().text_color(muted_fg).child(
                                "Choose which browsers route KeePassXC-Browser extension requests to KeePassZ.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .when(multiple_conflicts, |el| {
                                el.child(
                                    Button::new("browser-use-all")
                                        .small()
                                        .primary()
                                        .label("Use KeePassZ for All")
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.emit(SettingsEvent::ClaimAllConflictSlots);
                                        })),
                                )
                            })
                            .child(
                                Button::new("browser-refresh")
                                    .small()
                                    .ghost()
                                    .icon(IconName::RefreshCw)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(SettingsEvent::RefreshBrowserSlots);
                                    })),
                            ),
                    ),
            )
            .when(no_detected_browsers, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("No installed browsers detected yet. Open your browser once, then click Refresh."),
                )
            })
            .children(primary_rows)
            .when_some(self.browser_notice.clone(), |c, notice| {
                c.child(
                    div()
                        .flex()
                        .items_start()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(hsla(0.56, 0.72, 0.52, 0.10))
                        .border_1()
                        .border_color(hsla(0.56, 0.72, 0.52, 0.28))
                        .text_xs()
                        .text_color(info)
                        .child(
                            div()
                                .flex_shrink_0()
                                .pt(px(1.0))
                                .child(Icon::new(IconName::Info).size_3p5()),
                        )
                        .child(div().flex_1().min_w_0().child(SharedString::from(notice))),
                )
            })
            .when_some(self.browser_error.clone(), |c, e| {
                c.child(div().text_xs().text_color(err).child(SharedString::from(e)))
            })
            .child(div().h(px(1.0)).w_full().bg(border).my_1())
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_4()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child("Keep KeePassZ active if KeePassXC Desktop app launches"),
                            )
                            .child(div().text_xs().text_color(muted_fg).child(
                                "KeePassXC Desktop app overwrites browser settings each time it starts. While KeePassZ is running, it automatically restores your enabled browsers — you don’t need to quit KeePassXC Desktop app.",
                            )),
                    )
                    .child(
                        div().flex_shrink_0().pt(px(2.0)).child(
                            Switch::new("browser-auto-restore")
                                .checked(self.browser_auto_restore)
                                .on_click(cx.listener(|this, v: &bool, _, cx| {
                                    this.toggle_browser_auto_restore(*v, cx);
                                })),
                        ),
                    ),
            )
            .when(keepassxc_present, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("Tip: To stop overwrites even while KeePassZ is closed, turn off “Update native messaging manifest files at startup” in KeePassXC Desktop app → Settings → Browser Integration → Advanced."),
                )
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
                    .map(|c| format!("Paired {c}"))
                    .unwrap_or_else(|| "Paired".to_string());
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
                    .child(div().text_sm().font_medium().child("Paired extensions"))
                    .child(div().text_xs().text_color(muted_fg).child(
                        "Saved inside this vault (.kdbx), so paired browsers also work with KeePassXC Desktop app on the same file.",
                    )),
            )
            .when(no_assoc, |c| {
                c.child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child("No browser extensions are paired with this vault yet."),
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
                    .child(div().text_xs().text_color(muted_fg).child(
                        "Autofill logins and passkeys using the KeePassXC-Browser extension.",
                    )),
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
        let was_configured = self.sync_configured;
        self.sync_configured = configured;
        self.syncing = syncing;
        if let Some(st) = state {
            self.last_state = st;
        }
        self.last_error = error;
        if !configured {
            if self.sync_mode == SyncViewMode::Connected {
                self.sync_mode = SyncViewMode::Overview;
            }
        } else if !was_configured && self.sync_mode == SyncViewMode::Overview {
            self.sync_mode = SyncViewMode::Connected;
        }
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
            onedrive_client_id: self.od_client_id.read(cx).value().trim().to_string(),
        });
    }

    fn select_sync_provider(
        &mut self,
        kind: SyncBackendKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_kind = kind;
        self.sync_mode = SyncViewMode::Setup;
        self.last_error = None;
        self.remote_files.clear();
        if !self.sync_configured {
            self.sync_intent = SyncSetupIntent::LinkExisting;
            self.apply_intent_defaults(window, cx);
        }
        cx.notify();
    }

    fn set_sync_intent(
        &mut self,
        intent: SyncSetupIntent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_intent = intent;
        self.last_error = None;
        self.apply_intent_defaults(window, cx);
        cx.notify();
    }

    fn apply_intent_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_intent != SyncSetupIntent::UploadNew {
            return;
        }
        let default_name = self.default_filename.clone();
        match self.sync_kind {
            SyncBackendKind::Dropbox => {
                let current = self.dbx_path.read(cx).value().trim().to_string();
                if current.is_empty() {
                    self.dbx_path.update(cx, |s, cx| {
                        s.set_value(format!("/KeePassZ/{default_name}"), window, cx);
                    });
                }
            }
            SyncBackendKind::GoogleDrive => {
                // Upload as new file must not carry over an existing file_id.
                self.gd_file_id
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                if self.gd_file_name.read(cx).value().trim().is_empty() {
                    self.gd_file_name
                        .update(cx, |s, cx| s.set_value(default_name, window, cx));
                }
            }
            SyncBackendKind::OneDrive => {
                // Upload as new file must not carry over an existing item_id.
                self.od_item_id
                    .update(cx, |s, cx| s.set_value(String::new(), window, cx));
                if self.od_path.read(cx).value().trim().is_empty() {
                    self.od_path.update(cx, |s, cx| {
                        s.set_value(format!("/KeePassZ/{default_name}"), window, cx);
                    });
                }
            }
            SyncBackendKind::WebDav => {}
        }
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
                        if this.sync_intent == SyncSetupIntent::LinkExisting {
                            this.fetch_dropbox_files(window, cx);
                        }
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
        let app_key = {
            let v = self.dbx_app_key.read(cx).value().trim().to_string();
            if v.is_empty() {
                default_dropbox_app_key()
            } else {
                v
            }
        };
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

    fn start_google_oauth(
        &mut self,
        trigger_picker: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                .spawn(async move { run_google_oauth(&client_id, &client_secret, trigger_picker) })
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
                        if this.sync_intent == SyncSetupIntent::LinkExisting {
                            this.fetch_google_files(window, cx);
                        }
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
            self.last_error = Some("Sign in with Google first to browse authorized files.".into());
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
            let _ = this.update_in(cx, |this, window, cx| {
                this.listing_files = false;
                match res {
                    Ok(files) => {
                        if files.len() == 1 && this.sync_intent == SyncSetupIntent::LinkExisting {
                            let f = &files[0];
                            this.gd_file_name
                                .update(cx, |s, cx| s.set_value(f.name.clone(), window, cx));
                            this.gd_file_id
                                .update(cx, |s, cx| s.set_value(f.path_or_id.clone(), window, cx));
                        }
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

    fn start_onedrive_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.oauth_in_progress {
            return;
        }
        let client_id = self.od_client_id.read(cx).value().trim().to_string();
        self.emit_oauth_app_settings(cx);
        self.oauth_in_progress = true;
        self.last_error = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { run_onedrive_oauth(&client_id) })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                this.oauth_in_progress = false;
                match res {
                    Ok(tokens) => {
                        this.od_token.update(cx, |s, cx| {
                            s.set_value(tokens.access_token.clone(), window, cx);
                        });
                        if !tokens.refresh_token.is_empty() {
                            this.od_refresh.update(cx, |s, cx| {
                                s.set_value(tokens.refresh_token.clone(), window, cx);
                            });
                        }
                        this.onedrive_account = if tokens.account_label.is_empty() {
                            "Connected".into()
                        } else {
                            tokens.account_label
                        };
                        this.last_error = None;
                        if this.sync_intent == SyncSetupIntent::LinkExisting {
                            this.fetch_onedrive_files(window, cx);
                        }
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

    fn fetch_onedrive_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.listing_files {
            return;
        }
        let token = self.od_token.read(cx).value().trim().to_string();
        let refresh = self.od_refresh.read(cx).value().trim().to_string();
        let client_id = self.od_client_id.read(cx).value().trim().to_string();
        if token.is_empty() && refresh.is_empty() {
            self.last_error = Some("Sign in with Microsoft first to browse files.".into());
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
                    let backend = OneDriveBackend::new(
                        "/placeholder.kdbx",
                        "",
                        &token,
                        &refresh,
                        &client_id,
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
                        this.last_error = Some(format!("Failed to list OneDrive files: {err}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn build_profile(&self, cx: &Context<Self>) -> Result<SyncProfile, String> {
        let upload_new = !self.sync_configured && self.sync_intent == SyncSetupIntent::UploadNew;
        let backend = match self.sync_kind {
            SyncBackendKind::Dropbox => {
                let remote_path = self.dbx_path.read(cx).value().trim().to_string();
                let access_token = self.dbx_token.read(cx).value().trim().to_string();
                let refresh_token = self.dbx_refresh.read(cx).value().trim().to_string();
                if remote_path.is_empty() {
                    return Err("Dropbox remote path is required.".into());
                }
                if access_token.is_empty() && refresh_token.is_empty() {
                    return Err("Sign in with Dropbox first.".into());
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
                let file_id = if upload_new {
                    String::new()
                } else {
                    self.gd_file_id.read(cx).value().trim().to_string()
                };
                let access_token = self.gd_token.read(cx).value().trim().to_string();
                let refresh_token = self.gd_refresh.read(cx).value().trim().to_string();
                if file_name.is_empty() && file_id.is_empty() {
                    return Err(if upload_new {
                        "Enter a file name for the new Google Drive vault.".into()
                    } else {
                        "Choose a .kdbx file from Google Drive first.".into()
                    });
                }
                if access_token.is_empty() && refresh_token.is_empty() {
                    return Err("Sign in with Google first.".into());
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
            SyncBackendKind::OneDrive => {
                let remote_path = self.od_path.read(cx).value().trim().to_string();
                let item_id = if upload_new {
                    String::new()
                } else {
                    self.od_item_id.read(cx).value().trim().to_string()
                };
                let access_token = self.od_token.read(cx).value().trim().to_string();
                let refresh_token = self.od_refresh.read(cx).value().trim().to_string();
                if remote_path.is_empty() && item_id.is_empty() {
                    return Err("Select or enter a OneDrive .kdbx path.".into());
                }
                if access_token.is_empty() && refresh_token.is_empty() {
                    return Err("Sign in with Microsoft first.".into());
                }
                SyncBackendConfig::OneDrive {
                    remote_path,
                    item_id,
                    access_token,
                    refresh_token,
                    client_id: self.od_client_id.read(cx).value().trim().to_string(),
                    account_label: self.onedrive_account.clone(),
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
        };

        let state = if self.sync_configured {
            self.last_state.clone()
        } else {
            SyncState::default()
        };

        Ok(SyncProfile {
            backend,
            auto_sync: self.auto_sync,
            state,
        })
    }

    fn save_sync_clicked(&mut self, sync_now: bool, cx: &mut Context<Self>) {
        self.emit_oauth_app_settings(cx);
        match self.build_profile(cx) {
            Ok(profile) => {
                self.last_error = None;
                self.sync_configured = true;
                self.sync_mode = SyncViewMode::Connected;
                self.pending_profile = Some(profile);
                cx.emit(SettingsEvent::SaveSync { sync_now });
                cx.notify();
            }
            Err(msg) => {
                self.last_error = Some(msg);
                cx.notify();
            }
        }
    }

    fn disconnect_sync_clicked(&mut self, cx: &mut Context<Self>) {
        self.sync_configured = false;
        self.sync_mode = SyncViewMode::Overview;
        self.last_error = None;
        self.last_state = SyncState::default();
        self.remote_files.clear();
        cx.emit(SettingsEvent::DisconnectSync);
        cx.notify();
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
                if section == SettingsSection::Browser {
                    cx.emit(SettingsEvent::RefreshBrowserSlots);
                }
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

    fn render_general_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted_fg = cx.theme().muted_foreground;
        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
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
                    .gap_2()
                    .child(settings_group_label("Appearance", muted_fg))
                    .child(self.render_general_appearance_card(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(settings_group_label("System Tray", muted_fg))
                    .child(self.render_general_tray_card(cx)),
            )
    }

    fn render_general_appearance_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark_theme = theme.is_dark();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;

        let is_dark = self.dark_mode;
        let is_compact = self.compact_density;
        let zoom_percent = self.ui_zoom_percent;
        let zoom_hint = if cfg!(target_os = "macos") {
            "Scale the whole interface (⌘+ / ⌘− / ⌘0)"
        } else {
            "Scale the whole interface (Ctrl+ / Ctrl− / Ctrl+0)"
        };

        let theme_control = segmented_track(is_dark_theme)
            .child(segmented_option(
                "theme-light-btn",
                "Light",
                Some(IconName::Sun),
                !is_dark,
                false,
                is_dark_theme,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.dark_mode = false;
                    cx.emit(SettingsEvent::SetDarkMode(false));
                    cx.notify();
                }),
            ))
            .child(segmented_option(
                "theme-dark-btn",
                "Dark",
                Some(IconName::Moon),
                is_dark,
                false,
                is_dark_theme,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.dark_mode = true;
                    cx.emit(SettingsEvent::SetDarkMode(true));
                    cx.notify();
                }),
            ));

        let zoom_control = div()
            .flex()
            .items_center()
            .gap_1p5()
            .when(zoom_percent != DEFAULT_UI_ZOOM_PERCENT, |el| {
                el.child(
                    Button::new("zoom-reset-btn")
                        .ghost()
                        .xsmall()
                        .label("Reset")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set_ui_zoom(DEFAULT_UI_ZOOM_PERCENT, cx);
                        })),
                )
            })
            .child(
                Button::new("zoom-out-btn")
                    .outline()
                    .xsmall()
                    .icon(IconName::Minus)
                    .tooltip("Zoom Out")
                    .disabled(zoom_percent <= UI_ZOOM_STEPS[0])
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.step_ui_zoom(false, cx);
                    })),
            )
            .child(
                div()
                    .w(px(46.0))
                    .text_center()
                    .text_xs()
                    .font_medium()
                    .text_color(fg)
                    .font_features(tabular_font_features())
                    .child(format!("{zoom_percent}%")),
            )
            .child(
                Button::new("zoom-in-btn")
                    .outline()
                    .xsmall()
                    .icon(IconName::Plus)
                    .tooltip("Zoom In")
                    .disabled(zoom_percent >= UI_ZOOM_STEPS[UI_ZOOM_STEPS.len() - 1])
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.step_ui_zoom(true, cx);
                    })),
            );

        let density_control = segmented_track(is_dark_theme)
            .child(segmented_option(
                "density-comfort",
                "Comfortable",
                None,
                !is_compact,
                false,
                is_dark_theme,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.compact_density = false;
                    cx.emit(SettingsEvent::SetCompactDensity(false));
                    cx.notify();
                }),
            ))
            .child(segmented_option(
                "density-compact",
                "Compact",
                None,
                is_compact,
                false,
                is_dark_theme,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.compact_density = true;
                    cx.emit(SettingsEvent::SetCompactDensity(true));
                    cx.notify();
                }),
            ));

        grouped_card(secondary, border)
            .child(setting_row("Theme", None, theme_control, fg, muted_fg))
            .child(grouped_divider(border))
            .child(setting_row(
                "Interface Zoom",
                Some(SharedString::from(zoom_hint)),
                zoom_control,
                fg,
                muted_fg,
            ))
            .child(grouped_divider(border))
            .child(setting_row(
                "List Density",
                Some(SharedString::from(
                    "Adjust item row height in the vault list.",
                )),
                density_control,
                fg,
                muted_fg,
            ))
    }

    fn render_general_tray_style_control(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let style = self.tray_icon_style;

        segmented_track(is_dark)
            .child(segmented_option(
                "tray-style-color",
                "Color",
                None,
                style == TrayIconStyle::Color,
                false,
                is_dark,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.tray_icon_style = TrayIconStyle::Color;
                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                        style: this.tray_icon_style,
                        theme: this.tray_icon_theme,
                    });
                    cx.notify();
                }),
            ))
            .child(segmented_option(
                "tray-style-mono",
                "Monochrome",
                None,
                style == TrayIconStyle::Monochrome,
                false,
                is_dark,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.tray_icon_style = TrayIconStyle::Monochrome;
                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                        style: this.tray_icon_style,
                        theme: this.tray_icon_theme,
                    });
                    cx.notify();
                }),
            ))
    }

    fn render_general_tray_theme_control(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let icon_theme = self.tray_icon_theme;

        segmented_track(is_dark)
            .child(segmented_option(
                "tray-theme-system",
                "System",
                None,
                icon_theme == TrayIconTheme::System,
                false,
                is_dark,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.tray_icon_theme = TrayIconTheme::System;
                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                        style: this.tray_icon_style,
                        theme: this.tray_icon_theme,
                    });
                    cx.notify();
                }),
            ))
            .child(segmented_option(
                "tray-theme-light",
                "Light",
                Some(IconName::Sun),
                icon_theme == TrayIconTheme::Light,
                false,
                is_dark,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.tray_icon_theme = TrayIconTheme::Light;
                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                        style: this.tray_icon_style,
                        theme: this.tray_icon_theme,
                    });
                    cx.notify();
                }),
            ))
            .child(segmented_option(
                "tray-theme-dark",
                "Dark",
                Some(IconName::Moon),
                icon_theme == TrayIconTheme::Dark,
                false,
                is_dark,
                fg,
                muted_fg,
                cx.listener(|this, _, _, cx| {
                    this.tray_icon_theme = TrayIconTheme::Dark;
                    cx.emit(SettingsEvent::SetTrayIconAppearance {
                        style: this.tray_icon_style,
                        theme: this.tray_icon_theme,
                    });
                    cx.notify();
                }),
            ))
    }

    fn render_general_tray_card(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let close_to_tray = self.close_to_tray;
        let tray_available = self.tray_available;

        grouped_card(secondary, border)
            .child(setting_row(
                "Keep running in system tray",
                Some(SharedString::from(
                    "Closing the window leaves KeePassZ active for browser autofill and background sync.",
                )),
                Switch::new("close-to-tray-toggle")
                    .checked(close_to_tray)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.close_to_tray = *v;
                        cx.emit(SettingsEvent::SetCloseToTray(*v));
                        cx.notify();
                    })),
                fg,
                muted_fg,
            ))
            .child(grouped_divider(border))
            .child(setting_row(
                "Tray icon style",
                None,
                self.render_general_tray_style_control(cx),
                fg,
                muted_fg,
            ))
            .child(grouped_divider(border))
            .child(setting_row(
                "Tray icon theme",
                Some(SharedString::from(
                    "System automatically follows your OS light and dark theme.",
                )),
                self.render_general_tray_theme_control(cx),
                fg,
                muted_fg,
            ))
            .when(!tray_available, |card| {
                card.child(grouped_divider(border)).child(
                    div()
                        .px_4()
                        .py_2p5()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(
                            "No system tray was detected on this desktop. Closing the window will quit KeePassZ until a system tray is available.",
                        ),
                )
            })
    }

    fn render_sync_dropbox_fields(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let list_hover = cx.theme().list_hover;
        let is_dark = cx.theme().is_dark();
        let dbx_connected = !self.dbx_token.read(cx).value().trim().is_empty()
            || !self.dbx_refresh.read(cx).value().trim().is_empty();
        let link_existing =
            self.sync_configured || self.sync_intent == SyncSetupIntent::LinkExisting;
        let current_path = self.dbx_path.read(cx).value().trim().to_string();

        let dbx_file_rows: Vec<_> = self
            .remote_files
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                let path = f.path_or_id.clone();
                let selected = current_path == path;
                div()
                    .id(SharedString::from(format!("set-dbx-file-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |el| {
                        el.bg(hsla(0.475, 0.55, 0.45, if is_dark { 0.20 } else { 0.12 }))
                    })
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.dbx_path
                            .update(cx, |s, cx| s.set_value(path.clone(), window, cx));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .truncate()
                                    .child(SharedString::from(f.name.clone())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .truncate()
                                    .child(SharedString::from(f.path_or_id.clone())),
                            ),
                    )
                    .when(selected, |el| {
                        el.child(
                            Icon::new(IconName::Check)
                                .size_3p5()
                                .text_color(detail_label_color(is_dark)),
                        )
                    })
            })
            .collect();

        let acc_text = if self.dropbox_account.is_empty() {
            "Connected to Dropbox".to_string()
        } else {
            format!("Connected as {}", self.dropbox_account)
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .when(dbx_connected, |c| {
                c.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(hsla(0.41, 0.65, 0.45, 0.14))
                        .border_1()
                        .border_color(hsla(0.41, 0.65, 0.45, 0.32))
                        .text_xs()
                        .font_medium()
                        .text_color(hsla(0.41, 0.72, 0.48, 1.0))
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
                            .outline()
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
                    .when(dbx_connected && link_existing, |row| {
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
            .child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child("Full Dropbox access is needed so your vault can be shared with other KeePass apps (like KeePassium or Keepass2Android). If you prefer isolation, consider a separate cloud account dedicated to your vault."),
            )
            .when(link_existing && !dbx_file_rows.is_empty(), |c| {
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
                if link_existing {
                    "Dropbox File Path"
                } else {
                    "New Dropbox File Path"
                },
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
    }

    fn render_sync_google_fields(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let list_hover = cx.theme().list_hover;
        let is_dark = cx.theme().is_dark();
        let gd_connected = !self.gd_token.read(cx).value().trim().is_empty()
            || !self.gd_refresh.read(cx).value().trim().is_empty();
        let link_existing =
            self.sync_configured || self.sync_intent == SyncSetupIntent::LinkExisting;
        let current_id = self.gd_file_id.read(cx).value().trim().to_string();

        let gd_file_rows: Vec<_> =
            self.remote_files
                .iter()
                .enumerate()
                .map(|(idx, f)| {
                    let name = f.name.clone();
                    let id = f.path_or_id.clone();
                    let selected = current_id == id;
                    div()
                        .id(SharedString::from(format!("set-gd-file-{idx}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .when(selected, |el| {
                            el.bg(hsla(0.475, 0.55, 0.45, if is_dark { 0.20 } else { 0.12 }))
                        })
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
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(fg)
                                        .truncate()
                                        .child(SharedString::from(f.name.clone())),
                                )
                                .child(div().text_xs().text_color(muted_fg).truncate().child(
                                    SharedString::from(format!("File ID: {}", f.path_or_id)),
                                )),
                        )
                        .when(selected, |el| {
                            el.child(
                                Icon::new(IconName::Check)
                                    .size_3p5()
                                    .text_color(detail_label_color(is_dark)),
                            )
                        })
                })
                .collect();

        let acc_text = if self.google_account.is_empty() {
            "Connected to Google Drive".to_string()
        } else {
            format!("Connected as {}", self.google_account)
        };
        let auth_label = if self.oauth_in_progress {
            "Waiting for browser..."
        } else if link_existing {
            if gd_connected {
                "Pick Another .kdbx in Google Drive"
            } else {
                "Sign in & Choose .kdbx in Google Drive"
            }
        } else if gd_connected {
            "Re-authorize Google"
        } else {
            "Sign in with Google"
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .when(gd_connected, |c| {
                c.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(hsla(0.41, 0.65, 0.45, 0.14))
                        .border_1()
                        .border_color(hsla(0.41, 0.65, 0.45, 0.32))
                        .text_xs()
                        .font_medium()
                        .text_color(hsla(0.41, 0.72, 0.48, 1.0))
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
                        Button::new("set-gd-oauth")
                            .outline()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label(auth_label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_google_oauth(link_existing, window, cx);
                            })),
                    )
                    .when(gd_connected && link_existing, |row| {
                        row.child(
                            Button::new("set-gd-browse")
                                .outline()
                                .small()
                                .icon(IconName::FolderOpen)
                                .label(if self.listing_files {
                                    "Loading..."
                                } else {
                                    "Refresh Authorized Files"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.fetch_google_files(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child("Uses single-file access (drive.file) — KeePassZ can only access the .kdbx file you explicitly choose or create, not the rest of your Google Drive."),
            )
            .when(link_existing && !gd_file_rows.is_empty(), |c| {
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
                                .child("Authorized .kdbx files"),
                        )
                        .children(gd_file_rows),
                )
            })
            .child(field_group(
                if link_existing {
                    "Selected File Name"
                } else {
                    "New Google Drive File Name"
                },
                Input::new(&self.gd_file_name),
                muted_fg,
            ))
            .when(link_existing, |c| {
                c.child(field_group(
                    "File ID (filled automatically when picked)",
                    Input::new(&self.gd_file_id),
                    muted_fg,
                ))
            })
            .child(
                div().flex().child(
                    Button::new("set-gd-adv")
                        .ghost()
                        .xsmall()
                        .label(if self.show_google_advanced {
                            "Hide advanced OAuth settings"
                        } else {
                            "Advanced (OAuth Client ID / Manual Tokens)"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_google_advanced = !this.show_google_advanced;
                            cx.notify();
                        })),
                ),
            )
            .when(self.show_google_advanced, |c| {
                c.child(field_group(
                    "Google OAuth Desktop Client ID",
                    Input::new(&self.gd_client_id),
                    muted_fg,
                ))
                .child(field_group(
                    "Client Secret (optional)",
                    Input::new(&self.gd_client_secret).mask_toggle(),
                    muted_fg,
                ))
                .child(
                    div().flex().child(
                        Button::new("set-gd-manual-tok")
                            .ghost()
                            .xsmall()
                            .label(if self.show_manual_tokens {
                                "Hide manual tokens"
                            } else {
                                "Manual tokens"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_manual_tokens = !this.show_manual_tokens;
                                cx.notify();
                            })),
                    ),
                )
                .when(self.show_manual_tokens, |t| {
                    t.child(field_group(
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
    }

    fn render_sync_onedrive_fields(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bg = cx.theme().background;
        let border = cx.theme().border;
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let list_hover = cx.theme().list_hover;
        let is_dark = cx.theme().is_dark();
        let od_connected = !self.od_token.read(cx).value().trim().is_empty()
            || !self.od_refresh.read(cx).value().trim().is_empty();
        let link_existing =
            self.sync_configured || self.sync_intent == SyncSetupIntent::LinkExisting;
        let current_id = self.od_item_id.read(cx).value().trim().to_string();

        let od_file_rows: Vec<_> = self
            .remote_files
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                let id = f.path_or_id.clone();
                let display = f
                    .display_path
                    .clone()
                    .unwrap_or_else(|| format!("/{}", f.name));
                let selected = current_id == id;
                div()
                    .id(SharedString::from(format!("set-od-file-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |el| {
                        el.bg(hsla(0.475, 0.55, 0.45, if is_dark { 0.20 } else { 0.12 }))
                    })
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.od_path
                            .update(cx, |s, cx| s.set_value(display.clone(), window, cx));
                        this.od_item_id
                            .update(cx, |s, cx| s.set_value(id.clone(), window, cx));
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .truncate()
                                    .child(SharedString::from(f.name.clone())),
                            )
                            .child(
                                div().text_xs().text_color(muted_fg).truncate().child(
                                    SharedString::from(
                                        f.display_path
                                            .clone()
                                            .unwrap_or_else(|| f.path_or_id.clone()),
                                    ),
                                ),
                            ),
                    )
                    .when(selected, |el| {
                        el.child(
                            Icon::new(IconName::Check)
                                .size_3p5()
                                .text_color(detail_label_color(is_dark)),
                        )
                    })
            })
            .collect();

        let acc_text = if self.onedrive_account.is_empty() {
            "Connected to OneDrive".to_string()
        } else {
            format!("Connected as {}", self.onedrive_account)
        };

        div()
            .flex()
            .flex_col()
            .gap_3p5()
            .when(od_connected, |c| {
                c.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(hsla(0.41, 0.65, 0.45, 0.14))
                        .border_1()
                        .border_color(hsla(0.41, 0.65, 0.45, 0.32))
                        .text_xs()
                        .font_medium()
                        .text_color(hsla(0.41, 0.72, 0.48, 1.0))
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
                        Button::new("set-od-oauth")
                            .outline()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label(if self.oauth_in_progress {
                                "Waiting for browser..."
                            } else if od_connected {
                                "Re-authorize Microsoft"
                            } else {
                                "Sign in with Microsoft"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_onedrive_oauth(window, cx);
                            })),
                    )
                    .when(od_connected && link_existing, |row| {
                        row.child(
                            Button::new("set-od-browse")
                                .outline()
                                .small()
                                .icon(IconName::FolderOpen)
                                .label(if self.listing_files {
                                    "Loading..."
                                } else {
                                    "Browse .kdbx Files"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.fetch_onedrive_files(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted_fg)
                    .child("Works with personal Microsoft accounts. Microsoft’s sign-in screen may note an unverified publisher because KeePassZ is an independent open-source app."),
            )
            .when(link_existing && !od_file_rows.is_empty(), |c| {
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
                                .child("Select a .kdbx file from OneDrive"),
                        )
                        .children(od_file_rows),
                )
            })
            .child(field_group(
                if link_existing {
                    "OneDrive File Path"
                } else {
                    "New OneDrive File Path"
                },
                Input::new(&self.od_path),
                muted_fg,
            ))
            .child(
                div().flex().child(
                    Button::new("set-od-adv")
                        .ghost()
                        .xsmall()
                        .label(if self.show_onedrive_advanced {
                            "Hide advanced OAuth settings"
                        } else {
                            "Advanced (Client ID / Manual Tokens)"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_onedrive_advanced = !this.show_onedrive_advanced;
                            cx.notify();
                        })),
                ),
            )
            .when(self.show_onedrive_advanced, |c| {
                c.child(field_group(
                    "Microsoft Entra ID Client ID",
                    Input::new(&self.od_client_id),
                    muted_fg,
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted_fg)
                        .child(SharedString::from(format!(
                            "Redirect URI: {ONEDRIVE_REDIRECT_URI}"
                        ))),
                )
                .child(
                    div().flex().child(
                        Button::new("set-od-manual-tok")
                            .ghost()
                            .xsmall()
                            .label(if self.show_manual_tokens {
                                "Hide manual tokens"
                            } else {
                                "Manual tokens"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_manual_tokens = !this.show_manual_tokens;
                                cx.notify();
                            })),
                    ),
                )
                .when(self.show_manual_tokens, |t| {
                    t.child(field_group(
                        "Access Token",
                        Input::new(&self.od_token).mask_toggle(),
                        muted_fg,
                    ))
                    .child(field_group(
                        "Refresh Token",
                        Input::new(&self.od_refresh).mask_toggle(),
                        muted_fg,
                    ))
                })
            })
    }

    fn render_sync_webdav_fields(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted_fg = cx.theme().muted_foreground;
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(field_group(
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
    }

    fn render_sync_provider_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let list_hover = theme.list_hover;
        let primary = theme.primary;

        let providers: [(SyncBackendKind, IconName, &str, &str); 4] = [
            (
                SyncBackendKind::Dropbox,
                IconName::Cloud,
                "Dropbox",
                "Direct sync via Dropbox API",
            ),
            (
                SyncBackendKind::GoogleDrive,
                IconName::Cloud,
                "Google Drive",
                "Single-file access via Google Picker",
            ),
            (
                SyncBackendKind::OneDrive,
                IconName::Cloud,
                "OneDrive",
                "Direct sync with a personal Microsoft account",
            ),
            (
                SyncBackendKind::WebDav,
                IconName::Globe,
                "WebDAV",
                "Nextcloud, ownCloud, NAS, or any WebDAV server",
            ),
        ];

        let rows: Vec<_> = providers
            .into_iter()
            .enumerate()
            .map(|(idx, (kind, icon, title, desc))| {
                let has_divider = idx < 3;
                div()
                    .id(SharedString::from(format!("sync-pick-{title}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .cursor_pointer()
                    .when(has_divider, |el| el.border_b_1().border_color(border))
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_sync_provider(kind, window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded_lg()
                            .bg(hsla(0.475, 0.65, 0.44, if is_dark { 0.14 } else { 0.10 }))
                            .text_color(primary)
                            .child(Icon::new(icon).size_4()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().font_medium().text_color(fg).child(title))
                            .child(div().text_xs().text_color(muted_fg).child(desc)),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size_4()
                            .text_color(muted_fg),
                    )
            })
            .collect();

        grouped_card(secondary, border).children(rows)
    }

    fn render_sync_overview(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let ok = hsla(0.42, 0.62, 0.44, 1.0);
        let vault_path_str = self.vault_path.display().to_string();

        if let Some(folder) = &self.detected_sync_folder {
            let provider = folder.provider.label();
            let detected_card = grouped_card(secondary, border)
                .p_4()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .flex_shrink_0()
                                .w(px(34.0))
                                .h(px(34.0))
                                .rounded_lg()
                                .bg(hsla(0.42, 0.62, 0.45, 0.14))
                                .text_color(ok)
                                .child(Icon::new(IconName::CloudCheck).size_4()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .text_color(fg)
                                        .child(SharedString::from(format!(
                                            "Synced via {provider} folder"
                                        ))),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted_fg)
                                        .child(SharedString::from(format!(
                                            "Your vault is stored inside your {provider} synced folder. KeePassZ automatically reloads and merges changes from other devices — no cloud API sign-in is needed."
                                        ))),
                                ),
                        ),
                )
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(cx.theme().background)
                        .border_1()
                        .border_color(border)
                        .font_family(MONO_FONT_FAMILY)
                        .text_xs()
                        .text_color(muted_fg)
                        .truncate()
                        .child(SharedString::from(vault_path_str)),
                );

            return div().flex().flex_col().gap_5().child(detected_card).child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(settings_group_label(
                                "Direct Cloud Sync (Optional)",
                                muted_fg,
                            ))
                            .child(
                                Button::new("sync-toggle-cloud-anyway")
                                    .ghost()
                                    .xsmall()
                                    .label(if self.show_cloud_options_anyway {
                                        "Hide"
                                    } else {
                                        "Connect to a cloud API instead"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_cloud_options_anyway =
                                            !this.show_cloud_options_anyway;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.show_cloud_options_anyway, |el| {
                        el.child(self.render_sync_provider_list(cx))
                    }),
            );
        }

        let synced_folder_callout = grouped_card(secondary, border)
            .p_4()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded_lg()
                            .bg(hsla(0.475, 0.55, 0.45, if is_dark { 0.14 } else { 0.10 }))
                            .text_color(detail_label_color(is_dark))
                            .child(Icon::new(IconName::Folder).size_4()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(fg)
                                    .child("Already using a synced folder?"),
                            )
                            .child(
                                div().text_xs().text_color(muted_fg).child(
                                    "If you already use Dropbox, OneDrive, iCloud Drive, Google Drive, or Syncthing locally, simply place your .kdbx file in that folder and open it directly. KeePassZ detects external updates and merges conflicts safely — no cloud permissions needed.",
                                ),
                            ),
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
                    .gap_2()
                    .child(settings_group_label("Choose a Sync Service", muted_fg))
                    .child(self.render_sync_provider_list(cx)),
            )
            .child(synced_folder_callout)
    }

    fn render_sync_connected(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let ok = hsla(0.42, 0.62, 0.44, 1.0);
        let err_color = hsla(0.0, 0.80, 0.58, 1.0);
        let info = hsla(0.56, 0.72, 0.52, 1.0);

        let ts_text = self
            .last_state
            .last_synced_at
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_else(|| "Not synced yet".into());

        let (status_text, status_color, status_bg, status_border) = if self.syncing {
            (
                format!("Syncing with {}…", self.sync_kind.label()),
                info,
                hsla(0.56, 0.72, 0.52, 0.10),
                hsla(0.56, 0.72, 0.52, 0.30),
            )
        } else if let Some(err) = &self.last_error {
            (
                format!("Sync error — {err}"),
                err_color,
                hsla(0.0, 0.80, 0.58, 0.10),
                hsla(0.0, 0.80, 0.58, 0.30),
            )
        } else {
            let summary = self
                .last_state
                .last_summary
                .clone()
                .unwrap_or_else(|| "Connected".into());
            (
                format!("{summary} · Last synced {ts_text}"),
                ok,
                hsla(0.42, 0.62, 0.45, 0.10),
                hsla(0.42, 0.62, 0.45, 0.30),
            )
        };

        let (account_display, target_display) = match self.sync_kind {
            SyncBackendKind::Dropbox => (
                self.dropbox_account.clone(),
                self.dbx_path.read(cx).value().trim().to_string(),
            ),
            SyncBackendKind::GoogleDrive => (
                self.google_account.clone(),
                self.gd_file_name.read(cx).value().trim().to_string(),
            ),
            SyncBackendKind::OneDrive => (
                self.onedrive_account.clone(),
                self.od_path.read(cx).value().trim().to_string(),
            ),
            SyncBackendKind::WebDav => (
                self.webdav_user.read(cx).value().trim().to_string(),
                self.webdav_url.read(cx).value().trim().to_string(),
            ),
        };

        let details_card = grouped_card(secondary, border)
            .p_4()
            .gap_3p5()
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
                            .gap_3()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .flex_shrink_0()
                                    .w(px(34.0))
                                    .h(px(34.0))
                                    .rounded_lg()
                                    .bg(hsla(0.475, 0.65, 0.44, if is_dark { 0.14 } else { 0.10 }))
                                    .text_color(detail_label_color(is_dark))
                                    .child(
                                        Icon::new(if self.sync_kind == SyncBackendKind::WebDav {
                                            IconName::Globe
                                        } else {
                                            IconName::CloudCheck
                                        })
                                        .size_4(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(fg)
                                            .child(SharedString::from(self.sync_kind.label())),
                                    )
                                    .when(!account_display.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .text_xs()
                                                .text_color(muted_fg)
                                                .truncate()
                                                .child(SharedString::from(account_display)),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                Button::new("sync-conn-now")
                                    .primary()
                                    .small()
                                    .icon(IconName::RefreshCw)
                                    .label(if self.syncing {
                                        "Syncing..."
                                    } else {
                                        "Sync Now"
                                    })
                                    .disabled(self.syncing)
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(SettingsEvent::TriggerSyncNow);
                                    })),
                            )
                            .child(
                                Button::new("sync-conn-edit")
                                    .outline()
                                    .small()
                                    .label("Edit")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.sync_mode = SyncViewMode::Setup;
                                        this.remote_files.clear();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(status_bg)
                    .border_1()
                    .border_color(status_border)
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
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(SharedString::from(status_text)),
                    ),
            )
            .when(!target_display.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(muted_fg)
                                .child("Remote Vault"),
                        )
                        .child(
                            div()
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(cx.theme().background)
                                .border_1()
                                .border_color(border)
                                .font_family(MONO_FONT_FAMILY)
                                .text_xs()
                                .text_color(fg)
                                .truncate()
                                .child(SharedString::from(target_display)),
                        ),
                )
            });

        let prefs_card = grouped_card(secondary, border)
            .child(setting_row(
                "Automatic background sync",
                Some(SharedString::from(
                    "Sync on unlock, when returning to KeePassZ, after saving, and periodically in the background.",
                )),
                Switch::new("set-auto-sync-conn")
                    .checked(self.auto_sync)
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.auto_sync = *v;
                        this.save_sync_clicked(false, cx);
                    })),
                fg,
                muted_fg,
            ))
            .child(grouped_divider(border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .min_w_0()
                            .child(div().text_sm().font_medium().text_color(fg).child("Disconnect sync"))
                            .child(
                                div().text_xs().text_color(muted_fg).child(
                                    "Stops syncing this vault. Your local file and cloud copy are kept intact.",
                                ),
                            ),
                    )
                    .child(
                        Button::new("set-sync-disconnect-conn")
                            .outline()
                            .small()
                            .icon(IconName::Unlink)
                            .label("Disconnect")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.disconnect_sync_clicked(cx);
                            })),
                    ),
            );

        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(details_card)
            .child(prefs_card)
    }

    fn render_sync_setup(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let current_kind = self.sync_kind;
        let show_intent_picker = !self.sync_configured && current_kind != SyncBackendKind::WebDav;

        let provider_fields = match current_kind {
            SyncBackendKind::Dropbox => self.render_sync_dropbox_fields(cx).into_any_element(),
            SyncBackendKind::GoogleDrive => self.render_sync_google_fields(cx).into_any_element(),
            SyncBackendKind::OneDrive => self.render_sync_onedrive_fields(cx).into_any_element(),
            SyncBackendKind::WebDav => self.render_sync_webdav_fields(cx).into_any_element(),
        };

        let intent_desc = match self.sync_intent {
            SyncSetupIntent::LinkExisting => {
                "Connect to a .kdbx already in your cloud and safely merge entries. Your local file path stays unchanged."
            }
            SyncSetupIntent::UploadNew => {
                "Upload this vault as a new .kdbx file in your cloud. Your local file path stays unchanged."
            }
        };

        let primary_label = if self.syncing {
            "Syncing..."
        } else if self.sync_configured || current_kind == SyncBackendKind::WebDav {
            "Save & Sync Now"
        } else if self.sync_intent == SyncSetupIntent::LinkExisting {
            "Link & Merge Now"
        } else {
            "Upload & Enable Sync"
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("sync-setup-back")
                            .ghost()
                            .small()
                            .icon(IconName::ArrowLeft)
                            .label(if self.sync_configured {
                                "Back to Sync Status"
                            } else {
                                "All Sync Services"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.last_error = None;
                                this.sync_mode = if this.sync_configured {
                                    SyncViewMode::Connected
                                } else {
                                    SyncViewMode::Overview
                                };
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(hsla(0.475, 0.55, 0.45, 0.14))
                            .text_xs()
                            .font_medium()
                            .text_color(detail_label_color(is_dark))
                            .child(SharedString::from(current_kind.label())),
                    ),
            )
            .child(
                grouped_card(secondary, border)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_3p5()
                            .p_4()
                            .when(show_intent_picker, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            segmented_track(is_dark)
                                                .w_full()
                                                .child(segmented_option(
                                                    "sync-intent-link",
                                                    "Link existing file",
                                                    None,
                                                    self.sync_intent
                                                        == SyncSetupIntent::LinkExisting,
                                                    true,
                                                    is_dark,
                                                    fg,
                                                    muted_fg,
                                                    cx.listener(|this, _, window, cx| {
                                                        this.set_sync_intent(
                                                            SyncSetupIntent::LinkExisting,
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                                .child(segmented_option(
                                                    "sync-intent-upload",
                                                    "Upload as new file",
                                                    None,
                                                    self.sync_intent == SyncSetupIntent::UploadNew,
                                                    true,
                                                    is_dark,
                                                    fg,
                                                    muted_fg,
                                                    cx.listener(|this, _, window, cx| {
                                                        this.set_sync_intent(
                                                            SyncSetupIntent::UploadNew,
                                                            window,
                                                            cx,
                                                        );
                                                    }),
                                                )),
                                        )
                                        .child(
                                            div().text_xs().text_color(muted_fg).child(intent_desc),
                                        ),
                                )
                            })
                            .child(provider_fields),
                    )
                    .child(grouped_divider(border))
                    .child(setting_row(
                        "Automatic background sync",
                        Some(SharedString::from(
                            "Sync on unlock, on focus, after saving, and periodically.",
                        )),
                        Switch::new("set-auto-sync")
                            .checked(self.auto_sync)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.auto_sync = *v;
                                cx.notify();
                            })),
                        fg,
                        muted_fg,
                    ))
                    .when_some(self.last_error.clone(), |c, err| {
                        c.child(
                            div().px_4().pb_3().child(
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
                            ),
                        )
                    })
                    .child(grouped_divider(border))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_4()
                            .py_3()
                            .child(div().when(self.sync_configured, |row| {
                                row.child(
                                    Button::new("set-sync-disconnect")
                                        .ghost()
                                        .small()
                                        .icon(IconName::Unlink)
                                        .label("Disconnect")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.disconnect_sync_clicked(cx);
                                        })),
                                )
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("set-sync-save")
                                            .outline()
                                            .small()
                                            .label("Save Only")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_sync_clicked(false, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("set-sync-save-now")
                                            .primary()
                                            .small()
                                            .icon(IconName::RefreshCw)
                                            .label(primary_label)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !this.syncing {
                                                    this.save_sync_clicked(true, cx);
                                                }
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    fn render_sync_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted_fg = cx.theme().muted_foreground;

        let body = match self.sync_mode {
            SyncViewMode::Overview => self.render_sync_overview(cx).into_any_element(),
            SyncViewMode::Connected => self.render_sync_connected(cx).into_any_element(),
            SyncViewMode::Setup => self.render_sync_setup(cx).into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_lg().font_semibold().child("Sync"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .child("Keep your KDBX vault automatically merged across computers and phones."),
                            ),
                    )
                    .child(
                        Button::new("sync-open-guide")
                            .ghost()
                            .small()
                            .icon(IconName::ExternalLink)
                            .label("Sync Guide")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(err) = open_in_browser(SYNC_GUIDE_URL) {
                                    this.last_error = Some(err.to_string());
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .child(body)
    }

    fn render_security_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let os_auth_card = self.render_os_auth_card(cx);

        let clip_secs = self.clipboard_clear_secs;
        let clip_options: Vec<_> = [
            (keepassz_core::config::CLIPBOARD_CLEAR_SECS, "90s"),
            (0, "Never"),
        ]
        .into_iter()
        .map(|(val, label)| {
            segmented_option(
                format!("sec-clip-{val}"),
                label,
                None,
                clip_secs == val,
                false,
                is_dark,
                fg,
                muted_fg,
                cx.listener(move |this, _, _, cx| {
                    this.clipboard_clear_secs = val;
                    cx.emit(SettingsEvent::SetSecurity {
                        clipboard_clear_secs: this.clipboard_clear_secs,
                        auto_lock_minutes: this.auto_lock_minutes,
                    });
                    cx.notify();
                }),
            )
        })
        .collect();

        let lock_mins = self.auto_lock_minutes;
        let lock_options: Vec<_> = [
            (5u64, "5m"),
            (15, "15m"),
            (30, "30m"),
            (60, "60m"),
            (0, "Never"),
        ]
        .into_iter()
        .map(|(val, label)| {
            segmented_option(
                format!("sec-lock-{val}"),
                label,
                None,
                lock_mins == val,
                false,
                is_dark,
                fg,
                muted_fg,
                cx.listener(move |this, _, _, cx| {
                    this.auto_lock_minutes = val;
                    cx.emit(SettingsEvent::SetSecurity {
                        clipboard_clear_secs: this.clipboard_clear_secs,
                        auto_lock_minutes: this.auto_lock_minutes,
                    });
                    cx.notify();
                }),
            )
        })
        .collect();

        let clip_description = if clipboard_clear_needs_focus(cx) {
            "Automatically erase copied passwords and codes. On GNOME, only the focused window can \
             change the clipboard, so a copied value may not be erased while KeePassZ is in the \
             background."
        } else {
            "Automatically erase copied passwords and codes."
        };
        let timeouts_card = grouped_card(secondary, border)
            .child(setting_row(
                "Clear clipboard",
                Some(SharedString::from(clip_description)),
                segmented_track(is_dark).children(clip_options),
                fg,
                muted_fg,
            ))
            .child(grouped_divider(border))
            .child(setting_row(
                "Auto-lock on inactivity",
                Some(SharedString::from(
                    "Lock the vault automatically after being idle.",
                )),
                segmented_track(is_dark).children(lock_options),
                fg,
                muted_fg,
            ));

        div()
            .flex()
            .flex_col()
            .gap_5()
            .child(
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
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(settings_group_label("Quick Unlock", muted_fg))
                    .child(os_auth_card),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(settings_group_label("Clipboard & Auto-Lock", muted_fg))
                    .child(timeouts_card),
            )
    }

    fn render_about_section(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let bg = theme.background;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let is_dark = theme.is_dark();

        div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .pt_12()
            .gap_3()
            .child(render_hero_padlock(
                52.0,
                false,
                bg,
                is_dark,
                HeroPadlockState::Static,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_semibold()
                            .text_color(fg)
                            .child("KeePassZ"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted_fg)
                            .font_features(tabular_font_features())
                            .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
                    ),
            )
    }
}

fn join_names(names: &[String]) -> String {
    match names.len() {
        0 => String::new(),
        1 => names[0].clone(),
        2 => format!("{} and {}", names[0], names[1]),
        _ => format!("{} browsers", names.len()),
    }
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
        let fg = cx.theme().foreground;
        let narrow = window.viewport_size().width < px(760.0);

        let nav_general = self.nav_item(
            "set-nav-general",
            SettingsSection::General,
            "General",
            IconName::Settings,
            hsla(0.92, 0.72, 0.56, 0.16),
            hsla(0.92, 0.78, 0.62, 1.0),
            cx,
        );
        let nav_vault = self.nav_item(
            "set-nav-vault",
            SettingsSection::Vault,
            "Vault",
            IconName::KeyRound,
            hsla(0.48, 0.65, 0.45, 0.16),
            hsla(0.48, 0.72, 0.48, 1.0),
            cx,
        );
        let nav_sync = self.nav_item(
            "set-nav-sync",
            SettingsSection::Sync,
            "Sync",
            IconName::Cloud,
            hsla(0.58, 0.78, 0.54, 0.16),
            hsla(0.58, 0.82, 0.60, 1.0),
            cx,
        );
        let nav_browser = self.nav_item(
            "set-nav-browser",
            SettingsSection::Browser,
            "Browser",
            IconName::Puzzle,
            hsla(0.75, 0.60, 0.58, 0.16),
            hsla(0.75, 0.66, 0.66, 1.0),
            cx,
        );
        let nav_security = self.nav_item(
            "set-nav-security",
            SettingsSection::Security,
            "Security",
            IconName::Lock,
            hsla(0.10, 0.82, 0.52, 0.16),
            hsla(0.10, 0.85, 0.56, 1.0),
            cx,
        );
        let nav_about = self.nav_item(
            "set-nav-about",
            SettingsSection::About,
            "About",
            IconName::Info,
            hsla(0.42, 0.65, 0.46, 0.16),
            hsla(0.42, 0.70, 0.50, 1.0),
            cx,
        );

        let active_section = match self.section {
            SettingsSection::General => self.render_general_section(cx).into_any_element(),
            SettingsSection::Vault => self.render_vault_section(cx).into_any_element(),
            SettingsSection::Sync => self.render_sync_section(cx).into_any_element(),
            SettingsSection::Browser => self.render_browser_section(cx).into_any_element(),
            SettingsSection::Security => self.render_security_section(cx).into_any_element(),
            SettingsSection::About => self.render_about_section(cx).into_any_element(),
        };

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
                            .child(div().text_sm().font_semibold().child("Settings")),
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
                                    .w(px(212.0))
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
                            .px_8()
                            .py_6()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .w_full()
                                    .max_w(px(660.0))
                                    .gap_5()
                                    .child(active_section),
                            ),
                    ),
            )
            .with_animation(
                "settings-screen-enter",
                Animation::new(Duration::from_millis(160)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
                |el, delta| el.opacity(delta).top(px(8.0 * (1.0 - delta))),
            )
    }
}

/// Whether the compositor only lets the focused window change the clipboard, so the timed clear
/// can fail while KeePassZ is in the background. That is Mutter (GNOME, and Pantheon's Gala,
/// which is built on it) on Wayland; the other major compositors and X11 accept the change.
fn clipboard_clear_needs_focus(cx: &App) -> bool {
    cx.compositor_name() == "Wayland"
        && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| {
            desktops.split(':').any(|desktop| {
                desktop.eq_ignore_ascii_case("GNOME") || desktop.eq_ignore_ascii_case("Pantheon")
            })
        })
}
