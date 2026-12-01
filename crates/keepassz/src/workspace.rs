use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDateTime, Utc};
use gpui_kit::assets::IconName;
use gpui_kit::base::{Disableable as _, Easing, Presence, SelectableText, StyledExt as _, Transition};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    resizable::{ResizableState, h_resizable, resizable_panel},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    Animation, AnimationExt as _, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, PathPromptOptions, Pixels, Render, RenderImage, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription,
    UniformListScrollHandle, Window, actions, div, hsla, img, linear_color_stop, linear_gradient,
    prelude::FluentBuilder as _, px, relative, rgb, uniform_list,
};
use keepassz_core::{
    AppConfig, CustomField, DraftAttachment, EntryDetail, EntryDraft, EntryIcon, EntryIconChoice,
    EntrySummary, SidebarFilter, SidebarSnapshot, SortDirection, SortField, SortSpec,
    SyncBackendConfig, SyncProfile, SyncState, build_backend, estimate_strength,
    resolve_entry_icon, sync_vault, unique_attachment_name,
};
use secrecy::{ExposeSecret as _, SecretString};
use uuid::Uuid;

use crate::brand_icon::render_outline_padlock;
use crate::entry_icon::{
    ENTRY_ICON_CATALOG, EntryIconKind, custom_render_image_from_kdbx_bytes, icon_device_px,
    normalize_local_image_to_png, rasterize_builtin_to_png, render_builtin_entry_icon,
    render_entry_icon,
};
use crate::generator::{GeneratorDrawer, GeneratorEvent};
use crate::settings_view::SettingsSection;
use crate::theme::{
    MONO_FONT_WEIGHT, detail_label_color, disambiguated_font_features, tabular_font_features,
};
use crate::ui_helpers::{
    AttachmentKind, FieldFontTier, MASKED_SECRET_BULLETS, classify_attachment,
    classify_custom_field_tier, composite_over, format_card_number, format_file_size,
    is_card_number_field, is_previewable_attachment, password_highlights, split_url_scheme,
    strength_badge, strength_indicator, with_alpha,
};
use crate::unlock::UnlockedVault;
use crate::window_chrome::{self, TOP_BAR_HEIGHT};

mod browser_ops;

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

actions!(
    keepassz,
    [
        FocusSearch,
        NewItem,
        ToggleGenerator,
        OpenSettings,
        CloseSettings,
        LockVault,
        QuitApp,
        SaveItem,
        SyncNow,
        CancelEdit,
        SelectPrev,
        SelectNext,
        ZoomIn,
        ZoomOut,
        ZoomReset,
    ]
);

pub enum WorkspaceEvent {
    Lock,
    Quit,
    ToggleTheme,
    OpenSettings(SettingsSection),
    SyncProfileChanged,
    SyncStatusChanged,
    BrowserAssociationsChanged,
    SortChanged(SortSpec),
    MasterPasswordChanged(Result<(), String>),
}

/// Why a cloud sync runs. Only user-visible triggers report their outcome with a toast;
/// background syncs (unlock, window activation, periodic pull) just flip the sidebar status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SyncTrigger {
    /// Unlock, window activation, periodic timer, or a retry after a failed background sync.
    Background,
    /// Push after a local save.
    AfterSave,
    /// Explicit "Sync Now" (menu / shortcut) or a freshly saved sync configuration.
    Manual,
}

/// Periodic pull while the vault is unlocked. A no-change sync is a single metadata request
/// (`stat`), so this mostly costs one tiny HTTP round-trip per interval.
const BACKGROUND_SYNC_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// Re-activating the window pulls again only if the last sync is at least this old, so
/// alt-tabbing back and forth does not hammer the backend.
const ACTIVATION_SYNC_COOLDOWN: Duration = Duration::from_secs(60);
/// After a failed background sync (e.g. network still down right after resume), retry soon
/// and only surface the error in the status line if the retry fails too.
const BACKGROUND_SYNC_RETRY: Duration = Duration::from_secs(30);

// Three-pane layout widths in window-local logical pixels (they scale with the UI zoom).
// The detail-pane minimum matches 1Password's (~300px before its header actions truncate).
pub const SIDEBAR_DEFAULT_WIDTH: f32 = 230.0;
pub const SIDEBAR_MIN_WIDTH: f32 = 180.0;
const SIDEBAR_MAX_WIDTH: f32 = 340.0;
const LIST_PANE_DEFAULT_WIDTH: f32 = 340.0;
pub const LIST_PANE_MIN_WIDTH: f32 = 240.0;
const LIST_PANE_MAX_WIDTH: f32 = 560.0;
pub const DETAIL_PANE_MIN_WIDTH: f32 = 300.0;

const MAX_ATTACHMENT_BYTES: usize = 50 * 1024 * 1024;

struct CustomFieldRow {
    row_id: u64,
    name: Entity<InputState>,
    value: Entity<InputState>,
    protected: bool,
}

struct EditorAttachment {
    row_id: u64,
    original_name: Option<String>,
    name: String,
    size: usize,
    new_data: Option<Vec<u8>>,
}

enum AttachmentPreviewContent {
    Image {
        image: Arc<RenderImage>,
        width: u32,
        height: u32,
    },
    Text(String),
    Error(String),
}

struct AttachmentPreview {
    entry_id: Uuid,
    name: String,
    size: usize,
    content: AttachmentPreviewContent,
}

struct EditorForm {
    editing_id: Option<Uuid>,
    favorite: bool,
    group_id: Option<Uuid>,
    title: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    totp: Entity<InputState>,
    url: Entity<InputState>,
    tags: Entity<InputState>,
    notes: Entity<TextareaState>,
    custom_fields: Vec<CustomFieldRow>,
    next_custom_row_id: u64,
    attachments: Vec<EditorAttachment>,
    next_attachment_row_id: u64,
    original_explicit_builtin: Option<String>,
    original_custom_icon_id: Option<Uuid>,
    icon_choice: EntryIconChoice,
    _subscriptions: Vec<Subscription>,
}

pub struct VaultWorkspace {
    unlocked: UnlockedVault,
    clipboard_clear_secs: u64,
    auto_lock_minutes: u64,
    compact_density: bool,
    last_activity: Instant,

    focus_handle: FocusHandle,
    outer_resizable: Entity<ResizableState>,
    inner_resizable: Entity<ResizableState>,
    list_scroll_handle: UniformListScrollHandle,
    filter: SidebarFilter,
    sort: SortSpec,
    search_input: Entity<InputState>,
    query: String,
    selected_id: Option<Uuid>,
    reveal_password: bool,
    revealed_custom_fields: HashSet<String>,

    // Cached snapshots so render() stays O(visible rows) even on 500+ entry vaults
    cached_sidebar: SidebarSnapshot,
    cached_items: Vec<EntrySummary>,
    custom_icon_cache: RefCell<HashMap<(Uuid, bool, bool, u32, u32), Arc<RenderImage>>>,
    search_placeholder: String,

    // 1Password-style popovers: vertical app menu, sort menu, and item more-actions menu
    show_menu: bool,
    show_sort_menu: bool,
    show_item_menu: bool,
    timestamps_expanded: bool,

    editor: Option<EditorForm>,
    show_icon_picker: bool,
    icon_picker_search: Entity<InputState>,
    icon_picker_query: String,
    attachment_preview: Option<AttachmentPreview>,
    adding_group: bool,
    new_group_input: Entity<InputState>,
    generator: Entity<GeneratorDrawer>,
    show_generator: bool,

    // Background save state (prevents Argon2 save from blocking UI thread)
    saving: bool,
    save_pending: bool,
    /// Pending usage_count / last_access updates deferred until next save, lock, or exit.
    usage_dirty: bool,

    /// Toast of the newest save deferred while a save or sync was in flight.
    pending_save_toast: Option<String>,

    sync_profile: Option<SyncProfile>,
    syncing: bool,
    sync_error: Option<String>,
    /// Sync requested while a save/sync was running; runs once the current one finishes.
    sync_pending: Option<SyncTrigger>,
    /// Wall-clock time of the last finished sync attempt (success or failure). Wall-clock on
    /// purpose: `Instant` stops during suspend, but a laptop waking up should pull right away.
    last_sync_attempt: Option<std::time::SystemTime>,
    /// Consecutive failed background syncs (reset by any success).
    background_sync_failures: u32,
    status_toast: Option<String>,
    last_toast_text: String,
    toast_generation: u64,
    clipboard_generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for VaultWorkspace {}

impl Drop for VaultWorkspace {
    fn drop(&mut self) {
        // Persist any deferred usage_count / last_access updates locally on direct exit
        // (lock_vault already flushes asynchronously and clears `usage_dirty`).
        if self.usage_dirty {
            self.usage_dirty = false;
            let _ = self.unlocked.vault.save_file(
                &self.unlocked.path,
                &self.unlocked.master_password,
                self.unlocked.keyfile.as_deref(),
            );
        }
    }
}

impl Focusable for VaultWorkspace {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VaultWorkspace {
    /// Current sidebar width (the outer split's first panel), falling back to the default before
    /// the first layout pass.
    fn sidebar_width(&self, cx: &App) -> f32 {
        self.outer_resizable
            .read(cx)
            .sizes()
            .first()
            .map(|p| f32::from(*p))
            .filter(|w| *w > 0.0)
            .unwrap_or(SIDEBAR_DEFAULT_WIDTH)
    }

    pub fn new(
        unlocked: UnlockedVault,
        app_config: &AppConfig,
        sync_profile: Option<SyncProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let clipboard_clear_secs = app_config.clipboard_clear_secs;
        let auto_lock_minutes = app_config.auto_lock_minutes;
        let compact_density = app_config.compact_density;
        let initial_sort = app_config.sort;

        let cached_sidebar = unlocked.vault.sidebar_snapshot();
        let cached_items = unlocked
            .vault
            .list_entries(&SidebarFilter::All, "", initial_sort);
        let initial_selected = cached_items.first().map(|e| e.id);

        let outer_resizable = cx.new(|_| ResizableState::default());
        let inner_resizable = cx.new(|_| ResizableState::default());

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search in All Items..."));
        let sub_search = cx.subscribe_in(&search_input, window, |this, state, ev, _, cx| match ev {
            InputEvent::Change => {
                this.note_activity();
                this.query = state.read(cx).value().to_string();
                this.refresh_items_cache();
                cx.notify();
            }
            InputEvent::Focus | InputEvent::Blur => {
                cx.notify();
            }
            _ => {}
        });

        let new_group_input = cx.new(|cx| InputState::new(window, cx).placeholder("New group name"));
        let sub_group = cx.subscribe_in(&new_group_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm_add_group(window, cx);
            }
        });

        let icon_picker_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search services or categories...")
        });
        let sub_icon_search =
            cx.subscribe_in(&icon_picker_search, window, |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.icon_picker_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            });

        let generator = cx.new(|_| GeneratorDrawer::new(false));
        let sub_gen = cx.subscribe_in(&generator, window, |this, _, ev, window, cx| match ev {
            GeneratorEvent::Close => {
                this.show_generator = false;
                cx.notify();
            }
            GeneratorEvent::Copy(pw) => {
                this.copy_secret("Generated password", pw.clone(), true, cx);
            }
            GeneratorEvent::UsePassword(pw) => {
                if let Some(form) = &this.editor {
                    form.password
                        .update(cx, |s, cx| s.set_value(pw.clone(), window, cx));
                    this.show_generator = false;
                    this.show_toast("Applied generated password", cx);
                    cx.notify();
                }
            }
        });

        // 1-second timer for live TOTP countdowns + idle auto-lock check.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.auto_lock_minutes > 0
                            && this.last_activity.elapsed()
                                >= Duration::from_secs(this.auto_lock_minutes * 60)
                        {
                            cx.emit(WorkspaceEvent::Lock);
                            return;
                        }
                        this.maybe_periodic_sync(cx);
                        let has_totp = this
                            .selected_id
                            .and_then(|id| this.unlocked.vault.get_entry(id).ok())
                            .and_then(|d| d.totp)
                            .is_some();
                        if has_totp && this.editor.is_none() {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        // Pull remote changes when the user comes back to the window.
        let sub_activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.request_background_sync(ACTIVATION_SYNC_COOLDOWN, cx);
            }
        });

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let should_auto_sync = sync_profile.as_ref().is_some_and(|p| p.auto_sync);
        let mut this = Self {
            unlocked,
            clipboard_clear_secs,
            auto_lock_minutes,
            compact_density,
            last_activity: Instant::now(),
            focus_handle,
            outer_resizable,
            inner_resizable,
            list_scroll_handle: UniformListScrollHandle::new(),
            filter: SidebarFilter::All,
            sort: initial_sort,
            search_input,
            query: String::new(),
            selected_id: initial_selected,
            reveal_password: false,
            revealed_custom_fields: HashSet::new(),
            cached_sidebar,
            cached_items,
            custom_icon_cache: RefCell::new(HashMap::new()),
            search_placeholder: "Search in All Items...".to_string(),
            show_menu: false,
            show_sort_menu: false,
            show_item_menu: false,
            timestamps_expanded: false,
            editor: None,
            show_icon_picker: false,
            icon_picker_search,
            icon_picker_query: String::new(),
            attachment_preview: None,
            adding_group: false,
            new_group_input,
            generator,
            show_generator: false,
            saving: false,
            save_pending: false,
            usage_dirty: false,
            pending_save_toast: None,
            sync_profile,
            syncing: false,
            sync_error: None,
            sync_pending: None,
            last_sync_attempt: None,
            background_sync_failures: 0,
            status_toast: None,
            last_toast_text: String::new(),
            toast_generation: 0,
            clipboard_generation: 0,
            _subscriptions: vec![sub_search, sub_group, sub_icon_search, sub_gen, sub_activation],
        };
        if should_auto_sync {
            this.start_sync(SyncTrigger::Background, cx);
        }
        this
    }

    /// Release per-window GPU textures and subscriptions when the window is closed into the tray.
    pub fn on_window_detached(&mut self, cx: &mut Context<Self>) {
        self.custom_icon_cache.borrow_mut().clear();
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.show_icon_picker = false;
        self.attachment_preview = None;
        self.adding_group = false;
        self._subscriptions.clear();
        if let Some(form) = &mut self.editor {
            form._subscriptions.clear();
        }
        cx.notify();
    }

    /// Rebind window-scoped inputs and observers when the window is reopened from the system tray.
    pub fn rebind_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.custom_icon_cache.borrow_mut().clear();
        self.note_activity();

        let search_placeholder = self.search_placeholder.clone();
        let search_query = self.query.clone();
        self.search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(search_placeholder)
                .default_value(search_query)
        });
        let sub_search =
            cx.subscribe_in(&self.search_input, window, |this, state, ev, _, cx| match ev {
                InputEvent::Change => {
                    this.note_activity();
                    this.query = state.read(cx).value().to_string();
                    this.refresh_items_cache();
                    cx.notify();
                }
                InputEvent::Focus | InputEvent::Blur => {
                    cx.notify();
                }
                _ => {}
            });

        self.new_group_input = cx.new(|cx| InputState::new(window, cx).placeholder("New group name"));
        let sub_group = cx.subscribe_in(&self.new_group_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm_add_group(window, cx);
            }
        });

        let icon_picker_query = self.icon_picker_query.clone();
        self.icon_picker_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search services or categories...")
                .default_value(icon_picker_query)
        });
        let sub_icon_search =
            cx.subscribe_in(&self.icon_picker_search, window, |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.icon_picker_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            });

        let sub_gen = cx.subscribe_in(&self.generator, window, |this, _, ev, window, cx| match ev {
            GeneratorEvent::Close => {
                this.show_generator = false;
                cx.notify();
            }
            GeneratorEvent::Copy(pw) => {
                this.copy_secret("Generated password", pw.clone(), true, cx);
            }
            GeneratorEvent::UsePassword(pw) => {
                if let Some(form) = &this.editor {
                    form.password
                        .update(cx, |s, cx| s.set_value(pw.clone(), window, cx));
                    this.show_generator = false;
                    this.show_toast("Applied generated password", cx);
                    cx.notify();
                }
            }
        });

        let sub_activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.request_background_sync(ACTIVATION_SYNC_COOLDOWN, cx);
            }
        });

        self._subscriptions = vec![
            sub_search,
            sub_group,
            sub_icon_search,
            sub_gen,
            sub_activation,
        ];

        // Preserve any active entry editor draft across tray hide -> reopen.
        if let Some(old) = self.editor.take() {
            let title_val = old.title.read(cx).value().to_string();
            let username_val = old.username.read(cx).value().to_string();
            let password_val = old.password.read(cx).value().to_string();
            let totp_val = old.totp.read(cx).value().to_string();
            let url_val = old.url.read(cx).value().to_string();
            let tags_val = old.tags.read(cx).value().to_string();
            let notes_val = old.notes.read(cx).value().to_string();
            let cf_vals: Vec<(u64, String, String, bool)> = old
                .custom_fields
                .iter()
                .map(|row| {
                    (
                        row.row_id,
                        row.name.read(cx).value().to_string(),
                        row.value.read(cx).value().to_string(),
                        row.protected,
                    )
                })
                .collect();

            let title = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("e.g. GitHub, JCB Card")
                    .default_value(title_val)
            });
            let username = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("user@example.com")
                    .default_value(username_val)
            });
            let password = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Password")
                    .default_value(password_val)
            });
            let totp = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Base32 secret or otpauth://totp/...")
                    .default_value(totp_val)
            });
            let url = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("https://example.com")
                    .default_value(url_val)
            });
            let tags = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("work, dev, finance")
                    .default_value(tags_val)
            });
            let notes = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(3, 8)
                    .placeholder("Additional notes...")
                    .default_value(notes_val)
            });
            let custom_fields = cf_vals
                .into_iter()
                .map(|(row_id, name_val, value_val, protected)| CustomFieldRow {
                    row_id,
                    name: cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder("Field name")
                            .default_value(name_val)
                    }),
                    value: cx.new(|cx| {
                        InputState::new(window, cx)
                            .masked(protected)
                            .placeholder("Value")
                            .default_value(value_val)
                    }),
                    protected,
                })
                .collect();

            let sub_pw = cx.subscribe_in(&password, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            });
            let sub_title = cx.subscribe_in(&title, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            });
            let sub_url = cx.subscribe_in(&url, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            });

            self.editor = Some(EditorForm {
                editing_id: old.editing_id,
                favorite: old.favorite,
                group_id: old.group_id,
                title,
                username,
                password,
                totp,
                url,
                tags,
                notes,
                custom_fields,
                next_custom_row_id: old.next_custom_row_id,
                attachments: old.attachments,
                next_attachment_row_id: old.next_attachment_row_id,
                original_explicit_builtin: old.original_explicit_builtin,
                original_custom_icon_id: old.original_custom_icon_id,
                icon_choice: old.icon_choice,
                _subscriptions: vec![sub_pw, sub_title, sub_url],
            });
        }

        window.focus(&self.focus_handle, cx);
        self.request_background_sync(ACTIVATION_SYNC_COOLDOWN, cx);
        cx.notify();
    }

    pub fn note_activity(&mut self) {
        self.last_activity = Instant::now();
    }

    pub fn default_file_name(&self) -> String {
        self.unlocked
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Personal.kdbx")
            .to_string()
    }

    pub fn sync_profile_snapshot(&self) -> (PathBuf, Option<SyncProfile>) {
        (self.unlocked.path.clone(), self.sync_profile.clone())
    }

    pub fn sync_status_snapshot(&self) -> (bool, bool, Option<SyncState>, Option<String>) {
        (
            self.sync_profile.is_some(),
            self.syncing,
            self.sync_profile.as_ref().map(|p| p.state.clone()),
            self.sync_error.clone(),
        )
    }

    pub fn apply_preferences(
        &mut self,
        compact_density: bool,
        clipboard_clear_secs: u64,
        auto_lock_minutes: u64,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.compact_density = compact_density;
        self.clipboard_clear_secs = clipboard_clear_secs;
        self.auto_lock_minutes = auto_lock_minutes;
        cx.notify();
    }

    pub fn apply_sync_profile(
        &mut self,
        profile: SyncProfile,
        sync_now: bool,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.sync_profile = Some(profile);
        self.sync_error = None;
        cx.emit(WorkspaceEvent::SyncProfileChanged);
        cx.emit(WorkspaceEvent::SyncStatusChanged);
        if sync_now {
            self.trigger_sync(cx);
        } else {
            self.show_toast("Saved sync settings", cx);
        }
        cx.notify();
    }

    pub fn disconnect_sync(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.sync_profile = None;
        self.sync_error = None;
        cx.emit(WorkspaceEvent::SyncProfileChanged);
        cx.emit(WorkspaceEvent::SyncStatusChanged);
        self.show_toast("Sync disconnected", cx);
        cx.notify();
    }

    pub fn has_keyfile(&self) -> bool {
        self.unlocked.keyfile.is_some()
    }

    pub fn rename_vault(
        &mut self,
        new_name: String,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        self.note_activity();
        let trimmed = new_name.trim().to_string();
        if trimmed.is_empty() {
            return Err("Vault name cannot be empty.".into());
        }
        if self.unlocked.vault.set_name(&trimmed) {
            self.persist_vault(Some(format!("Renamed vault to “{trimmed}”")), cx);
        }
        Ok(self.unlocked.vault.name().to_string())
    }

    pub fn change_master_password(
        &mut self,
        current: SecretString,
        new_password: SecretString,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        if self.saving || self.syncing {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(
                "A save or sync is currently in progress. Please try again in a moment.".into(),
            )));
            return;
        }
        if !self.verify_master_password(&current) {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(
                "Current master password is incorrect.".into(),
            )));
            return;
        }
        if new_password.expose_secret().is_empty() {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(
                "New master password cannot be empty.".into(),
            )));
            return;
        }
        if self.verify_master_password(&new_password) {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(
                "New master password must be different from the current password.".into(),
            )));
            return;
        }

        self.saving = true;
        self.usage_dirty = false;
        cx.notify();

        let mut vault_snapshot = self.unlocked.vault.clone();
        vault_snapshot.mark_master_key_changed();
        let path = self.unlocked.path.clone();
        let keyfile = self.unlocked.keyfile.clone();
        let new_pw_for_save = SecretString::from(new_password.expose_secret().to_string());

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    vault_snapshot.save_file_with_backup(
                        &path,
                        &new_pw_for_save,
                        keyfile.as_deref(),
                    )
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match res {
                    Ok(_) => {
                        this.unlocked.vault.mark_master_key_changed();
                        this.unlocked.master_password = new_password;
                        cx.emit(WorkspaceEvent::MasterPasswordChanged(Ok(())));
                        if this.save_pending {
                            this.save_pending = false;
                            let toast = this
                                .pending_save_toast
                                .take()
                                .or_else(|| Some("Master password updated (backup saved)".into()));
                            this.persist_vault(toast, cx);
                            return;
                        }
                        this.show_toast("Master password updated (backup saved)", cx);
                        let after_save = this
                            .background_sync_enabled()
                            .then_some(SyncTrigger::AfterSave);
                        if let Some(trigger) = this.sync_pending.take().max(after_save) {
                            this.start_sync(trigger, cx);
                        }
                    }
                    Err(err) => {
                        cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(format!(
                            "Failed to save vault: {err}"
                        ))));
                        if this.save_pending {
                            this.save_pending = false;
                            let toast = this.pending_save_toast.take();
                            this.persist_vault(toast, cx);
                            return;
                        }
                        if let Some(trigger) = this.sync_pending.take() {
                            this.start_sync(trigger, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn scope_label(&self) -> String {
        match &self.filter {
            SidebarFilter::All => "All Items".to_string(),
            SidebarFilter::Favorites => "Favorites".to_string(),
            SidebarFilter::Archive => "Archive".to_string(),
            SidebarFilter::Trash => "Trash".to_string(),
            SidebarFilter::Group(gid) => self
                .cached_sidebar
                .groups
                .iter()
                .find(|g| g.id == *gid)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| "Group".to_string()),
            SidebarFilter::Tag(tag) => format!("#{tag}"),
        }
    }

    fn set_filter(&mut self, filter: SidebarFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.filter = filter;
        self.editor = None;
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.attachment_preview = None;
        self.refresh_items_cache();
        let placeholder = format!("Search in {}...", self.scope_label());
        self.search_input
            .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        cx.notify();
    }

    fn refresh_all_caches(&mut self) {
        self.cached_sidebar = self.unlocked.vault.sidebar_snapshot();
        // If user was viewing Archive or Trash and emptied/restored the last item, return to All Items cleanly.
        if (self.filter == SidebarFilter::Trash && self.cached_sidebar.trash_count == 0)
            || (self.filter == SidebarFilter::Archive && self.cached_sidebar.archive_count == 0)
        {
            self.filter = SidebarFilter::All;
        }
        self.refresh_items_cache();
    }

    fn refresh_items_cache(&mut self) {
        self.cached_items =
            self.unlocked
                .vault
                .list_entries(&self.filter, &self.query, self.sort);
        if !self
            .cached_items
            .iter()
            .any(|e| Some(e.id) == self.selected_id)
        {
            self.selected_id = self.cached_items.first().map(|e| e.id);
            self.reveal_password = false;
            self.revealed_custom_fields.clear();
            self.timestamps_expanded = false;
            self.show_item_menu = false;
            self.attachment_preview = None;
        }
    }

    fn select_delta(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.editor.is_some()
            || self.show_generator
            || self.attachment_preview.is_some()
            || self.adding_group
            || self.show_menu
            || self.show_item_menu
        {
            return;
        }
        if self.cached_items.is_empty() {
            return;
        }
        self.note_activity();
        let current_idx = self
            .selected_id
            .and_then(|id| self.cached_items.iter().position(|e| e.id == id))
            .unwrap_or(0);
        let next_idx = if delta < 0 {
            current_idx.saturating_sub((-delta) as usize)
        } else {
            (current_idx + delta as usize).min(self.cached_items.len() - 1)
        };
        if let Some(entry) = self.cached_items.get(next_idx) {
            self.selected_id = Some(entry.id);
            self.reveal_password = false;
            self.revealed_custom_fields.clear();
            self.timestamps_expanded = false;
            self.list_scroll_handle
                .scroll_to_item(next_idx, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// User-initiated "Sync Now" (menu, shortcut, or after saving sync settings).
    pub fn trigger_sync(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_menu = false;
        if self.sync_profile.is_none() {
            cx.emit(WorkspaceEvent::OpenSettings(SettingsSection::Sync));
            return;
        }
        self.start_sync(SyncTrigger::Manual, cx);
    }

    fn background_sync_enabled(&self) -> bool {
        self.sync_profile.as_ref().is_some_and(|p| p.auto_sync)
    }

    /// Passive pull (window activation): runs only if the last attempt is older than `min_age`.
    fn request_background_sync(&mut self, min_age: Duration, cx: &mut Context<Self>) {
        if !self.background_sync_enabled() || self.background_sync_blocked() {
            return;
        }
        if self.last_sync_attempt.is_some_and(|t| {
            t.elapsed().is_ok_and(|age| age < min_age)
        }) {
            return;
        }
        self.start_sync(SyncTrigger::Background, cx);
    }

    /// Called every second from the workspace timer: periodic pull, plus a quick retry after a
    /// failed background sync. Wall-clock based, so it fires right after resume from suspend.
    fn maybe_periodic_sync(&mut self, cx: &mut Context<Self>) {
        if !self.background_sync_enabled() || self.background_sync_blocked() {
            return;
        }
        let due = if self.background_sync_failures > 0 {
            BACKGROUND_SYNC_RETRY
        } else {
            BACKGROUND_SYNC_INTERVAL
        };
        // Never synced yet (auto-sync just enabled) counts as due. A clock set backwards makes
        // `elapsed()` fail; treat that as due too rather than stalling until it catches up.
        if self
            .last_sync_attempt
            .is_none_or(|last| last.elapsed().map_or(true, |age| age >= due))
        {
            self.start_sync(SyncTrigger::Background, cx);
        }
    }

    /// Background syncs wait while anything could race with replacing the in-memory vault:
    /// an in-flight sync/save, or an open editor (its form was seeded from the current entry).
    fn background_sync_blocked(&self) -> bool {
        self.syncing || self.saving || self.save_pending || self.editor.is_some()
    }

    fn start_sync(&mut self, trigger: SyncTrigger, cx: &mut Context<Self>) {
        let Some(profile) = self.sync_profile.clone() else {
            return;
        };
        // Saves and syncs both rewrite the local .kdbx; never run them concurrently.
        if self.syncing || self.saving {
            self.sync_pending = self.sync_pending.max(Some(trigger));
            return;
        }

        self.syncing = true;
        if trigger != SyncTrigger::Background {
            self.sync_error = None;
        }
        cx.emit(WorkspaceEvent::SyncStatusChanged);
        cx.notify();

        let local_path = self.unlocked.path.clone();
        let password = SecretString::from(self.unlocked.master_password.expose_secret().to_string());
        let keyfile = self.unlocked.keyfile.clone();
        let backend_cfg = profile.backend.clone();
        let prev_state = profile.state.clone();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let backend = build_backend(&backend_cfg)?;
                    sync_vault(
                        &local_path,
                        &password,
                        keyfile.as_deref(),
                        backend.as_ref(),
                        &prev_state,
                    )
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.finish_sync(trigger, result, cx);
            });
        })
        .detach();
    }

    fn finish_sync(
        &mut self,
        trigger: SyncTrigger,
        result: Result<keepassz_core::SyncResult, keepassz_core::SyncError>,
        cx: &mut Context<Self>,
    ) {
        self.syncing = false;
        self.last_sync_attempt = Some(std::time::SystemTime::now());
        match result {
            Ok(res) => {
                let summary = res.outcome.summary();
                let token_refreshed = res.refreshed_access_token.is_some();
                if let Some(mut updated_vault) = res.updated_vault {
                    if self.save_pending {
                        // The user edited while the sync ran (their save was deferred): keep
                        // those edits by merging them on top of the freshly pulled vault; the
                        // deferred save below then writes and pushes the merged result.
                        if let Err(err) = updated_vault.merge_from(&self.unlocked.vault) {
                            self.show_toast(format!("Sync merge failed: {err}"), cx);
                        }
                    }
                    self.unlocked.vault = updated_vault;
                    self.refresh_all_caches();
                }
                let mut state_changed = token_refreshed;
                if let Some(prof) = &mut self.sync_profile {
                    state_changed |= prof.state.last_local_sha256 != res.state.last_local_sha256
                        || prof.state.last_remote_rev != res.state.last_remote_rev;
                    prof.state = res.state;
                    if let Some(fresh_token) = res.refreshed_access_token {
                        match &mut prof.backend {
                            SyncBackendConfig::Dropbox { access_token, .. }
                            | SyncBackendConfig::GoogleDrive { access_token, .. } => {
                                *access_token = fresh_token;
                            }
                            _ => {}
                        }
                    }
                }
                self.sync_error = None;
                self.background_sync_failures = 0;
                // Quiet periodic no-op syncs should not rewrite the config file every few minutes.
                if state_changed || trigger != SyncTrigger::Background {
                    cx.emit(WorkspaceEvent::SyncProfileChanged);
                }
                cx.emit(WorkspaceEvent::SyncStatusChanged);
                if trigger != SyncTrigger::Background {
                    self.show_toast(format!("Sync: {summary}"), cx);
                }
            }
            Err(err) => {
                let msg = err.to_string();
                if trigger == SyncTrigger::Background {
                    // Stay quiet on the first failure (e.g. network not up yet after resume);
                    // the timer retries soon and only a repeated failure shows "Sync error".
                    self.background_sync_failures += 1;
                    if self.background_sync_failures >= 2 {
                        self.sync_error = Some(msg);
                    }
                } else {
                    self.sync_error = Some(msg.clone());
                    self.show_toast(format!("Sync error: {msg}"), cx);
                }
                cx.emit(WorkspaceEvent::SyncStatusChanged);
            }
        }

        if self.save_pending {
            // The deferred save triggers a follow-up push itself (auto-sync).
            self.save_pending = false;
            let toast = self.pending_save_toast.take();
            self.persist_vault(toast, cx);
        }
        if let Some(next) = self.sync_pending.take() {
            if self.saving {
                self.sync_pending = Some(next);
            } else {
                self.start_sync(next, cx);
            }
        }
        cx.notify();
    }

    fn persist_vault(&mut self, done_toast: Option<String>, cx: &mut Context<Self>) {
        self.note_activity();
        self.refresh_all_caches();
        // A save racing a sync could be overwritten by a pulled file (or vice versa): defer it
        // until the in-flight save/sync finishes (`finish_sync` merges edits into a pull).
        if self.saving || self.syncing {
            self.save_pending = true;
            if done_toast.is_some() {
                self.pending_save_toast = done_toast;
            }
            cx.notify();
            return;
        }
        self.saving = true;
        // Real saves include any pending usage_count / last_access updates for free.
        self.usage_dirty = false;
        cx.notify();

        let vault_snapshot = self.unlocked.vault.clone();
        let path = self.unlocked.path.clone();
        let password = SecretString::from(self.unlocked.master_password.expose_secret().to_string());
        let keyfile = self.unlocked.keyfile.clone();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    vault_snapshot.save_file_with_report(&path, &password, keyfile.as_deref())
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match res {
                    Ok(report) => {
                        let toast = if let Some(from) = report.upgraded_from {
                            Some(match done_toast {
                                Some(msg) => {
                                    format!("{msg} (upgraded {from} → KDBX 4.1, backup saved)")
                                }
                                None => format!("Upgraded {from} → KDBX 4.1 (backup saved)"),
                            })
                        } else {
                            done_toast
                        };
                        if this.save_pending {
                            this.save_pending = false;
                            let toast = this.pending_save_toast.take().or(toast);
                            this.persist_vault(toast, cx);
                            return;
                        }
                        if let Some(msg) = toast {
                            this.show_toast(msg, cx);
                        }
                        let after_save = this
                            .background_sync_enabled()
                            .then_some(SyncTrigger::AfterSave);
                        if let Some(trigger) = this.sync_pending.take().max(after_save) {
                            this.start_sync(trigger, cx);
                        }
                    }
                    Err(err) => {
                        if this.save_pending {
                            this.save_pending = false;
                            let toast = this.pending_save_toast.take().or(done_toast);
                            this.persist_vault(toast, cx);
                            return;
                        }
                        this.show_toast(format!("Save failed: {err}"), cx);
                        if let Some(trigger) = this.sync_pending.take() {
                            this.start_sync(trigger, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Record an entry usage event (`Copy`, `Open URL`, `Passkey`) in KDBX4 `<UsageCount>` and
    /// `<LastAccessTime>` without immediately saving or triggering cloud sync.
    pub fn record_entry_usage(&mut self, id: Uuid, cx: &mut Context<Self>) {
        if self.unlocked.vault.record_entry_usage(id) {
            self.usage_dirty = true;
            if matches!(
                self.sort.field,
                SortField::FrequentlyUsed | SortField::RecentlyUsed
            ) {
                self.refresh_items_cache();
                cx.notify();
            }
        }
    }

    /// Flush deferred usage-count updates to the local `.kdbx` file on a background thread
    /// (without triggering cloud sync or blocking the lock transition).
    pub fn flush_usage_in_background(&mut self, cx: &mut Context<Self>) {
        if !self.usage_dirty {
            return;
        }
        self.usage_dirty = false;
        let vault_snapshot = self.unlocked.vault.clone();
        let path = self.unlocked.path.clone();
        let password = SecretString::from(self.unlocked.master_password.expose_secret().to_string());
        let keyfile = self.unlocked.keyfile.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = vault_snapshot.save_file(&path, &password, keyfile.as_deref());
            })
            .detach();
    }

    /// Seal the credentials this vault was unlocked with, for Quick Unlock after locking.
    pub fn quick_unlock_ticket(&self) -> Option<crate::unlock::QuickUnlockTicket> {
        crate::unlock::QuickUnlockTicket::seal(
            self.unlocked.path.clone(),
            &self.unlocked.master_password,
            self.unlocked.keyfile.clone(),
        )
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        let text = msg.into();
        self.toast_generation += 1;
        let generation = self.toast_generation;
        self.last_toast_text = text.clone();
        self.status_toast = Some(text);
        cx.notify();

        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |this, cx| {
                if this.toast_generation == generation {
                    this.status_toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn copy_secret(
        &mut self,
        label: &str,
        value: String,
        sensitive: bool,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
        if sensitive && self.clipboard_clear_secs > 0 {
            let secs = self.clipboard_clear_secs;
            self.clipboard_generation += 1;
            let generation = self.clipboard_generation;
            self.show_toast(format!("Copied {label} (clears in {secs}s)"), cx);

            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(secs))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.clipboard_generation == generation {
                        let current = cx
                            .read_from_clipboard()
                            .and_then(|item| item.text());
                        if current.as_deref() == Some(value.as_str()) {
                            cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                            this.show_toast("Cleared sensitive clipboard entry", cx);
                        }
                    }
                });
            })
            .detach();
        } else {
            self.show_toast(format!("Copied {label}"), cx);
        }
    }

    fn custom_icon_image(
        &self,
        icon_uuid: Uuid,
        size_px: f32,
        scale_factor: f32,
        dark: bool,
        selected: bool,
    ) -> Option<Arc<RenderImage>> {
        let device_px = icon_device_px(size_px, scale_factor);
        let scale_tenths = (scale_factor.max(1.0) * 10.0).round() as u32;
        let key = (icon_uuid, dark, selected, device_px, scale_tenths);
        if let Some(cached) = self.custom_icon_cache.borrow().get(&key) {
            return Some(cached.clone());
        }
        let bytes = self.unlocked.vault.custom_icon_bytes(icon_uuid)?;
        let img = custom_render_image_from_kdbx_bytes(
            &bytes,
            dark,
            selected,
            device_px,
            scale_factor,
        )?;
        self.custom_icon_cache.borrow_mut().insert(key, img.clone());
        Some(img)
    }

    fn custom_image_for_entry_icon(
        &self,
        icon: &EntryIcon,
        fallback_custom_id: Option<Uuid>,
        size_px: f32,
        scale_factor: f32,
        dark: bool,
        selected: bool,
    ) -> Option<Arc<RenderImage>> {
        match icon {
            EntryIcon::Custom(cid) => {
                self.custom_icon_image(*cid, size_px, scale_factor, dark, selected)
            }
            EntryIcon::BuiltIn(_) => fallback_custom_id
                .and_then(|cid| self.custom_icon_image(cid, size_px, scale_factor, dark, selected)),
            EntryIcon::Placeholder => None,
        }
    }

    fn open_icon_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.icon_picker_query.clear();
        self.icon_picker_search.update(cx, |s, cx| {
            s.set_value(String::new(), window, cx);
            s.focus(window, cx);
        });
        self.show_icon_picker = true;
        cx.notify();
    }

    fn select_builtin_entry_icon(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.note_activity();
        let kdbx_png = rasterize_builtin_to_png(id);
        if let Some(form) = &mut self.editor {
            form.icon_choice = EntryIconChoice::BuiltIn {
                id: id.to_string(),
                kdbx_png,
            };
        }
        self.show_icon_picker = false;
        cx.notify();
    }

    fn reset_entry_icon_to_auto(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        if let Some(form) = &mut self.editor {
            form.icon_choice = EntryIconChoice::Automatic;
        }
        self.show_icon_picker = false;
        cx.notify();
    }

    fn pick_local_entry_icon(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose Entry Icon Image (PNG, JPEG, WebP, SVG)".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = std::fs::read(&path)
                        .map_err(|e| format!("Could not read file: {e}"))?;
                    normalize_local_image_to_png(&bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(png_bytes) => {
                    if let Some(form) = &mut this.editor {
                        form.icon_choice = EntryIconChoice::CustomPng(png_bytes);
                    }
                    this.show_icon_picker = false;
                    cx.notify();
                }
                Err(msg) => {
                    this.show_toast(msg, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn editor_has_manual_icon(&self) -> bool {
        let Some(form) = &self.editor else {
            return false;
        };
        match &form.icon_choice {
            EntryIconChoice::Unchanged => {
                form.original_explicit_builtin.is_some() || form.original_custom_icon_id.is_some()
            }
            EntryIconChoice::Automatic => false,
            EntryIconChoice::BuiltIn { .. } | EntryIconChoice::CustomPng(_) => true,
        }
    }

    fn editor_selected_builtin_id(&self) -> Option<&str> {
        let form = self.editor.as_ref()?;
        match &form.icon_choice {
            EntryIconChoice::Unchanged => form.original_explicit_builtin.as_deref(),
            EntryIconChoice::Automatic | EntryIconChoice::CustomPng(_) => None,
            EntryIconChoice::BuiltIn { id, .. } => Some(id.as_str()),
        }
    }

    fn open_new_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_menu = false;
        self.show_icon_picker = false;
        self.attachment_preview = None;
        let default_group = match &self.filter {
            SidebarFilter::Group(gid) => Some(*gid),
            _ => None,
        };
        self.open_editor_with(
            None,
            EntryDraft {
                group_id: default_group,
                ..Default::default()
            },
            Vec::new(),
            None,
            None,
            window,
            cx,
        );
    }

    fn open_edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_menu = false;
        self.show_icon_picker = false;
        self.attachment_preview = None;
        let Some(id) = self.selected_id else { return };
        let Ok(detail) = self.unlocked.vault.get_entry(id) else {
            return;
        };
        let orig_builtin = detail.explicit_builtin_icon.clone();
        let orig_custom = detail.custom_icon_id;
        let existing_attachments = detail.attachments;
        let draft = EntryDraft {
            title: detail.title,
            username: detail.username,
            password: detail.password.expose_secret().to_string(),
            url: detail.url,
            totp_uri: detail.totp_uri,
            notes: detail.notes,
            custom_fields: detail.custom_fields,
            tags: detail.tags,
            favorite: detail.favorite,
            group_id: Some(detail.group_id),
            ..Default::default()
        };
        self.open_editor_with(
            Some(id),
            draft,
            existing_attachments,
            orig_builtin,
            orig_custom,
            window,
            cx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn open_editor_with(
        &mut self,
        editing_id: Option<Uuid>,
        draft: EntryDraft,
        existing_attachments: Vec<keepassz_core::AttachmentInfo>,
        original_explicit_builtin: Option<String>,
        original_custom_icon_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. GitHub, JCB Card")
                .default_value(draft.title)
        });
        let username = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("user@example.com")
                .default_value(draft.username)
        });
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("Password")
                .default_value(draft.password)
        });
        let totp = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Base32 secret or otpauth://totp/...")
                .default_value(draft.totp_uri)
        });
        let url = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://example.com")
                .default_value(draft.url)
        });
        let tags = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("work, dev, finance")
                .default_value(draft.tags.join(", "))
        });
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Additional notes...")
                .default_value(draft.notes)
        });

        let mut custom_fields = Vec::with_capacity(draft.custom_fields.len());
        let mut next_custom_row_id = 1u64;
        for cf in draft.custom_fields {
            let row_id = next_custom_row_id;
            next_custom_row_id += 1;
            let name_input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Field name")
                    .default_value(cf.name)
            });
            let value_input = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(cf.protected)
                    .placeholder("Value")
                    .default_value(cf.value)
            });
            custom_fields.push(CustomFieldRow {
                row_id,
                name: name_input,
                value: value_input,
                protected: cf.protected,
            });
        }

        let sub_pw = cx.subscribe_in(&password, window, |_, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_title = cx.subscribe_in(&title, window, |_, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_url = cx.subscribe_in(&url, window, |_, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });

        title.update(cx, |s, cx| s.focus(window, cx));
        self.generator.update(cx, |g, cx| g.set_can_apply(true, cx));

        let mut attachments = Vec::with_capacity(existing_attachments.len());
        let mut next_attachment_row_id = 1u64;
        for att in existing_attachments {
            let row_id = next_attachment_row_id;
            next_attachment_row_id += 1;
            attachments.push(EditorAttachment {
                row_id,
                original_name: Some(att.name.clone()),
                name: att.name,
                size: att.size,
                new_data: None,
            });
        }

        self.editor = Some(EditorForm {
            editing_id,
            favorite: draft.favorite,
            group_id: draft.group_id,
            title,
            username,
            password,
            totp,
            url,
            tags,
            notes,
            custom_fields,
            next_custom_row_id,
            attachments,
            next_attachment_row_id,
            original_explicit_builtin,
            original_custom_icon_id,
            icon_choice: EntryIconChoice::Unchanged,
            _subscriptions: vec![sub_pw, sub_title, sub_url],
        });
        cx.notify();
    }

    fn add_editor_custom_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.editor else { return };
        let row_id = form.next_custom_row_id;
        form.next_custom_row_id += 1;
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Field name (e.g. CVV, PIN)"));
        let value = cx.new(|cx| InputState::new(window, cx).placeholder("Value"));
        name.update(cx, |s, cx| s.focus(window, cx));
        form.custom_fields.push(CustomFieldRow {
            row_id,
            name,
            value,
            protected: false,
        });
        cx.notify();
    }

    fn move_editor_custom_field(&mut self, row_id: u64, delta: isize, cx: &mut Context<Self>) {
        let Some(form) = &mut self.editor else { return };
        let Some(idx) = form.custom_fields.iter().position(|r| r.row_id == row_id) else {
            return;
        };
        let target = idx as isize + delta;
        if target < 0 || (target as usize) >= form.custom_fields.len() {
            return;
        }
        form.custom_fields.swap(idx, target as usize);
        cx.notify();
    }

    fn pick_editor_attachments(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach Files".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if paths.is_empty() {
                return;
            }
            let read_results = cx
                .background_executor()
                .spawn(async move {
                    let mut loaded: Vec<(String, Vec<u8>)> = Vec::new();
                    let mut errors: Vec<String> = Vec::new();
                    for path in paths {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("attachment")
                            .to_string();
                        match std::fs::metadata(&path) {
                            Ok(meta) if meta.len() as usize > MAX_ATTACHMENT_BYTES => {
                                errors.push(format!(
                                    "{name} exceeds the {} limit",
                                    format_file_size(MAX_ATTACHMENT_BYTES)
                                ));
                                continue;
                            }
                            Err(e) => {
                                errors.push(format!("Could not read {name}: {e}"));
                                continue;
                            }
                            Ok(_) => {}
                        }
                        match std::fs::read(&path) {
                            Ok(bytes) => loaded.push((name, bytes)),
                            Err(e) => errors.push(format!("Could not read {name}: {e}")),
                        }
                    }
                    (loaded, errors)
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                let (loaded, errors) = read_results;
                if let Some(form) = &mut this.editor {
                    let mut existing_names: Vec<String> =
                        form.attachments.iter().map(|a| a.name.clone()).collect();
                    let mut added = 0usize;
                    for (raw_name, bytes) in loaded {
                        let unique = unique_attachment_name(&raw_name, &existing_names);
                        existing_names.push(unique.clone());
                        let row_id = form.next_attachment_row_id;
                        form.next_attachment_row_id += 1;
                        form.attachments.push(EditorAttachment {
                            row_id,
                            original_name: None,
                            name: unique,
                            size: bytes.len(),
                            new_data: Some(bytes),
                        });
                        added += 1;
                    }
                    if let Some(first_err) = errors.first() {
                        this.show_toast(first_err.clone(), cx);
                    } else if added > 0 {
                        let msg = if added == 1 {
                            "Attached 1 file (save item to store)".to_string()
                        } else {
                            format!("Attached {added} files (save item to store)")
                        };
                        this.show_toast(msg, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn default_download_dir(&self) -> PathBuf {
        if let Ok(home) = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")) {
            let home_path = PathBuf::from(home);
            let downloads = home_path.join("Downloads");
            if downloads.is_dir() {
                return downloads;
            }
            if home_path.is_dir() {
                return home_path;
            }
        }
        self.unlocked
            .path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn save_attachment_as(&mut self, entry_id: Uuid, name: String, cx: &mut Context<Self>) {
        self.note_activity();
        let default_dir = self.default_download_dir();
        let rx = cx.prompt_for_new_path(&default_dir, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(dest_path))) = rx.await else {
                return;
            };
            let data = this.update(cx, |this, _| {
                this.unlocked.vault.get_attachment_data(entry_id, &name)
            });
            let Ok(Ok(bytes)) = data else {
                let _ = this.update(cx, |this, cx| {
                    this.show_toast("Attachment is no longer available", cx);
                });
                return;
            };
            let write_res = cx
                .background_executor()
                .spawn(async move { std::fs::write(&dest_path, &bytes) })
                .await;
            let _ = this.update(cx, |this, cx| match write_res {
                Ok(()) => {
                    this.record_entry_usage(entry_id, cx);
                    this.show_toast(format!("Saved {name}"), cx);
                }
                Err(err) => {
                    this.show_toast(format!("Failed to save attachment: {err}"), cx);
                }
            });
        })
        .detach();
    }

    fn open_attachment_preview(&mut self, entry_id: Uuid, name: String, cx: &mut Context<Self>) {
        self.note_activity();
        let Ok(bytes) = self.unlocked.vault.get_attachment_data(entry_id, &name) else {
            self.show_toast("Could not load attachment", cx);
            return;
        };
        let size = bytes.len();
        let kind = classify_attachment(&name);
        self.record_entry_usage(entry_id, cx);

        cx.spawn(async move |this, cx| {
            let content = cx
                .background_executor()
                .spawn(async move { decode_attachment_preview(kind, bytes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.selected_id == Some(entry_id) && this.editor.is_none() {
                    this.attachment_preview = Some(AttachmentPreview {
                        entry_id,
                        name,
                        size,
                        content,
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn cancel_editor(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_icon_picker = false;
        self.editor = None;
        self.generator
            .update(cx, |g, cx| g.set_can_apply(false, cx));
        cx.notify();
    }

    fn save_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        let Some(form) = &self.editor else { return };
        let title = form.title.read(cx).value().trim().to_string();
        if title.is_empty() {
            self.show_toast("Title is required", cx);
            return;
        }
        let tags: Vec<String> = form
            .tags
            .read(cx)
            .value()
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let custom_fields: Vec<CustomField> = form
            .custom_fields
            .iter()
            .filter_map(|row| {
                let name = row.name.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return None;
                }
                Some(CustomField {
                    name,
                    value: row.value.read(cx).value().to_string(),
                    protected: row.protected,
                })
            })
            .collect();

        let attachments: Vec<DraftAttachment> = form
            .attachments
            .iter()
            .filter_map(|att| match (&att.original_name, &att.new_data) {
                (Some(orig), None) => Some(DraftAttachment::Existing {
                    original_name: orig.clone(),
                    name: att.name.clone(),
                }),
                (_, Some(bytes)) => Some(DraftAttachment::New {
                    name: att.name.clone(),
                    data: bytes.clone(),
                    protected: true,
                }),
                _ => None,
            })
            .collect();

        let draft = EntryDraft {
            title,
            username: form.username.read(cx).value().to_string(),
            password: form.password.read(cx).value().to_string(),
            url: form.url.read(cx).value().to_string(),
            totp_uri: form.totp.read(cx).value().to_string(),
            notes: form.notes.read(cx).value().to_string(),
            custom_fields,
            attachments: Some(attachments),
            tags,
            favorite: form.favorite,
            group_id: form.group_id,
            icon_choice: form.icon_choice.clone(),
        };
        let editing_id = form.editing_id;

        let result = match editing_id {
            Some(id) => self.unlocked.vault.update_entry(id, draft).map(|()| id),
            None => self.unlocked.vault.add_entry(draft),
        };

        match result {
            Ok(saved_id) => {
                self.selected_id = Some(saved_id);
                self.reveal_password = false;
                self.revealed_custom_fields.clear();
                self.show_icon_picker = false;
                self.editor = None;
                self.generator
                    .update(cx, |g, cx| g.set_can_apply(false, cx));
                if matches!(self.filter, SidebarFilter::Trash) {
                    self.set_filter(SidebarFilter::All, window, cx);
                }
                let toast = if editing_id.is_some() {
                    "Saved changes to vault".to_string()
                } else {
                    "Created item & saved vault".to_string()
                };
                self.persist_vault(Some(toast), cx);
            }
            Err(err) => {
                self.show_toast(format!("Failed to save item: {err}"), cx);
            }
        }
        cx.notify();
    }

    fn confirm_add_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_group_input.read(cx).value().trim().to_string();
        if !name.is_empty() {
            let gid = self.unlocked.vault.add_group(name);
            self.persist_vault(Some("Group created".into()), cx);
            self.set_filter(SidebarFilter::Group(gid), window, cx);
        }
        self.adding_group = false;
        self.new_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn set_sort_field(&mut self, field: SortField, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_sort_menu = false;
        if self.sort.field != field {
            self.sort = SortSpec::for_field(field);
            self.refresh_items_cache();
            cx.emit(WorkspaceEvent::SortChanged(self.sort));
        }
        cx.notify();
    }

    fn set_sort_direction(&mut self, direction: SortDirection, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_sort_menu = false;
        if self.sort.direction != direction {
            self.sort.direction = direction;
            self.refresh_items_cache();
            cx.emit(WorkspaceEvent::SortChanged(self.sort));
        }
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.query.clear();
        self.search_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.refresh_items_cache();
        cx.notify();
    }

    /// Sidebar subtitle: the backend label stays put ("Dropbox • …") and only the state after
    /// the bullet changes while saving / syncing, so background syncs don't make it jump.
    fn sync_status_label(&self) -> (String, bool) {
        let Some(prof) = &self.sync_profile else {
            let label = if self.saving { "Local vault • Saving..." } else { "Local vault" };
            return (label.to_string(), false);
        };
        let backend = prof.backend.kind().label();
        if self.saving {
            (format!("{backend} • Saving..."), false)
        } else if self.syncing {
            (format!("{backend} • Syncing..."), false)
        } else if self.sync_error.is_some() {
            (format!("{backend} • Sync error"), true)
        } else {
            (format!("{backend} • Synced"), false)
        }
    }

    /// Full-height Left Pane (always visible, resizable).
    /// Trash is shown ONLY when non-empty (or actively selected).
    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sidebar_bg = cx.theme().sidebar;
        let sidebar_border = cx.theme().sidebar_border;
        let muted_fg = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let vault_name = self.unlocked.vault.name().to_string();
        let (sync_subtitle, sync_is_err) = self.sync_status_label();

        let snap = &self.cached_sidebar;
        let show_archive = snap.archive_count > 0 || self.filter == SidebarFilter::Archive;
        let show_trash = snap.trash_count > 0 || self.filter == SidebarFilter::Trash;
        let show_bottom_special = show_archive || show_trash;

        let all_row = self.sidebar_row(
            "nav-all",
            IconName::Inbox,
            "All Items",
            snap.active_count,
            self.filter == SidebarFilter::All,
            SidebarFilter::All,
            cx,
        );
        let fav_row = self.sidebar_row(
            "nav-fav",
            IconName::Star,
            "Favorites",
            snap.favorites_count,
            self.filter == SidebarFilter::Favorites,
            SidebarFilter::Favorites,
            cx,
        );
        let group_rows: Vec<_> = snap
            .groups
            .iter()
            .map(|g| {
                let target = SidebarFilter::Group(g.id);
                let active = self.filter == target;
                self.sidebar_row(
                    &format!("grp-{}", g.id),
                    IconName::Folder,
                    &g.name,
                    g.count,
                    active,
                    target,
                    cx,
                )
            })
            .collect();
        let tag_rows: Vec<_> = snap
            .tags
            .iter()
            .map(|t| {
                let target = SidebarFilter::Tag(t.name.clone());
                let active = self.filter == target;
                self.sidebar_row(
                    &format!("tag-{}", t.name),
                    IconName::Tag,
                    &t.name,
                    t.count,
                    active,
                    target,
                    cx,
                )
            })
            .collect();
        let archive_row = self.sidebar_row(
            "nav-archive",
            IconName::Archive,
            "Archive",
            snap.archive_count,
            self.filter == SidebarFilter::Archive,
            SidebarFilter::Archive,
            cx,
        );
        let trash_row = self.sidebar_row(
            "nav-trash",
            IconName::Trash,
            "Trash",
            snap.trash_count,
            self.filter == SidebarFilter::Trash,
            SidebarFilter::Trash,
            cx,
        );
        let has_tags = !tag_rows.is_empty();

        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let list_hover = cx.theme().list_hover;
        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(sidebar_bg)
            .rounded_tl(radii.top_left)
            .rounded_bl(radii.bottom_left)
            // 1Password-style 2-tier spacious sidebar header (~96px), intentionally sitting well
            // below the 52px content top bar so the two lines never awkwardly near-align and the
            // top-left corner has generous breathing room.
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(sidebar_border)
                    // Tier 1: quiet brand title (or left window-controls reserve) + vertical `⋮` menu
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .h(px(44.0))
                            .pt_1()
                            .when(!window_chrome::has_leading_controls(window, cx), |el| {
                                el.pl_5()
                            })
                            .pr_2p5()
                            .children(window_chrome::leading_controls_reserve(window, cx))
                            .child(window_chrome::with_window_drag(
                                div()
                                    .flex()
                                    .items_center()
                                    .flex_1()
                                    .h_full()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(fg)
                                            .opacity(0.90)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child("KeePassZ"),
                                    ),
                            ))
                            .child(
                                div().flex_shrink_0().child(
                                    Button::new("sidebar-menu-btn")
                                        .when(self.show_menu, |b| b.secondary())
                                        .when(!self.show_menu, |b| b.ghost())
                                        .w(px(32.0))
                                        .h(px(32.0))
                                        .icon(Icon::new(IconName::EllipsisVertical).size(px(18.0)))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.note_activity();
                                            this.show_sort_menu = false;
                                            this.show_item_menu = false;
                                            this.show_menu = !this.show_menu;
                                            cx.notify();
                                        })),
                                ),
                            ),
                    )
                    // Tier 2: Vault identity block (padlock + vault name + sync status)
                    .child(window_chrome::with_window_drag(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .pl_5()
                            .pr_4()
                            .pt_1()
                            .pb_3p5()
                            .min_w_0()
                            .child(render_outline_padlock(20.0, muted_fg))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .line_height(px(18.0))
                                            .font_semibold()
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(vault_name)),
                                    )
                                    .child(
                                        div()
                                            .mt(px(1.0))
                                            .text_xs()
                                            .line_height(px(15.0))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_color(if sync_is_err {
                                                hsla(0.0, 0.80, 0.58, 1.0)
                                            } else {
                                                muted_fg
                                            })
                                            .child(SharedString::from(sync_subtitle)),
                                    ),
                            ),
                    )),
            )
            // Scrollable navigation body with scrollbar
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_3()
                    .gap_4()
                    // Primary smart filters
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(all_row)
                            .child(fav_row),
                    )
                    // Groups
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
                                    .pl_2()
                                    .pr_0p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(muted_fg)
                                            .child("GROUPS"),
                                    )
                                    .child(
                                        // Compact 20x20 icon button whose `+` center aligns
                                        // squarely with the right-aligned count column below.
                                        div()
                                            .id("add-group-btn")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .w(px(20.0))
                                            .h(px(20.0))
                                            .rounded_md()
                                            .cursor_pointer()
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(list_hover).text_color(fg))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.note_activity();
                                                this.adding_group = !this.adding_group;
                                                if this.adding_group {
                                                    this.new_group_input
                                                        .update(cx, |s, cx| s.focus(window, cx));
                                                }
                                                cx.notify();
                                            }))
                                            .child(Icon::new(IconName::Plus).size(px(13.0))),
                                    ),
                            )
                            .when(self.adding_group, |el| {
                                el.child(
                                    div()
                                        .px_1()
                                        .child(Input::new(&self.new_group_input).small()),
                                )
                            })
                            .children(group_rows),
                    )
                    // Tags
                    .when(has_tags, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .px_2()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(muted_fg)
                                        .child("TAGS"),
                                )
                                .children(tag_rows),
                        )
                    })
                    // Archive & Trash: only visible when non-empty (or currently open)
                    .when(show_bottom_special, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .pt_2()
                                .border_t_1()
                                .border_color(sidebar_border)
                                .when(show_archive, |c| c.child(archive_row))
                                .when(show_trash, |c| c.child(trash_row)),
                        )
                    }),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn sidebar_row(
        &self,
        id: &str,
        icon: IconName,
        label: &str,
        count: usize,
        active: bool,
        target: SidebarFilter,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let sidebar_accent = theme.sidebar_accent;
        let list_hover = theme.list_hover;
        let icon_color = if active { fg } else { muted_fg };

        div()
            .id(SharedString::from(id.to_string()))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .when(active, |el| el.bg(sidebar_accent))
            .when(!active, |el| el.hover(move |s| s.bg(list_hover)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set_filter(target.clone(), window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w_0()
                    .child(
                        Icon::new(icon)
                            .size_4()
                            .flex_shrink_0()
                            .text_color(icon_color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(SharedString::from(label.to_string())),
                    ),
            )
            .when(count > 0, |el| {
                el.child(
                    div()
                        .text_xs()
                        .flex_shrink_0()
                        .text_color(if active { fg } else { muted_fg })
                        .opacity(if active { 0.78 } else { 1.0 })
                        .child(SharedString::from(count.to_string())),
                )
            })
    }

    /// Unified Top Bar spanning Middle + Right panes (1Password architecture):
    /// Centered scoped search bar flanked by native window drag regions, primary `+ New Item`
    /// action and window caption controls reserve on the right.
    fn render_content_top_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Rough visible width of the bar for the compact thresholds only. The viewport also counts
        // client-side shadow insets, so this overestimates slightly; the bar's real width comes
        // from its absolute placement (see `render`), where search shrinks to whatever is left.
        let visible_w = (f32::from(window.viewport_size().width) - self.sidebar_width(cx)).max(0.0);
        let compact = visible_w < 600.0;
        let icon_only_new = visible_w < 460.0;
        let hide_new = visible_w < 250.0;
        // Below this a squeezed search field is just a sliver of border, so drop it. The window
        // is far below its usable size by then.
        let hide_search = visible_w < 330.0;
        let theme = cx.theme();
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let search_focused = self.search_input.read(cx).focus_handle(cx).is_focused(window);
        let show_shortcut_hint = self.query.is_empty() && !search_focused && !compact;
        let shortcut_label = if cfg!(target_os = "macos") {
            "⌘K"
        } else {
            "Ctrl+K"
        };
        let hint_bg = if theme.is_dark() {
            hsla(0.0, 0.0, 1.0, 0.06)
        } else {
            hsla(0.0, 0.0, 0.0, 0.05)
        };
        let hint_border = theme.border;
        let hint_fg = theme.muted_foreground;

        div()
            .flex()
            .items_center()
            .h(px(TOP_BAR_HEIGHT))
            .w_full()
            .overflow_hidden()
            .pl_4()
            .when(!window_chrome::has_trailing_controls(window, cx), |el| {
                el.pr_4()
            })
            .bg(theme.background)
            .rounded_tr(radii.top_right)
            .border_b_1()
            .border_color(theme.border)
            .child(window_chrome::with_window_drag(
                div().flex_1().min_w(px(12.0)).h_full(),
            ))
            .when(!hide_search, |bar| bar.child(
                div()
                    .w(px(460.0))
                    .min_w(px(0.0))
                    .max_w(px(540.0))
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .child(
                        Input::new(&self.search_input)
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).size_4())
                            .when(show_shortcut_hint, |input| {
                                input.suffix(
                                    div()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(hint_bg)
                                        .border_1()
                                        .border_color(hint_border)
                                        .text_size(px(10.5))
                                        .line_height(px(14.0))
                                        .text_color(hint_fg)
                                        .opacity(0.85)
                                        .child(shortcut_label),
                                )
                            }),
                    ),
            ))
            .child(window_chrome::with_window_drag(
                div().flex_1().min_w(px(16.0)).h_full(),
            ))
            // A near-zero shrink factor: search (basis 460px) absorbs the squeeze until it is gone,
            // then this gives way (clipped) so the caption-controls reserve is never pushed under
            // the controls in an extremely narrow / highly zoomed window.
            .when(!hide_new, |bar| bar.child(
                div().flex_shrink(0.001).min_w_0().overflow_hidden().child(
                    Button::new("toolbar-new-item")
                        .primary()
                        .small()
                        .icon(IconName::Plus)
                        .map(|b| {
                            if icon_only_new {
                                b.tooltip("New Item")
                            } else {
                                b.label("New Item")
                            }
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_editor(window, cx);
                        })),
                ),
            ))
            .children(window_chrome::trailing_controls_reserve(window, cx))
    }

    /// Middle Pane: clean borderless sort strip (or tinted search-results bar) + virtualized list.
    fn render_item_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let item_count = self.cached_items.len();
        let is_trash = self.filter == SidebarFilter::Trash;
        let query_trimmed = self.query.trim().to_string();
        let is_searching = !query_trimmed.is_empty();

        let sort_icon = match self.sort.direction {
            SortDirection::Descending => IconName::ArrowDownWideNarrow,
            SortDirection::Ascending => IconName::ArrowUpNarrowWide,
        };
        let sort_tooltip = format!(
            "Sort: {} ({})",
            self.sort.field.label(),
            self.sort.direction_label()
        );
        let sort_active_bg = hsla(0.475, 0.65, 0.44, if is_dark { 0.24 } else { 0.16 });
        let sort_fg = if self.show_sort_menu {
            if is_dark {
                hsla(0.475, 0.72, 0.70, 1.0)
            } else {
                theme.primary
            }
        } else {
            theme.muted_foreground
        };

        let sort_btn = div()
            .flex_shrink_0()
            .rounded_md()
            .when(self.show_sort_menu, |el| el.bg(sort_active_bg))
            .child(
                Button::new("sort-menu-btn")
                    .ghost()
                    .xsmall()
                    .w(px(28.0))
                    .h(px(28.0))
                    .tooltip(sort_tooltip)
                    .icon(Icon::new(sort_icon).size(px(15.0)).text_color(sort_fg))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.note_activity();
                        this.show_menu = false;
                        this.show_item_menu = false;
                        this.show_sort_menu = !this.show_sort_menu;
                        cx.notify();
                    })),
            );

        let search_banner_bg = hsla(0.475, 0.65, 0.44, if is_dark { 0.18 } else { 0.11 });
        let search_banner_fg = if is_dark {
            hsla(0.475, 0.40, 0.92, 1.0)
        } else {
            theme.foreground
        };
        let float_pill_bg = if self.show_sort_menu {
            sort_active_bg
        } else {
            let mut c = theme.background;
            c.a = 0.88;
            c
        };
        let list_top_pad = px(38.0);

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.background)
            // Virtualized item rows + vertical scrollbar on scroll.
            // Uses a constant 38px top padding so row 0 rests cleanly below the floating sort
            // button (or search banner) initially, scrolls smoothly up behind the float button,
            // and never shifts vertically when typing or clearing search text.
            .when(item_count == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .pt(list_top_pad)
                        .items_center()
                        .justify_center()
                        .p_6()
                        .gap_3()
                        .text_center()
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(if is_searching {
                                    "No matching items in this view"
                                } else if is_trash {
                                    "Trash is empty"
                                } else {
                                    "No items yet"
                                }),
                        )
                        .when(!is_trash && !is_searching, |empty| {
                            empty.child(
                                Button::new("empty-new-item")
                                    .outline()
                                    .small()
                                    .icon(IconName::Plus)
                                    .label("New Item")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_new_editor(window, cx);
                                    })),
                            )
                        }),
                )
            })
            .when(item_count > 0, |el| {
                el.child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .child(
                            uniform_list(
                                "entry-uniform-list",
                                item_count + 1,
                                cx.processor(|this, range: Range<usize>, window, cx| {
                                    let scale_factor = window.scale_factor();
                                    let theme = cx.theme();
                                    let is_dark = theme.is_dark();
                                    let fg = theme.foreground;
                                    let muted_fg = theme.muted_foreground;
                                    let primary = theme.primary;
                                    let primary_fg = theme.primary_foreground;
                                    let selected_sub_fg = hsla(0.0, 0.0, 1.0, 0.80);
                                    let list_hover = theme.list_hover;
                                    let compact = this.compact_density;
                                    let row_h = if compact { px(48.0) } else { px(60.0) };
                                    let avatar_sz = if compact { 28.0 } else { 36.0 };
                                    let selected_id = this.selected_id;
                                    let total = this.cached_items.len();

                                    range
                                        .filter_map(|ix| {
                                            if ix == total {
                                                let count_label = if total == 1 {
                                                    "1 Item".to_string()
                                                } else {
                                                    format!("{total} Items")
                                                };
                                                return Some(
                                                    div()
                                                        .w_full()
                                                        .h(row_h)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_xs()
                                                        .text_color(muted_fg)
                                                        .opacity(0.72)
                                                        .child(SharedString::from(count_label))
                                                        .into_any_element(),
                                                );
                                            }
                                            let item = this.cached_items.get(ix)?;
                                            let is_selected = Some(item.id) == selected_id;
                                            let id = item.id;
                                            let subtitle = item.subtitle.clone();
                                            let title_fg = if is_selected { primary_fg } else { fg };
                                            let sub_fg =
                                                if is_selected { selected_sub_fg } else { muted_fg };

                                            Some(
                                                div()
                                                    .h(row_h)
                                                    .px_2()
                                                    .pb_1()
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "row-{id}"
                                                            )))
                                                            .flex()
                                                            .items_center()
                                                            .size_full()
                                                            .gap_2p5()
                                                            .px_2p5()
                                                            .rounded_lg()
                                                            .cursor_pointer()
                                                            .when(is_selected, |el| el.bg(primary))
                                                            .when(!is_selected, |el| {
                                                                el.hover(move |s| s.bg(list_hover))
                                                            })
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.note_activity();
                                                                    this.selected_id = Some(id);
                                                                    this.reveal_password = false;
                                                                    this.revealed_custom_fields
                                                                        .clear();
                                                                    this.timestamps_expanded =
                                                                        false;
                                                                    this.editor = None;
                                                                    this.show_menu = false;
                                                                    this.show_sort_menu = false;
                                                                    this.show_item_menu = false;
                                                                    this.attachment_preview = None;
                                                                    this.generator.update(
                                                                        cx,
                                                                        |g, cx| {
                                                                            g.set_can_apply(
                                                                                false, cx,
                                                                            )
                                                                        },
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(render_entry_icon(
                                                                &item.icon,
                                                                &item.title,
                                                                avatar_sz,
                                                                scale_factor,
                                                                is_dark,
                                                                is_selected,
                                                                this.custom_image_for_entry_icon(
                                                                    &item.icon,
                                                                    None,
                                                                    avatar_sz,
                                                                    scale_factor,
                                                                    is_dark,
                                                                    is_selected,
                                                                ),
                                                            ))
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .flex_col()
                                                                    .justify_center()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .overflow_hidden()
                                                                    .child(
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .justify_between()
                                                                            .gap_1()
                                                                            .min_w_0()
                                                                            .child(
                                                                                div()
                                                                                    .flex_1()
                                                                                    .min_w_0()
                                                                                    .text_sm()
                                                                                    .line_height(px(
                                                                                        18.0,
                                                                                    ))
                                                                                    .font_medium()
                                                                                    .text_color(
                                                                                        title_fg,
                                                                                    )
                                                                                    .overflow_hidden(
                                                                                    )
                                                                                    .whitespace_nowrap(
                                                                                    )
                                                                                    .text_ellipsis()
                                                                                    .child(
                                                                                        SharedString::from(
                                                                                            item.title
                                                                                                .clone(),
                                                                                        ),
                                                                                    ),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .gap_1()
                                                                                    .flex_shrink_0()
                                                                                    .when(
                                                                                        item.attachment_count > 0,
                                                                                        |b| {
                                                                                            b.child(
                                                                                                Icon::new(
                                                                                                    IconName::Paperclip,
                                                                                                )
                                                                                                .size_3()
                                                                                                .text_color(
                                                                                                    sub_fg,
                                                                                                ),
                                                                                            )
                                                                                        },
                                                                                    )
                                                                                    .when(
                                                                                        item.has_totp,
                                                                                        |b| {
                                                                                            b.child(
                                                                                                Icon::new(
                                                                                                    IconName::Clock,
                                                                                                )
                                                                                                .size_3()
                                                                                                .text_color(
                                                                                                    sub_fg,
                                                                                                ),
                                                                                            )
                                                                                        },
                                                                                    )
                                                                                    .when(
                                                                                        item.favorite,
                                                                                        |b| {
                                                                                            b.child(
                                                                                                Icon::new(
                                                                                                    IconName::StarFill,
                                                                                                )
                                                                                                .size_3()
                                                                                                .text_color(
                                                                                                    if is_selected {
                                                                                                        hsla(0.13, 0.96, 0.72, 1.0)
                                                                                                    } else {
                                                                                                        hsla(0.11, 0.90, 0.50, 1.0)
                                                                                                    },
                                                                                                ),
                                                                                            )
                                                                                        },
                                                                                    ),
                                                                            ),
                                                                    )
                                                                    .when(
                                                                        !subtitle.is_empty(),
                                                                        |sub| {
                                                                            sub.child(
                                                                                div()
                                                                                    .text_xs()
                                                                                    .line_height(px(
                                                                                        15.0,
                                                                                    ))
                                                                                    .text_color(
                                                                                        sub_fg,
                                                                                    )
                                                                                    .overflow_hidden(
                                                                                    )
                                                                                    .whitespace_nowrap(
                                                                                    )
                                                                                    .text_ellipsis()
                                                                                    .child(
                                                                                        SharedString::from(
                                                                                            subtitle,
                                                                                        ),
                                                                                    ),
                                                                            )
                                                                        },
                                                                    ),
                                                            ),
                                                    )
                                                    .into_any_element(),
                                            )
                                        })
                                        .collect()
                                }),
                            )
                            .track_scroll(&self.list_scroll_handle)
                            .size_full()
                            .pt(list_top_pad)
                            .pb_2(),
                        )
                        .vertical_scrollbar(&self.list_scroll_handle),
                )
            })
            // Floating top overlay:
            // - Searching: opaque-backed tinted search-results bar (34px tall) + clear `×` + sort
            // - Normal: small floating sort button at top-right (+ floating Empty Trash in Trash)
            .child(if is_searching {
                let summary = match item_count {
                    0 => format!("No results for “{query_trimmed}”"),
                    1 => format!("1 result for “{query_trimmed}”"),
                    n => format!("{n} results for “{query_trimmed}”"),
                };
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(34.0))
                    .bg(theme.background)
                    .occlude()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .size_full()
                            .px_3()
                            .bg(search_banner_bg)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(search_banner_fg)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(summary)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .flex_shrink_0()
                                    .child(
                                        Button::new("clear-search-banner-btn")
                                            .ghost()
                                            .xsmall()
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .tooltip("Clear search")
                                            .icon(Icon::new(IconName::X).size(px(13.0)))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.clear_search(window, cx);
                                            })),
                                    )
                                    .child(sort_btn),
                            ),
                    )
                    .into_any_element()
            } else {
                div()
                    .absolute()
                    .top(px(4.0))
                    .right(px(12.0))
                    .rounded_md()
                    .bg(float_pill_bg)
                    .occlude()
                    .child(sort_btn)
                    .into_any_element()
            })
            .when(!is_searching && is_trash && item_count > 0, |el| {
                let mut pill_bg = theme.background;
                pill_bg.a = 0.88;
                el.child(
                    div()
                        .absolute()
                        .top(px(4.0))
                        .left(px(10.0))
                        .rounded_md()
                        .bg(pill_bg)
                        .occlude()
                        .child(
                            Button::new("empty-trash-btn")
                                .ghost()
                                .xsmall()
                                .label("Empty Trash")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.unlocked.vault.empty_trash();
                                    this.persist_vault(Some("Trash emptied".into()), cx);
                                })),
                        ),
                )
            })
    }

    fn render_right_pane(&self, scale_factor: f32, cx: &mut Context<Self>) -> impl IntoElement {
        if self.editor.is_some() {
            return self.render_editor(scale_factor, cx).into_any_element();
        }
        self.render_detail(scale_factor, cx).into_any_element()
    }

    fn render_editor(&self, scale_factor: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let form = self.editor.as_ref().expect("editor checked");
        let is_editing = form.editing_id.is_some();
        let pw_strength = estimate_strength(form.password.read(cx).value().as_ref());
        let selected_group = form.group_id;

        let group_buttons: Vec<_> = {
            let mut btns = vec![
                Button::new("ed-grp-root")
                    .xsmall()
                    .when(selected_group.is_none(), |b| b.primary())
                    .when(selected_group.is_some(), |b| b.outline())
                    .label(self.unlocked.vault.name().to_string())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(f) = &mut this.editor {
                            f.group_id = None;
                            cx.notify();
                        }
                    })),
            ];
            for g in &self.cached_sidebar.groups {
                let gid = g.id;
                let active = selected_group == Some(gid);
                btns.push(
                    Button::new(SharedString::from(format!("ed-grp-{gid}")))
                        .xsmall()
                        .when(active, |b| b.primary())
                        .when(!active, |b| b.outline())
                        .label(g.name.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(f) = &mut this.editor {
                                f.group_id = Some(gid);
                                cx.notify();
                            }
                        })),
                );
            }
            btns
        };

        let custom_field_count = form.custom_fields.len();
        let custom_field_rows: Vec<_> = form
            .custom_fields
            .iter()
            .enumerate()
            .map(|(idx, row)| {
                let row_id = row.row_id;
                let protected = row.protected;
                let name_state = row.name.clone();
                let value_state = row.value.clone();
                let is_first = idx == 0;
                let is_last = idx + 1 == custom_field_count;
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .when(custom_field_count > 1, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_shrink_0()
                                .child(
                                    Button::new(SharedString::from(format!("cf-up-{row_id}")))
                                        .ghost()
                                        .xsmall()
                                        .w(px(22.0))
                                        .h(px(16.0))
                                        .disabled(is_first)
                                        .tooltip("Move field up")
                                        .icon(Icon::new(IconName::ChevronUp).size(px(12.0)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.move_editor_custom_field(row_id, -1, cx);
                                        })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("cf-down-{row_id}")))
                                        .ghost()
                                        .xsmall()
                                        .w(px(22.0))
                                        .h(px(16.0))
                                        .disabled(is_last)
                                        .tooltip("Move field down")
                                        .icon(Icon::new(IconName::ChevronDown).size(px(12.0)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.move_editor_custom_field(row_id, 1, cx);
                                        })),
                                ),
                        )
                    })
                    .child(div().w(px(180.0)).flex_shrink_0().child(Input::new(&name_state)))
                    .child(
                        div().flex_1().min_w_0().child(
                            if protected {
                                Input::new(&value_state).mask_toggle()
                            } else {
                                Input::new(&value_state)
                            },
                        ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("cf-prot-{row_id}")))
                            .when(protected, |b| b.secondary())
                            .when(!protected, |b| b.ghost())
                            .small()
                            .tooltip(if protected {
                                "Protected secret (click to make plain)"
                            } else {
                                "Plain field (click to protect)"
                            })
                            .icon(if protected {
                                IconName::Lock
                            } else {
                                IconName::Eye
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(f) = &mut this.editor
                                    && let Some(r) =
                                        f.custom_fields.iter_mut().find(|r| r.row_id == row_id)
                                {
                                    r.protected = !r.protected;
                                    let is_masked = r.protected;
                                    r.value.update(cx, |s, cx| s.set_masked(is_masked, window, cx));
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("cf-del-{row_id}")))
                            .ghost()
                            .small()
                            .tooltip("Remove field")
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = &mut this.editor {
                                    f.custom_fields.retain(|r| r.row_id != row_id);
                                    cx.notify();
                                }
                            })),
                    )
            })
            .collect();

        let editor_attachment_rows: Vec<_> = form
            .attachments
            .iter()
            .map(|att| {
                let row_id = att.row_id;
                let file_icon = match classify_attachment(&att.name) {
                    AttachmentKind::Image => IconName::Image,
                    AttachmentKind::Text => IconName::FileText,
                    AttachmentKind::Binary => IconName::File,
                };
                let size_text = format_file_size(att.size);
                let is_new = att.new_data.is_some();
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Icon::new(file_icon)
                                    .size_4()
                                    .flex_shrink_0()
                                    .text_color(theme.muted_foreground),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.foreground)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(att.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(SharedString::from(if is_new {
                                                format!("{size_text} • Pending save")
                                            } else {
                                                size_text
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("ed-att-del-{row_id}")))
                            .ghost()
                            .small()
                            .tooltip("Remove attachment")
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = &mut this.editor {
                                    f.attachments.retain(|a| a.row_id != row_id);
                                    cx.notify();
                                }
                            })),
                    )
            })
            .collect();

        let preview_title = form.title.read(cx).value().to_string();
        let preview_url = form.url.read(cx).value().to_string();
        let preview_username = form.username.read(cx).value().to_string();
        let preview_has_pw = !form.password.read(cx).value().is_empty();
        let preview_custom_fields: Vec<CustomField> = form
            .custom_fields
            .iter()
            .filter_map(|row| {
                let name = row.name.read(cx).value().trim().to_string();
                if name.is_empty() {
                    return None;
                }
                Some(CustomField {
                    name,
                    value: row.value.read(cx).value().to_string(),
                    protected: row.protected,
                })
            })
            .collect();

        let is_dark = theme.is_dark();
        let (preview_icon, preview_custom_img) = match &form.icon_choice {
            EntryIconChoice::CustomPng(bytes) => (
                EntryIcon::Custom(Uuid::nil()),
                custom_render_image_from_kdbx_bytes(
                    bytes,
                    is_dark,
                    false,
                    icon_device_px(48.0, scale_factor),
                    scale_factor,
                ),
            ),
            EntryIconChoice::BuiltIn { id, .. } => (EntryIcon::BuiltIn(id.clone()), None),
            EntryIconChoice::Automatic => (
                resolve_entry_icon(
                    None,
                    None,
                    &preview_title,
                    &preview_url,
                    &preview_username,
                    preview_has_pw,
                    &preview_custom_fields,
                ),
                None,
            ),
            EntryIconChoice::Unchanged => {
                let resolved = resolve_entry_icon(
                    form.original_explicit_builtin.as_deref(),
                    form.original_custom_icon_id,
                    &preview_title,
                    &preview_url,
                    &preview_username,
                    preview_has_pw,
                    &preview_custom_fields,
                );
                let img = self.custom_image_for_entry_icon(
                    &resolved,
                    form.original_custom_icon_id,
                    48.0,
                    scale_factor,
                    is_dark,
                    false,
                );
                (resolved, img)
            }
        };
        let icon_badge_bg = if is_dark { rgb(0x2a2c33) } else { rgb(0xffffff) };

        div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.background)
            // Aligned 40px subheader
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .h(px(40.0))
                    .px_6()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.foreground)
                            .child(if is_editing { "Edit Item" } else { "New Item" }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Button::new("editor-cancel")
                                    .ghost()
                                    .xsmall()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_editor(cx);
                                    })),
                            )
                            .child(
                                Button::new("editor-save")
                                    .primary()
                                    .xsmall()
                                    .icon(IconName::Check)
                                    .label("Save")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_editor(window, cx);
                                    })),
                            ),
                    ),
            )
            // Scrollable form body
            .child(
                div()
                    .id("editor-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_6()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w_full()
                            .max_w(px(720.0))
                            .mx_auto()
                            .gap_3p5()
                            .child(
                                div()
                                    .flex()
                                    .items_end()
                                    .gap_3p5()
                                    .w_full()
                                    .child(
                                        div()
                                            .id("editor-icon-btn")
                                            .relative()
                                            .cursor_pointer()
                                            .flex_shrink_0()
                                            .rounded(px(12.0))
                                            .hover(|s| s.opacity(0.90))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_icon_picker(window, cx);
                                            }))
                                            .child(render_entry_icon(
                                                &preview_icon,
                                                if preview_title.trim().is_empty() {
                                                    "?"
                                                } else {
                                                    &preview_title
                                                },
                                                48.0,
                                                scale_factor,
                                                is_dark,
                                                false,
                                                preview_custom_img,
                                            ))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .bottom(px(-4.0))
                                                    .right(px(-4.0))
                                                    .w(px(20.0))
                                                    .h(px(20.0))
                                                    .rounded_full()
                                                    .bg(icon_badge_bg)
                                                    .border_1()
                                                    .border_color(theme.border)
                                                    .shadow_xs()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        Icon::new(IconName::Pencil)
                                                            .size(px(11.0))
                                                            .text_color(theme.foreground),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(field_block("Title", Input::new(&form.title), cx)),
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
                                            .text_color(theme.muted_foreground)
                                            .child("Group"),
                                    )
                                    .child(
                                        div().flex().flex_wrap().gap_1p5().children(group_buttons),
                                    ),
                            )
                            .child(field_block("Username / Email", Input::new(&form.username), cx))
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
                                                    .text_color(theme.muted_foreground)
                                                    .child("Password"),
                                            )
                                            .child(strength_badge(pw_strength)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(Input::new(&form.password).mask_toggle()),
                                            )
                                            .child(
                                                Button::new("editor-open-gen")
                                                    .outline()
                                                    .icon(IconName::Sparkles)
                                                    .label("Generate")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.note_activity();
                                                        this.show_generator = true;
                                                        this.generator.update(cx, |g, cx| {
                                                            g.set_can_apply(true, cx);
                                                            g.regenerate(cx);
                                                        });
                                                        cx.notify();
                                                    })),
                                            ),
                                    ),
                            )
                            .child(field_block(
                                "One-Time Password (Base32 Secret or otpauth:// URI)",
                                Input::new(&form.totp),
                                cx,
                            ))
                            .child(field_block("Website URL", Input::new(&form.url), cx))
                            // Custom Fields section
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .pt_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(theme.muted_foreground)
                                                    .child("Custom Fields"),
                                            )
                                            .child(
                                                Button::new("editor-add-custom-field")
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Plus)
                                                    .label("Add Field")
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.add_editor_custom_field(
                                                                window, cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                                    .when(!custom_field_rows.is_empty(), |col| {
                                        col.children(custom_field_rows)
                                    }),
                            )
                            .child(field_block(
                                "Tags (comma-separated)",
                                Input::new(&form.tags),
                                cx,
                            ))
                            .child(field_block("Notes", Textarea::new(&form.notes), cx))
                            // Attachments section
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_2()
                                    .pt_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_medium()
                                                    .text_color(theme.muted_foreground)
                                                    .child("Attachments"),
                                            )
                                            .child(
                                                Button::new("editor-attach-file")
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::Paperclip)
                                                    .label("Attach File…")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.pick_editor_attachments(cx);
                                                    })),
                                            ),
                                    )
                                    .when(!editor_attachment_rows.is_empty(), |col| {
                                        col.children(editor_attachment_rows)
                                    }),
                            )
                            .with_animation(
                                "editor-form-enter",
                                Animation::new(Duration::from_millis(150))
                                    .with_easing(ease_out_cubic),
                                |el, delta| el.opacity(delta).top(px(8.0 * (1.0 - delta))),
                            ),
                    ),
            )
    }

    fn render_detail(&self, scale_factor: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let detail: Option<EntryDetail> = self
            .selected_id
            .and_then(|id| self.unlocked.vault.get_entry(id).ok());

        let root = div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.background);

        let Some(entry) = detail else {
            return root.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        Icon::new(IconName::KeyRound)
                            .size_8()
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Select an item or press Ctrl+N to create one"),
                    ),
            );
        };

        let entry_id = entry.id;
        let pw_plain = entry.password.expose_secret().to_string();
        let pw_strength = estimate_strength(&pw_plain);

        let label_color = detail_label_color(is_dark);
        let row_hover_bg = hsla(0.475, 0.55, 0.44, if is_dark { 0.14 } else { 0.08 });
        let row_active_bg = hsla(0.475, 0.62, 0.44, if is_dark { 0.28 } else { 0.19 });
        let hover_divider_color = hsla(0.475, 0.35, 0.50, if is_dark { 0.22 } else { 0.18 });
        // Exact opaque surface colors for floating hover actions (`Copy`, `Show`, `Open`,
        // `Preview`, `Save`): a short transparent->opaque left fade transitions smoothly into an
        // opaque full-height backdrop so underlying text never clutters the action label/icons,
        // and switches to `row_active_surface` on press so click feedback spans the whole row.
        let row_hover_surface = composite_over(theme.background, row_hover_bg);
        let row_active_surface = composite_over(row_hover_surface, row_active_bg);
        let note_surface = theme.secondary;
        let copy_fg: gpui_kit::Hsla = if is_dark {
            rgb(0x5ec2b3).into()
        } else {
            theme.primary
        };
        let tag_chip_bg: gpui_kit::Hsla = if is_dark {
            rgb(0x2a2d35).into()
        } else {
            rgb(0xf1f3f6).into()
        };
        let tag_chip_hover_bg: gpui_kit::Hsla = if is_dark {
            rgb(0x343843).into()
        } else {
            rgb(0xe5e9f0).into()
        };
        let tag_chip_active_bg: gpui_kit::Hsla = if is_dark {
            rgb(0x3e4351).into()
        } else {
            rgb(0xd8dfe9).into()
        };
        let disambig_features = disambiguated_font_features();
        let tabular_features = tabular_font_features();

        let has_user = !entry.username.is_empty();
        let has_pw = !pw_plain.is_empty();
        let has_totp = entry.totp.is_some();
        let has_url = !entry.url.is_empty();
        let has_primary_creds = has_user || has_pw || has_totp;

        // Separate single-line structured custom fields (border-only card, click-to-copy) from
        // multi-line custom fields (tinted selectable note blocks, like KDBX Notes).
        let (single_custom_fields, multiline_custom_fields): (Vec<_>, Vec<_>) = entry
            .custom_fields
            .iter()
            .enumerate()
            .partition(|(_, cf)| !cf.value.contains('\n'));
        let has_single_custom_fields = !single_custom_fields.is_empty();

        let single_custom_count = single_custom_fields.len();
        let custom_rows: Vec<_> = single_custom_fields
            .into_iter()
            .enumerate()
            .map(|(pos, (idx, cf))| {
                let is_last = pos + 1 == single_custom_count;
                let cf_name = cf.name.clone();
                let cf_val = cf.value.clone();
                let cf_prot = cf.protected;
                let is_card = cf_prot && is_card_number_field(&cf_name, &cf_val);
                let revealed = !cf_prot || self.revealed_custom_fields.contains(&cf_name);
                let display_val = if cf_val.is_empty() {
                    "—".to_string()
                } else if is_card {
                    format_card_number(&cf_val, revealed)
                } else if revealed {
                    cf_val.clone()
                } else {
                    MASKED_SECRET_BULLETS.to_string()
                };
                let font_tier = classify_custom_field_tier(&cf_name, &cf_val, cf_prot, revealed);
                let reveal_key = cf_name.clone();
                let copy_label = cf_name.clone();
                let copy_val = cf_val.clone();
                let has_val = !cf_val.is_empty();
                let row_group = SharedString::from(format!("cf-row-{idx}"));

                let value_el = match font_tier {
                    FieldFontTier::Normal => div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .text_color(theme.foreground)
                        .child(SharedString::from(display_val))
                        .into_any_element(),
                    FieldFontTier::Disambiguated { tabular } => div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .font_features(if tabular {
                            tabular_features.clone()
                        } else {
                            disambig_features.clone()
                        })
                        .text_color(theme.foreground)
                        .child(SharedString::from(display_val))
                        .into_any_element(),
                    FieldFontTier::ProtectedMono => div()
                        .font_family(theme.mono_font_family.clone())
                        .font_weight(MONO_FONT_WEIGHT)
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .text_color(theme.foreground)
                        .child(SharedString::from(display_val))
                        .into_any_element(),
                };

                let hide_in_flow = cf_prot && revealed && has_val;
                div()
                    .relative()
                    .group(row_group.clone())
                    .flex()
                    .items_stretch()
                    .w_full()
                    .when(!is_last, |r| r.border_b_1().border_color(theme.border))
                    .when(has_val, |r| r.hover(move |s| s.bg(row_hover_bg)))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .id(SharedString::from(format!("cf-copy-{idx}")))
                                    .w_full()
                                    .pl_4()
                                    .when(hide_in_flow, |el| el.pr_2())
                                    .when(!hide_in_flow, |el| el.pr_4())
                                    .py_2p5()
                                    .when(has_val, |el| {
                                        el.cursor_pointer()
                                            .active(move |s| s.bg(row_active_bg))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.record_entry_usage(entry_id, cx);
                                                this.copy_secret(
                                                    &copy_label,
                                                    copy_val.clone(),
                                                    cf_prot,
                                                    cx,
                                                );
                                            }))
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .w_full()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(label_color)
                                                    .child(SharedString::from(cf_name)),
                                            )
                                            .child(value_el),
                                    ),
                            )
                            .when(hide_in_flow, |col| {
                                col.child(
                                    div()
                                        .absolute()
                                        .right_0()
                                        .top_0()
                                        .bottom_0()
                                        .flex()
                                        .items_stretch()
                                        .opacity(0.0)
                                        .group_hover(row_group.clone(), |s| s.opacity(1.0))
                                        .child(left_fade_cap(
                                            SharedString::from(format!("cf-fade-{idx}")),
                                            row_group.clone(),
                                            row_hover_surface,
                                            row_active_surface,
                                            20.0,
                                        ))
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("cf-ov-{idx}")))
                                                .flex()
                                                .items_center()
                                                .h_full()
                                                .pl_1()
                                                .pr_2()
                                                .bg(row_hover_surface)
                                                .group_active(row_group.clone(), move |s| {
                                                    s.bg(row_active_surface)
                                                })
                                                .text_sm()
                                                .font_semibold()
                                                .text_color(copy_fg)
                                                .child("Copy"),
                                        ),
                                )
                            }),
                    )
                    .when(hide_in_flow, |row| {
                        let reveal_key = reveal_key.clone();
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .pr_1p5()
                                .flex_shrink_0()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    div()
                                        .w(px(1.0))
                                        .h(px(22.0))
                                        .bg(hover_divider_color)
                                        .opacity(0.0)
                                        .group_hover(row_group.clone(), |s| s.opacity(1.0)),
                                )
                                .child(
                                    div()
                                        .opacity(0.72)
                                        .group_hover(row_group.clone(), |s| s.opacity(1.0))
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "cf-rev-{idx}"
                                            )))
                                            .ghost()
                                            .w(px(34.0))
                                            .h(px(34.0))
                                            .tooltip("Hide")
                                            .icon(Icon::new(IconName::EyeOff).size(px(18.0)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.note_activity();
                                                this.revealed_custom_fields.remove(&reveal_key);
                                                cx.notify();
                                            })),
                                        ),
                                ),
                        )
                    })
                    .when(has_val && !hide_in_flow, |row| {
                        row.child(
                            div()
                                .absolute()
                                .right_0()
                                .top_0()
                                .bottom_0()
                                .flex()
                                .items_stretch()
                                .opacity(0.0)
                                .group_hover(row_group.clone(), |s| s.opacity(1.0))
                                .child(left_fade_cap(
                                    SharedString::from(format!("cf-fade-{idx}")),
                                    row_group.clone(),
                                    row_hover_surface,
                                    row_active_surface,
                                    20.0,
                                ))
                                .when(!cf_prot, |ov| {
                                    ov.child(
                                        div()
                                            .id(SharedString::from(format!("cf-ov-{idx}")))
                                            .flex()
                                            .items_center()
                                            .h_full()
                                            .pl_1()
                                            .pr_4()
                                            .bg(row_hover_surface)
                                            .group_active(row_group.clone(), move |s| {
                                                s.bg(row_active_surface)
                                            })
                                            .text_sm()
                                            .font_semibold()
                                            .text_color(copy_fg)
                                            .child("Copy"),
                                    )
                                })
                                .when(cf_prot, |ov| {
                                    ov.child(
                                        div()
                                            .id(SharedString::from(format!("cf-ov-{idx}")))
                                            .flex()
                                            .items_center()
                                            .h_full()
                                            .gap_2()
                                            .pl_1()
                                            .pr_1p5()
                                            .bg(row_hover_surface)
                                            .group_active(row_group.clone(), move |s| {
                                                s.bg(row_active_surface)
                                            })
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .text_color(copy_fg)
                                                    .child("Copy"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(1.0))
                                                    .h(px(22.0))
                                                    .bg(hover_divider_color),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| {
                                                            cx.stop_propagation();
                                                        },
                                                    )
                                                    .child(
                                                        Button::new(SharedString::from(format!(
                                                            "cf-rev-{idx}"
                                                        )))
                                                        .ghost()
                                                        .w(px(34.0))
                                                        .h(px(34.0))
                                                        .tooltip("Show")
                                                        .icon(
                                                            Icon::new(IconName::Eye).size(px(18.0)),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.note_activity();
                                                                this.revealed_custom_fields
                                                                    .insert(reveal_key.clone());
                                                                cx.notify();
                                                            },
                                                        )),
                                                    ),
                                            ),
                                    )
                                }),
                        )
                    })
            })
            .collect();

        // Multi-line custom field cards (e.g. recovery codes, private keys, multi-line text)
        let multiline_custom_cards: Vec<_> = multiline_custom_fields
            .into_iter()
            .map(|(idx, cf)| {
                let cf_name = cf.name.clone();
                let cf_val = cf.value.clone();
                let cf_prot = cf.protected;
                let revealed = !cf_prot || self.revealed_custom_fields.contains(&cf_name);
                let hide_in_header = cf_prot && revealed;
                let reveal_key = cf_name.clone();
                let copy_label = cf_name.clone();
                let copy_val = cf_val.clone();
                let card_group = SharedString::from(format!("cf-ml-{idx}"));

                let sel_id = {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    entry_id.hash(&mut hasher);
                    cf_name.hash(&mut hasher);
                    cf_val.hash(&mut hasher);
                    SharedString::from(format!("cf-ml-text-{:x}", hasher.finish()))
                };

                div()
                    .relative()
                    .group(card_group.clone())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_4()
                    .py_3()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .child(if hide_in_header {
                        let reveal_key = reveal_key.clone();
                        let copy_label = copy_label.clone();
                        let copy_val = copy_val.clone();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(label_color)
                                    .child(SharedString::from(cf_name)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_0p5()
                                    .flex_shrink_0()
                                    .child(
                                        div()
                                            .opacity(0.0)
                                            .group_hover(card_group.clone(), |s| s.opacity(1.0))
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "cf-ml-copy-{idx}"
                                                )))
                                                .ghost()
                                                .w(px(28.0))
                                                .h(px(28.0))
                                                .tooltip("Copy")
                                                .icon(Icon::new(IconName::Copy).size(px(15.0)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.record_entry_usage(entry_id, cx);
                                                    this.copy_secret(
                                                        &copy_label,
                                                        copy_val.clone(),
                                                        cf_prot,
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .opacity(0.72)
                                            .group_hover(card_group.clone(), |s| s.opacity(1.0))
                                            .child(
                                                Button::new(SharedString::from(format!(
                                                    "cf-ml-rev-{idx}"
                                                )))
                                                .ghost()
                                                .w(px(28.0))
                                                .h(px(28.0))
                                                .tooltip("Hide")
                                                .icon(Icon::new(IconName::EyeOff).size(px(15.0)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.note_activity();
                                                    this.revealed_custom_fields
                                                        .remove(&reveal_key);
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .text_xs()
                            .text_color(label_color)
                            .child(SharedString::from(cf_name))
                            .into_any_element()
                    })
                    .child(if revealed {
                        div()
                            .when(cf_prot, |el| {
                                el.font_family(theme.mono_font_family.clone())
                                    .font_weight(MONO_FONT_WEIGHT)
                            })
                            .text_size(px(14.0))
                            .line_height(px(21.0))
                            .text_color(theme.foreground)
                            .child(SelectableText::new(sel_id, SharedString::from(cf_val)))
                            .into_any_element()
                    } else {
                        div()
                            .text_size(px(14.0))
                            .line_height(px(21.0))
                            .text_color(theme.foreground)
                            .child(SharedString::from(MASKED_SECRET_BULLETS))
                            .into_any_element()
                    })
                    .when(!hide_in_header, |card| {
                        card.child(
                            div()
                                .absolute()
                                .top_1p5()
                                .right_2()
                                .h(px(30.0))
                                .flex()
                                .items_stretch()
                                .opacity(0.0)
                                .group_hover(card_group.clone(), |s| s.opacity(1.0))
                                .child(left_fade_cap_static(note_surface, 18.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_0p5()
                                        .h_full()
                                        .bg(note_surface)
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .when(cf_prot, |el| {
                                            el.child(
                                                Button::new(SharedString::from(format!(
                                                    "cf-ml-rev-{idx}"
                                                )))
                                                .ghost()
                                                .w(px(30.0))
                                                .h(px(30.0))
                                                .tooltip("Show")
                                                .icon(Icon::new(IconName::Eye).size(px(16.0)))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.note_activity();
                                                    this.revealed_custom_fields
                                                        .insert(reveal_key.clone());
                                                    cx.notify();
                                                })),
                                            )
                                        })
                                        .child(
                                            Button::new(SharedString::from(format!(
                                                "cf-ml-copy-{idx}"
                                            )))
                                            .ghost()
                                            .w(px(30.0))
                                            .h(px(30.0))
                                            .tooltip("Copy")
                                            .icon(Icon::new(IconName::Copy).size(px(16.0)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.record_entry_usage(entry_id, cx);
                                                this.copy_secret(
                                                    &copy_label,
                                                    copy_val.clone(),
                                                    cf_prot,
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
            })
            .collect();

        // Uniform icon-only right-aligned actions on the Title Hero row (no separate empty bar).
        let header_actions = div()
            .flex()
            .items_center()
            .gap_1()
            .flex_shrink_0()
            .when(!entry.in_trash && !entry.in_archive, |el| {
                el.child(
                    Button::new("detail-edit")
                        .ghost()
                        .w(px(32.0))
                        .h(px(32.0))
                        .tooltip("Edit")
                        .icon(Icon::new(IconName::Pencil).size(px(17.0)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_item_menu = false;
                            this.open_edit_selected(window, cx);
                        })),
                )
                .child(
                    Button::new("detail-fav")
                        .ghost()
                        .w(px(32.0))
                        .h(px(32.0))
                        .tooltip(if entry.favorite {
                            "Remove from Favorites"
                        } else {
                            "Add to Favorites"
                        })
                        .icon(
                            Icon::new(if entry.favorite {
                                IconName::StarFill
                            } else {
                                IconName::Star
                            })
                            .size(px(17.0))
                            .when(entry.favorite, |i| {
                                i.text_color(hsla(0.11, 0.90, 0.50, 1.0))
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Ok(fav) = this.unlocked.vault.toggle_favorite(entry_id) {
                                let msg = if fav {
                                    "Added to Favorites"
                                } else {
                                    "Removed from Favorites"
                                };
                                this.persist_vault(Some(msg.into()), cx);
                            }
                        })),
                )
                .child(
                    Button::new("detail-more")
                        .when(self.show_item_menu, |b| b.secondary())
                        .when(!self.show_item_menu, |b| b.ghost())
                        .w(px(32.0))
                        .h(px(32.0))
                        .tooltip("More actions")
                        .icon(Icon::new(IconName::Ellipsis).size(px(17.0)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.note_activity();
                            this.show_menu = false;
                            this.show_item_menu = !this.show_item_menu;
                            cx.notify();
                        })),
                )
            })
            .when(entry.in_archive, |el| {
                el.child(
                    Button::new("detail-unarchive")
                        .ghost()
                        .w(px(32.0))
                        .h(px(32.0))
                        .tooltip("Unarchive")
                        .icon(Icon::new(IconName::RotateCcw).size(px(17.0)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.unlocked.vault.unarchive_entry(entry_id).is_ok() {
                                this.persist_vault(Some("Restored from Archive".into()), cx);
                            }
                        })),
                )
                .child(
                    Button::new("detail-more-arch")
                        .when(self.show_item_menu, |b| b.secondary())
                        .when(!self.show_item_menu, |b| b.ghost())
                        .w(px(32.0))
                        .h(px(32.0))
                        .tooltip("More actions")
                        .icon(Icon::new(IconName::Ellipsis).size(px(17.0)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.note_activity();
                            this.show_menu = false;
                            this.show_item_menu = !this.show_item_menu;
                            cx.notify();
                        })),
                )
            })
            .when(entry.in_trash, |el| {
                el.child(
                    Button::new("detail-restore")
                        .ghost()
                        .w(px(32.0))
                        .h(px(32.0))
                        .tooltip("Restore")
                        .icon(Icon::new(IconName::RotateCcw).size(px(17.0)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.unlocked.vault.restore_from_trash(entry_id).is_ok() {
                                this.persist_vault(Some("Restored item".into()), cx);
                            }
                        })),
                )
                .child(
                    Button::new("detail-delete-forever")
                        .ghost()
                        .w(px(32.0))
                        .h(px(32.0))
                        .tooltip("Delete permanently")
                        .icon(Icon::new(IconName::Trash).size(px(17.0)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.unlocked.vault.delete_permanently(entry_id).is_ok() {
                                this.persist_vault(Some("Permanently deleted".into()), cx);
                            }
                        })),
                )
            });

        // Stable content-keyed ElementId so SelectableText refreshes its handle after edits.
        let notes_el_id = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            entry_id.hash(&mut hasher);
            entry.notes.hash(&mut hasher);
            SharedString::from(format!("notes-text-{:x}", hasher.finish()))
        };

        root.child(
            div()
                .id("detail-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .px_7()
                .pt_5()
                .pb_8()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap_5()
                        // Entry Title Hero + uniform icon-only actions (19.5px, vertically centered, up to 2 lines).
                        // In a narrow detail pane the actions wrap onto their own right-aligned row
                        // above the title (1Password-style) instead of squeezing the title until it
                        // breaks mid-word: wrap-reverse puts the wrapped line on top, and the title
                        // block's zero basis + min width decides when that happens.
                        .child(
                            div()
                                .flex()
                                .flex_wrap_reverse()
                                .items_center()
                                .justify_end()
                                .gap_3()
                                .w_full()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_3p5()
                                        .flex_1()
                                        .flex_basis(px(0.0))
                                        .min_w(px(220.0))
                                        .child(render_entry_icon(
                                            &entry.icon,
                                            &entry.title,
                                            48.0,
                                            scale_factor,
                                            is_dark,
                                            false,
                                            self.custom_image_for_entry_icon(
                                                &entry.icon,
                                                entry.custom_icon_id,
                                                48.0,
                                                scale_factor,
                                                is_dark,
                                                false,
                                            ),
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(19.5))
                                                .line_height(px(24.5))
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .overflow_hidden()
                                                .line_clamp(2)
                                                .text_ellipsis()
                                                .child(SharedString::from(entry.title.clone())),
                                        ),
                                )
                                .child(header_actions),
                        )
                        // Content column (left-aligned with comfortable max reading width)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .w_full()
                                .max_w(px(680.0))
                                .gap_5()
                                // Primary Credentials Card (border-only card on canvas background,
                                // holding Username / Password / TOTP like 1Password)
                                .when(has_primary_creds, |el| {
                                    el.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .w_full()
                                            .rounded_xl()
                                            .border_1()
                                            .border_color(theme.border)
                                            .bg(theme.background)
                                            .overflow_hidden()
                                            // Username
                                            .when(has_user, |card| {
                                                let user = entry.username.clone();
                                                let has_below = has_pw || has_totp;
                                                card.child(
                                                    div()
                                                        .relative()
                                                        .group("row-username")
                                                        .w_full()
                                                        .hover(move |s| s.bg(row_hover_bg))
                                                        .when(has_below, |r| {
                                                            r.border_b_1()
                                                                .border_color(theme.border)
                                                        })
                                                        .child(
                                                            div()
                                                                .id("row-copy-username")
                                                                .w_full()
                                                                .px_4()
                                                                .py_2p5()
                                                                .cursor_pointer()
                                                                .active(move |s| {
                                                                    s.bg(row_active_bg)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.record_entry_usage(
                                                                            entry_id, cx,
                                                                        );
                                                                        this.copy_secret(
                                                                            "username",
                                                                            user.clone(),
                                                                            false,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap_0p5()
                                                                        .w_full()
                                                                        .min_w_0()
                                                                        .child(
                                                                            div()
                                                                                .text_xs()
                                                                                .text_color(
                                                                                    label_color,
                                                                                )
                                                                                .child("Username"),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(14.0))
                                                                                .line_height(px(
                                                                                    20.0,
                                                                                ))
                                                                                .font_features(
                                                                                    disambig_features
                                                                                        .clone(),
                                                                                )
                                                                                .text_color(
                                                                                    theme.foreground,
                                                                                )
                                                                                .overflow_hidden()
                                                                                .whitespace_nowrap()
                                                                                .text_ellipsis()
                                                                                .child(
                                                                                    SharedString::from(
                                                                                        entry
                                                                                            .username
                                                                                            .clone(),
                                                                                    ),
                                                                                ),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .right_0()
                                                                .top_0()
                                                                .bottom_0()
                                                                .flex()
                                                                .items_stretch()
                                                                .opacity(0.0)
                                                                .group_hover(
                                                                    "row-username",
                                                                    |s| s.opacity(1.0),
                                                                )
                                                                .child(left_fade_cap(
                                                                    "username-fade",
                                                                    "row-username",
                                                                    row_hover_surface,
                                                                    row_active_surface,
                                                                    20.0,
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .id("username-ov")
                                                                        .flex()
                                                                        .items_center()
                                                                        .h_full()
                                                                        .pl_1()
                                                                        .pr_4()
                                                                        .bg(row_hover_surface)
                                                                        .group_active(
                                                                            "row-username",
                                                                            move |s| {
                                                                                s.bg(
                                                                                    row_active_surface,
                                                                                )
                                                                            },
                                                                        )
                                                                        .text_sm()
                                                                        .font_semibold()
                                                                        .text_color(copy_fg)
                                                                        .child("Copy"),
                                                                ),
                                                        ),
                                                )
                                            })
                                            // Password
                                            .when(has_pw, |card| {
                                                let pw = pw_plain.clone();
                                                let revealed = self.reveal_password;
                                                let pw_value_el = if revealed {
                                                    let runs =
                                                        password_highlights(&pw_plain, is_dark);
                                                    div()
                                                        .font_family(theme.mono_font_family.clone())
                                                        .font_weight(MONO_FONT_WEIGHT)
                                                        .text_size(px(14.0))
                                                        .line_height(px(20.0))
                                                        .text_color(theme.foreground)
                                                        .w_full()
                                                        .min_w_0()
                                                        .child(
                                                            StyledText::new(SharedString::from(
                                                                pw_plain.clone(),
                                                            ))
                                                            .with_highlights(runs),
                                                        )
                                                        .into_any_element()
                                                } else {
                                                    div()
                                                        .text_size(px(14.0))
                                                        .line_height(px(20.0))
                                                        .text_color(theme.foreground)
                                                        .child(SharedString::from(
                                                            MASKED_SECRET_BULLETS,
                                                        ))
                                                        .into_any_element()
                                                };
                                                card.child(
                                                    div()
                                                        .relative()
                                                        .group("row-password")
                                                        .flex()
                                                        .items_stretch()
                                                        .w_full()
                                                        .hover(move |s| s.bg(row_hover_bg))
                                                        .when(has_totp, |r| {
                                                            r.border_b_1()
                                                                .border_color(theme.border)
                                                        })
                                                        .child(
                                                            div()
                                                                .relative()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .child(
                                                                    div()
                                                                        .id("row-copy-password")
                                                                        .w_full()
                                                                        .pl_4()
                                                                        .when(revealed, |el| {
                                                                            el.pr_2()
                                                                        })
                                                                        .when(!revealed, |el| {
                                                                            el.pr_4()
                                                                        })
                                                                        .py_2p5()
                                                                        .cursor_pointer()
                                                                        .active(move |s| {
                                                                            s.bg(row_active_bg)
                                                                        })
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                this.record_entry_usage(
                                                                                    entry_id, cx,
                                                                                );
                                                                                this.copy_secret(
                                                                                    "password",
                                                                                    pw.clone(),
                                                                                    true,
                                                                                    cx,
                                                                                );
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .flex_col()
                                                                                .gap_0p5()
                                                                                .w_full()
                                                                                .min_w_0()
                                                                                .child(
                                                                                    div()
                                                                                        .text_xs()
                                                                                        .text_color(
                                                                                            label_color,
                                                                                        )
                                                                                        .child(
                                                                                            "Password",
                                                                                        ),
                                                                                )
                                                                                .child(pw_value_el),
                                                                        ),
                                                                )
                                                                .when(revealed, |col| {
                                                                    col.child(
                                                                        div()
                                                                            .absolute()
                                                                            .right_0()
                                                                            .top_0()
                                                                            .bottom_0()
                                                                            .flex()
                                                                            .items_stretch()
                                                                            .opacity(0.0)
                                                                            .group_hover(
                                                                                "row-password",
                                                                                |s| s.opacity(1.0),
                                                                            )
                                                                            .child(left_fade_cap(
                                                                                "pw-fade",
                                                                                "row-password",
                                                                                row_hover_surface,
                                                                                row_active_surface,
                                                                                20.0,
                                                                            ))
                                                                            .child(
                                                                                div()
                                                                                    .id("pw-ov")
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .h_full()
                                                                                    .pl_1()
                                                                                    .pr_2()
                                                                                    .bg(row_hover_surface)
                                                                                    .group_active(
                                                                                        "row-password",
                                                                                        move |s| {
                                                                                            s.bg(row_active_surface)
                                                                                        },
                                                                                    )
                                                                                    .text_sm()
                                                                                    .font_semibold()
                                                                                    .text_color(
                                                                                        copy_fg,
                                                                                    )
                                                                                    .child("Copy"),
                                                                            ),
                                                                    )
                                                                }),
                                                        )
                                                        // Strength indicator only while hidden & idle (hides on reveal and hover).
                                                        .when(!revealed, |row| {
                                                            row.child(
                                                                div()
                                                                    .absolute()
                                                                    .right_4()
                                                                    .top_0()
                                                                    .bottom_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .opacity(1.0)
                                                                    .group_hover(
                                                                        "row-password",
                                                                        |s| s.opacity(0.0),
                                                                    )
                                                                    .child(strength_indicator(
                                                                        pw_strength,
                                                                        theme.muted_foreground,
                                                                    )),
                                                            )
                                                        })
                                                        // When revealed, Hide stays in-flow so long passwords never hide behind it.
                                                        .when(revealed, |row| {
                                                            row.child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .pr_1p5()
                                                                    .flex_shrink_0()
                                                                    .on_mouse_down(
                                                                        MouseButton::Left,
                                                                        |_, _, cx| {
                                                                            cx.stop_propagation();
                                                                        },
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .w(px(1.0))
                                                                            .h(px(22.0))
                                                                            .bg(hover_divider_color)
                                                                            .opacity(0.0)
                                                                            .group_hover(
                                                                                "row-password",
                                                                                |s| s.opacity(1.0),
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .opacity(0.72)
                                                                            .group_hover(
                                                                                "row-password",
                                                                                |s| s.opacity(1.0),
                                                                            )
                                                                            .child(
                                                                                Button::new(
                                                                                    "toggle-pw-reveal",
                                                                                )
                                                                                .ghost()
                                                                                .w(px(34.0))
                                                                                .h(px(34.0))
                                                                                .tooltip("Hide")
                                                                                .icon(
                                                                                    Icon::new(
                                                                                        IconName::EyeOff,
                                                                                    )
                                                                                    .size(px(18.0)),
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        |this,
                                                                                         _,
                                                                                         _,
                                                                                         cx| {
                                                                                            this.note_activity();
                                                                                            this.reveal_password = false;
                                                                                            cx.notify();
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                            ),
                                                                    ),
                                                            )
                                                        })
                                                        // While hidden, Copy + Show float as a full-height opaque strip with a short left fade.
                                                        .when(!revealed, |row| {
                                                            row.child(
                                                                div()
                                                                    .absolute()
                                                                    .right_0()
                                                                    .top_0()
                                                                    .bottom_0()
                                                                    .flex()
                                                                    .items_stretch()
                                                                    .opacity(0.0)
                                                                    .group_hover(
                                                                        "row-password",
                                                                        |s| s.opacity(1.0),
                                                                    )
                                                                    .child(left_fade_cap(
                                                                        "pw-fade",
                                                                        "row-password",
                                                                        row_hover_surface,
                                                                        row_active_surface,
                                                                        20.0,
                                                                    ))
                                                                    .child(
                                                                        div()
                                                                            .id("pw-ov")
                                                                            .flex()
                                                                            .items_center()
                                                                            .h_full()
                                                                            .gap_2()
                                                                            .pl_1()
                                                                            .pr_1p5()
                                                                            .bg(row_hover_surface)
                                                                            .group_active(
                                                                                "row-password",
                                                                                move |s| {
                                                                                    s.bg(
                                                                                        row_active_surface,
                                                                                    )
                                                                                },
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .text_sm()
                                                                                    .font_semibold()
                                                                                    .text_color(
                                                                                        copy_fg,
                                                                                    )
                                                                                    .child("Copy"),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .w(px(1.0))
                                                                                    .h(px(22.0))
                                                                                    .bg(hover_divider_color),
                                                                            )
                                                                            .child(
                                                                                div()
                                                                                    .flex()
                                                                                    .items_center()
                                                                                    .on_mouse_down(
                                                                                        MouseButton::Left,
                                                                                        |_, _, cx| {
                                                                                            cx.stop_propagation();
                                                                                        },
                                                                                    )
                                                                                    .child(
                                                                                        Button::new(
                                                                                            "toggle-pw-reveal",
                                                                                        )
                                                                                        .ghost()
                                                                                        .w(px(34.0))
                                                                                        .h(px(34.0))
                                                                                        .tooltip(
                                                                                            "Show",
                                                                                        )
                                                                                        .icon(
                                                                                            Icon::new(
                                                                                                IconName::Eye,
                                                                                            )
                                                                                            .size(px(
                                                                                                18.0,
                                                                                            )),
                                                                                        )
                                                                                        .on_click(
                                                                                            cx.listener(
                                                                                                |this,
                                                                                                 _,
                                                                                                 _,
                                                                                                 cx| {
                                                                                                    this.note_activity();
                                                                                                    this.reveal_password = true;
                                                                                                    cx.notify();
                                                                                                },
                                                                                            ),
                                                                                        ),
                                                                                    ),
                                                                            ),
                                                                    ),
                                                            )
                                                        }),
                                                )
                                            })
                                            // One-Time Password (TOTP)
                                            .when_some(entry.totp.clone(), |card, totp| {
                                                let code = totp.code.clone();
                                                let frac = if totp.period_secs > 0 {
                                                    (totp.remaining_secs as f32
                                                        / totp.period_secs as f32)
                                                        .clamp(0.0, 1.0)
                                                } else {
                                                    0.0
                                                };
                                                let urgent = totp.remaining_secs <= 5;
                                                let accent = if urgent {
                                                    hsla(0.04, 0.85, 0.56, 1.0)
                                                } else {
                                                    theme.primary
                                                };

                                                card.child(
                                                    div()
                                                        .relative()
                                                        .group("row-totp")
                                                        .w_full()
                                                        .hover(move |s| s.bg(row_hover_bg))
                                                        .child(
                                                            div()
                                                                .id("row-copy-totp")
                                                                .w_full()
                                                                .px_4()
                                                                .py_2p5()
                                                                .cursor_pointer()
                                                                .active(move |s| {
                                                                    s.bg(row_active_bg)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.record_entry_usage(
                                                                            entry_id, cx,
                                                                        );
                                                                        this.copy_secret(
                                                                            "TOTP code",
                                                                            code.clone(),
                                                                            true,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .gap_0p5()
                                                                        .w_full()
                                                                        .min_w_0()
                                                                        .child(
                                                                            div()
                                                                                .text_xs()
                                                                                .text_color(
                                                                                    label_color,
                                                                                )
                                                                                .child(
                                                                                    "One-Time Password",
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_size(px(19.0))
                                                                                .line_height(px(
                                                                                    24.0,
                                                                                ))
                                                                                .font_features(
                                                                                    tabular_features
                                                                                        .clone(),
                                                                                )
                                                                                .text_color(
                                                                                    theme.foreground,
                                                                                )
                                                                                .child(
                                                                                    SharedString::from(
                                                                                        totp.formatted,
                                                                                    ),
                                                                                ),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .right_0()
                                                                .top_0()
                                                                .bottom_0()
                                                                .flex()
                                                                .items_stretch()
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .items_stretch()
                                                                        .h_full()
                                                                        .opacity(0.0)
                                                                        .group_hover(
                                                                            "row-totp",
                                                                            |s| s.opacity(1.0),
                                                                        )
                                                                        .child(left_fade_cap(
                                                                            "totp-fade",
                                                                            "row-totp",
                                                                            row_hover_surface,
                                                                            row_active_surface,
                                                                            16.0,
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .id("totp-ov")
                                                                                .flex()
                                                                                .items_center()
                                                                                .h_full()
                                                                                .pl_1()
                                                                                .pr_3()
                                                                                .bg(row_hover_surface)
                                                                                .group_active(
                                                                                    "row-totp",
                                                                                    move |s| {
                                                                                        s.bg(
                                                                                            row_active_surface,
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .text_sm()
                                                                                .font_semibold()
                                                                                .text_color(copy_fg)
                                                                                .child("Copy"),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .flex()
                                                                        .flex_col()
                                                                        .justify_center()
                                                                        .items_end()
                                                                        .pr_4()
                                                                        .gap_1()
                                                                        .child(
                                                                            div()
                                                                                .text_xs()
                                                                                .font_features(
                                                                                    tabular_features
                                                                                        .clone(),
                                                                                )
                                                                                .text_color(
                                                                                    if urgent {
                                                                                        accent
                                                                                    } else {
                                                                                        theme
                                                                                            .muted_foreground
                                                                                    },
                                                                                )
                                                                                .child(
                                                                                    SharedString::from(
                                                                                        format!(
                                                                                            "{}s",
                                                                                            totp.remaining_secs
                                                                                        ),
                                                                                    ),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .w(px(36.0))
                                                                                .h(px(3.0))
                                                                                .rounded_full()
                                                                                .bg(theme.border)
                                                                                .overflow_hidden()
                                                                                .child(
                                                                                    div()
                                                                                        .h_full()
                                                                                        .w(relative(
                                                                                            frac,
                                                                                        ))
                                                                                        .bg(accent),
                                                                                ),
                                                                        ),
                                                                ),
                                                        ),
                                                )
                                            }),
                                    )
                                })
                                // Single-line Custom Fields Card (credit cards, finance, identity, etc.)
                                .when(has_single_custom_fields, |el| {
                                    el.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .w_full()
                                            .rounded_xl()
                                            .border_1()
                                            .border_color(theme.border)
                                            .bg(theme.background)
                                            .overflow_hidden()
                                            .children(custom_rows),
                                    )
                                })
                                // Website (flat open section: primary click = Open with "Open" hover label,
                                // secondary sibling icon button = Copy URL)
                                .when(has_url, |el| {
                                    let url_open = entry.url.clone();
                                    let url_copy = entry.url.clone();
                                    let (scheme, host_rest) = split_url_scheme(&entry.url);
                                    let scheme = scheme.to_string();
                                    let host_rest = host_rest.to_string();

                                    el.child(
                                        div()
                                            .relative()
                                            .group("row-website")
                                            .w_full()
                                            .rounded_lg()
                                            .overflow_hidden()
                                            .hover(move |s| s.bg(row_hover_bg))
                                            .child(
                                                div()
                                                    .id("open-url")
                                                    .w_full()
                                                    .px_4()
                                                    .py_2()
                                                    .cursor_pointer()
                                                    .active(move |s| s.bg(row_active_bg))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.note_activity();
                                                            this.record_entry_usage(entry_id, cx);
                                                            let target = if url_open
                                                                .starts_with("http://")
                                                                || url_open.starts_with("https://")
                                                            {
                                                                url_open.clone()
                                                            } else {
                                                                format!("https://{url_open}")
                                                            };
                                                            cx.open_url(&target);
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .gap_0p5()
                                                            .w_full()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(label_color)
                                                                    .child("Website"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_baseline()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .text_size(px(14.0))
                                                                    .line_height(px(20.0))
                                                                    .overflow_hidden()
                                                                    .whitespace_nowrap()
                                                                    .when(!scheme.is_empty(), |u| {
                                                                        u.child(
                                                                            div()
                                                                                .flex_shrink_0()
                                                                                .text_color(
                                                                                    theme
                                                                                        .muted_foreground,
                                                                                )
                                                                                .child(
                                                                                    SharedString::from(
                                                                                        scheme,
                                                                                    ),
                                                                                ),
                                                                        )
                                                                    })
                                                                    .child(
                                                                        div()
                                                                            .min_w_0()
                                                                            .overflow_hidden()
                                                                            .whitespace_nowrap()
                                                                            .text_ellipsis()
                                                                            .text_color(theme.link)
                                                                            .group_hover(
                                                                                "row-website",
                                                                                |s| s.underline(),
                                                                            )
                                                                            .child(
                                                                                SharedString::from(
                                                                                    host_rest,
                                                                                ),
                                                                            ),
                                                                    ),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .right_0()
                                                    .top_0()
                                                    .bottom_0()
                                                    .flex()
                                                    .items_stretch()
                                                    .opacity(0.0)
                                                    .group_hover("row-website", |s| s.opacity(1.0))
                                                    .child(left_fade_cap(
                                                        "website-fade",
                                                        "row-website",
                                                        row_hover_surface,
                                                        row_active_surface,
                                                        20.0,
                                                    ))
                                                    .child(
                                                        div()
                                                            .id("website-ov")
                                                            .flex()
                                                            .items_center()
                                                            .h_full()
                                                            .gap_2()
                                                            .pl_1()
                                                            .pr_1p5()
                                                            .bg(row_hover_surface)
                                                            .group_active("row-website", move |s| {
                                                                s.bg(row_active_surface)
                                                            })
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_semibold()
                                                                    .text_color(copy_fg)
                                                                    .child("Open"),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w(px(1.0))
                                                                    .h(px(22.0))
                                                                    .bg(hover_divider_color),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .on_mouse_down(
                                                                        MouseButton::Left,
                                                                        |_, _, cx| {
                                                                            cx.stop_propagation();
                                                                        },
                                                                    )
                                                                    .child(
                                                                        Button::new("copy-url")
                                                                            .ghost()
                                                                            .w(px(34.0))
                                                                            .h(px(34.0))
                                                                            .tooltip("Copy URL")
                                                                            .icon(
                                                                                Icon::new(
                                                                                    IconName::Copy,
                                                                                )
                                                                                .size(px(17.0)),
                                                                            )
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      _,
                                                                                      cx| {
                                                                                    this.record_entry_usage(
                                                                                        entry_id, cx,
                                                                                    );
                                                                                    this.copy_secret(
                                                                                        "website URL",
                                                                                        url_copy
                                                                                            .clone(),
                                                                                        false,
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            )),
                                                                    ),
                                                            ),
                                                    ),
                                            ),
                                    )
                                })
                                // Passkey (clean open flat section)
                                .when_some(entry.passkey.clone(), |el, pk| {
                                    let username = if pk.username.is_empty() {
                                        "Passkey".to_string()
                                    } else {
                                        pk.username.clone()
                                    };
                                    el.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .px_4()
                                            .py_1()
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_shrink_0()
                                                    .items_center()
                                                    .justify_center()
                                                    .w(px(30.0))
                                                    .h(px(30.0))
                                                    .rounded_lg()
                                                    .bg(hsla(0.475, 0.62, 0.45, 0.14))
                                                    .text_color(label_color)
                                                    .child(
                                                        Icon::new(IconName::FingerprintPattern)
                                                            .size_4(),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_0p5()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(label_color)
                                                            .child("Passkey"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(14.0))
                                                            .line_height(px(20.0))
                                                            .text_color(theme.foreground)
                                                            .truncate()
                                                            .child(SharedString::from(username)),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .truncate()
                                                            .child(SharedString::from(
                                                                pk.rp_id.clone(),
                                                            )),
                                                    ),
                                            ),
                                    )
                                })
                                // Multi-line custom fields (tinted selectable blocks)
                                .children(multiline_custom_cards)
                                // Notes (tinted bordered card signalling multi-line selectable user notes
                                // — works identically for Login trailing notes and standalone Secure Notes;
                                // Copy button floats over the top-right corner with a translucent backdrop)
                                .when(!entry.notes.is_empty(), |el| {
                                    let notes_copy = entry.notes.clone();
                                    el.child(
                                        div()
                                            .relative()
                                            .group("row-notes")
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .px_4()
                                            .py_3()
                                            .rounded_xl()
                                            .border_1()
                                            .border_color(theme.border)
                                            .bg(theme.secondary)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(label_color)
                                                    .child("Notes"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .line_height(px(21.0))
                                                    .text_color(theme.foreground)
                                                    .child(SelectableText::new(
                                                        notes_el_id,
                                                        SharedString::from(entry.notes.clone()),
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .top_1p5()
                                                    .right_2()
                                                    .h(px(30.0))
                                                    .flex()
                                                    .items_stretch()
                                                    .opacity(0.0)
                                                    .group_hover("row-notes", |s| s.opacity(1.0))
                                                    .child(left_fade_cap_static(note_surface, 18.0))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .h_full()
                                                            .bg(note_surface)
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                |_, _, cx| {
                                                                    cx.stop_propagation();
                                                                },
                                                            )
                                                            .child(
                                                                Button::new("copy-notes")
                                                                    .ghost()
                                                                    .w(px(30.0))
                                                                    .h(px(30.0))
                                                                    .tooltip("Copy notes")
                                                                    .icon(
                                                                        Icon::new(IconName::Copy)
                                                                            .size(px(16.0)),
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.record_entry_usage(
                                                                                entry_id, cx,
                                                                            );
                                                                            this.copy_secret(
                                                                                "notes",
                                                                                notes_copy.clone(),
                                                                                false,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                            ),
                                                    ),
                                            ),
                                    )
                                })
                                // Attachments (KDBX4 binaries: click to preview image/text in-memory
                                // or save binary files; hover overlay exposes Preview + Save As)
                                .when(!entry.attachments.is_empty(), |el| {
                                    let att_count = entry.attachments.len();
                                    let att_rows: Vec<_> = entry
                                        .attachments
                                        .iter()
                                        .enumerate()
                                        .map(|(idx, att)| {
                                            let is_last = idx + 1 == att_count;
                                            let att_name = att.name.clone();
                                            let att_name_primary = att.name.clone();
                                            let att_name_save = att.name.clone();
                                            let previewable =
                                                is_previewable_attachment(&att.name, att.size);
                                            let file_icon = match classify_attachment(&att.name) {
                                                AttachmentKind::Image => IconName::Image,
                                                AttachmentKind::Text => IconName::FileText,
                                                AttachmentKind::Binary => IconName::File,
                                            };
                                            let size_label = format_file_size(att.size);
                                            let row_group =
                                                SharedString::from(format!("att-row-{idx}"));

                                            div()
                                                .relative()
                                                .group(row_group.clone())
                                                .w_full()
                                                .when(!is_last, |r| {
                                                    r.border_b_1().border_color(theme.border)
                                                })
                                                .hover(move |s| s.bg(row_hover_bg))
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!(
                                                            "att-open-{idx}"
                                                        )))
                                                        .flex()
                                                        .items_center()
                                                        .gap_3()
                                                        .w_full()
                                                        .px_4()
                                                        .py_2p5()
                                                        .cursor_pointer()
                                                        .active(move |s| s.bg(row_active_bg))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if previewable {
                                                                    this.open_attachment_preview(
                                                                        entry_id,
                                                                        att_name_primary.clone(),
                                                                        cx,
                                                                    );
                                                                } else {
                                                                    this.save_attachment_as(
                                                                        entry_id,
                                                                        att_name_primary.clone(),
                                                                        cx,
                                                                    );
                                                                }
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .flex()
                                                                .flex_shrink_0()
                                                                .items_center()
                                                                .justify_center()
                                                                .w(px(30.0))
                                                                .h(px(30.0))
                                                                .rounded_lg()
                                                                .bg(hsla(
                                                                    0.475,
                                                                    0.62,
                                                                    0.45,
                                                                    if is_dark { 0.16 } else { 0.11 },
                                                                ))
                                                                .text_color(label_color)
                                                                .child(
                                                                    Icon::new(file_icon).size_4(),
                                                                ),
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
                                                                        .text_size(px(14.0))
                                                                        .line_height(px(20.0))
                                                                        .font_medium()
                                                                        .text_color(
                                                                            theme.foreground,
                                                                        )
                                                                        .overflow_hidden()
                                                                        .whitespace_nowrap()
                                                                        .text_ellipsis()
                                                                        .child(SharedString::from(
                                                                            att_name,
                                                                        )),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_xs()
                                                                        .font_features(
                                                                            tabular_features.clone(),
                                                                        )
                                                                        .text_color(
                                                                            theme.muted_foreground,
                                                                        )
                                                                        .child(SharedString::from(
                                                                            size_label,
                                                                        )),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .absolute()
                                                        .right_0()
                                                        .top_0()
                                                        .bottom_0()
                                                        .flex()
                                                        .items_stretch()
                                                        .opacity(0.0)
                                                        .group_hover(row_group.clone(), |s| {
                                                            s.opacity(1.0)
                                                        })
                                                        .child(left_fade_cap(
                                                            SharedString::from(format!(
                                                                "att-fade-{idx}"
                                                            )),
                                                            row_group.clone(),
                                                            row_hover_surface,
                                                            row_active_surface,
                                                            20.0,
                                                        ))
                                                        .when(previewable, |ov| {
                                                            ov.child(
                                                                div()
                                                                    .id(SharedString::from(format!(
                                                                        "att-ov-{idx}"
                                                                    )))
                                                                    .flex()
                                                                    .items_center()
                                                                    .h_full()
                                                                    .gap_2()
                                                                    .pl_1()
                                                                    .pr_1p5()
                                                                    .bg(row_hover_surface)
                                                                    .group_active(
                                                                        row_group.clone(),
                                                                        move |s| {
                                                                            s.bg(row_active_surface)
                                                                        },
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_sm()
                                                                            .font_semibold()
                                                                            .text_color(copy_fg)
                                                                            .child("Preview"),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .w(px(1.0))
                                                                            .h(px(22.0))
                                                                            .bg(hover_divider_color),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .flex()
                                                                            .items_center()
                                                                            .on_mouse_down(
                                                                                MouseButton::Left,
                                                                                |_, _, cx| {
                                                                                    cx.stop_propagation();
                                                                                },
                                                                            )
                                                                            .child(
                                                                                Button::new(
                                                                                    SharedString::from(
                                                                                        format!(
                                                                                            "att-save-{idx}"
                                                                                        ),
                                                                                    ),
                                                                                )
                                                                                .ghost()
                                                                                .w(px(34.0))
                                                                                .h(px(34.0))
                                                                                .tooltip("Save As…")
                                                                                .icon(
                                                                                    Icon::new(
                                                                                        IconName::Download,
                                                                                    )
                                                                                    .size(px(17.0)),
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              _,
                                                                                              cx| {
                                                                                            this.save_attachment_as(
                                                                                                entry_id,
                                                                                                att_name_save.clone(),
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    ),
                                                                                ),
                                                                            ),
                                                                    ),
                                                            )
                                                        })
                                                        .when(!previewable, |ov| {
                                                            ov.child(
                                                                div()
                                                                    .id(SharedString::from(format!(
                                                                        "att-ov-{idx}"
                                                                    )))
                                                                    .flex()
                                                                    .items_center()
                                                                    .h_full()
                                                                    .gap_1p5()
                                                                    .pl_1()
                                                                    .pr_4()
                                                                    .bg(row_hover_surface)
                                                                    .group_active(
                                                                        row_group.clone(),
                                                                        move |s| {
                                                                            s.bg(row_active_surface)
                                                                        },
                                                                    )
                                                                    .text_sm()
                                                                    .font_semibold()
                                                                    .text_color(copy_fg)
                                                                    .child(
                                                                        Icon::new(
                                                                            IconName::Download,
                                                                        )
                                                                        .size(px(15.0))
                                                                        .text_color(copy_fg),
                                                                    )
                                                                    .child("Save"),
                                                            )
                                                        }),
                                                )
                                        })
                                        .collect();

                                    el.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .w_full()
                                            .child(
                                                div()
                                                    .px_4()
                                                    .text_xs()
                                                    .text_color(label_color)
                                                    .child("Attachments"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .w_full()
                                                    .rounded_xl()
                                                    .border_1()
                                                    .border_color(theme.border)
                                                    .bg(theme.background)
                                                    .overflow_hidden()
                                                    .children(att_rows),
                                            ),
                                    )
                                })
                                // Tags (flat open section with soft borderless chips like 1Password)
                                .when(!entry.tags.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap_1p5()
                                            .px_4()
                                            .py_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(label_color)
                                                    .child("Tags"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_wrap()
                                                    .gap_1p5()
                                                    .children(entry.tags.iter().enumerate().map(
                                                        |(idx, tag)| {
                                                            let tag_filter = tag.clone();
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "detail-tag-{idx}"
                                                                )))
                                                                .px_2p5()
                                                                .py_0p5()
                                                                .rounded_full()
                                                                .bg(tag_chip_bg)
                                                                .cursor_pointer()
                                                                .hover(move |s| {
                                                                    s.bg(tag_chip_hover_bg)
                                                                })
                                                                .active(move |s| {
                                                                    s.bg(tag_chip_active_bg)
                                                                })
                                                                .text_xs()
                                                                .text_color(theme.foreground)
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.set_filter(
                                                                            SidebarFilter::Tag(
                                                                                tag_filter.clone(),
                                                                            ),
                                                                            window,
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(SharedString::from(
                                                                    tag.clone(),
                                                                ))
                                                        },
                                                    )),
                                            ),
                                    )
                                })
                                // 1Password-style collapsible timestamp timeline
                                .when(
                                    entry.last_modified.is_some() || entry.created.is_some(),
                                    |el| {
                                        let expanded = self.timestamps_expanded;
                                        let muted = theme.muted_foreground;
                                        let line_color = theme.border;
                                        let hover_bg = theme.list_hover;

                                        let (summary_text, show_created_child) =
                                            match (entry.last_modified, entry.created) {
                                                (Some(lm), created) => (
                                                    format!("Last edited {}", format_local_ts(lm)),
                                                    created,
                                                ),
                                                (None, Some(cr)) => (
                                                    format!("Created {}", format_local_ts(cr)),
                                                    None,
                                                ),
                                                (None, None) => unreachable!(),
                                            };

                                        let history = &entry.history_timestamps;
                                        let visible_history: Vec<NaiveDateTime> =
                                            history.iter().take(5).copied().collect();
                                        let hidden_history_count =
                                            history.len().saturating_sub(visible_history.len());
                                        let has_children = show_created_child.is_some()
                                            || !visible_history.is_empty();

                                        let connector = |h_px: f32| {
                                            div()
                                                .ml(px(2.0))
                                                .my_1()
                                                .w(px(1.0))
                                                .h(px(h_px))
                                                .bg(line_color)
                                        };

                                        el.child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .pt_1()
                                                .child(
                                                    div()
                                                        .id("toggle-timestamps")
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .pl_0p5()
                                                        .pr_2()
                                                        .py_1()
                                                        .rounded_md()
                                                        .text_xs()
                                                        .font_features(tabular_features.clone())
                                                        .text_color(muted)
                                                        .when(has_children, |btn| {
                                                            btn.cursor_pointer()
                                                                .hover(move |s| s.bg(hover_bg))
                                                                .active(move |s| {
                                                                    s.bg(row_active_bg)
                                                                })
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.note_activity();
                                                                        this.timestamps_expanded =
                                                                            !this
                                                                                .timestamps_expanded;
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                        })
                                                        .when(has_children, |btn| {
                                                            btn.child(
                                                                Icon::new(if expanded {
                                                                    IconName::ChevronDown
                                                                } else {
                                                                    IconName::ChevronRight
                                                                })
                                                                .size(px(12.0)),
                                                            )
                                                        })
                                                        .child(SharedString::from(summary_text)),
                                                )
                                                .when(expanded && has_children, |col| {
                                                    col.child(
                                                        div()
                                                            .flex()
                                                            .flex_col()
                                                            .pl(px(20.0))
                                                            .text_xs()
                                                            .font_features(tabular_features.clone())
                                                            .text_color(muted)
                                                            .children(
                                                                visible_history.into_iter().map(
                                                                    |ts| {
                                                                        div()
                                                                            .flex()
                                                                            .flex_col()
                                                                            .child(connector(14.0))
                                                                            .child(
                                                                                SharedString::from(
                                                                                    format!(
                                                                                        "Edited {}",
                                                                                        format_local_ts(
                                                                                            ts
                                                                                        )
                                                                                    ),
                                                                                ),
                                                                            )
                                                                    },
                                                                ),
                                                            )
                                                            .when(
                                                                hidden_history_count > 0,
                                                                |col| {
                                                                    let label = if hidden_history_count
                                                                        == 1
                                                                    {
                                                                        "+ 1 earlier edit"
                                                                            .to_string()
                                                                    } else {
                                                                        format!(
                                                                            "+ {hidden_history_count} earlier edits"
                                                                        )
                                                                    };
                                                                    col.child(connector(10.0))
                                                                        .child(SharedString::from(
                                                                            label,
                                                                        ))
                                                                },
                                                            )
                                                            .when_some(
                                                                show_created_child,
                                                                |col, ts| {
                                                                    col.child(connector(18.0))
                                                                        .child(SharedString::from(
                                                                            format!(
                                                                                "Created {}",
                                                                                format_local_ts(ts)
                                                                            ),
                                                                        ))
                                                                },
                                                            ),
                                                    )
                                                }),
                                        )
                                    },
                                ),
                        )
                        // Subtle smooth transition whenever the selected item changes
                        .with_animation(
                            SharedString::from(format!("detail-enter-{entry_id}")),
                            Animation::new(Duration::from_millis(140)).with_easing(ease_out_cubic),
                            |el, delta| el.opacity(delta).top(px(6.0 * (1.0 - delta))),
                        ),
                ),
        )
    }

    fn menu_item<F>(
        &self,
        id: &str,
        icon: IconName,
        label: &str,
        shortcut: Option<&str>,
        on_click: F,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<F>
    where
        F: Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let hover = cx.theme().list_hover;

        div()
            .id(SharedString::from(id.to_string()))
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .px_2p5()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show_menu = false;
                on_click(this, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .text_sm()
                    .text_color(fg)
                    .child(Icon::new(icon).size_4().text_color(muted))
                    .child(SharedString::from(label.to_string())),
            )
            .when_some(shortcut, |el, sc| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(SharedString::from(sc.to_string())),
                )
            })
    }

    fn render_app_menu(&self, progress: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let border = theme.border;
        let popover = theme.popover;
        let sync_label = if self.syncing {
            "Syncing..."
        } else if self.sync_profile.is_some() {
            "Sync Now"
        } else {
            "Set Up Sync..."
        };
        let sync_icon = if self.syncing {
            IconName::LoaderCircle
        } else if self.sync_error.is_some() {
            IconName::CloudOff
        } else if self.sync_profile.is_some() {
            IconName::CloudCheck
        } else {
            IconName::Cloud
        };

        let m_new = self.menu_item(
            "menu-new-item",
            IconName::Plus,
            "New Item",
            Some("Ctrl+N"),
            |this, window, cx| this.open_new_editor(window, cx),
            cx,
        );
        let m_gen = self.menu_item(
            "menu-generator",
            IconName::Sparkles,
            "Password Generator",
            Some("Ctrl+G"),
            |this, _, cx| {
                this.note_activity();
                this.show_generator = true;
                cx.notify();
            },
            cx,
        );
        let m_sync = self.menu_item(
            "menu-sync",
            sync_icon,
            sync_label,
            Some("Ctrl+Shift+S"),
            |this, _, cx| this.trigger_sync(cx),
            cx,
        );
        let m_settings = self.menu_item(
            "menu-settings",
            IconName::Settings,
            "Settings...",
            Some("Ctrl+,"),
            |this, _, cx| {
                this.note_activity();
                cx.emit(WorkspaceEvent::OpenSettings(SettingsSection::General));
            },
            cx,
        );
        let m_theme = self.menu_item(
            "menu-theme",
            if is_dark { IconName::Sun } else { IconName::Moon },
            if is_dark {
                "Switch to Light Mode"
            } else {
                "Switch to Dark Mode"
            },
            None,
            |this, _, cx| {
                this.note_activity();
                cx.emit(WorkspaceEvent::ToggleTheme);
            },
            cx,
        );
        let m_lock = self.menu_item(
            "menu-lock",
            IconName::Lock,
            "Lock Vault",
            Some("Ctrl+L"),
            |_, _, cx| cx.emit(WorkspaceEvent::Lock),
            cx,
        );
        let m_quit = self.menu_item(
            "menu-quit",
            IconName::LogOut,
            "Quit KeePassZ",
            Some("Ctrl+Q"),
            |_, _, cx| cx.emit(WorkspaceEvent::Quit),
            cx,
        );

        let slide_y = -8.0 * (1.0 - progress);

        div()
            .id("app-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_menu = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(44.0 + slide_y))
                    .left(px(12.0))
                    .w(px(248.0))
                    .p_1p5()
                    .rounded_xl()
                    .bg(popover)
                    .border_1()
                    .border_color(border)
                    .shadow_xl()
                    .opacity(progress)
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(m_new)
                    .child(m_gen)
                    .child(m_sync)
                    .child(div().h(px(1.0)).my_1().bg(border))
                    .child(m_settings)
                    .child(m_theme)
                    .child(div().h(px(1.0)).my_1().bg(border))
                    .child(m_lock)
                    .child(m_quit),
            )
    }

    /// 1Password-style Sort popover menu anchored beneath the middle pane's sort button.
    fn render_sort_menu(&self, progress: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let popover = theme.popover;
        let hover = theme.list_hover;
        let fg = theme.foreground;
        let check_color = if theme.is_dark() {
            hsla(0.475, 0.72, 0.66, 1.0)
        } else {
            theme.primary
        };

        let sidebar_w = self.sidebar_width(cx);
        let list_w = self
            .inner_resizable
            .read(cx)
            .sizes()
            .first()
            .map(|p| f32::from(*p))
            .filter(|w| *w > 0.0)
            .unwrap_or(LIST_PANE_DEFAULT_WIDTH);

        let menu_w = 220.0_f32;
        // Right-align the popover with the floating sort button at the right edge of the middle pane.
        let left_x = (sidebar_w + list_w - menu_w - 10.0).max(sidebar_w + 8.0);
        let top_y = TOP_BAR_HEIGHT + 36.0;
        let slide_y = -6.0 * (1.0 - progress);

        let current_field = self.sort.field;
        let current_dir = self.sort.direction;

        let field_rows: Vec<_> = SortField::ALL
            .into_iter()
            .map(|field| {
                let active = field == current_field;
                div()
                    .id(SharedString::from(format!("sort-field-{}", field.label())))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(fg)
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_sort_field(field, cx);
                    }))
                    .child(SharedString::from(field.label()))
                    .when(active, |el| {
                        el.child(Icon::new(IconName::Check).size_4().text_color(check_color))
                    })
            })
            .collect();

        let dir_rows: Vec<_> = current_field
            .direction_choices()
            .into_iter()
            .map(|(dir, label)| {
                let active = dir == current_dir;
                div()
                    .id(SharedString::from(format!("sort-dir-{label}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(fg)
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_sort_direction(dir, cx);
                    }))
                    .child(SharedString::from(label))
                    .when(active, |el| {
                        el.child(Icon::new(IconName::Check).size_4().text_color(check_color))
                    })
            })
            .collect();

        div()
            .id("sort-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_sort_menu = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(top_y + slide_y))
                    .left(px(left_x))
                    .w(px(menu_w))
                    .p_1p5()
                    .rounded_xl()
                    .bg(popover)
                    .border_1()
                    .border_color(border)
                    .shadow_xl()
                    .opacity(progress)
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .children(field_rows)
                    .child(div().h(px(1.0)).my_1().bg(border))
                    .children(dir_rows),
            )
    }

    /// Item-level `⋯` More Actions popover (keeps destructive Move to Trash safely away from Edit).
    fn render_item_menu(&self, progress: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let popover = theme.popover;
        let hover = theme.list_hover;
        let danger_fg = hsla(0.0, 0.78, 0.56, 1.0);

        let Some(entry) = self
            .selected_id
            .and_then(|id| self.unlocked.vault.get_entry(id).ok())
        else {
            return div().into_any_element();
        };

        let entry_id = entry.id;
        let user = entry.username.clone();
        let pw = entry.password.expose_secret().to_string();
        let is_archived = entry.in_archive;
        let has_passkey = entry.passkey.is_some();
        let slide_y = -6.0 * (1.0 - progress);

        // Only show actions that are NOT already exposed directly outside the `⋯` menu:
        // - Normal entries have Edit & Favorite outside, so the menu holds Copy shortcuts,
        //   Remove Passkey, Archive, and Move to Trash.
        // - Archived entries have Unarchive outside, so the menu holds Edit, Copy shortcuts,
        //   Remove Passkey, and Move to Trash.
        let m_edit = is_archived.then(|| {
            self.menu_item(
                "imenu-edit",
                IconName::Pencil,
                "Edit Item",
                None,
                |this, window, cx| {
                    this.show_item_menu = false;
                    this.open_edit_selected(window, cx);
                },
                cx,
            )
        });
        let m_archive = (!is_archived).then(|| {
            self.menu_item(
                "imenu-archive",
                IconName::Archive,
                "Archive",
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    if this.unlocked.vault.archive_entry(entry_id).is_ok() {
                        this.persist_vault(Some("Moved to Archive".into()), cx);
                    }
                },
                cx,
            )
        });

        // The previous version (with the passkey) stays in the entry history.
        let m_remove_passkey = has_passkey.then(|| {
            self.menu_item(
                "imenu-remove-passkey",
                IconName::FingerprintPattern,
                "Remove Passkey",
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    if let Ok(true) = this.unlocked.vault.remove_passkey(entry_id) {
                        this.persist_vault(Some("Removed passkey".into()), cx);
                    }
                },
                cx,
            )
        });

        let m_copy_user = (!user.is_empty()).then(|| {
            let u = user.clone();
            self.menu_item(
                "imenu-copy-user",
                IconName::Copy,
                "Copy Username",
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    this.record_entry_usage(entry_id, cx);
                    this.copy_secret("username", u.clone(), false, cx);
                },
                cx,
            )
        });
        let m_copy_pw = (!pw.is_empty()).then(|| {
            let p = pw.clone();
            self.menu_item(
                "imenu-copy-pw",
                IconName::KeyRound,
                "Copy Password",
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    this.record_entry_usage(entry_id, cx);
                    this.copy_secret("password", p.clone(), true, cx);
                },
                cx,
            )
        });
        let has_top_items = m_edit.is_some() || m_copy_user.is_some() || m_copy_pw.is_some();

        div()
            .id("item-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_item_menu = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(TOP_BAR_HEIGHT + 64.0 + slide_y))
                    .right(px(28.0))
                    .w(px(216.0))
                    .p_1p5()
                    .rounded_xl()
                    .bg(popover)
                    .border_1()
                    .border_color(border)
                    .shadow_xl()
                    .opacity(progress)
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .when_some(m_edit, |el, item| el.child(item))
                    .when_some(m_copy_user, |el, item| el.child(item))
                    .when_some(m_copy_pw, |el, item| el.child(item))
                    .when(has_top_items, |el| {
                        el.child(div().h(px(1.0)).my_1().bg(border))
                    })
                    .when_some(m_remove_passkey, |el, item| el.child(item))
                    .when_some(m_archive, |el, item| el.child(item))
                    .child(
                        div()
                            .id("imenu-trash")
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .cursor_pointer()
                            .text_sm()
                            .text_color(danger_fg)
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.show_item_menu = false;
                                if this.unlocked.vault.move_to_trash(entry_id).is_ok() {
                                    this.persist_vault(Some("Moved to Trash".into()), cx);
                                }
                            }))
                            .child(Icon::new(IconName::Trash).size_4().text_color(danger_fg))
                            .child("Move to Trash"),
                    ),
            )
            .into_any_element()
    }

    fn render_icon_picker_modal(
        &self,
        progress: f32,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let modal_bg = theme.popover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let hover_bg = theme.list_hover;
        let primary = theme.primary;
        let query_lower = self.icon_picker_query.trim().to_lowercase();
        let selected_builtin = self.editor_selected_builtin_id().map(str::to_string);
        let has_manual = self.editor_has_manual_icon();

        let render_section = |heading: &'static str, kind: EntryIconKind| {
            let matching: Vec<_> = ENTRY_ICON_CATALOG
                .iter()
                .filter(|s| s.kind == kind && s.matches_query(&query_lower))
                .collect();
            if matching.is_empty() {
                return None;
            }
            let tiles: Vec<_> = matching
                .into_iter()
                .map(|spec| {
                    let id = spec.id;
                    let is_active = selected_builtin.as_deref() == Some(id);
                    div()
                        .id(SharedString::from(format!("pick-icon-{id}")))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1()
                        .w(px(74.0))
                        .py_2()
                        .px_1()
                        .rounded_lg()
                        .cursor_pointer()
                        .border_1()
                        .when(is_active, |el| {
                            el.bg(hsla(0.475, 0.65, 0.44, if is_dark { 0.20 } else { 0.12 }))
                                .border_color(primary)
                        })
                        .when(!is_active, |el| {
                            el.border_color(hsla(0.0, 0.0, 0.0, 0.0))
                                .hover(move |s| s.bg(hover_bg))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_builtin_entry_icon(id, cx);
                        }))
                        .child(render_builtin_entry_icon(spec, 42.0, scale_factor, is_dark, false))
                        .child(
                            div()
                                .w_full()
                                .text_center()
                                .text_size(px(10.5))
                                .text_color(if is_active { fg } else { muted })
                                .truncate()
                                .child(SharedString::from(spec.label)),
                        )
                })
                .collect();

            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(muted)
                            .child(heading),
                    )
                    .child(div().flex().flex_wrap().gap_1().children(tiles)),
            )
        };

        let services_section = render_section("Services", EntryIconKind::Service);
        let categories_section = render_section("Categories", EntryIconKind::Category);
        let empty = services_section.is_none() && categories_section.is_none();

        div()
            .id("icon-picker-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(hsla(0.0, 0.0, 0.0, 0.48 * progress))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_icon_picker = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("icon-picker-modal")
                    .relative()
                    .top(px(14.0 * (1.0 - progress)))
                    .opacity(progress)
                    .w_full()
                    .max_w(px(520.0))
                    .rounded_xl()
                    .bg(modal_bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .flex()
                    .flex_col()
                    // Modal header
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .px_5()
                            .pt_4()
                            .pb_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(fg)
                                    .child("Choose Entry Icon"),
                            )
                            .child(
                                Button::new("icon-picker-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_icon_picker = false;
                                        cx.notify();
                                    })),
                            ),
                    )
                    // Search bar
                    .child(
                        div().px_5().pb_3().child(
                            Input::new(&self.icon_picker_search)
                                .small()
                                .prefix(Icon::new(IconName::Search).size_4())
                                .cleanable(true),
                        ),
                    )
                    // Scrollable icon grid
                    .child(
                        div()
                            .id("icon-picker-scroll")
                            .flex()
                            .flex_col()
                            .gap_4()
                            .px_5()
                            .pb_4()
                            .h(px(360.0))
                            .overflow_y_scrollbar()
                            .when_some(services_section, |el, s| el.child(s))
                            .when_some(categories_section, |el, s| el.child(s))
                            .when(empty, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .h(px(160.0))
                                        .text_sm()
                                        .text_color(muted)
                                        .child("No matching icons"),
                                )
                            }),
                    )
                    // Footer actions
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_5()
                            .py_3()
                            .border_t_1()
                            .border_color(border)
                            .child(
                                Button::new("icon-picker-upload")
                                    .outline()
                                    .small()
                                    .icon(IconName::Image)
                                    .label("Upload Image…")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pick_local_entry_icon(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(has_manual, |el| {
                                        el.child(
                                            Button::new("icon-picker-reset")
                                                .ghost()
                                                .small()
                                                .icon(IconName::RotateCcw)
                                                .label("Reset to Auto")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.reset_entry_icon_to_auto(cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("icon-picker-done")
                                            .secondary()
                                            .small()
                                            .label("Close")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.show_icon_picker = false;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    fn render_attachment_preview_modal(
        &self,
        preview: &AttachmentPreview,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let modal_bg = theme.popover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let entry_id = preview.entry_id;
        let name = preview.name.clone();
        let name_save = preview.name.clone();
        let size_label = format_file_size(preview.size);

        let file_icon = match classify_attachment(&preview.name) {
            AttachmentKind::Image => IconName::Image,
            AttachmentKind::Text => IconName::FileText,
            AttachmentKind::Binary => IconName::File,
        };

        let copy_text = match &preview.content {
            AttachmentPreviewContent::Text(t) => Some(t.clone()),
            _ => None,
        };
        let dim_badge = match &preview.content {
            AttachmentPreviewContent::Image { width, height, .. } => {
                Some(format!("{width} × {height}"))
            }
            _ => None,
        };
        let meta_line = match dim_badge {
            Some(dims) => format!("{size_label} • {dims}"),
            None => size_label,
        };

        let body = match &preview.content {
            AttachmentPreviewContent::Image {
                image,
                width,
                height,
            } => {
                let w = (*width as f32).max(1.0);
                let h = (*height as f32).max(1.0);
                let max_w = 640.0_f32;
                let max_h = 460.0_f32;
                let scale = (max_w / w).min(max_h / h).min(1.0);
                let disp_w = (w * scale).max(64.0);
                let disp_h = (h * scale).max(64.0);
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w_full()
                    .min_h(px(180.0))
                    .p_4()
                    .rounded_lg()
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(border)
                    .child(
                        img(image.clone())
                            .w(px(disp_w))
                            .h(px(disp_h))
                            .rounded_md(),
                    )
                    .into_any_element()
            }
            AttachmentPreviewContent::Text(text) => {
                let sel_id = {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    entry_id.hash(&mut hasher);
                    name.hash(&mut hasher);
                    text.len().hash(&mut hasher);
                    SharedString::from(format!("att-preview-text-{:x}", hasher.finish()))
                };
                div()
                    .id("att-preview-text-scroll")
                    .w_full()
                    .max_h(px(440.0))
                    .overflow_y_scrollbar()
                    .p_4()
                    .rounded_lg()
                    .bg(theme.secondary)
                    .border_1()
                    .border_color(border)
                    .font_family(theme.mono_font_family.clone())
                    .font_weight(MONO_FONT_WEIGHT)
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(fg)
                    .child(SelectableText::new(sel_id, SharedString::from(text.clone())))
                    .into_any_element()
            }
            AttachmentPreviewContent::Error(err) => div()
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .min_h(px(160.0))
                .p_6()
                .rounded_lg()
                .bg(theme.secondary)
                .border_1()
                .border_color(border)
                .child(
                    div()
                        .w_full()
                        .text_center()
                        .text_sm()
                        .text_color(muted)
                        .child(SharedString::from(err.clone())),
                )
                .into_any_element(),
        };

        div()
            .id("att-preview-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .bg(hsla(0.0, 0.0, 0.0, 0.52))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.attachment_preview = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("att-preview-modal")
                    .w_full()
                    .max_w(px(700.0))
                    .rounded_xl()
                    .bg(modal_bg)
                    .border_1()
                    .border_color(border)
                    .shadow_xl()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_5()
                            .py_3p5()
                            .border_b_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        Icon::new(file_icon)
                                            .size_4()
                                            .flex_shrink_0()
                                            .text_color(muted),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .text_color(fg)
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .child(SharedString::from(name)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(muted)
                                                    .child(SharedString::from(meta_line)),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("att-preview-close")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.attachment_preview = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(div().p_5().child(body))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_5()
                            .py_3()
                            .border_t_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("att-preview-save")
                                            .outline()
                                            .small()
                                            .icon(IconName::Download)
                                            .label("Save As…")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.save_attachment_as(
                                                    entry_id,
                                                    name_save.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .when_some(copy_text, |el, txt| {
                                        el.child(
                                            Button::new("att-preview-copy")
                                                .outline()
                                                .small()
                                                .icon(IconName::Copy)
                                                .label("Copy Text")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.copy_secret(
                                                        "attachment text",
                                                        txt.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                Button::new("att-preview-done")
                                    .secondary()
                                    .small()
                                    .label("Close")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.attachment_preview = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }
}

fn decode_attachment_preview(kind: AttachmentKind, bytes: Vec<u8>) -> AttachmentPreviewContent {
    match kind {
        AttachmentKind::Image => {
            let img = match image::load_from_memory(&bytes) {
                Ok(img) => img,
                Err(e) => {
                    return AttachmentPreviewContent::Error(format!(
                        "Could not decode image preview: {e}"
                    ));
                }
            };
            let orig_w = img.width();
            let orig_h = img.height();
            let resized = if orig_w > 1280 || orig_h > 920 {
                img.resize(1280, 920, image::imageops::FilterType::Lanczos3)
            } else {
                img
            };
            let mut rgba = resized.to_rgba8();
            for px in rgba.pixels_mut() {
                px.0.swap(0, 2);
            }
            let render_img = Arc::new(RenderImage::new(vec![image::Frame::new(rgba)]));
            AttachmentPreviewContent::Image {
                image: render_img,
                width: orig_w,
                height: orig_h,
            }
        }
        AttachmentKind::Text => {
            if bytes.contains(&0) {
                return AttachmentPreviewContent::Error(
                    "This file contains binary data and cannot be previewed as text.".into(),
                );
            }
            match String::from_utf8(bytes) {
                Ok(text) => AttachmentPreviewContent::Text(text),
                Err(e) => AttachmentPreviewContent::Text(
                    String::from_utf8_lossy(e.as_bytes()).into_owned(),
                ),
            }
        }
        AttachmentKind::Binary => AttachmentPreviewContent::Error(
            "Preview is not available for this file type. Use Save As… to export it.".into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::{AttachmentPreviewContent, decode_attachment_preview};
    use crate::ui_helpers::AttachmentKind;

    #[test]
    fn decodes_image_and_text_attachment_previews() {
        let png: Vec<u8> = vec![
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x10, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x91, 0x68, 0x36, 0x00, 0x00, 0x00, 0x45, 0x49, 0x44, 0x41, 0x54, 0x78,
            0xda, 0x63, 0x90, 0xe8, 0xaf, 0x43, 0x46, 0xff, 0x31, 0x00, 0x9a, 0x02, 0x06, 0x64,
            0x45, 0xb8, 0x34, 0x20, 0xb3, 0xa1, 0x1a, 0x90, 0x49, 0xac, 0x1a, 0xe0, 0x24, 0x59,
            0x36, 0x90, 0xe6, 0x07, 0xfc, 0x0e, 0xc0, 0xd4, 0xcf, 0x40, 0xd0, 0xd1, 0x04, 0x34,
            0x0c, 0x49, 0x1b, 0x08, 0x06, 0x2b, 0x16, 0x0d, 0xf8, 0x23, 0x0e, 0xbb, 0x06, 0x3c,
            0x8e, 0xa6, 0x86, 0x0d, 0x24, 0xf9, 0x01, 0x00, 0xb4, 0xa5, 0x7d, 0xe7, 0x43, 0xc5,
            0x0d, 0xf9, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        match decode_attachment_preview(AttachmentKind::Image, png) {
            AttachmentPreviewContent::Image { width, height, .. } => {
                assert_eq!((width, height), (16, 16));
            }
            _ => panic!("expected decoded 16x16 image preview"),
        }

        match decode_attachment_preview(AttachmentKind::Text, b"hello\nworld".to_vec()) {
            AttachmentPreviewContent::Text(s) => assert_eq!(s, "hello\nworld"),
            _ => panic!("expected text preview"),
        }

        assert!(matches!(
            decode_attachment_preview(AttachmentKind::Text, vec![0x61, 0x00, 0x62]),
            AttachmentPreviewContent::Error(_)
        ));
    }
}

fn left_fade_gradient(surface: Hsla) -> gpui_kit::Background {
    linear_gradient(
        90.0,
        linear_color_stop(with_alpha(surface, 0.0), 0.0),
        linear_color_stop(surface, 1.0),
    )
}

fn left_fade_cap(
    id: impl Into<gpui_kit::ElementId>,
    group: impl Into<SharedString>,
    hover_surface: Hsla,
    active_surface: Hsla,
    width_px: f32,
) -> impl IntoElement {
    div()
        .id(id.into())
        .w(px(width_px))
        .h_full()
        .flex_shrink_0()
        .bg(left_fade_gradient(hover_surface))
        .group_active(group, move |s| s.bg(left_fade_gradient(active_surface)))
}

fn left_fade_cap_static(surface: Hsla, width_px: f32) -> impl IntoElement {
    div()
        .w(px(width_px))
        .h_full()
        .flex_shrink_0()
        .bg(left_fade_gradient(surface))
}

fn format_local_ts(ts: NaiveDateTime) -> String {
    DateTime::<Utc>::from_naive_utc_and_offset(ts, Utc)
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

fn field_block(
    label: &str,
    input: impl IntoElement,
    cx: &Context<VaultWorkspace>,
) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_medium()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(label.to_string())),
        )
        .child(input)
}

impl Render for VaultWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let desired_placeholder = format!("Search in {}...", self.scope_label());
        if self.search_placeholder != desired_placeholder {
            self.search_placeholder = desired_placeholder.clone();
            self.search_input
                .update(cx, |s, cx| s.set_placeholder(desired_placeholder, window, cx));
        }

        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let scale_factor = window.scale_factor();

        // Smooth enter/exit Presence animations for Menus, Generator Modal, and Toast
        let menu_presence = Presence::new("app-menu-presence", self.show_menu)
            .transition(Transition::new(Duration::from_millis(140)).easing(Easing::EaseOut))
            .sample(window, cx);
        let sort_menu_presence = Presence::new("sort-menu-presence", self.show_sort_menu)
            .transition(Transition::new(Duration::from_millis(140)).easing(Easing::EaseOut))
            .sample(window, cx);
        let item_menu_presence = Presence::new("item-menu-presence", self.show_item_menu)
            .transition(Transition::new(Duration::from_millis(140)).easing(Easing::EaseOut))
            .sample(window, cx);
        let gen_presence = Presence::new("gen-modal-presence", self.show_generator)
            .transition(Transition::new(Duration::from_millis(160)).easing(Easing::EaseOut))
            .sample(window, cx);
        let icon_picker_presence = Presence::new("icon-picker-presence", self.show_icon_picker)
            .transition(Transition::new(Duration::from_millis(160)).easing(Easing::EaseOut))
            .sample(window, cx);
        let toast_presence = Presence::new("toast-presence", self.status_toast.is_some())
            .transition(Transition::new(Duration::from_millis(180)).easing(Easing::EaseOut))
            .sample(window, cx);

        div()
            .key_context("KeePassZWorkspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.note_activity();
                this.show_menu = false;
                this.show_sort_menu = false;
                this.search_input.update(cx, |s, cx| s.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &NewItem, window, cx| {
                this.open_new_editor(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleGenerator, _, cx| {
                this.note_activity();
                this.show_menu = false;
                this.show_sort_menu = false;
                this.show_generator = !this.show_generator;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.note_activity();
                this.show_menu = false;
                this.show_sort_menu = false;
                cx.emit(WorkspaceEvent::OpenSettings(SettingsSection::General));
            }))
            .on_action(cx.listener(|_, _: &LockVault, _, cx| {
                cx.emit(WorkspaceEvent::Lock);
            }))
            .on_action(cx.listener(|this, _: &SaveItem, window, cx| {
                if this.editor.is_some() {
                    this.save_editor(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SyncNow, _, cx| {
                this.trigger_sync(cx);
            }))
            .on_action(cx.listener(|this, _: &SelectPrev, _, cx| {
                this.select_delta(-1, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                this.select_delta(1, cx);
            }))
            .on_action(cx.listener(|this, _: &CancelEdit, _, cx| {
                if this.attachment_preview.is_some() {
                    this.attachment_preview = None;
                    cx.notify();
                } else if this.show_item_menu {
                    this.show_item_menu = false;
                    cx.notify();
                } else if this.show_sort_menu {
                    this.show_sort_menu = false;
                    cx.notify();
                } else if this.show_menu {
                    this.show_menu = false;
                    cx.notify();
                } else if this.show_icon_picker {
                    this.show_icon_picker = false;
                    cx.notify();
                } else if this.show_generator {
                    this.show_generator = false;
                    cx.notify();
                } else if this.editor.is_some() {
                    this.cancel_editor(cx);
                } else if this.adding_group {
                    this.adding_group = false;
                    cx.notify();
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .map(|el| {
                let radii = gpui_kit::component::window_corner_radii(window, cx);
                el.rounded_tl(radii.top_left)
                    .rounded_tr(radii.top_right)
                    .rounded_bl(radii.bottom_left)
                    .rounded_br(radii.bottom_right)
            })
            // Outer resizable split: Full-height Left Sidebar | Right Content Area (Unified Top Bar + Resizable List/Detail)
            .child(
                h_resizable("workspace-outer")
                    .with_state(&self.outer_resizable)
                    .child(
                        resizable_panel()
                            .size(px(SIDEBAR_DEFAULT_WIDTH))
                            .size_range(px(SIDEBAR_MIN_WIDTH)..px(SIDEBAR_MAX_WIDTH))
                            .fixed()
                            .child(self.render_sidebar(window, cx)),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(LIST_PANE_MIN_WIDTH + DETAIL_PANE_MIN_WIDTH)..Pixels::MAX)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .size_full()
                                    .min_w_0()
                                    // Placeholder for the top bar, which is overlaid at the
                                    // workspace root (below) so it tracks the *visible* width.
                                    .child(div().h(px(TOP_BAR_HEIGHT)).flex_shrink_0())
                                    .child(
                                        div().flex_1().min_h_0().min_w_0().child(
                                            h_resizable("workspace-inner")
                                                .with_state(&self.inner_resizable)
                                                .child(
                                                    resizable_panel()
                                                        .size(px(LIST_PANE_DEFAULT_WIDTH))
                                                        .size_range(px(LIST_PANE_MIN_WIDTH)..px(LIST_PANE_MAX_WIDTH))
                                                        .child(self.render_item_list(cx)),
                                                )
                                                .child(
                                                    resizable_panel()
                                                        .size_range(px(DETAIL_PANE_MIN_WIDTH)..Pixels::MAX)
                                                        .child(self.render_right_pane(scale_factor, cx)),
                                                ),
                                        ),
                                    ),
                            ),
                    ),
            )
            // Unified top bar over the list + detail panes. Those panes keep their minimum widths
            // and simply run off the right edge of a too-narrow window (like 1Password's detail
            // pane), so the bar is pinned to the workspace's visible edges instead of living inside
            // them: search shrinks first and `New Item` / the caption-controls reserve stay put.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(self.sidebar_width(cx)))
                    .right_0()
                    .child(self.render_content_top_bar(window, cx)),
            )
            // Animated vertical three-dot app popover menu
            .when(menu_presence.should_render(), |el| {
                el.child(self.render_app_menu(menu_presence.progress, cx))
            })
            // Animated 1Password-style sort popover menu
            .when(sort_menu_presence.should_render(), |el| {
                el.child(self.render_sort_menu(sort_menu_presence.progress, cx))
            })
            // Animated item-level `⋯` more actions menu
            .when(item_menu_presence.should_render(), |el| {
                el.child(self.render_item_menu(item_menu_presence.progress, cx))
            })
            // Animated centered Password Generator modal overlay
            .when(gen_presence.should_render(), |el| {
                let p = gen_presence.progress;
                el.child(
                    div()
                        .id("generator-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .bg(hsla(0.0, 0.0, 0.0, 0.48 * p))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_generator = false;
                                cx.notify();
                            }),
                        )
                        .child(
                            div()
                                .relative()
                                .top(px(14.0 * (1.0 - p)))
                                .opacity(p)
                                .w_full()
                                .max_w(px(420.0))
                                .occlude()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(self.generator.clone()),
                        ),
                )
            })
            // Animated centered Entry Icon Picker modal overlay
            .when(icon_picker_presence.should_render(), |el| {
                el.child(self.render_icon_picker_modal(
                    icon_picker_presence.progress,
                    scale_factor,
                    cx,
                ))
            })
            // In-memory Attachment Preview modal overlay
            .when_some(self.attachment_preview.as_ref(), |el, preview| {
                el.child(self.render_attachment_preview_modal(preview, cx))
            })
            // Animated bottom-right status toast
            .when(
                toast_presence.should_render() && !self.last_toast_text.is_empty(),
                |el| {
                    let p = toast_presence.progress;
                    let text = self
                        .status_toast
                        .clone()
                        .unwrap_or_else(|| self.last_toast_text.clone());
                    el.child(
                        div()
                            .absolute()
                            .bottom(px(16.0 - 10.0 * (1.0 - p)))
                            .right_4()
                            .opacity(p)
                            .px_3p5()
                            .py_2()
                            .rounded_lg()
                            .bg(fg)
                            .text_color(bg)
                            .text_xs()
                            .font_medium()
                            .shadow_md()
                            .child(SharedString::from(text)),
                    )
                },
            )
    }
}
