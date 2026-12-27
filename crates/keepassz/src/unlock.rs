mod migration;

use std::cell::Cell;
#[cfg(target_os = "macos")]
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::Utc;
use gpui_kit::assets::IconName;
use gpui_kit::base::{SelectableText, StyledExt as _};
#[cfg(target_os = "macos")]
use gpui_kit::canvas;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Escape as InputEscape, Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    spinner::Spinner,
};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, AppContext as _, ClipboardItem, Context, Entity,
    EventEmitter, FocusHandle, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px, relative,
};
use gpui_kit::{Bounds, Pixels, Point};
use keepassz_auth::fingerprint::{self, RetryHint};
use keepassz_auth::persist::HelloKey;
use keepassz_auth::{AuthError, DialogMethods, Method, Purpose, SealedSecret};
use keepassz_core::{
    AppConfig, DROPBOX_REDIRECT_URI, DropboxBackend, GoogleDriveBackend, ImportReport,
    ImportSource, ONEDRIVE_REDIRECT_URI, OneDriveBackend, RemoteVaultFile, SyncBackendConfig,
    SyncBackendKind, SyncError, SyncProfile, SyncState, Vault, begin_dropbox_oauth,
    begin_google_oauth, begin_onedrive_oauth, build_backend, default_dropbox_app_key,
    default_google_client_id, default_google_client_secret, default_onedrive_client_id,
    detect_synced_folder, estimate_strength, sync::sha256_hex,
};
use secrecy::SecretString;

use crate::brand_icon::{
    HeroPadlockState, PADLOCK_POP_SECS, PadlockPose, eval_open_pose, render_hero_padlock,
};
#[cfg(target_os = "macos")]
use crate::embedded_touch_id::{self, EMBEDDED_VIEW_PT, EmbeddedTouchId};
use crate::i18n::{self, tr, ts};
use crate::os_auth;
use crate::paint_scale::{ScaleOrigin, paint_scale};
use crate::quick_unlock_store::StoredQuickUnlock;
use crate::ui_helpers::{
    OAUTH_RETRY_COOLDOWN, auth_method_icon, open_browser_url, strength_badge, strength_bar,
};
use crate::window_chrome::{self, TOP_BAR_HEIGHT};

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// The lock screen's padlock.
const HERO_MARK_SIZE: f32 = 68.0;
/// The fingerprint view's fingerprint (circle).
const FINGERPRINT_HERO_SIZE: f32 = 88.0;

/// Mismatches before the lock screen stops waiting for a finger (as `pam_fprintd`), so the
/// reader's own attempts aren't used up: Touch ID then wants the login password.
const MAX_FINGERPRINT_MISMATCHES: u8 = 3;

/// The lock screen's in-app fingerprint ([`Method::Fingerprint`] on Linux, through fprintd).
#[derive(Default)]
struct FingerprintUi {
    /// The reader (for wording) and what polkit's dialog offers, probed once per lock screen.
    probe: Option<(Option<fingerprint::Reader>, DialogMethods)>,
    probing: bool,
    status: FingerprintStatus,
    no_matches: u8,
    /// A verification holds the reader until its `Done` event arrives.
    running: bool,
    /// Dropping it cancels the running verification.
    cancel: Option<async_channel::Sender<()>>,
    task: Option<Task<()>>,
}

/// The lock screen's native macOS inline Touch ID (`LAAuthenticationView`).
#[cfg(target_os = "macos")]
#[derive(Default)]
struct MacTouchIdUi {
    active: Option<EmbeddedTouchId>,
    /// Mirror of `active`'s `NSView` so the GPUI `canvas` prepaint callback keeps its frame
    /// locked to the slot on every resize / zoom / animation tick without a 1-frame lag.
    mounted_view: Rc<RefCell<Option<objc2::rc::Retained<objc2_app_kit::NSView>>>>,
    slot_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    task: Option<Task<()>>,
    /// `(vault_path, for_se_decrypt)` that `active` was created for; if either changes, re-arm.
    armed_key: Option<(PathBuf, bool)>,
    /// Set when `LAAuthenticationView` cannot evaluate (clamshell mode without Touch ID / Apple
    /// Watch, or too many mismatches); falls back to the standard system dialog button.
    fallback_to_button: bool,
    no_matches: u8,
    sync_scheduled: Rc<Cell<bool>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum FingerprintStatus {
    #[default]
    Ready,
    Hint(RetryHint),
    /// Stopped after too many mismatches, until the next lock.
    TooManyAttempts,
    /// The reader wants the login password first (Touch ID lockout / after boot).
    PasswordRequired,
    /// Lid closed, reader busy or gone: tried again when the window is activated next.
    Paused,
}

fn retry_hint_text(hint: RetryHint) -> SharedString {
    tr(match hint {
        RetryHint::Rescan => "unlock.retry_rescan",
        RetryHint::TooShort => "unlock.retry_too_short",
        RetryHint::NotCentered => "unlock.retry_not_centered",
        RetryHint::RemoveFinger => "unlock.retry_remove_finger",
        RetryHint::TooFast => "unlock.retry_too_fast",
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WizardStep {
    Welcome,
    ImportSource,
    ImportFile(ImportSource),
    /// Route A (new) — Step 2: Vault name & save location.
    CreateDetails,
    /// Route A (new) — Step 3: Master password & confirmation.
    CreatePassword,
    /// Route B (existing) — Step 2: Where is your vault? (This computer / Google Drive / Dropbox / OneDrive / WebDAV).
    ExistingSource,
    /// Route B-local — Step 3: Pick a `.kdbx` file.
    LocalFile,
    /// Route B-local — Step 4: Unlock chosen local vault.
    LocalUnlock,
    /// Route B-cloud — Step 3: Connect provider & pick remote `.kdbx`.
    CloudConnect,
    /// Route B-cloud — Step 4: Master password & local copy location.
    CloudUnlock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnlockScreen {
    QuickUnlock,
    Wizard(WizardStep),
}

pub struct UnlockedVault {
    pub path: PathBuf,
    pub vault: Vault,
    /// SHA-256 of the file as `vault` last saw it (opened, saved, or synced). Saves merge in
    /// whatever another app wrote when the file no longer matches.
    pub disk_sha256: Option<String>,
    pub master_password: SecretString,
    pub keyfile: Option<PathBuf>,
    /// Optional sync profile automatically attached (e.g., when opened via cloud setup).
    pub initial_sync_profile: Option<SyncProfile>,
    /// Post-unlock zoom duration in milliseconds if unlocked from QuickUnlock (`None` for wizard).
    pub reveal_sweep_ms: Option<u64>,
    pub import_report: Option<ImportReport>,
}

/// Credentials of a vault to re-open after OS authentication (Quick Unlock): sealed in memory
/// from earlier in this session, or saved on this PC (Windows, Keep after restart).
#[derive(Clone)]
pub struct QuickUnlockTicket {
    pub path: PathBuf,
    pub keyfile: Option<PathBuf>,
    secret: TicketSecret,
}

#[derive(Clone)]
enum TicketSecret {
    /// This session's master password; the OS confirms the user. Dropped when the app quits.
    Memory(Arc<SealedSecret>),
    /// The same, and the unlock creates the Windows Hello key that keeps it after a restart
    /// (Windows Hello verifies the user while doing so).
    MemoryKeep(Arc<SealedSecret>),
    /// Saved on this PC; Windows Hello opens it.
    Saved {
        key: Arc<HelloKey>,
        sealed_password: Arc<Vec<u8>>,
    },
}

impl QuickUnlockTicket {
    pub fn seal(path: PathBuf, password: &SecretString, keyfile: Option<PathBuf>) -> Option<Self> {
        Some(Self {
            path,
            keyfile,
            secret: TicketSecret::Memory(Arc::new(SealedSecret::seal(password)?)),
        })
    }

    /// The vault kept after a restart, if any.
    pub fn saved(stored: &StoredQuickUnlock) -> Option<Self> {
        let vault = stored.vault.as_ref()?;
        Some(Self {
            path: vault.path.clone(),
            keyfile: vault.keyfile.clone(),
            secret: TicketSecret::Saved {
                key: Arc::clone(&stored.key),
                sealed_password: Arc::clone(&vault.sealed_password),
            },
        })
    }

    /// This session's ticket, set to also keep the password after a restart.
    pub fn keeping_after_restart(self) -> Self {
        let secret = match self.secret {
            TicketSecret::Memory(sealed) => TicketSecret::MemoryKeep(sealed),
            other => other,
        };
        Self { secret, ..self }
    }
}

/// OS authentication for a Quick Unlock went through.
enum QuickAuthorized {
    /// The OS confirmed the user: the ticket's sealed password opens the vault.
    Confirmed,
    /// The Windows Hello key was created: keep the password with it, then open the vault.
    KeyCreated(HelloKey),
    /// Windows Hello opened the saved password.
    Opened(SecretString),
}

pub enum UnlockEvent {
    Unlocked,
    /// Quick Unlock credentials no longer open the vault (password changed / keyfile moved).
    QuickUnlockInvalid,
    /// The Windows Hello key was created and the password kept with it (Keep after restart).
    QuickUnlockKept(StoredQuickUnlock),
    /// The Windows Hello key of the saved password is gone (Windows Hello or the TPM was reset).
    QuickUnlockKeyLost,
    /// The user navigated to the vault switcher or setup wizard (leaves any transient
    /// browser-triggered unlock flow).
    UserNavigated,
    OAuthAppUpdated {
        dropbox_app_key: String,
        google_client_id: String,
        google_client_secret: String,
        onedrive_client_id: String,
    },
}

pub struct UnlockView {
    screen: UnlockScreen,
    /// Whether this is the cold-launch first unlock of the app (slower, richer motion) versus a
    /// same-session re-unlock (brisker tempo).
    cold_launch: bool,
    /// Whether at least one vault was configured before entering the wizard (shows "Back to Unlock").
    has_configured_vault: bool,
    recent_vaults: Vec<PathBuf>,
    sync_label_hint: Option<String>,
    browser_unlock_hint: Option<String>,
    show_keyfile: bool,
    show_vault_switcher: bool,
    show_manual_local_path: bool,
    /// Tracks whether the user explicitly chose a custom save location during vault creation.
    create_path_customized: bool,
    /// Incremented on wizard step transitions for clean subtle enter motion.
    wizard_transition_gen: u64,
    staged_import: Option<migration::StagedImport>,
    copied_export_url: Option<(&'static str, u64)>,
    copied_export_url_seq: u64,

    open_path_input: Entity<InputState>,
    open_password_input: Entity<InputState>,
    open_keyfile_input: Entity<InputState>,
    create_name_input: Entity<InputState>,
    create_path_input: Entity<InputState>,
    create_password_input: Entity<InputState>,
    create_confirm_input: Entity<InputState>,

    // Background unlock / create state (prevents Argon2 from freezing the UI thread)
    unlocking: bool,
    /// Active padlock mechanical opening `(started_at, time_scale)`. For OS auth (fingerprint /
    /// Touch ID / Windows Hello), only begins *after* the OS confirms authentication.
    padlock_opening: Option<(Instant, f32)>,
    /// When authentication fails, snaps the padlock smoothly back from the exact pose reached.
    padlock_revert: Option<(PadlockPose, Instant)>,
    /// Laid-out bounds of the lock screen's hero (padlock), the focal point of the unlock zoom.
    hero_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// While the root plays the post-unlock zoom: the hero's own extra paint scale. The screen
    /// then leaves its background to the root, which fades it without scaling it.
    reveal_hero_scale: Option<f32>,
    unlock_status: String,
    error_shake_gen: u64,

    // Cloud setup state
    cloud_kind: SyncBackendKind,
    cloud_busy: bool,
    cloud_oauth_in_progress: bool,
    cloud_oauth_cooldown: bool,
    cloud_oauth_seq: u64,
    cloud_oauth_cancel: Option<Arc<AtomicBool>>,
    cloud_oauth_url: Option<String>,
    cloud_oauth_copied: bool,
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
    /// The user chose the master password although Quick Unlock is offered.
    password_mode: bool,
    /// Lock-screen mode focus was last moved for (`true` = OS authentication), so focus follows
    /// mode changes without being pulled back on every frame.
    focused_quick_mode: Option<bool>,
    focus_handle: FocusHandle,
    fingerprint: FingerprintUi,
    #[cfg(target_os = "macos")]
    mac_touch_id: MacTouchIdUi,
    /// The vault opened; this screen only remains for the reveal animation.
    unlocked: bool,
    _subscriptions: Vec<Subscription>,
}

impl Drop for UnlockView {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        self.stop_mac_touch_id();
        if let Some(flag) = self.cloud_oauth_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

impl EventEmitter<UnlockEvent> for UnlockView {}

impl UnlockView {
    pub fn new(
        initial_path: Option<PathBuf>,
        cold_launch: bool,
        app_config: &AppConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let recent_vaults = app_config.recent_vaults.clone();
        let active_path = initial_path.or_else(|| recent_vaults.first().cloned());
        let sync_label_hint = active_path.as_deref().and_then(|p| {
            app_config
                .get_sync_profile(p)
                .map(|prof| prof.backend.kind().label().to_string())
                .or_else(|| {
                    detect_synced_folder(p).map(|f| {
                        rust_i18n::t!("unlock.sync_folder_hint", provider = f.provider.label())
                            .into_owned()
                    })
                })
        });
        let default_open = active_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let default_new_path = default_vault_save_path("Personal.kdbx")
            .display()
            .to_string();

        let has_configured_vault = !default_open.is_empty();
        let screen = if has_configured_vault {
            UnlockScreen::QuickUnlock
        } else {
            UnlockScreen::Wizard(WizardStep::Welcome)
        };

        let gd_cid = if !app_config.oauth_google_client_id.is_empty() {
            app_config.oauth_google_client_id.clone()
        } else {
            default_google_client_id()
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
                .placeholder(tr("unlock.master_password_placeholder"))
        });
        let open_keyfile_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("unlock.keyfile_path_placeholder"))
        });

        let create_name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Personal")
                .default_value("Personal")
        });
        let create_path_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/path/to/Personal.kdbx")
                .default_value(default_new_path)
        });
        let create_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr("unlock.create_password_placeholder"))
        });
        let create_confirm_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr("unlock.confirm_password_placeholder"))
        });

        let cloud_app_key = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("settings.sync.gd_client_id"))
                .default_value(gd_cid)
        });
        let cloud_client_secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr("unlock.google_secret_optional_placeholder"))
                .default_value(gd_csec)
        });
        let cloud_remote_path =
            cx.new(|cx| InputState::new(window, cx).placeholder("Personal.kdbx"));
        let cloud_file_id = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("unlock.google_file_id_optional_placeholder"))
        });
        let cloud_webdav_url = cx.new(|cx| {
            InputState::new(window, cx).placeholder("https://cloud.example.com/dav/Vault.kdbx")
        });
        let cloud_webdav_user =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("field.username")));
        let cloud_webdav_pass = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr("field.password"))
        });
        let cloud_local_cache = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("unlock.local_kdbx_placeholder"))
                .default_value(
                    default_vault_save_path(DEFAULT_VAULT_FILENAME)
                        .display()
                        .to_string(),
                )
        });
        let cloud_password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(tr("unlock.master_password_placeholder"))
        });

        let sub_open = cx.subscribe_in(&open_password_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.submit_open(window, cx);
            }
        });
        let sub_create_name = cx.subscribe_in(
            &create_name_input,
            window,
            |this, input, ev, window, cx| match ev {
                InputEvent::Change => {
                    if !this.create_path_customized {
                        let raw = input.read(cx).value().trim().to_string();
                        let filename = sanitize_vault_filename(&raw);
                        let next_path = default_vault_save_path(&filename).display().to_string();
                        this.create_path_input
                            .update(cx, |s, cx| s.set_value(next_path, window, cx));
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.advance_to_create_password(window, cx);
                }
                _ => {}
            },
        );
        let sub_create_pw = cx.subscribe_in(
            &create_password_input,
            window,
            |this, _, ev, window, cx| match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    this.create_confirm_input
                        .update(cx, |s, cx| s.focus(window, cx));
                }
                _ => {}
            },
        );
        let sub_create_confirm =
            cx.subscribe_in(&create_confirm_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_create(window, cx);
                }
            });
        let sub_local_path =
            cx.subscribe_in(&open_path_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && matches!(this.screen, UnlockScreen::Wizard(WizardStep::LocalFile))
                {
                    this.advance_to_local_unlock(window, cx);
                }
            });
        let sub_cloud_pw = cx.subscribe_in(&cloud_password, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.submit_cloud_open(window, cx);
            }
        });

        let focus_handle = cx.focus_handle();
        if matches!(screen, UnlockScreen::QuickUnlock) {
            open_password_input.update(cx, |state, cx| state.focus(window, cx));
        } else {
            window.focus(&focus_handle, cx);
        }

        Self {
            screen,
            cold_launch,
            has_configured_vault,
            recent_vaults,
            sync_label_hint,
            browser_unlock_hint: None,
            show_keyfile: false,
            show_vault_switcher: false,
            show_manual_local_path: false,
            create_path_customized: false,
            wizard_transition_gen: 0,
            staged_import: None,
            copied_export_url: None,
            copied_export_url_seq: 0,
            open_path_input,
            open_password_input,
            open_keyfile_input,
            create_name_input,
            create_path_input,
            create_password_input,
            create_confirm_input,
            unlocking: false,
            padlock_opening: None,
            padlock_revert: None,
            hero_bounds: Rc::new(Cell::new(None)),
            reveal_hero_scale: None,
            unlock_status: String::new(),
            error_shake_gen: 0,
            cloud_kind: SyncBackendKind::GoogleDrive,
            cloud_busy: false,
            cloud_oauth_in_progress: false,
            cloud_oauth_cooldown: false,
            cloud_oauth_seq: 0,
            cloud_oauth_cancel: None,
            cloud_oauth_url: None,
            cloud_oauth_copied: false,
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
            password_mode: false,
            focused_quick_mode: None,
            focus_handle,
            fingerprint: FingerprintUi::default(),
            #[cfg(target_os = "macos")]
            mac_touch_id: MacTouchIdUi::default(),
            unlocked: false,
            _subscriptions: vec![
                cx.observe_window_activation(window, |this, window, cx| {
                    this.on_window_activation(window, cx);
                }),
                sub_open,
                sub_create_name,
                sub_create_pw,
                sub_create_confirm,
                sub_local_path,
                sub_cloud_pw,
            ],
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

    pub fn set_browser_unlock_hint(&mut self, hint: Option<String>, cx: &mut Context<Self>) {
        if self.browser_unlock_hint != hint {
            self.browser_unlock_hint = hint;
            cx.notify();
        }
    }

    /// Quick Unlock applies to the vault currently shown on the lock screen.
    fn quick_offer(&self, cx: &Context<Self>) -> Option<(QuickUnlockTicket, Method)> {
        let (ticket, method) = self.quick_unlock.as_ref()?;
        let current = self.open_path_input.read(cx).value().trim().to_string();
        (matches!(self.screen, UnlockScreen::QuickUnlock) && Path::new(&current) == ticket.path)
            .then(|| (ticket.clone(), *method))
    }

    /// The lock screen leads with OS authentication (the button for its dialog, or the
    /// fingerprint view): Quick Unlock is offered and the user hasn't switched to the master
    /// password (or been switched to it because the reader can't be used).
    fn quick_mode(&self, cx: &Context<Self>) -> bool {
        !self.password_mode && self.quick_offer(cx).is_some()
    }

    /// Switch to the master password field, optionally typing `initial` into it (typing on the
    /// OS-authentication screen goes straight to the password).
    fn use_master_password(
        &mut self,
        initial: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_os = "macos")]
        self.stop_mac_touch_id();
        self.password_mode = true;
        self.focused_quick_mode = Some(false);
        self.error_message = None;
        self.open_password_input.update(cx, |s, cx| {
            s.focus(window, cx);
            if let Some(text) = initial {
                s.insert(text, window, cx);
            }
        });
        cx.notify();
    }

    /// Back to OS authentication from the master password field (and start it right away when
    /// `prompt` is set).
    fn use_quick_unlock(&mut self, prompt: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking {
            return;
        }
        self.password_mode = false;
        self.show_keyfile = false;
        self.error_message = None;
        self.open_password_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.focused_quick_mode = Some(true);
        window.focus(&self.focus_handle, cx);
        if prompt {
            self.start_quick_unlock(window, cx);
        }
        cx.notify();
    }

    /// Keys on the OS-authentication screen: `Enter` / `Space` start it, typing or pasting
    /// switches to the master password with that text.
    fn on_quick_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.quick_mode(cx) || self.unlocking {
            return;
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let plain = !m.control && !m.alt && !m.platform && !m.function;
        let inline_biometric = self.in_app_fingerprint(cx) || self.embedded_touch_id(cx);
        match ks.key.as_str() {
            // The inline biometric views have nothing to press (`Space` types, as any character).
            "enter" if inline_biometric => {}
            "enter" | "space" if plain && !m.shift && !inline_biometric => {
                cx.stop_propagation();
                self.start_quick_unlock(window, cx);
            }
            "v" if (m.control || m.platform) && !m.alt => {
                cx.stop_propagation();
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .map(|t| t.trim_end_matches(['\r', '\n']).to_string());
                self.use_master_password(text, window, cx);
            }
            _ if plain => {
                if let Some(text) = ks
                    .key_char
                    .as_ref()
                    .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                {
                    cx.stop_propagation();
                    self.use_master_password(Some(text.clone()), window, cx);
                }
            }
            _ => {}
        }
    }

    fn goto_wizard(&mut self, step: WizardStep, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking || self.cloud_busy {
            return;
        }
        #[cfg(target_os = "macos")]
        self.stop_mac_touch_id();
        self.cancel_cloud_oauth(cx);
        if !matches!(step, WizardStep::CreateDetails | WizardStep::CreatePassword) {
            self.staged_import = None;
            self.create_password_input
                .update(cx, |s, cx| s.set_value("", window, cx));
            self.create_confirm_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.screen = UnlockScreen::Wizard(step);
        self.show_vault_switcher = false;
        self.browser_unlock_hint = None;
        self.error_message = None;
        self.wizard_transition_gen += 1;
        cx.emit(UnlockEvent::UserNavigated);

        match step {
            WizardStep::CreateDetails => {
                self.create_name_input
                    .update(cx, |s, cx| s.focus(window, cx));
            }
            WizardStep::CreatePassword => {
                self.create_password_input
                    .update(cx, |s, cx| s.focus(window, cx));
            }
            WizardStep::LocalUnlock => {
                self.open_password_input.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                    s.focus(window, cx);
                });
            }
            WizardStep::CloudUnlock => {
                self.cloud_password.update(cx, |s, cx| s.focus(window, cx));
            }
            _ => {
                window.focus(&self.focus_handle, cx);
            }
        }
        cx.notify();
    }

    fn return_to_quick_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking || self.cloud_busy {
            return;
        }
        self.cancel_cloud_oauth(cx);
        self.screen = UnlockScreen::QuickUnlock;
        self.show_vault_switcher = false;
        self.error_message = None;
        self.open_password_input
            .update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn advance_to_create_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path_str = self.create_path_input.read(cx).value().trim().to_string();
        if path_str.is_empty() {
            self.error_message = Some(ts("unlock.error_choose_save_location"));
            cx.notify();
            return;
        }
        let mut path = PathBuf::from(&path_str);
        if path.extension().is_none() {
            path.set_extension("kdbx");
        }
        if path.exists() {
            self.error_message = Some(
                rust_i18n::t!(
                    "unlock.error_file_exists_choose_other",
                    path = compact_display_path(&path)
                )
                .into_owned(),
            );
            cx.notify();
            return;
        }
        self.goto_wizard(WizardStep::CreatePassword, window, cx);
    }

    fn advance_to_local_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path_str = self.open_path_input.read(cx).value().trim().to_string();
        if path_str.is_empty() {
            self.error_message = Some(ts("unlock.error_choose_kdbx_first"));
            cx.notify();
            return;
        }
        let path = PathBuf::from(&path_str);
        if !path.is_file() {
            self.error_message = Some(ts("unlock.error_kdbx_not_found"));
            cx.notify();
            return;
        }
        self.show_keyfile = false;
        self.goto_wizard(WizardStep::LocalUnlock, window, cx);
    }

    fn advance_to_cloud_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.cloud_kind {
            SyncBackendKind::Dropbox => {
                if self.cloud_access_token.is_empty() && self.cloud_refresh_token.is_empty() {
                    self.error_message = Some(ts("settings.sync.dbx_signin_first"));
                    cx.notify();
                    return;
                }
                let remote = self.cloud_remote_path.read(cx).value().trim().to_string();
                if remote.is_empty() {
                    self.error_message = Some(ts("unlock.error_select_dbx_path"));
                    cx.notify();
                    return;
                }
                let name = cloud_local_filename(&remote, false);
                self.cloud_local_cache.update(cx, |s, cx| {
                    s.set_value(
                        default_vault_save_path(&name).display().to_string(),
                        window,
                        cx,
                    );
                });
            }
            SyncBackendKind::GoogleDrive => {
                if self.cloud_access_token.is_empty() && self.cloud_refresh_token.is_empty() {
                    self.error_message = Some(ts("settings.sync.gd_signin_first"));
                    cx.notify();
                    return;
                }
                let name = self.cloud_remote_path.read(cx).value().trim().to_string();
                let fid = self.cloud_file_id.read(cx).value().trim().to_string();
                if name.is_empty() && fid.is_empty() {
                    self.error_message = Some(ts("unlock.error_select_gd_file"));
                    cx.notify();
                    return;
                }
                let local_name = cloud_local_filename(&name, false);
                self.cloud_local_cache.update(cx, |s, cx| {
                    s.set_value(
                        default_vault_save_path(&local_name).display().to_string(),
                        window,
                        cx,
                    );
                });
            }
            SyncBackendKind::OneDrive => {
                if self.cloud_access_token.is_empty() && self.cloud_refresh_token.is_empty() {
                    self.error_message = Some(ts("settings.sync.od_signin_first"));
                    cx.notify();
                    return;
                }
                let remote = self.cloud_remote_path.read(cx).value().trim().to_string();
                let item_id = self.cloud_file_id.read(cx).value().trim().to_string();
                if remote.is_empty() && item_id.is_empty() {
                    self.error_message = Some(ts("unlock.error_select_od_path"));
                    cx.notify();
                    return;
                }
                let name = cloud_local_filename(&remote, false);
                self.cloud_local_cache.update(cx, |s, cx| {
                    s.set_value(
                        default_vault_save_path(&name).display().to_string(),
                        window,
                        cx,
                    );
                });
            }
            SyncBackendKind::WebDav => {
                let url = self.cloud_webdav_url.read(cx).value().trim().to_string();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    self.error_message = Some(ts("unlock.error_valid_webdav_url"));
                    cx.notify();
                    return;
                }
                let name = cloud_local_filename(&url, true);
                self.cloud_local_cache.update(cx, |s, cx| {
                    s.set_value(
                        default_vault_save_path(&name).display().to_string(),
                        window,
                        cx,
                    );
                });
            }
        }
        self.goto_wizard(WizardStep::CloudUnlock, window, cx);
    }

    /// Unlock with OS authentication (fingerprint / Touch ID / Windows Hello) using the
    /// sealed credentials from the previous unlock, or the ones saved on this PC (Windows Hello
    /// opens them). With the in-app fingerprint, this is polkit's dialog for what the reader
    /// can't do (face, security key, login password).
    fn start_quick_unlock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.unlocking || self.cloud_busy {
            return;
        }
        let Some((ticket, method)) = self.quick_offer(cx) else {
            return;
        };
        let in_app_fingerprint = self.in_app_fingerprint(cx);
        // Keep the padlock visibly closed while waiting on OS authentication (fingerprint /
        // Touch ID / Windows Hello); the opening animation starts only once the OS approves.
        self.unlocking = true;
        self.padlock_opening = None;
        self.padlock_revert = None;
        self.unlock_status = match method {
            _ if in_app_fingerprint => ts("unlock.status_waiting_auth"),
            Method::Fingerprint => ts("unlock.status_touch_sensor"),
            m => rust_i18n::t!(
                "unlock.status_waiting_method",
                method = i18n::auth_method_label(m).as_ref()
            )
            .into_owned(),
        };
        self.error_message = None;
        #[cfg(target_os = "macos")]
        self.stop_mac_touch_id();
        // polkit's dialog runs pam_fprintd itself: let go of the reader first.
        let reader_released = self.stop_fingerprint();
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            if let Some(released) = reader_released {
                released.await;
            }
            let result = match ticket.secret {
                TicketSecret::Memory(_) => {
                    os_auth::authenticate(Purpose::Unlock, ts("unlock.os_auth_reason"))
                        .await
                        .map(|()| QuickAuthorized::Confirmed)
                }
                TicketSecret::MemoryKeep(_) => os_auth::create_hello_key()
                    .await
                    .map(QuickAuthorized::KeyCreated),
                TicketSecret::Saved {
                    key,
                    sealed_password,
                } => os_auth::open_saved_password(key, sealed_password)
                    .await
                    .map(QuickAuthorized::Opened),
            };
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(authorized) => this.finish_quick_unlock(authorized, window, cx),
                Err(err) => this.quick_unlock_failed(err, method, in_app_fingerprint, window, cx),
            });
        })
        .detach();
    }

    fn quick_unlock_failed(
        &mut self,
        err: AuthError,
        method: Method,
        in_app_fingerprint: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.trigger_padlock_revert();
        self.unlocking = false;
        self.unlock_status.clear();
        self.error_message = match err {
            AuthError::Cancelled => None,
            AuthError::Denied => {
                self.error_shake_gen += 1;
                Some(match method {
                    _ if in_app_fingerprint => ts("unlock.error_verify_retry"),
                    // "Use master password" sits right above.
                    Method::SystemPassword => ts("unlock.error_login_pw_mismatch"),
                    m => rust_i18n::t!(
                        "unlock.error_method_mismatch",
                        method = i18n::auth_method_label(m).as_ref()
                    )
                    .into_owned(),
                })
            }
            // The saved password can't be opened any more: the app drops it, which leaves the
            // master password field.
            AuthError::KeyLost => {
                self.error_shake_gen += 1;
                cx.emit(UnlockEvent::QuickUnlockKeyLost);
                Some(ts("unlock.error_master_pw_needed_again"))
            }
            other => Some(other.to_string()),
        };
        if self.quick_mode(cx) {
            window.focus(&self.focus_handle, cx);
        } else {
            self.open_password_input
                .update(cx, |s, cx| s.focus(window, cx));
        }
        self.sync_fingerprint(window, cx);
        #[cfg(target_os = "macos")]
        self.sync_mac_touch_id(window, cx);
        cx.notify();
    }

    /// The OS (or the in-app fingerprint) verified the user: open the vault with the sealed
    /// master password (keeping it after a restart first, when the Windows Hello key was just
    /// created for that).
    fn finish_quick_unlock(
        &mut self,
        authorized: QuickAuthorized,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((ticket, _)) = self.quick_offer(cx) else {
            self.unlocking = false;
            self.unlock_status.clear();
            cx.notify();
            return;
        };
        let session_password = || match &ticket.secret {
            TicketSecret::Memory(sealed) | TicketSecret::MemoryKeep(sealed) => sealed.unseal(),
            TicketSecret::Saved { .. } => None,
        };
        let password = match authorized {
            QuickAuthorized::Opened(password) => Some(password),
            QuickAuthorized::Confirmed => session_password(),
            QuickAuthorized::KeyCreated(key) => session_password().inspect(|password| {
                if let Some(kept) = StoredQuickUnlock::new(key).with_vault(
                    &ticket.path,
                    password,
                    ticket.keyfile.as_deref(),
                ) {
                    cx.emit(UnlockEvent::QuickUnlockKept(kept));
                }
            }),
        };
        let Some(password) = password else {
            self.trigger_padlock_revert();
            self.unlocking = false;
            self.unlock_status.clear();
            cx.emit(UnlockEvent::QuickUnlockInvalid);
            cx.notify();
            return;
        };
        self.unlock_status = ts("unlock.status_unlocking");
        self.begin_unlock(ticket.path, password, ticket.keyfile, true, window, cx);
    }

    // --------------------------------------------------------- inline Touch ID (macOS)

    /// Whether the lock screen should present macOS's native inline `LAAuthenticationView`
    /// (Touch ID / Apple Watch with no floating system dialog) instead of a button.
    fn embedded_touch_id(&self, cx: &Context<Self>) -> bool {
        #[cfg(target_os = "macos")]
        {
            #[cfg(debug_assertions)]
            if std::env::var("KEEPASSZ_AUTH_MOCK")
                .ok()
                .is_some_and(|v| !v.is_empty())
            {
                return false;
            }
            !self.mac_touch_id.fallback_to_button
                && self
                    .quick_offer(cx)
                    .is_some_and(|(_, method)| method.is_biometric())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = cx;
            false
        }
    }

    #[cfg(target_os = "macos")]
    fn stop_mac_touch_id(&mut self) {
        self.mac_touch_id.task = None;
        self.mac_touch_id.armed_key = None;
        *self.mac_touch_id.mounted_view.borrow_mut() = None;
        if let Some(mut active) = self.mac_touch_id.active.take() {
            active.stop();
        }
    }

    #[cfg(target_os = "macos")]
    fn sync_mac_touch_id(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let offer = self.quick_offer(cx);
        let wanted = self.embedded_touch_id(cx)
            && self.quick_mode(cx)
            && window.is_window_active()
            && !self.unlocking
            && !self.unlocked
            && !self.show_vault_switcher;
        let Some((ticket, _method)) = offer.filter(|_| wanted) else {
            self.stop_mac_touch_id();
            return;
        };

        let for_se_decrypt = matches!(ticket.secret, TicketSecret::Saved { .. });
        let key = (ticket.path.clone(), for_se_decrypt);

        if self.mac_touch_id.active.is_some() {
            if self.mac_touch_id.armed_key.as_ref() != Some(&key) {
                self.stop_mac_touch_id();
            } else {
                if let Some(bounds) = self.mac_touch_id.slot_bounds.get()
                    && let Some(view) = self.mac_touch_id.mounted_view.borrow().as_ref()
                {
                    embedded_touch_id::update_view_frame(view, window, bounds);
                }
                return;
            }
        }

        let Some(bounds) = self
            .mac_touch_id
            .slot_bounds
            .get()
            .filter(|b| f32::from(b.size.width) > 1.0 && f32::from(b.size.height) > 1.0)
        else {
            // Slot bounds aren't measured yet on the first frame; the slot's `canvas` prepaint
            // schedules `sync_mac_touch_id` as soon as it measures the slot.
            return;
        };

        let Some((embedded, rx)) =
            EmbeddedTouchId::attach(window, bounds, for_se_decrypt, "unlock your KeePassZ vault")
        else {
            self.mac_touch_id.fallback_to_button = true;
            cx.notify();
            return;
        };

        *self.mac_touch_id.mounted_view.borrow_mut() = Some(embedded.ns_view());
        self.mac_touch_id.active = Some(embedded);
        self.mac_touch_id.armed_key = Some(key);
        self.mac_touch_id.task = Some(cx.spawn_in(window, async move |this, cx| {
            let outcome = rx.recv().await;
            if let Ok(result) = outcome {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.on_mac_touch_id_result(result, window, cx);
                });
            }
        }));
    }

    #[cfg(target_os = "macos")]
    fn on_mac_touch_id_result(
        &mut self,
        result: Result<(), AuthError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mac_touch_id.task = None;
        self.mac_touch_id.armed_key = None;
        *self.mac_touch_id.mounted_view.borrow_mut() = None;

        match result {
            Ok(()) => {
                if self.unlocking || self.unlocked {
                    if let Some(mut active) = self.mac_touch_id.active.take() {
                        active.stop();
                    }
                    return;
                }
                // Detach the `LAAuthenticationView` without invalidating its authenticated
                // `LAContext` so Secure Enclave decryption can reuse it with zero popup.
                let auth_ctx = self
                    .mac_touch_id
                    .active
                    .take()
                    .and_then(|mut active| active.take_authenticated_context());
                let Some((ticket, method)) = self.quick_offer(cx) else {
                    return;
                };
                self.unlocking = true;
                self.padlock_opening = None;
                self.padlock_revert = None;
                self.unlock_status = ts("unlock.status_unlocking");
                self.error_message = None;
                cx.notify();

                match ticket.secret {
                    TicketSecret::Memory(_) => {
                        drop(auth_ctx);
                        self.finish_quick_unlock(QuickAuthorized::Confirmed, window, cx);
                    }
                    TicketSecret::MemoryKeep(_) => {
                        drop(auth_ctx);
                        cx.spawn_in(window, async move |this, cx| {
                            let authorized = match os_auth::create_hello_key_silent().await {
                                Ok(key) => QuickAuthorized::KeyCreated(key),
                                Err(_) => QuickAuthorized::Confirmed,
                            };
                            let _ = this.update_in(cx, |this, window, cx| {
                                this.finish_quick_unlock(authorized, window, cx);
                            });
                        })
                        .detach();
                    }
                    TicketSecret::Saved {
                        key,
                        sealed_password,
                    } => {
                        cx.spawn_in(window, async move |this, cx| {
                            let res = match auth_ctx {
                                Some(ctx) => {
                                    os_auth::open_saved_password_with_context(
                                        key,
                                        sealed_password,
                                        ctx,
                                    )
                                    .await
                                }
                                None => os_auth::open_saved_password(key, sealed_password).await,
                            };
                            let _ = this.update_in(cx, |this, window, cx| match res {
                                Ok(pw) => this.finish_quick_unlock(
                                    QuickAuthorized::Opened(pw),
                                    window,
                                    cx,
                                ),
                                Err(err) => {
                                    this.quick_unlock_failed(err, method, false, window, cx)
                                }
                            });
                        })
                        .detach();
                    }
                }
            }
            Err(AuthError::Cancelled) => {
                if let Some(mut active) = self.mac_touch_id.active.take() {
                    active.stop();
                }
            }
            Err(AuthError::Denied) => {
                if let Some(mut active) = self.mac_touch_id.active.take() {
                    active.stop();
                }
                self.mac_touch_id.no_matches += 1;
                self.error_shake_gen += 1;
                if self.mac_touch_id.no_matches >= MAX_FINGERPRINT_MISMATCHES {
                    self.mac_touch_id.fallback_to_button = true;
                    self.error_message = Some(ts("unlock.error_touch_id_mismatch_fallback"));
                } else {
                    self.error_message = Some(
                        rust_i18n::t!("unlock.error_method_mismatch", method = "Touch ID")
                            .into_owned(),
                    );
                    self.sync_mac_touch_id(window, cx);
                }
                cx.notify();
            }
            Err(AuthError::Unavailable(reason)) | Err(AuthError::Failed(reason)) => {
                if let Some(mut active) = self.mac_touch_id.active.take() {
                    active.stop();
                }
                eprintln!(
                    "keepassz: embedded Touch ID unavailable, falling back to button: {reason}"
                );
                self.mac_touch_id.fallback_to_button = true;
                cx.notify();
            }
            Err(AuthError::KeyLost) => {
                if let Some(mut active) = self.mac_touch_id.active.take() {
                    active.stop();
                }
                self.error_shake_gen += 1;
                cx.emit(UnlockEvent::QuickUnlockKeyLost);
                self.error_message =
                    Some("Your master password is needed again. Enter it to unlock.".into());
                cx.notify();
            }
        }
    }

    // ------------------------------------------------------------- in-app fingerprint (Linux)

    /// The lock screen waits for a finger itself (fprintd) next to the master password field,
    /// instead of leading with a button for the OS dialog.
    fn in_app_fingerprint(&self, cx: &Context<Self>) -> bool {
        cfg!(target_os = "linux")
            && self
                .quick_offer(cx)
                .is_some_and(|(_, method)| method == Method::Fingerprint)
    }

    /// The reader is (or will be, once the window is active) waiting for a finger.
    fn fingerprint_listening(&self) -> bool {
        matches!(
            self.fingerprint.status,
            FingerprintStatus::Ready | FingerprintStatus::Hint(_)
        )
    }

    /// The reader can't be used for now: on to the master password field (and stay there).
    fn fingerprint_unusable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.password_mode {
            self.use_master_password(None, window, cx);
        }
    }

    /// Start or stop waiting for a finger: only while this lock screen is in front (the
    /// reader is unusable for sudo, the screen locker and polkit while we hold it).
    fn sync_fingerprint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let enabled = self.in_app_fingerprint(cx);
        if enabled && self.fingerprint.probe.is_none() && !self.fingerprint.probing {
            self.fingerprint.probing = true;
            cx.spawn(async move |this, cx| {
                let probe = os_auth::fingerprint_details().await;
                let _ = this.update(cx, |this, cx| {
                    this.fingerprint.probing = false;
                    this.fingerprint.probe = Some(probe);
                    cx.notify();
                });
            })
            .detach();
        }
        let wanted = enabled
            && window.is_window_active()
            && !self.unlocking
            && !self.unlocked
            && self.fingerprint_listening();
        if !wanted {
            // Closing the channel cancels it; the reader is released before `Done` arrives,
            // and only then can the next verification claim it.
            self.fingerprint.cancel = None;
        } else if !self.fingerprint.running {
            self.start_fingerprint(window, cx);
        }
    }

    fn start_fingerprint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (cancel_tx, cancel_rx) = async_channel::bounded::<()>(1);
        let (events_tx, events_rx) = async_channel::unbounded();
        // Owns the D-Bus calls and always releases the reader, even when this view is gone
        // (dropping `cancel_tx` cancels it).
        cx.background_spawn(fingerprint::verify(events_tx, cancel_rx))
            .detach();
        self.fingerprint.cancel = Some(cancel_tx);
        self.fingerprint.running = true;
        self.fingerprint.task = Some(cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events_rx.recv().await {
                let done = matches!(event, fingerprint::Event::Done(_));
                let alive = this
                    .update_in(cx, |this, window, cx| {
                        this.on_fingerprint_event(event, window, cx)
                    })
                    .is_ok();
                if done || !alive {
                    break;
                }
            }
        }));
    }

    /// Cancel the running verification. The returned task finishes once the reader is
    /// released.
    fn stop_fingerprint(&mut self) -> Option<Task<()>> {
        // Closing the channel cancels it.
        self.fingerprint.cancel = None;
        self.fingerprint
            .running
            .then(|| self.fingerprint.task.take())
            .flatten()
    }

    fn on_fingerprint_event(
        &mut self,
        event: fingerprint::Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use fingerprint::{Event, Outcome};
        match event {
            Event::Retry(hint) => {
                self.fingerprint.status = FingerprintStatus::Hint(hint);
                self.error_message = None;
            }
            Event::Done(outcome) => {
                self.fingerprint.cancel = None;
                self.fingerprint.running = false;
                if matches!(self.fingerprint.status, FingerprintStatus::Hint(_)) {
                    self.fingerprint.status = FingerprintStatus::Ready;
                }
                match outcome {
                    Outcome::Match => {
                        if !self.unlocking && !self.unlocked {
                            self.unlocking = true;
                            self.error_message = None;
                            self.finish_quick_unlock(QuickAuthorized::Confirmed, window, cx);
                        }
                    }
                    Outcome::NoMatch => {
                        self.fingerprint.no_matches += 1;
                        self.error_shake_gen += 1;
                        if self.fingerprint.no_matches >= MAX_FINGERPRINT_MISMATCHES {
                            // Don't use up the reader's own attempts (Touch ID then wants the
                            // login password): the master password is right here.
                            self.fingerprint.status = FingerprintStatus::TooManyAttempts;
                            self.fingerprint_unusable(window, cx);
                            self.error_message =
                                Some("Too many attempts. Enter your master password.".into());
                        } else {
                            self.error_message = Some(ts("unlock.error_not_recognized"));
                        }
                    }
                    Outcome::PasswordRequired => {
                        self.fingerprint.status = FingerprintStatus::PasswordRequired;
                        self.fingerprint_unusable(window, cx);
                    }
                    Outcome::LidClosed => {
                        self.fingerprint.status = FingerprintStatus::Paused;
                        self.fingerprint_unusable(window, cx);
                    }
                    Outcome::Unavailable(reason) => {
                        eprintln!("keepassz: fingerprint reader unavailable: {reason}");
                        self.fingerprint.status = FingerprintStatus::Paused;
                        self.fingerprint_unusable(window, cx);
                    }
                    Outcome::Cancelled => {}
                }
                self.sync_fingerprint(window, cx);
            }
        }
        cx.notify();
    }

    fn on_window_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A busy reader or a closed lid may have changed while we were away.
        if window.is_window_active() && self.fingerprint.status == FingerprintStatus::Paused {
            self.fingerprint.status = FingerprintStatus::Ready;
        }
        self.sync_fingerprint(window, cx);
        #[cfg(target_os = "macos")]
        {
            if window.is_window_active()
                && self.mac_touch_id.fallback_to_button
                && self.mac_touch_id.no_matches < MAX_FINGERPRINT_MISMATCHES
                && keepassz_auth::MacAuthContext::new().can_evaluate_embedded()
            {
                self.mac_touch_id.fallback_to_button = false;
            }
            self.sync_mac_touch_id(window, cx);
        }
        cx.notify();
    }

    fn select_recent_vault(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        self.stop_mac_touch_id();
        let full = path.display().to_string();
        let cfg = AppConfig::load();
        self.sync_label_hint = cfg
            .get_sync_profile(path)
            .map(|prof| prof.backend.kind().label().to_string())
            .or_else(|| {
                detect_synced_folder(path).map(|f| {
                    rust_i18n::t!("unlock.sync_folder_hint", provider = f.provider.label())
                        .into_owned()
                })
            });
        self.open_path_input
            .update(cx, |s, cx| s.set_value(full, window, cx));
        self.open_password_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        self.show_vault_switcher = false;
        self.error_message = None;
        cx.notify();
    }

    fn switch_cloud_provider(
        &mut self,
        kind: SyncBackendKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_cloud_oauth(cx);
        self.cloud_kind = kind;
        self.show_cloud_advanced = false;
        self.cloud_account.clear();
        self.cloud_access_token.clear();
        self.cloud_refresh_token.clear();
        self.cloud_files.clear();
        self.cloud_file_id.update(cx, |s, cx| {
            s.set_value("", window, cx);
        });
        self.cloud_local_cache.update(cx, |s, cx| {
            s.set_value(
                default_vault_save_path(DEFAULT_VAULT_FILENAME)
                    .display()
                    .to_string(),
                window,
                cx,
            );
        });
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
                    s.set_placeholder(tr("settings.sync.dbx_app_key"), window, cx);
                    s.set_value(key, window, cx);
                });
                self.cloud_remote_path.update(cx, |s, cx| {
                    s.set_placeholder("/KeePassZ/Personal.kdbx", window, cx);
                    s.set_value("", window, cx);
                });
            }
            SyncBackendKind::GoogleDrive => {
                let cid = if !cfg.oauth_google_client_id.is_empty() {
                    cfg.oauth_google_client_id
                } else {
                    default_google_client_id()
                };
                let csec = if !cfg.oauth_google_client_secret.is_empty() {
                    cfg.oauth_google_client_secret
                } else {
                    default_google_client_secret()
                };
                self.show_cloud_advanced = cid.is_empty();
                self.cloud_app_key.update(cx, |s, cx| {
                    s.set_placeholder(tr("settings.sync.gd_client_id"), window, cx);
                    s.set_value(cid, window, cx);
                });
                self.cloud_client_secret.update(cx, |s, cx| {
                    s.set_value(csec, window, cx);
                });
                self.cloud_remote_path.update(cx, |s, cx| {
                    s.set_placeholder("Personal.kdbx", window, cx);
                    s.set_value("", window, cx);
                });
            }
            SyncBackendKind::OneDrive => {
                let cid = if !cfg.oauth_onedrive_client_id.is_empty() {
                    cfg.oauth_onedrive_client_id
                } else {
                    default_onedrive_client_id()
                };
                self.show_cloud_advanced = cid.is_empty();
                self.cloud_app_key.update(cx, |s, cx| {
                    s.set_placeholder(tr("settings.sync.od_client_id"), window, cx);
                    s.set_value(cid, window, cx);
                });
                self.cloud_remote_path.update(cx, |s, cx| {
                    s.set_placeholder("/KeePassZ/Personal.kdbx", window, cx);
                    s.set_value("", window, cx);
                });
            }
            SyncBackendKind::WebDav => {}
        }
        cx.notify();
    }

    fn cancel_cloud_oauth(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.cloud_oauth_cancel.take() {
            flag.store(true, Ordering::Relaxed);
        }
        if self.cloud_oauth_in_progress
            || self.cloud_oauth_cooldown
            || self.cloud_oauth_url.is_some()
        {
            self.cloud_oauth_seq = self.cloud_oauth_seq.wrapping_add(1);
            self.cloud_oauth_in_progress = false;
            self.cloud_oauth_cooldown = false;
            self.cloud_oauth_url = None;
            self.cloud_oauth_copied = false;
            cx.notify();
        }
    }

    fn arm_cloud_oauth_cooldown(&mut self, seq: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud_oauth_cooldown = true;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(OAUTH_RETRY_COOLDOWN).await;
            let _ = this.update(cx, |this, cx| {
                if this.cloud_oauth_seq == seq && this.cloud_oauth_cooldown {
                    this.cloud_oauth_cooldown = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn copy_cloud_oauth_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.cloud_oauth_url.clone() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(url));
        let seq = self.cloud_oauth_seq;
        self.cloud_oauth_copied = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                if this.cloud_oauth_seq == seq && this.cloud_oauth_copied {
                    this.cloud_oauth_copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn start_cloud_oauth(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_busy || self.unlocking || self.cloud_oauth_cooldown {
            return;
        }
        // If an OAuth callback listener is already active, simply reopen the exact same
        // authorization URL (no loopback port conflict and the same `state` remains valid).
        if self.cloud_oauth_in_progress
            && let Some(url) = self.cloud_oauth_url.clone()
        {
            let seq = self.cloud_oauth_seq;
            self.error_message = None;
            if let Err(err) = open_browser_url(&url, cx) {
                self.error_message = Some(err);
            }
            self.arm_cloud_oauth_cooldown(seq, window, cx);
            cx.notify();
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
                onedrive_client_id: String::new(),
            });
        } else if kind == SyncBackendKind::GoogleDrive {
            cx.emit(UnlockEvent::OAuthAppUpdated {
                dropbox_app_key: String::new(),
                google_client_id: app_key_or_cid.clone(),
                google_client_secret: client_secret.clone(),
                onedrive_client_id: String::new(),
            });
        } else if kind == SyncBackendKind::OneDrive {
            cx.emit(UnlockEvent::OAuthAppUpdated {
                dropbox_app_key: String::new(),
                google_client_id: String::new(),
                google_client_secret: String::new(),
                onedrive_client_id: app_key_or_cid.clone(),
            });
        }

        if let Some(prev) = self.cloud_oauth_cancel.take() {
            prev.store(true, Ordering::Relaxed);
        }
        self.cloud_oauth_seq = self.cloud_oauth_seq.wrapping_add(1);
        let seq = self.cloud_oauth_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cloud_oauth_cancel = Some(Arc::clone(&cancel));
        self.cloud_oauth_in_progress = true;
        self.cloud_oauth_copied = false;
        self.error_message = None;

        // Prepare the flow and open the browser on the UI thread (attaches xdg-activation on Wayland).
        let pending = match kind {
            SyncBackendKind::Dropbox => Some(begin_dropbox_oauth(&app_key_or_cid)),
            SyncBackendKind::GoogleDrive => {
                Some(begin_google_oauth(&app_key_or_cid, &client_secret, true))
            }
            SyncBackendKind::OneDrive => Some(begin_onedrive_oauth(&app_key_or_cid)),
            SyncBackendKind::WebDav => None,
        };
        if let Some(Ok(pending)) = &pending {
            let url = pending.auth_url().to_string();
            self.cloud_oauth_url = Some(url.clone());
            if let Err(err) = open_browser_url(&url, cx) {
                self.error_message = Some(err);
            }
            self.arm_cloud_oauth_cooldown(seq, window, cx);
        } else {
            self.cloud_oauth_url = None;
            self.cloud_oauth_cooldown = false;
        }
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let finish = || match pending {
                        Some(pending) => pending?.finish(&cancel),
                        None => Err(SyncError::InvalidConfig(
                            "OAuth only applies to Dropbox, Google Drive, and OneDrive".into(),
                        )),
                    };
                    match kind {
                        SyncBackendKind::Dropbox => {
                            let tokens = finish()?;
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
                            let tokens = finish()?;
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
                        SyncBackendKind::OneDrive => {
                            let tokens = finish()?;
                            let backend = OneDriveBackend::new(
                                "/placeholder.kdbx",
                                "",
                                &tokens.access_token,
                                &tokens.refresh_token,
                                &app_key_or_cid,
                            )?;
                            let files = backend.list_kdbx_files().unwrap_or_default();
                            Ok((tokens, files))
                        }
                        SyncBackendKind::WebDav => Err(SyncError::InvalidConfig(
                            "OAuth only applies to Dropbox, Google Drive, and OneDrive".into(),
                        )),
                    }
                })
                .await;

            let _ = this.update_in(cx, |this, window, cx| {
                if this.cloud_oauth_seq != seq {
                    return;
                }
                this.cloud_oauth_in_progress = false;
                this.cloud_oauth_cooldown = false;
                this.cloud_oauth_cancel = None;
                this.cloud_oauth_url = None;
                this.cloud_oauth_copied = false;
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
                            let local_name = cloud_local_filename(&first.name, false);
                            this.cloud_local_cache.update(cx, |s, cx| {
                                s.set_value(
                                    default_vault_save_path(&local_name).display().to_string(),
                                    window,
                                    cx,
                                );
                            });
                            match kind {
                                SyncBackendKind::Dropbox => {
                                    this.cloud_remote_path.update(cx, |s, cx| {
                                        s.set_value(first.path_or_id.clone(), window, cx);
                                    });
                                }
                                SyncBackendKind::OneDrive => {
                                    let display = first
                                        .display_path
                                        .clone()
                                        .unwrap_or_else(|| format!("/{}", first.name));
                                    this.cloud_remote_path.update(cx, |s, cx| {
                                        s.set_value(display, window, cx);
                                    });
                                    this.cloud_file_id.update(cx, |s, cx| {
                                        s.set_value(first.path_or_id.clone(), window, cx);
                                    });
                                }
                                SyncBackendKind::GoogleDrive | SyncBackendKind::WebDav => {
                                    this.cloud_remote_path.update(cx, |s, cx| {
                                        s.set_value(first.name.clone(), window, cx);
                                    });
                                    this.cloud_file_id.update(cx, |s, cx| {
                                        s.set_value(first.path_or_id.clone(), window, cx);
                                    });
                                }
                            }
                        }
                        this.cloud_files = files;
                        this.error_message = None;
                    }
                    Err(SyncError::Cancelled) => {}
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
            self.error_message = Some(ts("unlock.error_choose_local_cache"));
            cx.notify();
            return;
        }
        if password_str.is_empty() {
            self.error_message = Some(ts("unlock.error_enter_vault_master_pw"));
            cx.notify();
            return;
        }

        let backend_cfg = match self.cloud_kind {
            SyncBackendKind::Dropbox => {
                let remote_path = self.cloud_remote_path.read(cx).value().trim().to_string();
                if self.cloud_access_token.is_empty() && self.cloud_refresh_token.is_empty() {
                    self.error_message = Some(ts("settings.sync.dbx_signin_first"));
                    cx.notify();
                    return;
                }
                if remote_path.is_empty() {
                    self.error_message = Some(ts("unlock.error_select_dbx_path"));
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
                    self.error_message = Some(ts("settings.sync.gd_signin_first"));
                    cx.notify();
                    return;
                }
                if file_name.is_empty() && file_id.is_empty() {
                    self.error_message = Some(ts("unlock.error_select_gd_file"));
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
            SyncBackendKind::OneDrive => {
                let remote_path = self.cloud_remote_path.read(cx).value().trim().to_string();
                let item_id = self.cloud_file_id.read(cx).value().trim().to_string();
                if self.cloud_access_token.is_empty() && self.cloud_refresh_token.is_empty() {
                    self.error_message = Some(ts("settings.sync.od_signin_first"));
                    cx.notify();
                    return;
                }
                if remote_path.is_empty() && item_id.is_empty() {
                    self.error_message = Some(ts("unlock.error_select_od_path"));
                    cx.notify();
                    return;
                }
                SyncBackendConfig::OneDrive {
                    remote_path,
                    item_id,
                    access_token: self.cloud_access_token.clone(),
                    refresh_token: self.cloud_refresh_token.clone(),
                    client_id: self.cloud_app_key.read(cx).value().trim().to_string(),
                    account_label: self.cloud_account.clone(),
                }
            }
            SyncBackendKind::WebDav => {
                let url = self.cloud_webdav_url.read(cx).value().trim().to_string();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    self.error_message = Some(ts("unlock.error_valid_webdav_url"));
                    cx.notify();
                    return;
                }
                SyncBackendConfig::WebDav {
                    url,
                    username: self.cloud_webdav_user.read(cx).value().trim().to_string(),
                    password: self.cloud_webdav_pass.read(cx).value().to_string(),
                }
            }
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
                        disk_sha256: Some(sha256_hex(&bytes)),
                        master_password: master,
                        keyfile: None,
                        initial_sync_profile: Some(profile),
                        import_report: None,
                        reveal_sweep_ms: None,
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
                        this.error_message = Some(
                            rust_i18n::t!("unlock.error_cloud_open_failed", error = err)
                                .into_owned(),
                        );
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn browse_open_vault(
        &mut self,
        auto_advance: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                    if auto_advance {
                        this.show_keyfile = false;
                        this.goto_wizard(WizardStep::LocalUnlock, window, cx);
                    } else {
                        cx.notify();
                    }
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
        let current = PathBuf::from(self.create_path_input.read(cx).value().trim());
        let suggested = current
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Personal.kdbx")
            .to_string();
        let default_dir = current
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                default_vault_save_path("Personal.kdbx")
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = rx.await {
                if path.extension().is_none() {
                    path.set_extension("kdbx");
                }
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.create_path_customized = true;
                    this.create_path_input
                        .update(cx, |state, cx| state.set_value(path_str, window, cx));
                    this.error_message = None;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn browse_cloud_cache_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = PathBuf::from(self.cloud_local_cache.read(cx).value().trim());
        let suggested = current
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_VAULT_FILENAME)
            .to_string();
        let default_dir = current
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                default_vault_save_path(DEFAULT_VAULT_FILENAME)
                    .parent()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."))
            });
        let rx = cx.prompt_for_new_path(&default_dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut path))) = rx.await {
                if path.extension().is_none() {
                    path.set_extension("kdbx");
                }
                let path_str = path.display().to_string();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.cloud_local_cache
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
            self.error_message = Some(ts("unlock.error_select_kdbx_path"));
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
            if self.quick_mode(cx) {
                self.start_quick_unlock(window, cx);
                return;
            }
            self.error_message = Some(ts("unlock.error_enter_master_pw"));
            self.error_shake_gen += 1;
            cx.notify();
            return;
        }
        let password = SecretString::from(pw_raw);
        self.begin_unlock(path, password, keyfile, false, window, cx);
    }

    fn trigger_padlock_revert(&mut self) {
        if let Some((t0, time_scale)) = self.padlock_opening.take() {
            let pose = eval_open_pose(t0.elapsed().as_secs_f32(), time_scale);
            self.padlock_revert = Some((pose, Instant::now()));
        }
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
        let on_quick_lock = matches!(self.screen, UnlockScreen::QuickUnlock);
        // Cold-launch full decrypt gets a more unhurried tempo; same-session re-unlocks (and OS
        // Quick Unlock) run crisper.
        let cold = self.cold_launch && !via_quick;
        let time_scale = if cold { 1.0 } else { 0.65 };
        // Post-unlock zoom-through (see `unlock_reveal_frame` in main.rs).
        let sweep_ms = match (on_quick_lock, cold) {
            (false, _) => None,
            (true, true) => Some(430),
            (true, false) => Some(330),
        };
        // A shown padlock opens. The inline biometric views (Linux fingerprint / macOS Touch
        // ID) stand in its place with their own spinner, and go straight to the zoom.
        let biometric_view =
            self.quick_mode(cx) && (self.in_app_fingerprint(cx) || self.embedded_touch_id(cx));

        self.unlocking = true;
        if on_quick_lock && !biometric_view {
            self.padlock_opening = Some((Instant::now(), time_scale));
        }
        self.padlock_revert = None;
        self.unlock_status = ts("unlock.status_unlocking");
        self.error_message = None;
        cx.notify();

        let opened = self.padlock_opening;
        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let (vault, disk_sha256) =
                        Vault::open_file_with_sha256(&path, &password, keyfile.as_deref())?;
                    Ok::<UnlockedVault, keepassz_core::VaultError>(UnlockedVault {
                        path,
                        vault,
                        disk_sha256: Some(disk_sha256),
                        master_password: password,
                        keyfile,
                        initial_sync_profile: None,
                        reveal_sweep_ms: sweep_ms,
                        import_report: None,
                    })
                })
                .await;

            match res {
                Ok(unlocked) => {
                    // Wait until the shackle has popped free (0ms if the KDF took longer), so the
                    // padlock visibly opens; its swing then plays on under the zoom.
                    if on_quick_lock && let Some((t0, scale)) = opened {
                        let target_dur = PADLOCK_POP_SECS * scale;
                        let remaining = target_dur - t0.elapsed().as_secs_f32();
                        if remaining > 0.008 {
                            cx.background_executor()
                                .timer(Duration::from_secs_f32(remaining))
                                .await;
                        }
                    }
                    let _ = this.update_in(cx, |this, _, cx| {
                        // The screen zooms away as it is (opening padlock, spinner,
                        // "Unlocking…") rather than flashing back to its idle prompt first.
                        this.unlocked = true;
                        this.error_message = None;
                        this.pending_unlocked = Some(unlocked);
                        cx.emit(UnlockEvent::Unlocked);
                    });
                }
                Err(err) => {
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.trigger_padlock_revert();
                        this.unlocking = false;
                        this.unlock_status.clear();
                        this.error_shake_gen += 1;
                        let msg = err.to_string();
                        if via_quick {
                            this.error_message = Some(ts("unlock.error_master_pw_needed_again"));
                            cx.emit(UnlockEvent::QuickUnlockInvalid);
                        } else if msg.to_lowercase().contains("invalid")
                            || msg.to_lowercase().contains("hmac")
                            || msg.to_lowercase().contains("incorrect")
                        {
                            this.error_message = Some(ts("unlock.error_incorrect_master_pw"));
                        } else {
                            this.error_message = Some(
                                rust_i18n::t!("unlock.error_unable_to_unlock", error = err)
                                    .into_owned(),
                            );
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
            self.error_message = Some(ts("unlock.error_specify_create_location"));
            cx.notify();
            return;
        }
        if pw.is_empty() {
            self.error_message = Some(ts("unlock.error_master_pw_empty"));
            cx.notify();
            return;
        }
        if pw != confirm {
            self.error_message = Some(ts("unlock.error_master_pw_mismatch"));
            cx.notify();
            return;
        }

        let mut path = PathBuf::from(path_str);
        if path.extension().is_none() {
            path.set_extension("kdbx");
        }
        if path.exists() {
            self.error_message = Some(
                rust_i18n::t!(
                    "unlock.error_file_exists_other_location",
                    path = compact_display_path(&path)
                )
                .into_owned(),
            );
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
        let staged = self.staged_import.take();
        self.unlock_status = ts("unlock.status_creating");
        self.error_message = None;
        cx.notify();

        cx.spawn_in(window, async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    let (vault, import_meta) = match staged {
                        Some(mut staged) => {
                            staged.vault.set_name(vault_name);
                            (staged.vault, Some((staged.report, staged.back_step)))
                        }
                        None => (Vault::new(vault_name), None),
                    };
                    let saved = match vault.save_file_with_report(&path, &master, None) {
                        Ok(saved) => saved,
                        Err(err) => {
                            return Err((
                                err,
                                import_meta.map(|(report, back_step)| migration::StagedImport {
                                    vault,
                                    report,
                                    back_step,
                                }),
                            ));
                        }
                    };
                    Ok(UnlockedVault {
                        import_report: import_meta.map(|(report, _)| report),
                        path,
                        vault,
                        disk_sha256: Some(saved.sha256),
                        master_password: master,
                        keyfile: None,
                        initial_sync_profile: None,
                        reveal_sweep_ms: None,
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
                    Err((err, staged)) => {
                        this.staged_import = staged;
                        this.error_message = Some(
                            rust_i18n::t!("unlock.error_create_failed", error = err).into_owned(),
                        );
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    // -------------------------------------------------------------------------
    // Lock Screen (once a vault is configured)
    // -------------------------------------------------------------------------

    /// Whether the in-app fingerprint reader is a Mac's Touch ID sensor.
    fn fingerprint_is_touch_id(&self) -> bool {
        self.fingerprint
            .probe
            .as_ref()
            .and_then(|(reader, _)| reader.as_ref())
            .is_some_and(|r| r.is_touch_id())
    }

    /// What to call the in-app fingerprint ("Touch ID" on a Mac's sensor).
    fn fingerprint_name(&self) -> SharedString {
        if self.fingerprint_is_touch_id() {
            tr("auth.method.touch_id")
        } else {
            i18n::auth_method_label(Method::Fingerprint)
        }
    }

    /// The fingerprint view's instruction (empty until the reader is known).
    fn fingerprint_instruction(&self) -> SharedString {
        let Some((reader, _)) = &self.fingerprint.probe else {
            return SharedString::default();
        };
        // One line in the 320px column, like macOS's "Touch ID or enter your password".
        match reader {
            Some(r) if r.is_touch_id() => tr("unlock.biometric_touch_id_or_pw"),
            _ => tr("unlock.biometric_fingerprint_or_pw"),
        }
    }

    /// Links to polkit's dialog for what it offers besides the fingerprint.
    fn fingerprint_dialog_links(
        &self,
        link: &dyn Fn(&'static str, Option<Icon>, String) -> gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some((_, dialog)) = &self.fingerprint.probe else {
            return Vec::new();
        };
        let open_dialog = |id: &'static str, icon: IconName, label: String| {
            link(id, Some(icon.into()), label)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.start_quick_unlock(window, cx);
                }))
                .into_any_element()
        };
        let mut links = Vec::new();
        if dialog.face {
            links.push(open_dialog(
                "unlock-with-face",
                IconName::ScanFace,
                ts("unlock.unlock_with_face"),
            ));
        }
        if dialog.security_key {
            links.push(open_dialog(
                "unlock-with-security-key",
                IconName::KeyRound,
                ts("unlock.unlock_with_security_key"),
            ));
        }
        links
    }

    /// The fingerprint view's hero (like macOS's Touch ID prompt), in the padlock's place: red
    /// after a mismatch, a spinner while polkit's dialog is open.
    fn render_fingerprint_hero(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let primary = theme.primary;
        let tint = if theme.is_dark() { 0.18 } else { 0.12 };
        let busy = self.unlocking;
        let accent = if !busy && self.error_message.is_some() {
            crate::palette::palette(theme.is_dark()).danger
        } else {
            primary
        };
        div()
            .flex()
            .justify_center()
            .child(
                div()
                    .size(px(FINGERPRINT_HERO_SIZE))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(accent.opacity(tint))
                    .child(if busy {
                        Spinner::new()
                            .icon(IconName::LoaderCircle)
                            .color(primary)
                            .with_size(px(36.0))
                            .into_any_element()
                    } else {
                        Icon::new(IconName::FingerprintPattern)
                            .size(px(50.0))
                            .text_color(accent)
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    /// The macOS inline Touch ID (`LAAuthenticationView`) hero, taking the padlock's place just
    /// like Linux's in-app fingerprint hero (`FINGERPRINT_HERO_SIZE`), so both platforms share
    /// the same lock screen layout and padlock-opening swap.
    #[cfg(target_os = "macos")]
    fn render_mac_touch_id_hero(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let primary = theme.primary;
        let muted_fg = theme.muted_foreground;
        let busy = self.unlocking;
        let show_inactive_placeholder =
            !busy && !window.is_window_active() && self.mac_touch_id.active.is_none();
        let slot_bounds = self.mac_touch_id.slot_bounds.clone();
        let mounted_view = self.mac_touch_id.mounted_view.clone();
        let sync_scheduled = self.mac_touch_id.sync_scheduled.clone();
        let weak = cx.entity().downgrade();
        let hero_px = FINGERPRINT_HERO_SIZE.max(EMBEDDED_VIEW_PT / window.zoom().max(0.25));

        div()
            .flex()
            .justify_center()
            .child(
                div()
                    .relative()
                    .size(px(hero_px))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(busy, |d| {
                        d.child(
                            Spinner::new()
                                .icon(IconName::LoaderCircle)
                                .color(primary)
                                .with_size(px(36.0)),
                        )
                    })
                    .when(show_inactive_placeholder, |d| {
                        d.child(
                            Icon::new(IconName::FingerprintPattern)
                                .size(px(50.0))
                                .text_color(muted_fg.opacity(0.35)),
                        )
                    })
                    .child(
                        div().absolute().inset_0().child(
                            canvas(
                                move |bounds, window, _cx| {
                                    slot_bounds.set(Some(bounds));
                                    if let Some(view) = mounted_view.borrow().as_ref() {
                                        embedded_touch_id::update_view_frame(view, window, bounds);
                                    } else if !sync_scheduled.replace(true) {
                                        let weak = weak.clone();
                                        window.on_next_frame(move |window, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.mac_touch_id.sync_scheduled.set(false);
                                                this.sync_mac_touch_id(window, cx);
                                            });
                                        });
                                    }
                                },
                                |_, _, _, _| {},
                            )
                            .size_full(),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// The inline biometric view's one line: what to do, a retry hint, what went wrong, or
    /// progress (shared by Linux in-app fingerprint and macOS embedded Touch ID).
    fn render_biometric_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let fg = cx.theme().foreground;
        let red = crate::palette::palette(cx.theme().is_dark()).danger;
        let busy = self.unlocking;
        let failed = !busy && self.error_message.is_some();
        let text: SharedString = if busy {
            self.unlock_status.clone().into()
        } else if let Some(err) = &self.error_message {
            err.clone().into()
        } else if self.embedded_touch_id(cx) {
            match self.quick_offer(cx).map(|(_, m)| m) {
                Some(Method::TouchId) | None => tr("unlock.biometric_touch_id_or_pw"),
                Some(method) => SharedString::from(
                    rust_i18n::t!(
                        "unlock.biometric_method_or_pw",
                        method = i18n::auth_method_label(method).as_ref()
                    )
                    .into_owned(),
                ),
            }
        } else if let FingerprintStatus::Hint(hint) = self.fingerprint.status {
            retry_hint_text(hint)
        } else {
            self.fingerprint_instruction()
        };
        div()
            .text_sm()
            .text_center()
            .text_color(if failed { red } else { fg })
            .when(failed, |d| d.font_medium())
            .child(text)
            .into_any_element()
    }

    /// The lock screen's form, leading with OS authentication when Quick Unlock is offered:
    /// - through an OS dialog, a single button (`Enter`);
    /// - with inline biometrics (Linux fprintd or macOS `LAAuthenticationView`), the biometric
    ///   hero view, which needs no click.
    ///
    /// Typing, pasting or "Use master password" switches to the master password; `Esc` in the
    /// empty field or the link under it comes back. Errors overlay below the form, so the
    /// centered stack is laid out on what's visible.
    fn render_quick_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let quick_method = self.quick_offer(cx).map(|(_, method)| method);
        let quick_mode = self.quick_mode(cx);
        let in_app_fingerprint = self.in_app_fingerprint(cx);
        let embedded_touch_id = self.embedded_touch_id(cx);
        let inline_biometric = in_app_fingerprint || embedded_touch_id;
        let busy = self.unlocking;
        let shake_gen = self.error_shake_gen;

        let link = move |id: &'static str, icon: Option<Icon>, label: String| {
            div()
                .id(id)
                .self_center()
                .flex()
                .items_center()
                .gap_1p5()
                .px_2()
                .py_1()
                .rounded_md()
                .text_sm()
                .text_color(muted_fg)
                .when_some(icon, |d, icon| d.child(icon.size_3p5()))
                .child(SharedString::from(label))
                .when(busy, |d| d.opacity(0.5))
                .when(!busy, |d| {
                    d.cursor_pointer().hover(move |s| s.text_color(fg))
                })
        };
        let use_master_password = |cx: &mut Context<Self>| {
            link(
                "use-master-password",
                None,
                ts("unlock.use_master_password"),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.unlocking {
                    this.use_master_password(None, window, cx);
                }
            }))
        };
        let dialog_links = if in_app_fingerprint {
            self.fingerprint_dialog_links(&link, cx)
        } else {
            Vec::new()
        };
        let biometric_view = quick_mode && inline_biometric;

        let content = div().relative().flex().flex_col().w_full().gap_2p5();
        let content = match quick_method.filter(|_| quick_mode) {
            // Inline biometrics (Linux fingerprint / macOS Touch ID) and their instruction sit in
            // the padlock's and the vault name's places (see `render_quick_unlock`).
            Some(_) if inline_biometric => content
                .child(use_master_password(cx))
                .children(dialog_links),
            Some(method) => content
                .child(
                    Button::new("quick-unlock-os")
                        .primary()
                        .large()
                        .w_full()
                        .icon(auth_method_icon(method).size_4())
                        .label(if busy {
                            self.unlock_status.clone()
                        } else {
                            rust_i18n::t!(
                                "unlock.unlock_with_method",
                                method = i18n::auth_method_label(method).as_ref()
                            )
                            .into_owned()
                        })
                        // Keeps its colors while the OS prompt is open (spinner, no clicks).
                        .loading(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.start_quick_unlock(window, cx);
                        })),
                )
                .child(use_master_password(cx)),
            None => {
                // The way back to OS authentication: always for an OS dialog, for the in-app
                // fingerprint while the reader is listening.
                let back =
                    quick_method.filter(|_| !in_app_fingerprint || self.fingerprint_listening());
                content
                    .child(
                        div()
                            .w_full()
                            // `Esc` in the empty field goes back to OS authentication.
                            .when(back.is_some(), |d| {
                                d.capture_action(cx.listener(
                                    |this, _: &InputEscape, window, cx| {
                                        if this.open_password_input.read(cx).value().is_empty() {
                                            cx.stop_propagation();
                                            this.use_quick_unlock(false, window, cx);
                                        }
                                    },
                                ))
                            })
                            .child(Input::new(&self.open_password_input).large().mask_toggle()),
                    )
                    .when(self.show_keyfile, |col| {
                        col.child(
                            div()
                                .flex()
                                .items_center()
                                .w_full()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.open_keyfile_input).small()),
                                )
                                .child(
                                    Button::new("quick-browse-kf")
                                        .outline()
                                        .small()
                                        .label(tr("unlock.browse_short"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.browse_keyfile(window, cx);
                                        })),
                                ),
                        )
                    })
                    .child(
                        Button::new("unlock-submit")
                            .primary()
                            .large()
                            .w_full()
                            // Spins (and stays inert) while decrypting: on re-unlocks it is
                            // the only progress shown, with no padlock.
                            .loading(busy)
                            .label(if busy {
                                self.unlock_status.clone()
                            } else {
                                ts("unlock.unlock_button")
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_open(window, cx);
                            })),
                    )
                    .when_some(back, |col, method| {
                        let (icon, label) = if in_app_fingerprint {
                            (
                                auth_method_icon(Method::Fingerprint),
                                self.fingerprint_name(),
                            )
                        } else {
                            (auth_method_icon(method), i18n::auth_method_label(method))
                        };
                        // An OS dialog opens right away; inline biometric views just wait.
                        let prompt = !in_app_fingerprint && !embedded_touch_id;
                        col.child(
                            link(
                                "use-quick-unlock",
                                Some(icon),
                                rust_i18n::t!("unlock.use_method", method = label.as_ref())
                                    .into_owned(),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.use_quick_unlock(prompt, window, cx);
                                },
                            )),
                        )
                    })
                    .when(
                        in_app_fingerprint
                            && self.fingerprint.status == FingerprintStatus::PasswordRequired,
                        |col| col.child(self.render_password_required(&link, cx)),
                    )
            }
        };
        let form = div().relative().w_full().child(content);
        // Inline biometric views shake their hero instead.
        let form = if shake_gen > 0 && !biometric_view {
            form.with_animation(
                SharedString::from(format!("pw-shake-{shake_gen}")),
                Animation::new(Duration::from_millis(320)),
                |el, delta| {
                    let decay = 1.0 - delta;
                    let offset = (delta * std::f32::consts::TAU * 3.0).sin() * 7.0 * decay;
                    el.left(px(offset))
                },
            )
            .into_any_element()
        } else {
            form.into_any_element()
        };

        // Errors show right below the form without taking layout space, so the centered stack
        // neither shifts when one appears nor carries an empty slot. Inline biometric views show
        // their errors in place of the instruction instead.
        let error = self
            .error_message
            .clone()
            .filter(|_| !biometric_view)
            .map(|err| {
                div()
                    .absolute()
                    .top(relative(1.0))
                    .left_0()
                    .right_0()
                    .mt_2p5()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(crate::palette::palette(cx.theme().is_dark()).danger)
                            .child(SharedString::from(err)),
                    )
            });
        div()
            .relative()
            .w_full()
            .mt_6()
            .child(form)
            .children(error)
            .into_any_element()
    }

    /// The reader wants the login password first (Touch ID after boot or a lockout): say so
    /// and open polkit's dialog, which asks for it.
    fn render_password_required(
        &self,
        link: &dyn Fn(&'static str, Option<Icon>, String) -> gpui_kit::Stateful<gpui_kit::Div>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted_fg = cx.theme().muted_foreground;
        let touch_id = self.fingerprint_is_touch_id();
        div()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .pt_1()
                    .text_xs()
                    .text_color(muted_fg)
                    .text_center()
                    .child(if touch_id {
                        tr("unlock.login_password_required_touch_id")
                    } else {
                        tr("unlock.login_password_required_fingerprint")
                    }),
            )
            .child(
                link(
                    "enter-login-password",
                    None,
                    ts("unlock.enter_login_password"),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.start_quick_unlock(window, cx);
                })),
            )
            .into_any_element()
    }

    /// Center of the lock screen's hero (padlock) as last laid out, in window coordinates.
    pub fn hero_center(&self) -> Option<Point<Pixels>> {
        self.hero_bounds.get().map(|bounds| bounds.center())
    }

    /// Hands the lock screen to the root's post-unlock zoom (`Some(hero_scale)`), or back.
    pub fn set_reveal_hero_scale(&mut self, hero_scale: Option<f32>) {
        self.reveal_hero_scale = hero_scale;
    }

    fn render_quick_unlock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // Rendering only happens while the window is shown; leaving is handled by the
        // window-activation observer.
        self.sync_fingerprint(window, cx);
        #[cfg(target_os = "macos")]
        self.sync_mac_touch_id(window, cx);
        // Focus follows the mode: the screen itself (Enter / typing) for OS authentication, the
        // field for the master password. Only on a change, so a click elsewhere keeps its focus.
        let quick_mode = self.quick_mode(cx);
        if self.focused_quick_mode != Some(quick_mode) && !self.unlocking {
            self.focused_quick_mode = Some(quick_mode);
            if quick_mode {
                window.focus(&self.focus_handle, cx);
            } else {
                self.open_password_input
                    .update(cx, |s, cx| s.focus(window, cx));
            }
        }

        let theme = cx.theme();
        let bg = theme.background;
        let popover_bg = theme.popover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let list_hover = theme.list_hover;
        let primary = theme.primary;
        let is_dark = theme.is_dark();

        let current_path_str = self.open_path_input.read(cx).value().trim().to_string();
        let current_path = PathBuf::from(&current_path_str);
        let vault_title = current_path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| ts("common.default_vault_name"));
        let file_name = current_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let subtitle: Option<String> = match (&self.sync_label_hint, file_name.is_empty()) {
            (Some(sync), false) => Some(format!("{sync} · {file_name}")),
            (Some(sync), true) => Some(sync.clone()),
            (None, false) => Some(file_name.clone()),
            (None, true) => None,
        };

        // The switcher lists the current vault even when it isn't a recent one yet.
        let mut all_recents = self.recent_vaults.clone();
        if !current_path_str.is_empty() && !all_recents.contains(&current_path) {
            all_recents.insert(0, current_path.clone());
        }

        let form = self.render_quick_form(cx);

        // Inline biometric views (Linux fprintd / macOS embedded Touch ID) take the padlock's
        // place (their line, the vault name's) until the padlock opens; both keep their sizes so
        // nothing moves when switching.
        let embedded_touch_id = self.embedded_touch_id(cx);
        let biometric_view = quick_mode && (self.in_app_fingerprint(cx) || embedded_touch_id);
        let biometric_hero = biometric_view && self.padlock_opening.is_none();
        let hero = if biometric_hero {
            #[cfg(target_os = "macos")]
            let hero = if embedded_touch_id {
                self.render_mac_touch_id_hero(window, cx)
            } else {
                self.render_fingerprint_hero(cx)
            };
            #[cfg(not(target_os = "macos"))]
            let hero = self.render_fingerprint_hero(cx);
            let shake_gen = self.error_shake_gen;
            if shake_gen > 0 {
                div()
                    .relative()
                    .child(hero)
                    .with_animation(
                        SharedString::from(format!("fp-shake-{shake_gen}")),
                        Animation::new(Duration::from_millis(320)),
                        |el, delta| {
                            let decay = 1.0 - delta;
                            let offset = (delta * std::f32::consts::TAU * 3.0).sin() * 7.0 * decay;
                            el.left(px(offset))
                        },
                    )
                    .into_any_element()
            } else {
                hero
            }
        } else {
            // Hero padlock with realistic mechanical stiction, pop, bounce & 180° swing
            let padlock = render_hero_padlock(
                HERO_MARK_SIZE,
                true,
                bg,
                is_dark,
                HeroPadlockState::LockScreen {
                    opening: self.padlock_opening,
                    revert: self.padlock_revert,
                },
            );
            if biometric_view {
                // Opening after a match: in the biometric hero's layout height (the canvas keeps
                // its motion room as overflow), so the screen doesn't shift as it unlocks.
                let overflow = (HERO_MARK_SIZE * 1.56 - FINGERPRINT_HERO_SIZE) / 2.0;
                div()
                    .flex()
                    .justify_center()
                    .my(px(-overflow))
                    .child(padlock)
                    .into_any_element()
            } else {
                padlock.into_any_element()
            }
        };
        let hero = div().child(hero).with_animation(
            SharedString::from(format!("hero-{biometric_hero}")),
            Animation::new(Duration::from_millis(160)).with_easing(ease_out_cubic),
            |el, delta| el.opacity(delta),
        );
        let hero = paint_scale(
            hero,
            self.reveal_hero_scale.unwrap_or(1.0),
            ScaleOrigin::Center,
        )
        .report_bounds(self.hero_bounds.clone());
        let biometric_line = biometric_view.then(|| self.render_biometric_line(cx));

        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .id("quick-unlock-screen")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.on_quick_key_down(ev, window, cx);
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .when(self.reveal_hero_scale.is_none(), |el| el.bg(bg))
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .text_color(fg)
            // Clean integrated top bar: window drag area only (no redundant brand badge or theme toggle)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(TOP_BAR_HEIGHT))
                    .flex_shrink_0()
                    .child(window_chrome::with_window_drag(div().flex_1().h_full()))
                    .children(window_chrome::trailing_controls_reserve(window, cx)),
            )
            // Single-axis centered unlock stack (strictly symmetric 320px column)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .px_6()
                    .pb_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .w_full()
                            .max_w(px(320.0))
                            .child(hero)
                            // Vault identity, or the inline biometric view's line right under it.
                            .when_some(biometric_line, |col, line| {
                                col.child(div().w_full().mt_3().flex().justify_center().child(line))
                            })
                            .when(!biometric_view, |col| {
                                col.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .w_full()
                                        .mt_1()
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
                                        .when_some(subtitle, |el, sub| {
                                            el.child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted_fg)
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .child(SharedString::from(sub)),
                                            )
                                        }),
                                )
                            })
                            // Symmetric 320px form column (OS authentication or master password)
                            // with its error slot
                            .child(form)
                            // Each view is centered on its own content: switching views
                            // (OS authentication ↔ master password) re-enters the column, so the
                            // new position reads as a transition rather than a jump.
                            .with_animation(
                                SharedString::from(format!("quick-unlock-enter-{quick_mode}")),
                                Animation::new(Duration::from_millis(200))
                                    .with_easing(ease_out_cubic),
                                |el, delta| el.opacity(delta).top(px(6.0 * (1.0 - delta))),
                            ),
                    ),
            )
            // Quiet centered footer for infrequent actions
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .pb_5()
                    .px_6()
                    .flex_shrink_0()
                    // Quick Unlock already holds the keyfile; it only matters for the password.
                    .when(!quick_mode, |el| {
                        el.child(
                            Button::new("quick-toggle-kf")
                                .ghost()
                                .xsmall()
                                .text_color(muted_fg)
                                .label(if self.show_keyfile {
                                    tr("unlock.hide_keyfile")
                                } else {
                                    tr("unlock.use_keyfile")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_keyfile = !this.show_keyfile;
                                    this.show_vault_switcher = false;
                                    cx.notify();
                                })),
                        )
                        .child(div().text_xs().text_color(muted_fg).child("·"))
                    })
                    // The current vault, opening the switcher (recent vaults, open or create).
                    .child(
                        Button::new("quick-switch-popover-btn")
                            .ghost()
                            .xsmall()
                            .text_color(muted_fg)
                            .label(if file_name.is_empty() {
                                ts("unlock.open_or_create")
                            } else {
                                file_name.clone()
                            })
                            .child(Icon::new(IconName::ChevronUp).size_3())
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.unlocking {
                                    return;
                                }
                                this.show_vault_switcher = !this.show_vault_switcher;
                                #[cfg(target_os = "macos")]
                                this.sync_mac_touch_id(window, cx);
                                #[cfg(not(target_os = "macos"))]
                                let _ = window;
                                if this.show_vault_switcher {
                                    this.browser_unlock_hint = None;
                                    cx.emit(UnlockEvent::UserNavigated);
                                }
                                cx.notify();
                            })),
                    ),
            )
            // Why the window just came up: a browser asked for the vault (cleared after 30s or
            // on navigation). At the top, out of the centered stack, so nothing moves.
            .when_some(self.browser_unlock_hint.clone(), |root, hint| {
                root.child(
                    div()
                        .absolute()
                        .top(px(TOP_BAR_HEIGHT))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(crate::palette::palette(is_dark).keyfile_badge_bg)
                                .text_color(crate::palette::palette(is_dark).keyfile_badge_fg)
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_xs()
                                .font_medium()
                                .child(Icon::new(IconName::Plug).size_3())
                                .child(SharedString::from(hint)),
                        )
                        .with_animation(
                            "browser-unlock-hint",
                            Animation::new(Duration::from_millis(200)).with_easing(ease_out_cubic),
                            |el, delta| el.opacity(delta),
                        ),
                )
            })
            // Vault switcher popover anchored neatly above the footer
            .when(self.show_vault_switcher, |root| {
                root.child(
                    div()
                        .id("vault-switcher-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                this.show_vault_switcher = false;
                                #[cfg(target_os = "macos")]
                                this.sync_mac_touch_id(window, cx);
                                #[cfg(not(target_os = "macos"))]
                                let _ = window;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .id("vault-switcher-popover")
                                .absolute()
                                .bottom(px(52.0))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .w(px(280.0))
                                        .p_1p5()
                                        .rounded_xl()
                                        .bg(popover_bg)
                                        .border_1()
                                        .border_color(border)
                                        .shadow_lg()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .children(all_recents.into_iter().enumerate().map(
                                            |(idx, path)| {
                                                let active =
                                                    path.display().to_string() == current_path_str;
                                                let name = path
                                                    .file_stem()
                                                    .and_then(|n| n.to_str())
                                                    .map(String::from)
                                                    .unwrap_or_else(|| ts("common.vault"));
                                                let short_path = compact_display_path(&path);
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "vault-sw-item-{idx}"
                                                    )))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap_2()
                                                    .px_2p5()
                                                    .py_2()
                                                    .rounded_lg()
                                                    .cursor_pointer()
                                                    .hover(move |s| s.bg(list_hover))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.select_recent_vault(
                                                                &path, window, cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .min_w_0()
                                                            .flex_1()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_medium()
                                                                    .text_color(fg)
                                                                    .overflow_hidden()
                                                                    .whitespace_nowrap()
                                                                    .text_ellipsis()
                                                                    .child(SharedString::from(
                                                                        name,
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(muted_fg)
                                                                    .overflow_hidden()
                                                                    .whitespace_nowrap()
                                                                    .text_ellipsis()
                                                                    .child(SharedString::from(
                                                                        short_path,
                                                                    )),
                                                            ),
                                                    )
                                                    .when(active, |row| {
                                                        row.child(
                                                            Icon::new(IconName::Check)
                                                                .size_3p5()
                                                                .text_color(primary),
                                                        )
                                                    })
                                            },
                                        ))
                                        .child(div().h(px(1.0)).my_1().bg(border))
                                        .child(
                                            div()
                                                .id("vault-sw-add")
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .px_2p5()
                                                .py_2()
                                                .rounded_lg()
                                                .cursor_pointer()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(fg)
                                                .hover(move |s| s.bg(list_hover))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.goto_wizard(
                                                        WizardStep::Welcome,
                                                        window,
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    Icon::new(IconName::Plus)
                                                        .size_3p5()
                                                        .text_color(muted_fg),
                                                )
                                                .child(tr("unlock.open_or_create_another")),
                                        ),
                                ),
                        ),
                )
            })
    }

    // -------------------------------------------------------------------------
    // Onboarding & Add-Vault Multi-Step Wizard
    // -------------------------------------------------------------------------

    fn render_wizard(
        &self,
        step: WizardStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let bg = theme.background;
        let sidebar_bg = theme.sidebar;
        let fg = theme.foreground;
        let compact = window.viewport_size().width < px(600.0);

        // Welcome uses the serene main canvas; form steps sit cleanly on a card over `sidebar_bg`.
        let canvas_bg = if step == WizardStep::Welcome {
            bg
        } else {
            sidebar_bg
        };

        let body = match step {
            WizardStep::Welcome => self.render_wizard_welcome(cx).into_any_element(),
            WizardStep::ImportSource => self.render_import_sources(cx).into_any_element(),
            WizardStep::ImportFile(source) => self
                .render_import_file(source, window, cx)
                .into_any_element(),
            WizardStep::CreateDetails => self.render_wizard_create_details(cx).into_any_element(),
            WizardStep::CreatePassword => self.render_wizard_create_password(cx).into_any_element(),
            WizardStep::ExistingSource => self.render_wizard_existing_source(cx).into_any_element(),
            WizardStep::LocalFile => self.render_wizard_local_file(cx).into_any_element(),
            WizardStep::LocalUnlock => self.render_wizard_local_unlock(cx).into_any_element(),
            WizardStep::CloudConnect => self.render_wizard_cloud_connect(cx).into_any_element(),
            WizardStep::CloudUnlock => self.render_wizard_cloud_unlock(cx).into_any_element(),
        };

        let step_gen = self.wizard_transition_gen;

        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .id("wizard-screen")
            .track_focus(&self.focus_handle)
            .flex()
            .flex_col()
            .size_full()
            .bg(canvas_bg)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .text_color(fg)
            // Integrated top bar: optional Back to Unlock (only when returning from an existing vault) + drag region
            .child({
                let top_strip = window_chrome::leading_controls_top_strip(window, cx);
                let has_top_strip = top_strip.is_some();
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .children(top_strip)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(if has_top_strip { 40.0 } else { TOP_BAR_HEIGHT }))
                            .pl_4()
                            .when(!window_chrome::has_trailing_controls(window, cx), |el| {
                                el.pr_4()
                            })
                            .when(
                                self.has_configured_vault && step == WizardStep::Welcome,
                                |el| {
                                    el.child(
                                        div().flex_shrink_0().child(
                                            Button::new("wizard-back-unlock")
                                                .ghost()
                                                .small()
                                                .icon(IconName::ArrowLeft)
                                                .label(tr("unlock.back_to_unlock"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.return_to_quick_unlock(window, cx);
                                                })),
                                        ),
                                    )
                                },
                            )
                            .child(window_chrome::with_window_drag(
                                div().flex_1().min_w(px(16.0)).h_full(),
                            ))
                            .children(window_chrome::trailing_controls_reserve(window, cx)),
                    )
            })
            .child(
                div()
                    .id("wizard-scroll")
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
                            .when(compact, |el| el.px_4().py_4())
                            .when(!compact, |el| el.px_6().pb_10().pt_2())
                            .child(
                                div().w_full().max_w(px(440.0)).child(body).with_animation(
                                    SharedString::from(format!("wizard-step-{step_gen}")),
                                    Animation::new(Duration::from_millis(160))
                                        .with_easing(ease_out_cubic),
                                    |el, delta| el.opacity(delta).top(px(6.0 * (1.0 - delta))),
                                ),
                            ),
                    ),
            )
    }

    fn render_wizard_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let bg = theme.background;
        let card = theme.secondary;
        let card_hover = theme.secondary_hover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let is_dark = theme.is_dark();

        let title = if self.has_configured_vault {
            tr("unlock.add_vault_title")
        } else {
            tr("unlock.welcome_title")
        };

        let choice_card =
            |id: &'static str,
             icon: IconName,
             heading: SharedString,
             desc: SharedString,
             on_click: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_3p5()
                    .w_full()
                    .p_4()
                    .rounded_xl()
                    .bg(card)
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .hover(move |s| s.bg(card_hover).border_color(primary))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_click(this, window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(38.0))
                            .h(px(38.0))
                            .rounded_lg()
                            .flex_shrink_0()
                            .bg(crate::palette::palette(is_dark)
                                .teal_tint
                                .opacity(if is_dark { 0.16 } else { 0.11 }))
                            .text_color(primary)
                            .child(Icon::new(icon).size_4()),
                    )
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
                                    .font_semibold()
                                    .text_color(fg)
                                    .child(heading),
                            )
                            .child(div().text_xs().text_color(muted_fg).child(desc)),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size_4()
                            .text_color(muted_fg),
                    )
            };

        div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .gap_6()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(render_hero_padlock(
                        56.0,
                        false,
                        bg,
                        is_dark,
                        HeroPadlockState::Static,
                    ))
                    .child(
                        div()
                            .mt_2()
                            .text_2xl()
                            .font_semibold()
                            .text_color(fg)
                            .child(title),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap_3()
                    .child(choice_card(
                        "wizard-choice-create",
                        IconName::Plus,
                        tr("unlock.choice_create_title"),
                        tr("unlock.choice_create_desc"),
                        Box::new(|this, window, cx| {
                            this.goto_wizard(WizardStep::CreateDetails, window, cx);
                        }),
                    ))
                    .child(choice_card(
                        "wizard-choice-import",
                        IconName::Download,
                        tr("unlock.choice_import_title"),
                        tr("unlock.choice_import_desc"),
                        Box::new(|this, window, cx| {
                            this.goto_wizard(WizardStep::ImportSource, window, cx);
                        }),
                    ))
                    .child(choice_card(
                        "wizard-choice-existing",
                        IconName::FolderOpen,
                        tr("unlock.choice_existing_title"),
                        tr("unlock.choice_existing_desc"),
                        Box::new(|this, window, cx| {
                            this.goto_wizard(WizardStep::ExistingSource, window, cx);
                        }),
                    )),
            )
    }

    /// Reusable framed step card with back navigation, subtle step dots, heading, and error banner.
    fn wizard_card(
        &self,
        back_step: WizardStep,
        step_index: usize,
        step_total: usize,
        heading: impl Into<SharedString>,
        subtitle: Option<SharedString>,
        content: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let bg = theme.background;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;

        div()
            .flex()
            .flex_col()
            .w_full()
            .p_6()
            .gap_5()
            .rounded_xl()
            .bg(bg)
            .border_1()
            .border_color(border)
            .shadow_sm()
            // Top nav row: Back + subtle step dots
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Button::new("wizard-step-back")
                            .ghost()
                            .xsmall()
                            .text_color(muted_fg)
                            .icon(Icon::new(IconName::ArrowLeft).size_3p5())
                            .label(tr("common.back"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.goto_wizard(back_step, window, cx);
                            })),
                    )
                    .when(step_total > 1, |row| {
                        row.child(div().flex().items_center().gap_1p5().children(
                            (0..step_total).map(|i| {
                                let active = i == step_index;
                                let done = i < step_index;
                                div()
                                    .h(px(6.0))
                                    .w(px(if active { 18.0 } else { 6.0 }))
                                    .rounded_full()
                                    .bg(if active || done { primary } else { border })
                            }),
                        ))
                    }),
            )
            // Step heading
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_semibold()
                            .text_color(fg)
                            .child(SelectableText::new("wizard-heading", heading.into())),
                    )
                    .when_some(subtitle, |col, sub| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(muted_fg)
                                .child(SelectableText::new("wizard-subtitle", sub)),
                        )
                    }),
            )
            // Body
            .child(content)
            // Inline error banner
            .when_some(self.error_message.clone(), |el, err| {
                let danger = crate::palette::palette(cx.theme().is_dark()).danger;
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_lg()
                        .bg(danger.opacity(0.12))
                        .border_1()
                        .border_color(danger.opacity(0.35))
                        .text_xs()
                        .text_color(danger)
                        .child(SelectableText::new("wizard-error", SharedString::from(err))),
                )
            })
    }

    /// Route A — Step 2: Name & Save Location.
    fn render_wizard_create_details(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;

        let path_preview =
            compact_display_path(Path::new(self.create_path_input.read(cx).value().trim()));

        let content = div()
            .flex()
            .flex_col()
            .gap_4()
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
                            .child(tr("unlock.vault_name")),
                    )
                    .child(Input::new(&self.create_name_input).large()),
            )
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
                            .child(tr("unlock.save_location")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(secondary)
                            .border_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(fg)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(path_preview)),
                            )
                            .child(
                                Button::new("wizard-create-change-path")
                                    .ghost()
                                    .xsmall()
                                    .label(tr("settings.vault.change_ellipsis"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.browse_create_path(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                Button::new("wizard-create-next")
                    .primary()
                    .large()
                    .w_full()
                    .label(tr("common.continue"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.advance_to_create_password(window, cx);
                    })),
            );

        let (back, index, total, subtitle) = match &self.staged_import {
            Some(staged) => (staged.back_step, 2, 4, staged.preview()),
            None => (
                WizardStep::Welcome,
                0,
                2,
                tr("unlock.create_details_subtitle"),
            ),
        };
        self.wizard_card(
            back,
            index,
            total,
            tr("unlock.create_details_title"),
            Some(subtitle),
            content,
            cx,
        )
    }

    /// Route A — Step 3: Master Password & Confirmation.
    fn render_wizard_create_password(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let muted_fg = theme.muted_foreground;

        let pw_val = self.create_password_input.read(cx).value();
        let strength = estimate_strength(pw_val.as_ref());

        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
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
                                    .child(tr("unlock.master_password")),
                            )
                            .when(!pw_val.is_empty(), |row| {
                                row.child(strength_badge(strength, is_dark))
                            }),
                    )
                    .child(
                        Input::new(&self.create_password_input)
                            .large()
                            .mask_toggle(),
                    )
                    // Subtle strength meter bar
                    .child(strength_bar(strength, is_dark)),
            )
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
                            .child(tr("unlock.confirm_master_password")),
                    )
                    .child(Input::new(&self.create_confirm_input).large().mask_toggle()),
            )
            .child(
                Button::new("create-submit")
                    .primary()
                    .large()
                    .w_full()
                    .disabled(self.unlocking)
                    .when(self.unlocking, |b| b.icon(IconName::LoaderCircle))
                    .label(if self.unlocking {
                        self.unlock_status.clone()
                    } else if self.staged_import.is_some() {
                        ts("unlock.create_import_button")
                    } else {
                        ts("unlock.create_vault_button")
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.submit_create(window, cx);
                    })),
            );

        self.wizard_card(
            WizardStep::CreateDetails,
            if self.staged_import.is_some() { 3 } else { 1 },
            if self.staged_import.is_some() { 4 } else { 2 },
            tr("unlock.create_password_title"),
            Some(tr("unlock.create_password_subtitle")),
            content,
            cx,
        )
    }

    /// Route B — Step 2: Where is your existing vault?
    fn render_wizard_existing_source(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let list_hover = theme.list_hover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;
        let is_dark = theme.is_dark();

        let source_row =
            |id: &'static str,
             icon: IconName,
             title: SharedString,
             desc: SharedString,
             has_divider: bool,
             on_click: Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3p5()
                    .py_3()
                    .cursor_pointer()
                    .when(has_divider, |el| el.border_b_1().border_color(border))
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_click(this, window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded_lg()
                            .flex_shrink_0()
                            .bg(crate::palette::palette(is_dark)
                                .teal_tint
                                .opacity(if is_dark { 0.14 } else { 0.10 }))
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
            };

        let list = div()
            .flex()
            .flex_col()
            .rounded_xl()
            .bg(secondary)
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(source_row(
                "src-local",
                IconName::HardDrive,
                tr("unlock.source_local_title"),
                tr("unlock.source_local_desc"),
                true,
                Box::new(|this, window, cx| {
                    this.show_manual_local_path = false;
                    this.goto_wizard(WizardStep::LocalFile, window, cx);
                }),
            ))
            .child(source_row(
                "src-gdrive",
                IconName::Cloud,
                SharedString::from("Google Drive"),
                tr("unlock.source_gd_desc"),
                true,
                Box::new(|this, window, cx| {
                    this.switch_cloud_provider(SyncBackendKind::GoogleDrive, window, cx);
                    this.goto_wizard(WizardStep::CloudConnect, window, cx);
                }),
            ))
            .child(source_row(
                "src-dropbox",
                IconName::Cloud,
                SharedString::from("Dropbox"),
                tr("unlock.source_dbx_desc"),
                true,
                Box::new(|this, window, cx| {
                    this.switch_cloud_provider(SyncBackendKind::Dropbox, window, cx);
                    this.goto_wizard(WizardStep::CloudConnect, window, cx);
                }),
            ))
            .child(source_row(
                "src-onedrive",
                IconName::Cloud,
                SharedString::from("OneDrive"),
                tr("unlock.source_od_desc"),
                true,
                Box::new(|this, window, cx| {
                    this.switch_cloud_provider(SyncBackendKind::OneDrive, window, cx);
                    this.goto_wizard(WizardStep::CloudConnect, window, cx);
                }),
            ))
            .child(source_row(
                "src-webdav",
                IconName::Globe,
                SharedString::from("WebDAV"),
                tr("unlock.source_wd_desc"),
                false,
                Box::new(|this, window, cx| {
                    this.switch_cloud_provider(SyncBackendKind::WebDav, window, cx);
                    this.goto_wizard(WizardStep::CloudConnect, window, cx);
                }),
            ));

        self.wizard_card(
            WizardStep::Welcome,
            0,
            3,
            tr("unlock.existing_source_title"),
            Some(tr("unlock.existing_source_subtitle")),
            list,
            cx,
        )
    }

    /// Route B (local) — Step 3: Pick a local `.kdbx` file.
    fn render_wizard_local_file(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let list_hover = theme.list_hover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;

        let recents = self.recent_vaults.clone();

        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                Button::new("wizard-browse-local")
                    .primary()
                    .large()
                    .w_full()
                    .icon(IconName::FolderOpen)
                    .label(tr("unlock.choose_kdbx_button"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.browse_open_vault(true, window, cx);
                    })),
            )
            .when(!recents.is_empty(), |col| {
                col.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_medium()
                                .text_color(muted_fg)
                                .child(tr("unlock.recent_vaults")),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .rounded_lg()
                                .bg(secondary)
                                .border_1()
                                .border_color(border)
                                .overflow_hidden()
                                .children(recents.into_iter().enumerate().map(|(idx, path)| {
                                    let name = path
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .map(String::from)
                                        .unwrap_or_else(|| ts("common.vault"));
                                    let short = compact_display_path(&path);
                                    div()
                                        .id(SharedString::from(format!("wizard-recent-{idx}")))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_3()
                                        .py_2()
                                        .cursor_pointer()
                                        .when(idx > 0, |el| el.border_t_1().border_color(border))
                                        .hover(move |s| s.bg(list_hover))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.select_recent_vault(&path, window, cx);
                                            this.goto_wizard(WizardStep::LocalUnlock, window, cx);
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(fg)
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .child(SharedString::from(name)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .child(SharedString::from(short)),
                                                ),
                                        )
                                        .child(
                                            Icon::new(IconName::ChevronRight)
                                                .size_3p5()
                                                .text_color(primary),
                                        )
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div().flex().justify_center().child(
                            Button::new("wizard-local-manual-toggle")
                                .ghost()
                                .xsmall()
                                .text_color(muted_fg)
                                .label(if self.show_manual_local_path {
                                    tr("unlock.hide_manual_path")
                                } else {
                                    tr("unlock.enter_path_manually")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_manual_local_path = !this.show_manual_local_path;
                                    cx.notify();
                                })),
                        ),
                    )
                    .when(self.show_manual_local_path, |col| {
                        col.child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.open_path_input)),
                                )
                                .child(
                                    Button::new("wizard-local-manual-next")
                                        .outline()
                                        .label(tr("unlock.next"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.advance_to_local_unlock(window, cx);
                                        })),
                                ),
                        )
                    }),
            );

        self.wizard_card(
            WizardStep::ExistingSource,
            1,
            3,
            tr("unlock.local_file_title"),
            Some(tr("unlock.local_file_subtitle")),
            content,
            cx,
        )
    }

    /// Route B (local) — Step 4: Unlock chosen local vault.
    fn render_wizard_local_unlock(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let path_str = self.open_path_input.read(cx).value().trim().to_string();
        let path = PathBuf::from(&path_str);
        let vault_name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| ts("common.vault"));
        let short_path = compact_display_path(&path);
        let busy = self.unlocking;

        let content = div()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(Input::new(&self.open_password_input).large().mask_toggle())
            .when(self.show_keyfile, |col| {
                col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&self.open_keyfile_input).small()),
                        )
                        .child(
                            Button::new("wizard-browse-kf")
                                .outline()
                                .small()
                                .label(tr("unlock.browse_short"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.browse_keyfile(window, cx);
                                })),
                        ),
                )
            })
            .child(
                Button::new("wizard-local-unlock-submit")
                    .primary()
                    .large()
                    .w_full()
                    .disabled(busy)
                    .when(self.unlocking, |b| b.icon(IconName::LoaderCircle))
                    .label(if self.unlocking {
                        self.unlock_status.clone()
                    } else {
                        ts("unlock.unlock_vault_button")
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.submit_open(window, cx);
                    })),
            )
            .child(
                div().flex().justify_center().child(
                    Button::new("wizard-toggle-kf")
                        .ghost()
                        .xsmall()
                        .label(if self.show_keyfile {
                            tr("unlock.hide_keyfile")
                        } else {
                            tr("unlock.use_a_keyfile")
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_keyfile = !this.show_keyfile;
                            cx.notify();
                        })),
                ),
            );

        self.wizard_card(
            WizardStep::LocalFile,
            2,
            3,
            rust_i18n::t!("unlock.unlock_named", name = vault_name).into_owned(),
            Some(SharedString::from(short_path)),
            content,
            cx,
        )
    }

    /// Route B2 — Step 3: Connect to chosen cloud provider & pick vault file.
    fn render_cloud_oauth_waiting_actions(
        &self,
        prefix: &str,
        muted_fg: Hsla,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let copied = self.cloud_oauth_copied;
        let has_url = self.cloud_oauth_url.is_some();
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap_3()
            .when(has_url, |row| {
                row.child(
                    Button::new(SharedString::from(format!("cloud-oauth-copy-{prefix}")))
                        .ghost()
                        .xsmall()
                        .text_color(muted_fg)
                        .label(if copied {
                            tr("unlock.copied_signin_link")
                        } else {
                            tr("unlock.copy_signin_link")
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.copy_cloud_oauth_url(window, cx);
                        })),
                )
            })
            .child(
                Button::new(SharedString::from(format!("cloud-oauth-cancel-{prefix}")))
                    .ghost()
                    .xsmall()
                    .text_color(muted_fg)
                    .label(tr("common.cancel"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_cloud_oauth(cx);
                    })),
            )
    }

    fn render_wizard_cloud_connect(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let list_hover = theme.list_hover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let primary = theme.primary;

        let kind = self.cloud_kind;
        let connected = !self.cloud_access_token.is_empty() || !self.cloud_refresh_token.is_empty();

        let cloud_file_rows: Vec<_> = self
            .cloud_files
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                let name = f.name.clone();
                let path_or_id = f.path_or_id.clone();
                let display_sub = f
                    .display_path
                    .clone()
                    .unwrap_or_else(|| f.path_or_id.clone());
                let display_for_click = display_sub.clone();
                div()
                    .id(SharedString::from(format!("cloud-pick-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .when(idx > 0, |el| el.border_t_1().border_color(border))
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let local_name = cloud_local_filename(&name, false);
                        this.cloud_local_cache.update(cx, |s, cx| {
                            s.set_value(
                                default_vault_save_path(&local_name).display().to_string(),
                                window,
                                cx,
                            );
                        });
                        match kind {
                            SyncBackendKind::Dropbox => {
                                this.cloud_remote_path.update(cx, |s, cx| {
                                    s.set_value(path_or_id.clone(), window, cx)
                                });
                            }
                            SyncBackendKind::OneDrive => {
                                this.cloud_remote_path.update(cx, |s, cx| {
                                    s.set_value(display_for_click.clone(), window, cx);
                                });
                                this.cloud_file_id.update(cx, |s, cx| {
                                    s.set_value(path_or_id.clone(), window, cx)
                                });
                            }
                            SyncBackendKind::GoogleDrive | SyncBackendKind::WebDav => {
                                this.cloud_remote_path
                                    .update(cx, |s, cx| s.set_value(name.clone(), window, cx));
                                this.cloud_file_id.update(cx, |s, cx| {
                                    s.set_value(path_or_id.clone(), window, cx)
                                });
                            }
                        }
                        this.goto_wizard(WizardStep::CloudUnlock, window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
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
                                    .child(SharedString::from(display_sub)),
                            ),
                    )
                    .child(
                        Icon::new(IconName::ChevronRight)
                            .size_3p5()
                            .text_color(primary),
                    )
            })
            .collect();

        let (heading, subtitle) = match kind {
            SyncBackendKind::Dropbox => (
                tr("unlock.connect_dbx_title"),
                if connected {
                    tr("unlock.connect_dbx_sub_connected")
                } else {
                    tr("unlock.connect_dbx_sub_idle")
                },
            ),
            SyncBackendKind::GoogleDrive => (
                tr("unlock.connect_gd_title"),
                if connected {
                    tr("unlock.connect_gd_sub_connected")
                } else {
                    tr("unlock.connect_gd_sub_idle")
                },
            ),
            SyncBackendKind::OneDrive => (
                tr("unlock.connect_od_title"),
                if connected {
                    tr("unlock.connect_od_sub_connected")
                } else {
                    tr("unlock.connect_od_sub_idle")
                },
            ),
            SyncBackendKind::WebDav => (tr("unlock.connect_wd_title"), tr("unlock.connect_wd_sub")),
        };

        let mut cloud_file_rows_opt = Some(cloud_file_rows);
        let content =
            div()
                .flex()
                .flex_col()
                .gap_3p5()
                // Dropbox OAuth flow
                .when(kind == SyncBackendKind::Dropbox, |col| {
                    let rows = cloud_file_rows_opt.take().unwrap_or_default();
                    col.when(connected, |c| {
                        c.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(crate::palette::palette(false).teal_tint.opacity(0.14))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(primary)
                                        .child(Icon::new(IconName::Check).size_3p5())
                                        .child(SharedString::from(
                                            rust_i18n::t!(
                                                "unlock.connected_account",
                                                account = &self.cloud_account
                                            )
                                            .into_owned(),
                                        )),
                                )
                                .child(
                                    Button::new("cloud-reconnect-dbx")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.cloud_oauth_cooldown)
                                        .label(if self.cloud_oauth_cooldown {
                                            tr("settings.sync.opening_short")
                                        } else if self.cloud_oauth_in_progress {
                                            tr("settings.sync.open_again")
                                        } else {
                                            tr("unlock.reconnect")
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_cloud_oauth(window, cx);
                                        })),
                                ),
                        )
                    })
                    .when(!connected, |c| {
                        c.child(
                            Button::new("cloud-oauth-signin")
                                .primary()
                                .large()
                                .w_full()
                                .disabled(self.cloud_busy || self.cloud_oauth_cooldown)
                                .icon(if self.cloud_oauth_cooldown {
                                    IconName::LoaderCircle
                                } else {
                                    IconName::ExternalLink
                                })
                                .label(if self.cloud_oauth_cooldown {
                                    tr("settings.sync.opening_browser")
                                } else if self.cloud_oauth_in_progress {
                                    tr("settings.sync.open_browser_again")
                                } else {
                                    tr("settings.sync.dbx_signin_btn")
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_cloud_oauth(window, cx);
                                })),
                        )
                        .when(self.cloud_oauth_in_progress, |c| {
                            c.child(self.render_cloud_oauth_waiting_actions("dbx", muted_fg, cx))
                        })
                        .child(
                            div().flex().justify_center().child(
                                Button::new("cloud-dbx-adv-toggle")
                                    .ghost()
                                    .xsmall()
                                    .text_color(muted_fg)
                                    .label(if self.show_cloud_advanced {
                                        tr("unlock.adv_dbx_hide")
                                    } else {
                                        tr("unlock.adv_dbx_show")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_cloud_advanced = !this.show_cloud_advanced;
                                        cx.notify();
                                    })),
                            ),
                        )
                        .when(self.show_cloud_advanced, |adv| {
                            adv.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(Input::new(&self.cloud_app_key))
                                    .child(
                                        div().text_xs().text_color(muted_fg).child(
                                            SharedString::from(
                                                rust_i18n::t!(
                                                    "settings.sync.redirect_uri",
                                                    uri = DROPBOX_REDIRECT_URI
                                                )
                                                .into_owned(),
                                            ),
                                        ),
                                    ),
                            )
                        })
                    })
                    .when(connected && !rows.is_empty(), |c| {
                        c.child(
                            div()
                                .flex()
                                .flex_col()
                                .rounded_lg()
                                .bg(secondary)
                                .border_1()
                                .border_color(border)
                                .overflow_hidden()
                                .children(rows),
                        )
                    })
                    .when(connected, |c| {
                        c.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(muted_fg)
                                        .child(tr("unlock.or_enter_dbx_path")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(Input::new(&self.cloud_remote_path)),
                                        )
                                        .child(
                                            Button::new("cloud-dbx-continue")
                                                .primary()
                                                .label(tr("common.continue"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.advance_to_cloud_unlock(window, cx);
                                                })),
                                        ),
                                ),
                        )
                    })
                })
                // Google Drive OAuth flow
                .when(kind == SyncBackendKind::GoogleDrive, |col| {
                    let rows = cloud_file_rows_opt.take().unwrap_or_default();
                    col.when(connected, |c| {
                        c.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(crate::palette::palette(false).teal_tint.opacity(0.14))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(primary)
                                        .child(Icon::new(IconName::Check).size_3p5())
                                        .child(SharedString::from(
                                            rust_i18n::t!(
                                                "unlock.connected_account",
                                                account = &self.cloud_account
                                            )
                                            .into_owned(),
                                        )),
                                )
                                .child(
                                    Button::new("cloud-reconnect-gd")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.cloud_oauth_cooldown)
                                        .label(if self.cloud_oauth_cooldown {
                                            tr("settings.sync.opening_short")
                                        } else if self.cloud_oauth_in_progress {
                                            tr("settings.sync.open_again")
                                        } else {
                                            tr("unlock.reconnect")
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_cloud_oauth(window, cx);
                                        })),
                                ),
                        )
                    })
                    .when(!connected, |c| {
                        c.child(
                            Button::new("cloud-oauth-signin")
                                .primary()
                                .large()
                                .w_full()
                                .disabled(self.cloud_busy || self.cloud_oauth_cooldown)
                                .icon(if self.cloud_oauth_cooldown {
                                    IconName::LoaderCircle
                                } else {
                                    IconName::ExternalLink
                                })
                                .label(if self.cloud_oauth_cooldown {
                                    tr("settings.sync.opening_browser")
                                } else if self.cloud_oauth_in_progress {
                                    tr("settings.sync.open_browser_again")
                                } else {
                                    tr("unlock.signin_choose_kdbx")
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_cloud_oauth(window, cx);
                                })),
                        )
                        .when(self.cloud_oauth_in_progress, |c| {
                            c.child(self.render_cloud_oauth_waiting_actions("gd", muted_fg, cx))
                        })
                        .child(
                            div().flex().justify_center().child(
                                Button::new("cloud-gd-adv-toggle")
                                    .ghost()
                                    .xsmall()
                                    .text_color(muted_fg)
                                    .label(if self.show_cloud_advanced {
                                        tr("unlock.adv_gd_hide")
                                    } else {
                                        tr("unlock.adv_gd_show")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_cloud_advanced = !this.show_cloud_advanced;
                                        cx.notify();
                                    })),
                            ),
                        )
                        .when(self.show_cloud_advanced, |adv| {
                            adv.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .child(Input::new(&self.cloud_app_key))
                                    .child(Input::new(&self.cloud_client_secret).mask_toggle()),
                            )
                        })
                    })
                    .when(connected && !rows.is_empty(), |c| {
                        c.child(
                            div()
                                .flex()
                                .flex_col()
                                .rounded_lg()
                                .bg(secondary)
                                .border_1()
                                .border_color(border)
                                .overflow_hidden()
                                .children(rows),
                        )
                    })
                    .when(connected, |c| {
                        c.child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.cloud_remote_path)),
                                )
                                .child(
                                    Button::new("cloud-gd-continue")
                                        .primary()
                                        .label(tr("common.continue"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.advance_to_cloud_unlock(window, cx);
                                        })),
                                ),
                        )
                    })
                })
                // OneDrive OAuth flow
                .when(kind == SyncBackendKind::OneDrive, |col| {
                    let rows = cloud_file_rows_opt.take().unwrap_or_default();
                    col.when(connected, |c| {
                        c.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .bg(crate::palette::palette(false).teal_tint.opacity(0.14))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(primary)
                                        .child(Icon::new(IconName::Check).size_3p5())
                                        .child(SharedString::from(
                                            rust_i18n::t!(
                                                "unlock.connected_account",
                                                account = &self.cloud_account
                                            )
                                            .into_owned(),
                                        )),
                                )
                                .child(
                                    Button::new("cloud-reconnect-od")
                                        .ghost()
                                        .xsmall()
                                        .disabled(self.cloud_oauth_cooldown)
                                        .label(if self.cloud_oauth_cooldown {
                                            tr("settings.sync.opening_short")
                                        } else if self.cloud_oauth_in_progress {
                                            tr("settings.sync.open_again")
                                        } else {
                                            tr("unlock.reconnect")
                                        })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_cloud_oauth(window, cx);
                                        })),
                                ),
                        )
                    })
                    .when(!connected, |c| {
                        c.child(
                            Button::new("cloud-oauth-signin-od")
                                .primary()
                                .large()
                                .w_full()
                                .disabled(self.cloud_busy || self.cloud_oauth_cooldown)
                                .icon(if self.cloud_oauth_cooldown {
                                    IconName::LoaderCircle
                                } else {
                                    IconName::ExternalLink
                                })
                                .label(if self.cloud_oauth_cooldown {
                                    tr("settings.sync.opening_browser")
                                } else if self.cloud_oauth_in_progress {
                                    tr("settings.sync.open_browser_again")
                                } else {
                                    tr("settings.sync.od_signin_btn")
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.start_cloud_oauth(window, cx);
                                })),
                        )
                        .when(self.cloud_oauth_in_progress, |c| {
                            c.child(self.render_cloud_oauth_waiting_actions("od", muted_fg, cx))
                        })
                        .child(
                            div().flex().justify_center().child(
                                Button::new("cloud-od-adv-toggle")
                                    .ghost()
                                    .xsmall()
                                    .text_color(muted_fg)
                                    .label(if self.show_cloud_advanced {
                                        tr("unlock.adv_od_hide")
                                    } else {
                                        tr("unlock.adv_od_show")
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_cloud_advanced = !this.show_cloud_advanced;
                                        cx.notify();
                                    })),
                            ),
                        )
                        .when(self.show_cloud_advanced, |adv| {
                            adv.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1p5()
                                    .child(Input::new(&self.cloud_app_key))
                                    .child(
                                        div().text_xs().text_color(muted_fg).child(
                                            SharedString::from(
                                                rust_i18n::t!(
                                                    "settings.sync.redirect_uri",
                                                    uri = ONEDRIVE_REDIRECT_URI
                                                )
                                                .into_owned(),
                                            ),
                                        ),
                                    ),
                            )
                        })
                    })
                    .when(connected && !rows.is_empty(), |c| {
                        c.child(
                            div()
                                .flex()
                                .flex_col()
                                .rounded_lg()
                                .bg(secondary)
                                .border_1()
                                .border_color(border)
                                .overflow_hidden()
                                .children(rows),
                        )
                    })
                    .when(connected, |c| {
                        c.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(muted_fg)
                                        .child(tr("unlock.or_enter_od_path")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(Input::new(&self.cloud_remote_path)),
                                        )
                                        .child(
                                            Button::new("cloud-od-continue")
                                                .primary()
                                                .label(tr("common.continue"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.advance_to_cloud_unlock(window, cx);
                                                })),
                                        ),
                                ),
                        )
                    })
                })
                // WebDAV flow
                .when(kind == SyncBackendKind::WebDav, |col| {
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(muted_fg)
                                    .child(tr("unlock.vault_url_label")),
                            )
                            .child(Input::new(&self.cloud_webdav_url)),
                    )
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
                                    .child(tr("field.username")),
                            )
                            .child(Input::new(&self.cloud_webdav_user)),
                    )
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
                                    .child(tr("field.password")),
                            )
                            .child(Input::new(&self.cloud_webdav_pass).mask_toggle()),
                    )
                    .child(
                        Button::new("cloud-wd-continue")
                            .primary()
                            .large()
                            .w_full()
                            .label(tr("common.continue"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.advance_to_cloud_unlock(window, cx);
                            })),
                    )
                });

        self.wizard_card(
            WizardStep::ExistingSource,
            1,
            3,
            heading,
            Some(subtitle),
            content,
            cx,
        )
    }

    /// Route B2 — Step 4: Enter master password & confirm local cache copy location.
    fn render_wizard_cloud_unlock(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let secondary = theme.secondary;
        let border = theme.border;
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;

        let is_webdav = self.cloud_kind == SyncBackendKind::WebDav;
        let remote_label = if is_webdav {
            self.cloud_webdav_url.read(cx).value().trim().to_string()
        } else {
            self.cloud_remote_path.read(cx).value().trim().to_string()
        };
        let derived_file = cloud_local_filename(&remote_label, is_webdav);
        let vault_name = Path::new(&derived_file)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| ts("common.vault"));
        let cache_preview =
            compact_display_path(Path::new(self.cloud_local_cache.read(cx).value().trim()));

        let content = div()
            .flex()
            .flex_col()
            .gap_4()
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
                            .child(tr("unlock.master_password")),
                    )
                    .child(Input::new(&self.cloud_password).large().mask_toggle()),
            )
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
                            .child(tr("unlock.local_synced_copy")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(secondary)
                            .border_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .text_color(fg)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(cache_preview)),
                            )
                            .child(
                                Button::new("wizard-cloud-change-cache")
                                    .ghost()
                                    .xsmall()
                                    .label(tr("settings.vault.change_ellipsis"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.browse_cloud_cache_path(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                Button::new("cloud-download-unlock")
                    .primary()
                    .large()
                    .w_full()
                    .disabled(self.cloud_busy)
                    .icon(if self.cloud_busy {
                        IconName::LoaderCircle
                    } else {
                        IconName::Cloud
                    })
                    .label(if self.cloud_busy {
                        tr("unlock.status_downloading")
                    } else {
                        tr("unlock.download_and_unlock")
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.submit_cloud_open(window, cx);
                    })),
            );

        self.wizard_card(
            WizardStep::CloudConnect,
            2,
            3,
            rust_i18n::t!("unlock.unlock_named", name = vault_name).into_owned(),
            Some(SharedString::from(format!(
                "{} · {}",
                self.cloud_kind.label(),
                remote_label
            ))),
            content,
            cx,
        )
    }
}

const DEFAULT_VAULT_FILENAME: &str = "Vault.kdbx";

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

/// Derive a safe local `.kdbx` filename from a cloud path, filename, or WebDAV URL,
/// preserving the original remote file name whenever possible.
fn cloud_local_filename(remote: &str, is_url: bool) -> String {
    let trimmed = remote.trim();
    if trimmed.is_empty() {
        return DEFAULT_VAULT_FILENAME.to_string();
    }

    let segment = if is_url {
        let without_fragment = trimmed.split('#').next().unwrap_or(trimmed);
        let without_query = without_fragment
            .split('?')
            .next()
            .unwrap_or(without_fragment);
        let path_part = without_query
            .split_once("://")
            .and_then(|(_, rest)| rest.split_once('/').map(|(_, p)| p))
            .unwrap_or("");
        let raw_seg = path_part
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("");
        percent_decode_utf8(raw_seg)
    } else {
        trimmed
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("")
            .to_string()
    };

    let cleaned: String = segment
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string();

    let has_kdbx_ext = cleaned.len() >= 5
        && cleaned.as_bytes()[cleaned.len() - 5..].eq_ignore_ascii_case(b".kdbx");
    let stem = if has_kdbx_ext {
        cleaned[..cleaned.len() - 5].trim().trim_matches('.')
    } else {
        cleaned.trim_matches('.')
    };

    if stem.is_empty() {
        DEFAULT_VAULT_FILENAME.to_string()
    } else {
        format!("{stem}.kdbx")
    }
}

fn sanitize_vault_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect::<String>()
        .trim()
        .to_string();
    let has_kdbx_ext = cleaned.len() >= 5
        && cleaned.as_bytes()[cleaned.len() - 5..].eq_ignore_ascii_case(b".kdbx");
    let stem = if has_kdbx_ext {
        cleaned[..cleaned.len() - 5].trim().trim_matches('.')
    } else {
        cleaned.trim_matches('.')
    };
    if stem.is_empty() {
        "Personal.kdbx".to_string()
    } else {
        format!("{stem}.kdbx")
    }
}

fn compact_display_path(path: &Path) -> String {
    let full = path.display().to_string();
    if let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .and_then(|h| h.into_string().ok())
        .filter(|h| !h.is_empty())
        && let Some(rest) = full.strip_prefix(&home)
    {
        return format!("~{rest}");
    }
    full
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
            UnlockScreen::Wizard(step) => {
                #[cfg(target_os = "macos")]
                self.stop_mac_touch_id();
                self.render_wizard(step, window, cx).into_any_element()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_local_filename_preserves_remote_names() {
        assert_eq!(
            cloud_local_filename("/KeePassZ/Personal.kdbx", false),
            "Personal.kdbx"
        );
        assert_eq!(
            cloud_local_filename("My Passwords.kdbx", false),
            "My Passwords.kdbx"
        );
        assert_eq!(cloud_local_filename("/Sub/Work.KDBX", false), "Work.kdbx");
        assert_eq!(cloud_local_filename("Personal", false), "Personal.kdbx");
        assert_eq!(
            cloud_local_filename(
                "https://cloud.example.com/dav/My%20Vault.kdbx?download=1",
                true
            ),
            "My Vault.kdbx"
        );
        assert_eq!(
            cloud_local_filename(
                "https://cloud.example.com/dav/%E3%83%91%E3%82%B9%E3%83%AF%E3%83%BC%E3%83%89.kdbx",
                true
            ),
            "パスワード.kdbx"
        );
        assert_eq!(
            cloud_local_filename("https://cloud.example.com/dav/Secrets/", true),
            "Secrets.kdbx"
        );
        assert_eq!(
            cloud_local_filename("https://cloud.example.com/", true),
            "Vault.kdbx"
        );
        assert_eq!(cloud_local_filename("", false), "Vault.kdbx");
        assert_eq!(cloud_local_filename(".kdbx", false), "Vault.kdbx");
    }
}
