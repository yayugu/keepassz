use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, NaiveDateTime, Utc};
use gpui_kit::assets::IconName;
use gpui_kit::base::{
    Disableable as _, Easing, Presence, SelectableText, StyledExt as _, Transition,
};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, ThemeStyled as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    resizable::{ResizableState, h_resizable, resizable_panel},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context,
    Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, PathPromptOptions, Pixels,
    Render, RenderImage, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    StyleRefinement, Styled as _, StyledText, Subscription, TextRun, UniformListScrollHandle,
    WeakEntity, Window, actions, canvas, div, img, prelude::FluentBuilder as _, px, relative,
    uniform_list,
};
use keepassz_core::{
    AppConfig, CustomField, DetectedSyncFolder, DraftAttachment, EntryCategory, EntryDetail,
    EntryDraft, EntryIcon, EntryIconChoice, EntrySummary, EntryTemplate, IdentitySuggestion,
    ImportError, SaveReport, SidebarCollapsed, SidebarFilter, SidebarSnapshot, SortField,
    SyncBackendConfig, SyncProfile, SyncState, Vault, VaultError, build_backend,
    detect_synced_folder, estimate_strength, is_internal_tag, resolve_entry_icon_with_template,
    same_semantic_field, sync::sha256_hex, sync_vault, unique_attachment_name,
};
use secrecy::{ExposeSecret as _, SecretString};
use uuid::Uuid;

use crate::brand_icon::render_outline_padlock;
use crate::detail_row::{
    DetailActionRow, DetailNoteCard, DetailRowButton, DetailRowCard, DetailRowColors,
    detail_row_group,
};
use crate::entry_icon::{
    ENTRY_ICON_CATALOG, EntryIconKind, custom_render_image_from_kdbx_bytes, icon_device_px,
    normalize_local_image_to_png, rasterize_builtin_to_png, render_builtin_entry_icon,
    render_entry_icon, render_template_icon_tile,
};
use crate::generator::{GeneratorDrawer, GeneratorEvent};
use crate::i18n::{self, tr, ts};
use crate::settings_view::SettingsSection;
use crate::theme::{
    MONO_FONT_WEIGHT, detail_label_color, disambiguated_font_features, favorite_star_color,
    tabular_font_features,
};
use crate::ui_helpers::{
    AttachmentKind, FieldFontTier, MASKED_SECRET_BULLETS, POPOVER_CONTROL_INDENT,
    POPOVER_LABEL_WIDTH, attached_popover, bounds_tracker, classify_attachment,
    classify_custom_field_tier, format_card_number, format_file_size, grouped_card,
    grouped_divider, is_card_number_field, is_previewable_attachment, password_highlights,
    popover_label, popover_motion, popover_opens_above, popover_row, popover_surface,
    popover_switch_row, scroll_observer, split_url_scheme, strength_indicator, with_alpha,
};
use crate::unlock::UnlockedVault;
use crate::window_chrome::{self, TOP_BAR_HEIGHT};

mod browser_ops;
mod identity_suggest;

use identity_suggest::{IdentitySuggest, SuggestTarget};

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
        ExtendSelectPrev,
        ExtendSelectNext,
        SelectAllItems,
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
    SortChanged(SortField),
    SidebarCollapsedChanged(SidebarCollapsed),
    MasterPasswordChanged(Result<(), String>),
    ImportFinished(Result<String, String>),
    OpenEntry(Uuid),
}

pub(crate) fn format_import_error(err: &VaultError) -> String {
    match err {
        VaultError::Import(kind) => match kind {
            ImportError::EmptyFile => ts("settings.vault.import_err_empty"),
            ImportError::KeePassDatabase => ts("settings.vault.import_err_kdbx"),
            ImportError::EncryptedBitwarden => ts("settings.vault.import_err_bw_encrypted"),
            ImportError::BitwardenCsv => ts("settings.vault.import_err_bw_csv"),
            ImportError::OnePasswordCsv => ts("settings.vault.import_err_1p_csv"),
            ImportError::UnsupportedFormat => ts("settings.vault.import_err_unsupported"),
            ImportError::CorruptedFile => ts("settings.vault.import_err_corrupted"),
        },
        _ => ts("settings.vault.import_err_read_failed"),
    }
}

fn import_summary(report: &keepassz_core::ImportReport) -> String {
    let key = match (report.imported, report.duplicates) {
        (0, 0) => "settings.vault.import_empty",
        (0, _) => "settings.vault.import_all_duplicates",
        (_, 0) => "settings.vault.import_success",
        _ => "settings.vault.import_success_with_duplicates",
    };
    rust_i18n::t!(
        key,
        source = report.source.label(),
        count = report.imported,
        duplicates = report.duplicates
    )
    .into_owned()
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

const DISK_WATCH_INTERVAL: Duration = Duration::from_secs(5);
const DISK_WATCH_ACTIVATION_COOLDOWN: Duration = Duration::from_secs(2);

type DiskMeta = (Option<std::time::SystemTime>, u64);

fn read_disk_meta(path: &std::path::Path) -> Option<DiskMeta> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

enum ExternalDiskCheck {
    Unchanged(Option<DiskMeta>),
    Reloaded {
        vault: Vault,
        sha256: String,
        meta: Option<DiskMeta>,
    },
    DecryptFailed {
        sha256: String,
        meta: Option<DiskMeta>,
    },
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

// Detail-pane title hero (icon + title, with the icon-only header actions beside it).
const HERO_ICON: f32 = 48.0;
const HERO_GAP: f32 = 14.0;
const HERO_TITLE_SIZE: f32 = 19.5;
/// Narrowest title text kept beside the header actions before they wrap below it. Only a
/// near-minimum-width detail pane (< ~334px) gets there; above that a long title is clamped to two
/// lines and ellipsized instead (roughly one long word, e.g. "Workspace", still fits).
const HERO_TITLE_MIN_TEXT_W: f32 = 100.0;
/// Header action buttons: 32px ghost hit box around a 17px icon.
const HERO_ACTION_BOX: f32 = 32.0;
const HERO_ACTION_GLYPH: f32 = 17.0;
/// Space between the title line and the action icons when the actions wrap below it.
const HERO_ACTIONS_ROW_GAP: f32 = 8.0;

/// One-line rendered width of a detail hero title (UI font, semibold, `HERO_TITLE_SIZE`).
fn hero_title_width(title: &str, window: &Window) -> f32 {
    let text = SharedString::from(title.replace(['\r', '\n'], " "));
    let run = TextRun {
        len: text.len(),
        font: gpui_kit::Font {
            weight: gpui_kit::FontWeight::SEMIBOLD,
            ..crate::theme::ui_font()
        },
        color: gpui_kit::Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, px(HERO_TITLE_SIZE), &[run], None)
        .width
        .into()
}

const MAX_ATTACHMENT_BYTES: usize = 50 * 1024 * 1024;

/// Common custom field name suggestions offered inside the Field Options popover, paired with
/// their sensible default `protected` (sensitive) setting.
const CUSTOM_FIELD_SUGGESTIONS: &[(&str, bool)] = &[
    ("Email", false),
    ("Phone", false),
    ("PIN", true),
    ("CVV", true),
    ("Card Number", true),
    ("Expiration", false),
    ("Account Number", true),
    ("Recovery Code", true),
    ("License Key", true),
    ("Security Question", false),
    ("Security Answer", true),
];

struct CustomFieldRow {
    row_id: u64,
    name: String,
    value: Entity<InputState>,
    protected: bool,
    focused: bool,
    /// Window bounds of the row (popover side selection) and of its `⋯` trigger.
    row_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    opt_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _sub: Subscription,
}

struct EditorUrlRow {
    row_id: u64,
    input: Entity<InputState>,
    _sub: Subscription,
}

struct EditorFieldOptions {
    row_id: u64,
    original_name: String,
    name_input: Entity<InputState>,
    is_newly_added: bool,
    _sub: Subscription,
}

#[derive(Clone, Copy, Default)]
struct EditPopoverProgress {
    generator: Option<f32>,
    field_options: Option<f32>,
    url_help: Option<f32>,
}

/// Wider than the generator so the name suggestions wrap into two rows beside the label column.
const FIELD_OPTIONS_WIDTH: f32 = 448.0;
const URL_HELP_WIDTH: f32 = 356.0;
/// Upper-bound heights used only to pick the side a popover opens on, so the side doesn't flip
/// while its content grows or shrinks (generator mode switch, suggestion filtering).
const GENERATOR_POPOVER_MAX_HEIGHT: f32 = 360.0;
const FIELD_OPTIONS_MAX_HEIGHT: f32 = 240.0;
const URL_HELP_MAX_HEIGHT: f32 = 320.0;

#[derive(Clone, Debug)]
struct DraggedCustomField {
    row_id: u64,
    from_idx: usize,
    label: String,
}

impl Render for DraggedCustomField {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let bar_color = theme.muted_foreground;
        div()
            .px_3()
            .py_2()
            .max_w(px(240.0))
            .rounded_lg()
            .bg(theme.popover)
            .border_1()
            .border_color(theme.primary)
            .shadow_lg()
            .opacity(0.95)
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.5))
                    .flex_shrink_0()
                    .child(div().w(px(11.0)).h(px(1.5)).rounded_full().bg(bar_color))
                    .child(div().w(px(11.0)).h(px(1.5)).rounded_full().bg(bar_color))
                    .child(div().w(px(11.0)).h(px(1.5)).rounded_full().bg(bar_color)),
            )
            .child(
                div()
                    .text_sm()
                    .font_medium()
                    .text_color(theme.foreground)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(self.label.clone())),
            )
    }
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

#[derive(Clone, Debug, PartialEq, Eq)]
enum SidebarMenuTarget {
    Group {
        id: Uuid,
        name: String,
        count: usize,
    },
    Tag {
        name: String,
        count: usize,
    },
}

#[derive(Clone, Debug)]
struct SidebarContextMenu {
    target: SidebarMenuTarget,
    x: f32,
    y: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ItemMenuAction {
    Archive,
    Unarchive,
    RemoveSingleTag(String),
    RemoveTagSubmenu,
    MoveToTrash,
    Restore,
    DeletePermanently,
}

#[derive(Clone, Debug)]
struct ItemContextMenu {
    ids: Vec<Uuid>,
    x: f32,
    y: f32,
    in_trash: bool,
    in_archive: bool,
    common_tags: Vec<String>,
    selected_index: Option<usize>,
    submenu_open: bool,
    submenu_index: usize,
}

impl ItemContextMenu {
    fn actions(&self) -> Vec<ItemMenuAction> {
        let mut actions = Vec::with_capacity(4);
        if self.in_trash {
            actions.push(ItemMenuAction::Restore);
        } else if self.in_archive {
            actions.push(ItemMenuAction::Unarchive);
        } else {
            actions.push(ItemMenuAction::Archive);
        }
        if self.common_tags.len() == 1 {
            actions.push(ItemMenuAction::RemoveSingleTag(self.common_tags[0].clone()));
        } else if self.common_tags.len() > 1 {
            actions.push(ItemMenuAction::RemoveTagSubmenu);
        }
        if self.in_trash {
            actions.push(ItemMenuAction::DeletePermanently);
        } else {
            actions.push(ItemMenuAction::MoveToTrash);
        }
        actions
    }
}

fn common_tags_for_entries<'a>(tag_lists: impl IntoIterator<Item = &'a [String]>) -> Vec<String> {
    let mut iter = tag_lists.into_iter();
    let Some(first) = iter.next() else {
        return Vec::new();
    };
    let mut common: Vec<String> = Vec::new();
    for tag in first {
        if !common.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            common.push(tag.clone());
        }
    }
    for tags in iter {
        common.retain(|c| tags.iter().any(|t| t.eq_ignore_ascii_case(c)));
        if common.is_empty() {
            break;
        }
    }
    common.sort_by(|a, b| {
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(b))
    });
    common
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SidebarRenameTarget {
    Group(Uuid),
    Tag(String),
}

#[derive(Clone, Debug)]
struct PendingGroupDelete {
    id: Uuid,
    name: String,
    count: usize,
}

/// One entry-list row (icon, title, subtitle, favorite star). Rendered by both the virtualized
/// list and the drag preview, so a dragged row looks exactly like the row it was lifted from.
#[derive(Clone)]
struct EntryRow {
    title: SharedString,
    subtitle: SharedString,
    icon: EntryIcon,
    custom_image: Option<Arc<RenderImage>>,
    favorite: bool,
    selected: bool,
    compact: bool,
}

impl EntryRow {
    /// Outer list slot height, including the 4px gap (`pb_1`) below the row card.
    fn slot_height(compact: bool) -> Pixels {
        if compact { px(48.0) } else { px(60.0) }
    }

    fn avatar_size(compact: bool) -> f32 {
        if compact { 28.0 } else { 36.0 }
    }

    /// The row card itself (fills its parent; the caller adds id / hover / drag / click).
    fn render(&self, scale_factor: f32, cx: &App) -> gpui_kit::Div {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let selected = self.selected;
        let (title_fg, sub_fg) = if selected {
            (
                theme.primary_foreground,
                crate::palette::palette(is_dark).on_primary_muted,
            )
        } else {
            (theme.foreground, theme.muted_foreground)
        };
        div()
            .flex()
            .items_center()
            .size_full()
            .gap_2p5()
            .px_2p5()
            .rounded_lg()
            .when(selected, |el| el.bg(theme.primary))
            .child(render_entry_icon(
                &self.icon,
                &self.title,
                Self::avatar_size(self.compact),
                scale_factor,
                is_dark,
                selected,
                self.custom_image.clone(),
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
                            .min_w_0()
                            .text_sm()
                            .line_height(px(18.0))
                            .font_medium()
                            .text_color(title_fg)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(self.title.clone()),
                    )
                    .when(!self.subtitle.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .line_height(px(15.0))
                                .text_color(sub_fg)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(self.subtitle.clone()),
                        )
                    }),
            )
            .when(self.favorite, |el| {
                el.child(
                    Icon::new(IconName::StarFill)
                        .size(px(14.0))
                        .flex_shrink_0()
                        .text_color(favorite_star_color(is_dark, selected)),
                )
            })
    }
}

#[derive(Clone)]
struct DraggedEntry {
    ids: Vec<Uuid>,
    row: EntryRow,
    /// Width of the row card in the list at drag start, so the preview keeps the same size and
    /// stays under the cursor at the point where it was grabbed.
    width: Option<Pixels>,
}

impl Render for DraggedEntry {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let hover_bg = theme.list_hover;
        let count = self.ids.len();
        let card_w = self
            .width
            .unwrap_or_else(|| px(LIST_PANE_DEFAULT_WIDTH - 16.0));
        let card_h = EntryRow::slot_height(self.row.compact) - px(4.0);
        let badge_bg = if self.row.selected {
            theme.background
        } else {
            theme.primary
        };
        let badge_fg = if self.row.selected {
            theme.primary
        } else {
            theme.primary_foreground
        };

        let mut preview_row = self.row.clone();
        if count > 1 {
            preview_row.favorite = false;
        }

        div()
            .relative()
            .w(card_w)
            .h(card_h)
            .when(count > 1, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(4.0))
                        .left(px(4.0))
                        .size_full()
                        .rounded_lg()
                        .bg(theme.secondary)
                        .border_1()
                        .border_color(theme.border)
                        .shadow_md(),
                )
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .rounded_lg()
                    .bg(theme.background)
                    .shadow_lg()
                    .child(
                        preview_row
                            .render(window.scale_factor(), cx)
                            .when(!preview_row.selected, |el| el.bg(hover_bg))
                            .when(count > 1, |el| el.pr(px(38.0))),
                    )
                    .when(count > 1, |el| {
                        el.child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right(px(10.0))
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .min_w(px(22.0))
                                        .h(px(22.0))
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(badge_bg)
                                        .shadow_sm()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_semibold()
                                        .text_color(badge_fg)
                                        .child(SharedString::from(count.to_string())),
                                ),
                        )
                    }),
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SidebarDropTarget {
    All,
    Favorites,
    Group { id: Uuid, name: String },
    Tag(String),
    Archive,
    Trash,
}

fn category_icon(cat: EntryCategory) -> IconName {
    match cat {
        EntryCategory::Login => IconName::Globe,
        EntryCategory::CreditCard => IconName::CreditCard,
        EntryCategory::Note => IconName::StickyNote,
        EntryCategory::Password => IconName::KeyRound,
        EntryCategory::Wifi => IconName::Wifi,
        EntryCategory::BankAccount => IconName::Landmark,
        EntryCategory::License => IconName::Award,
        EntryCategory::Identity => IconName::IdCard,
        EntryCategory::Server => IconName::Server,
    }
}

fn template_icon(tpl: EntryTemplate) -> IconName {
    match tpl {
        EntryTemplate::Login => IconName::Globe,
        EntryTemplate::CreditCard => IconName::CreditCard,
        EntryTemplate::Note => IconName::StickyNote,
        EntryTemplate::Password => IconName::KeyRound,
        EntryTemplate::Wifi => IconName::Wifi,
        EntryTemplate::BankAccount => IconName::Landmark,
        EntryTemplate::License => IconName::Award,
        EntryTemplate::Identity => IconName::IdCard,
    }
}

struct EditorForm {
    editing_id: Option<Uuid>,
    template: EntryTemplate,
    favorite: bool,
    group_id: Option<Uuid>,
    title: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    totp: Entity<InputState>,
    urls: Vec<EditorUrlRow>,
    next_url_row_id: u64,
    tags: Vec<String>,
    tag_input: Entity<InputState>,
    notes: Entity<TextareaState>,
    custom_fields: Vec<CustomFieldRow>,
    next_custom_row_id: u64,
    field_options: Option<EditorFieldOptions>,
    attachments: Vec<EditorAttachment>,
    next_attachment_row_id: u64,
    original_explicit_builtin: Option<String>,
    original_custom_icon_id: Option<Uuid>,
    icon_choice: EntryIconChoice,
    show_username: bool,
    show_password: bool,
    show_url: bool,
    show_totp: bool,
    show_url_help: bool,
    show_group_menu: bool,
    show_template_menu: bool,
    show_add_field_menu: bool,
    show_inline_generator: bool,
    tag_input_focused: bool,
    /// Usernames and email addresses used across the vault, offered under the Username and
    /// email fields (collected once per editor session).
    identity_pool: Rc<Vec<IdentitySuggestion>>,
    identity_suggest: Option<IdentitySuggest>,
    /// The suggestion just filled in, so the change it causes doesn't reopen the dropdown.
    identity_accepted: Option<(SuggestTarget, String)>,
    /// Window bounds of the Username label + input column (dropdown side selection).
    username_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

// Keep scroll invalidations local to the list. The other panes can reuse their
// layout and paint until their own controls or the shared workspace change.
#[derive(Clone, Copy)]
enum Pane {
    Sidebar,
    Items,
    Detail,
}

struct WorkspacePane {
    workspace: WeakEntity<VaultWorkspace>,
    pane: Pane,
}

impl WorkspacePane {
    fn new(pane: Pane, cx: &mut Context<VaultWorkspace>) -> Entity<Self> {
        let workspace = cx.entity();
        cx.new(|cx| {
            if !matches!(pane, Pane::Items) {
                cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
            }
            Self {
                workspace: workspace.downgrade(),
                pane,
            }
        })
    }
}

impl Render for WorkspacePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.workspace.update(cx, |workspace, cx| match self.pane {
            Pane::Sidebar => workspace.render_sidebar(window, cx).into_any_element(),
            Pane::Items => workspace.render_item_list(cx).into_any_element(),
            Pane::Detail => workspace
                .render_right_pane(window.scale_factor(), window, cx)
                .into_any_element(),
        });
        div().flex().flex_col().size_full().children(content.ok())
    }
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
    sidebar_pane: Entity<WorkspacePane>,
    items_pane: Entity<WorkspacePane>,
    detail_pane: Entity<WorkspacePane>,
    list_scroll_handle: UniformListScrollHandle,
    list_hover_pause: Option<(Instant, gpui_kit::Task<()>)>,
    filter: SidebarFilter,
    sort: SortField,
    search_input: Entity<InputState>,
    query: String,
    selected_id: Option<Uuid>,
    selected_ids: HashSet<Uuid>,
    selection_anchor: Option<Uuid>,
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
    sort_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    edit_gen_btn_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    edit_url_help_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    edit_pw_row_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    edit_url_row_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// This frame's enter/exit progress of the Edit screen's row-attached popovers, sampled in
    /// `render` before the editor rows that host them are built (`None` = not rendered).
    edit_popover_progress: EditPopoverProgress,
    show_item_menu: bool,
    timestamps_expanded: bool,
    sidebar_collapsed: SidebarCollapsed,
    sidebar_menu: Option<SidebarContextMenu>,
    item_context_menu: Option<ItemContextMenu>,
    item_context_menu_focus: FocusHandle,
    renaming_sidebar: Option<SidebarRenameTarget>,
    rename_sidebar_input: Entity<InputState>,
    pending_group_delete: Option<PendingGroupDelete>,

    editor: Option<EditorForm>,
    show_new_item_picker: bool,
    new_item_picker_index: usize,
    new_item_picker_focus: FocusHandle,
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
    /// Rate limit for usage counted from browser requests (`get-logins` fires on every page load).
    browser_usage: browser_ops::BrowserUsageThrottle,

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
    /// Detected local cloud/P2P sync folder containing the vault file (if any).
    detected_sync_folder: Option<DetectedSyncFolder>,
    /// Last observed `(mtime, len)` of the local vault file for cheap external-change detection.
    disk_meta: Option<DiskMeta>,
    /// Background disk-reload task currently in flight.
    reloading_disk: bool,
    /// Last time we checked disk metadata for external changes.
    last_disk_check: Option<Instant>,
    /// SHA-256 of an external on-disk rewrite that failed to decrypt (prevents repeat toasts).
    failed_disk_sha256: Option<String>,
    status_toast: Option<String>,
    last_toast_text: String,
    toast_generation: u64,
    clipboard_generation: u64,
    /// The sensitive value last copied while clipboard clearing is on, until it is cleared.
    copied_secret: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for VaultWorkspace {}

impl Drop for VaultWorkspace {
    fn drop(&mut self) {
        // Persist any deferred usage_count / last_access updates locally on direct exit
        // (lock_vault already flushes asynchronously and clears `usage_dirty`).
        if self.usage_dirty {
            self.usage_dirty = false;
            let _ = self.unlocked.vault.save_file_merging(
                &self.unlocked.path,
                &self.unlocked.master_password,
                self.unlocked.keyfile.as_deref(),
                self.unlocked.disk_sha256.as_deref(),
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
        let initial_sidebar_collapsed = app_config.sidebar_collapsed;

        let cached_sidebar = unlocked.vault.sidebar_snapshot();
        let cached_items = unlocked
            .vault
            .list_entries(&SidebarFilter::All, "", initial_sort);
        let initial_selected = cached_items.first().map(|e| e.id);

        let outer_resizable = cx.new(|_| ResizableState::default());
        let inner_resizable = cx.new(|_| ResizableState::default());

        let initial_search_placeholder = ts("workspace.search.placeholder_all");
        let search_input = cx
            .new(|cx| InputState::new(window, cx).placeholder(initial_search_placeholder.clone()));
        let sub_search =
            cx.subscribe_in(&search_input, window, |this, state, ev, _, cx| match ev {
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

        let new_group_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("workspace.editor.new_group_placeholder"))
        });
        let sub_group = cx.subscribe_in(&new_group_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm_add_group(window, cx);
            }
        });

        let rename_sidebar_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("workspace.editor.new_name_placeholder"))
        });
        let sub_rename_sidebar =
            cx.subscribe_in(&rename_sidebar_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.confirm_sidebar_rename(window, cx);
                }
            });

        let icon_picker_search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("workspace.modal.icon_picker_search"))
        });
        let sub_icon_search =
            cx.subscribe_in(&icon_picker_search, window, |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.icon_picker_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            });

        let generator = cx.new(|cx| GeneratorDrawer::new(false, cx));
        let sub_gen = cx.subscribe_in(&generator, window, |this, _, ev, window, cx| match ev {
            GeneratorEvent::Close => {
                this.show_generator = false;
                if let Some(form) = &mut this.editor {
                    form.show_inline_generator = false;
                }
                cx.notify();
            }
            GeneratorEvent::Copy(pw) => {
                let label = ts("workspace.detail.label_generated_password");
                this.copy_secret(&label, pw.clone(), true, cx);
            }
            GeneratorEvent::UsePassword(pw) => {
                if let Some(form) = &mut this.editor {
                    form.show_password = true;
                    form.password
                        .update(cx, |s, cx| s.set_value(pw.clone(), window, cx));
                    form.show_inline_generator = false;
                    this.show_generator = false;
                    this.show_toast(ts("workspace.toast.applied_password"), cx);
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
                        this.maybe_check_external_disk_change(false, cx);
                        let has_totp = (this.selected_ids.len() == 1)
                            && this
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

        // Pull remote changes and check for external disk updates when returning to the window.
        let sub_activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.request_background_sync(ACTIVATION_SYNC_COOLDOWN, cx);
                this.maybe_check_external_disk_change(true, cx);
            }
        });

        let focus_handle = cx.focus_handle();
        let new_item_picker_focus = cx.focus_handle();
        let item_context_menu_focus = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let should_auto_sync = sync_profile.is_some();
        let detected_sync_folder = detect_synced_folder(&unlocked.path);
        let disk_meta = read_disk_meta(&unlocked.path);
        let initial_selected_ids: HashSet<Uuid> = initial_selected.into_iter().collect();
        let mut this = Self {
            unlocked,
            clipboard_clear_secs,
            auto_lock_minutes,
            compact_density,
            last_activity: Instant::now(),
            focus_handle,
            outer_resizable,
            inner_resizable,
            sidebar_pane: WorkspacePane::new(Pane::Sidebar, cx),
            items_pane: WorkspacePane::new(Pane::Items, cx),
            detail_pane: WorkspacePane::new(Pane::Detail, cx),
            list_scroll_handle: UniformListScrollHandle::new(),
            list_hover_pause: None,
            filter: SidebarFilter::All,
            sort: initial_sort,
            search_input,
            query: String::new(),
            selected_id: initial_selected,
            selected_ids: initial_selected_ids,
            selection_anchor: initial_selected,
            reveal_password: false,
            revealed_custom_fields: HashSet::new(),
            cached_sidebar,
            cached_items,
            custom_icon_cache: RefCell::new(HashMap::new()),
            search_placeholder: initial_search_placeholder,
            show_menu: false,
            show_sort_menu: false,
            sort_btn_bounds: Rc::new(Cell::new(None)),
            edit_gen_btn_bounds: Rc::new(Cell::new(None)),
            edit_url_help_bounds: Rc::new(Cell::new(None)),
            edit_pw_row_bounds: Rc::new(Cell::new(None)),
            edit_url_row_bounds: Rc::new(Cell::new(None)),
            edit_popover_progress: EditPopoverProgress::default(),
            show_item_menu: false,
            timestamps_expanded: false,
            sidebar_collapsed: initial_sidebar_collapsed,
            sidebar_menu: None,
            item_context_menu: None,
            item_context_menu_focus,
            renaming_sidebar: None,
            rename_sidebar_input,
            pending_group_delete: None,
            editor: None,
            show_new_item_picker: false,
            new_item_picker_index: 0,
            new_item_picker_focus,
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
            browser_usage: Default::default(),
            pending_save_toast: None,
            sync_profile,
            syncing: false,
            sync_error: None,
            sync_pending: None,
            last_sync_attempt: None,
            background_sync_failures: 0,
            detected_sync_folder,
            disk_meta,
            reloading_disk: false,
            last_disk_check: Some(Instant::now()),
            failed_disk_sha256: None,
            status_toast: None,
            last_toast_text: String::new(),
            toast_generation: 0,
            clipboard_generation: 0,
            copied_secret: None,
            _subscriptions: vec![
                sub_search,
                sub_group,
                sub_rename_sidebar,
                sub_icon_search,
                sub_gen,
                sub_activation,
            ],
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
        self.sidebar_menu = None;
        self.renaming_sidebar = None;
        self.pending_group_delete = None;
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
            cx.subscribe_in(
                &self.search_input,
                window,
                |this, state, ev, _, cx| match ev {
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
                },
            );

        self.new_group_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("workspace.editor.new_group_placeholder"))
        });
        let sub_group =
            cx.subscribe_in(&self.new_group_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.confirm_add_group(window, cx);
                }
            });

        self.rename_sidebar_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("workspace.editor.new_name_placeholder"))
        });
        let sub_rename_sidebar = cx.subscribe_in(
            &self.rename_sidebar_input,
            window,
            |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.confirm_sidebar_rename(window, cx);
                }
            },
        );

        let icon_picker_query = self.icon_picker_query.clone();
        self.icon_picker_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("workspace.modal.icon_picker_search"))
                .default_value(icon_picker_query)
        });
        let sub_icon_search = cx.subscribe_in(
            &self.icon_picker_search,
            window,
            |this, state, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.icon_picker_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        );

        let sub_gen = cx.subscribe_in(
            &self.generator,
            window,
            |this, _, ev, window, cx| match ev {
                GeneratorEvent::Close => {
                    this.show_generator = false;
                    if let Some(form) = &mut this.editor {
                        form.show_inline_generator = false;
                    }
                    cx.notify();
                }
                GeneratorEvent::Copy(pw) => {
                    let label = ts("workspace.detail.label_generated_password");
                    this.copy_secret(&label, pw.clone(), true, cx);
                }
                GeneratorEvent::UsePassword(pw) => {
                    if let Some(form) = &mut this.editor {
                        form.password
                            .update(cx, |s, cx| s.set_value(pw.clone(), window, cx));
                        form.show_inline_generator = false;
                        this.show_generator = false;
                        this.show_toast(ts("workspace.toast.applied_password"), cx);
                        cx.notify();
                    }
                }
            },
        );

        let sub_activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.request_background_sync(ACTIVATION_SYNC_COOLDOWN, cx);
            }
        });

        self._subscriptions = vec![
            sub_search,
            sub_group,
            sub_rename_sidebar,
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
            let url_vals: Vec<(u64, String)> = old
                .urls
                .iter()
                .map(|row| (row.row_id, row.input.read(cx).value().to_string()))
                .collect();
            let tags_list = old.tags;
            let tag_input_val = old.tag_input.read(cx).value().to_string();
            let notes_val = old.notes.read(cx).value().to_string();
            let cf_vals: Vec<(u64, String, String, bool)> = old
                .custom_fields
                .iter()
                .map(|row| {
                    (
                        row.row_id,
                        row.name.clone(),
                        row.value.read(cx).value().to_string(),
                        row.protected,
                    )
                })
                .collect();

            let tpl = old.template;
            let title = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(i18n::template_title_placeholder(tpl))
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
                    .placeholder(i18n::template_password_placeholder(tpl))
                    .default_value(password_val)
            });
            let totp = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr("workspace.editor.totp_placeholder"))
                    .default_value(totp_val)
            });
            let urls: Vec<EditorUrlRow> = url_vals
                .into_iter()
                .enumerate()
                .map(|(idx, (row_id, val))| {
                    let ph = if idx == 0 {
                        tpl.url_placeholder()
                    } else {
                        "https://another-domain.example.com"
                    };
                    Self::create_editor_url_row(row_id, val, ph, window, cx)
                })
                .collect();
            let tag_input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(tr("workspace.editor.add_tag_placeholder"))
                    .default_value(tag_input_val)
            });
            let notes = cx.new(|cx| {
                let (min_rows, max_rows) = if tpl.prominent_notes() {
                    (6, 14)
                } else {
                    (3, 8)
                };
                TextareaState::new(window, cx)
                    .auto_grow(min_rows, max_rows)
                    .placeholder(tr("workspace.editor.add_notes_placeholder"))
                    .default_value(notes_val)
            });
            let custom_fields = cf_vals
                .into_iter()
                .map(|(row_id, name_val, value_val, protected)| {
                    let fallback = ts("workspace.editor.custom_field_value_placeholder");
                    let placeholder = i18n::custom_field_placeholder(
                        tpl,
                        &name_val,
                        tpl.placeholder_for_field(&name_val).unwrap_or(&fallback),
                    );
                    Self::create_custom_field_row(
                        row_id,
                        name_val,
                        value_val,
                        placeholder,
                        protected,
                        window,
                        cx,
                    )
                })
                .collect();

            let sub_pw = Self::create_password_input_sub(&password, window, cx);
            let sub_username = Self::create_username_input_sub(&username, window, cx);
            let sub_title = cx.subscribe_in(&title, window, |_, _, ev, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            });
            let sub_tag_input =
                cx.subscribe_in(&tag_input, window, |this, state, ev, window, cx| match ev {
                    InputEvent::PressEnter { .. } => {
                        this.commit_editor_tag_input(window, cx);
                    }
                    InputEvent::Change => {
                        let val = state.read(cx).value();
                        if val.contains(',') || val.contains('、') {
                            this.commit_editor_tag_input(window, cx);
                        } else {
                            cx.notify();
                        }
                    }
                    InputEvent::Focus => {
                        if let Some(f) = &mut this.editor {
                            f.tag_input_focused = true;
                            cx.notify();
                        }
                    }
                    InputEvent::Blur => {
                        if let Some(f) = &mut this.editor {
                            f.tag_input_focused = false;
                            cx.notify();
                        }
                    }
                });

            self.editor = Some(EditorForm {
                editing_id: old.editing_id,
                template: old.template,
                favorite: old.favorite,
                group_id: old.group_id,
                title,
                username,
                password,
                totp,
                urls,
                next_url_row_id: old.next_url_row_id,
                tags: tags_list,
                tag_input,
                notes,
                custom_fields,
                next_custom_row_id: old.next_custom_row_id,
                field_options: None,
                attachments: old.attachments,
                next_attachment_row_id: old.next_attachment_row_id,
                original_explicit_builtin: old.original_explicit_builtin,
                original_custom_icon_id: old.original_custom_icon_id,
                icon_choice: old.icon_choice,
                show_username: old.show_username,
                show_password: old.show_password,
                show_url: old.show_url,
                show_totp: old.show_totp,
                show_url_help: false,
                show_group_menu: false,
                show_template_menu: false,
                show_add_field_menu: false,
                show_inline_generator: false,
                tag_input_focused: false,
                identity_pool: old.identity_pool,
                identity_suggest: None,
                identity_accepted: None,
                username_bounds: old.username_bounds,
                _subscriptions: vec![sub_pw, sub_username, sub_title, sub_tag_input],
            });
        }

        window.focus(&self.focus_handle, cx);
        self.request_background_sync(ACTIVATION_SYNC_COOLDOWN, cx);
        cx.notify();
    }

    /// Update live input placeholders after a runtime UI language switch.
    pub fn refresh_locale(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = self.search_placeholder_for_current_scope();
        self.search_placeholder = placeholder.clone();
        self.search_input
            .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        self.new_group_input.update(cx, |s, cx| {
            s.set_placeholder(tr("workspace.editor.new_group_placeholder"), window, cx)
        });
        self.rename_sidebar_input.update(cx, |s, cx| {
            s.set_placeholder(tr("workspace.editor.new_name_placeholder"), window, cx)
        });
        self.icon_picker_search.update(cx, |s, cx| {
            s.set_placeholder(tr("workspace.modal.icon_picker_search"), window, cx)
        });
        if let Some(form) = &self.editor {
            let tpl = form.template;
            let title = form.title.clone();
            let password = form.password.clone();
            let totp = form.totp.clone();
            let tag_input = form.tag_input.clone();
            let field_opt_name = form.field_options.as_ref().map(|o| o.name_input.clone());
            let fallback = ts("workspace.editor.custom_field_value_placeholder");
            let cf_updates: Vec<(Entity<InputState>, SharedString)> = form
                .custom_fields
                .iter()
                .map(|r| {
                    let ph = i18n::custom_field_placeholder(
                        tpl,
                        &r.name,
                        tpl.placeholder_for_field(&r.name).unwrap_or(&fallback),
                    );
                    (r.value.clone(), ph)
                })
                .collect();
            title.update(cx, |s, cx| {
                s.set_placeholder(i18n::template_title_placeholder(tpl), window, cx)
            });
            password.update(cx, |s, cx| {
                s.set_placeholder(i18n::template_password_placeholder(tpl), window, cx)
            });
            totp.update(cx, |s, cx| {
                s.set_placeholder(tr("workspace.editor.totp_placeholder"), window, cx)
            });
            tag_input.update(cx, |s, cx| {
                s.set_placeholder(tr("workspace.editor.add_tag_placeholder"), window, cx)
            });
            if let Some(name_input) = field_opt_name {
                name_input.update(cx, |s, cx| {
                    s.set_placeholder(
                        tr("workspace.editor.custom_field_name_placeholder"),
                        window,
                        cx,
                    )
                });
            }
            for (ent, ph) in cf_updates {
                ent.update(cx, |s, cx| s.set_placeholder(ph, window, cx));
            }
        }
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

    pub fn detected_sync_folder(&self) -> Option<DetectedSyncFolder> {
        self.detected_sync_folder.clone()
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
            self.show_toast(ts("workspace.toast.saved_sync_settings"), cx);
        }
        cx.notify();
    }

    pub fn disconnect_sync(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.sync_profile = None;
        self.sync_error = None;
        cx.emit(WorkspaceEvent::SyncProfileChanged);
        cx.emit(WorkspaceEvent::SyncStatusChanged);
        self.show_toast(ts("workspace.toast.sync_disconnected"), cx);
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
            return Err(ts("workspace.toast.vault_name_empty"));
        }
        if self.unlocked.vault.set_name(&trimmed) {
            self.persist_vault(
                Some(rust_i18n::t!("workspace.toast.renamed_vault", name = trimmed).into_owned()),
                cx,
            );
        }
        Ok(self.unlocked.vault.name().to_string())
    }

    pub fn import_from_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.note_activity();
        if self.saving || self.syncing {
            let err = ts("workspace.toast.master_pw_busy");
            cx.emit(WorkspaceEvent::ImportFinished(Err(err)));
            return;
        }
        cx.spawn(async move |this, cx| {
            let read_res = cx
                .background_executor()
                .spawn(async move { std::fs::read(&path) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let bytes = match read_res {
                    Ok(b) => b,
                    Err(_) => {
                        let err = ts("settings.vault.import_err_read_failed");
                        cx.emit(WorkspaceEvent::ImportFinished(Err(err)));
                        return;
                    }
                };
                match this.unlocked.vault.import_bytes(&bytes) {
                    Ok(report) => {
                        let summary = import_summary(&report);
                        if report.imported > 0 {
                            this.refresh_all_caches();
                            if this.selected_ids.is_empty()
                                && let Some(first) = this.cached_items.first().map(|e| e.id)
                            {
                                this.select_single(first);
                            }
                            this.persist_vault(None, cx);
                        }
                        cx.emit(WorkspaceEvent::ImportFinished(Ok(summary)));
                    }
                    Err(err) => {
                        let msg = format_import_error(&err);
                        cx.emit(WorkspaceEvent::ImportFinished(Err(msg)));
                    }
                }
            });
        })
        .detach();
    }

    pub fn change_master_password(
        &mut self,
        current: SecretString,
        new_password: SecretString,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        if self.saving || self.syncing {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(ts(
                "workspace.toast.master_pw_busy",
            ))));
            return;
        }
        if !self.verify_master_password(&current) {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(ts(
                "workspace.toast.master_pw_incorrect",
            ))));
            return;
        }
        if new_password.expose_secret().is_empty() {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(ts(
                "workspace.toast.master_pw_empty",
            ))));
            return;
        }
        if self.verify_master_password(&new_password) {
            cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(ts(
                "workspace.toast.master_pw_same",
            ))));
            return;
        }

        self.saving = true;
        self.usage_dirty = false;
        cx.notify();

        let mut vault_snapshot = self.unlocked.vault.clone();
        vault_snapshot.mark_master_key_changed();
        let path = self.unlocked.path.clone();
        let keyfile = self.unlocked.keyfile.clone();
        let known_sha256 = self.unlocked.disk_sha256.clone();
        let current_pw = SecretString::from(current.expose_secret().to_string());
        let new_pw_for_save = SecretString::from(new_password.expose_secret().to_string());

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    vault_snapshot
                        .save_file_merging_with_new_password(
                            &path,
                            &current_pw,
                            &new_pw_for_save,
                            keyfile.as_deref(),
                            known_sha256.as_deref(),
                        )
                        .map(|report| (vault_snapshot, report))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match res {
                    Ok((saved_vault, report)) => {
                        this.adopt_saved(saved_vault, &report);
                        this.unlocked.vault.mark_master_key_changed();
                        this.unlocked.master_password = new_password;
                        cx.emit(WorkspaceEvent::MasterPasswordChanged(Ok(())));
                        if this.save_pending {
                            this.save_pending = false;
                            let toast = this
                                .pending_save_toast
                                .take()
                                .or_else(|| Some(ts("workspace.toast.master_pw_updated_backup")));
                            this.persist_vault(toast, cx);
                            return;
                        }
                        this.show_toast(ts("workspace.toast.master_pw_updated_backup"), cx);
                        let after_save = this
                            .background_sync_enabled()
                            .then_some(SyncTrigger::AfterSave);
                        if let Some(trigger) = this.sync_pending.take().max(after_save) {
                            this.start_sync(trigger, cx);
                        }
                    }
                    Err(err) => {
                        let err_msg = i18n::vault_error_message(&err);
                        cx.emit(WorkspaceEvent::MasterPasswordChanged(Err(rust_i18n::t!(
                            "workspace.toast.failed_save_vault",
                            error = err_msg
                        )
                        .into_owned())));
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
            SidebarFilter::All => ts("workspace.sidebar.all_items"),
            SidebarFilter::Favorites => ts("workspace.sidebar.favorites"),
            SidebarFilter::Category(cat) => i18n::category_sidebar_label(*cat).to_string(),
            SidebarFilter::Passkeys => ts("workspace.sidebar.passkeys"),
            SidebarFilter::Totp => ts("workspace.sidebar.one_time_codes"),
            SidebarFilter::Attachments => ts("workspace.sidebar.attachments"),
            SidebarFilter::Archive => ts("workspace.sidebar.archive"),
            SidebarFilter::Trash => ts("workspace.sidebar.trash"),
            SidebarFilter::Group(gid) => self
                .cached_sidebar
                .groups
                .iter()
                .find(|g| g.id == *gid)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| ts("workspace.sidebar.group_fallback")),
            SidebarFilter::Tag(tag) => format!("#{tag}"),
        }
    }

    fn search_placeholder_for_current_scope(&self) -> String {
        if matches!(self.filter, SidebarFilter::All) {
            ts("workspace.search.placeholder_all")
        } else {
            rust_i18n::t!(
                "workspace.search.placeholder_in",
                scope = self.scope_label()
            )
            .into_owned()
        }
    }

    fn select_single(&mut self, id: Uuid) {
        self.selected_id = Some(id);
        self.selection_anchor = Some(id);
        self.selected_ids.clear();
        self.selected_ids.insert(id);
        self.reveal_password = false;
        self.revealed_custom_fields.clear();
        self.timestamps_expanded = false;
        self.show_item_menu = false;
        self.attachment_preview = None;
    }

    fn selected_ids_in_order(&self) -> Vec<Uuid> {
        self.cached_items
            .iter()
            .filter(|e| self.selected_ids.contains(&e.id))
            .map(|e| e.id)
            .collect()
    }

    fn set_filter(&mut self, filter: SidebarFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.filter = filter;
        self.editor = None;
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.sidebar_menu = None;
        self.item_context_menu = None;
        self.attachment_preview = None;
        self.selected_ids.clear();
        self.selected_id = None;
        self.selection_anchor = None;
        self.refresh_items_cache();
        let placeholder = self.search_placeholder_for_current_scope();
        self.search_placeholder = placeholder.clone();
        self.search_input
            .update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        cx.notify();
    }

    fn refresh_all_caches(&mut self) {
        self.cached_sidebar = self.unlocked.vault.sidebar_snapshot();
        // If user was viewing an auto-hidden view that became empty (or a deleted group/tag),
        // return to All Items cleanly.
        let should_reset = match &self.filter {
            SidebarFilter::Trash => self.cached_sidebar.trash_count == 0,
            SidebarFilter::Archive => self.cached_sidebar.archive_count == 0,
            SidebarFilter::Passkeys => self.cached_sidebar.passkeys_count == 0,
            SidebarFilter::Totp => self.cached_sidebar.totp_count == 0,
            SidebarFilter::Attachments => self.cached_sidebar.attachments_count == 0,
            SidebarFilter::Category(cat) => !self
                .cached_sidebar
                .categories
                .iter()
                .any(|c| c.category == *cat),
            SidebarFilter::Group(gid) => !self.cached_sidebar.groups.iter().any(|g| g.id == *gid),
            SidebarFilter::Tag(tag) => !self
                .cached_sidebar
                .tags
                .iter()
                .any(|t| t.name.eq_ignore_ascii_case(tag)),
            SidebarFilter::All | SidebarFilter::Favorites => false,
        };
        if should_reset {
            self.filter = SidebarFilter::All;
        }
        self.refresh_items_cache();
    }

    fn refresh_items_cache(&mut self) {
        self.cached_items = self
            .unlocked
            .vault
            .list_entries(&self.filter, &self.query, self.sort);
        let visible_ids: HashSet<Uuid> = self.cached_items.iter().map(|e| e.id).collect();
        self.selected_ids.retain(|id| visible_ids.contains(id));

        if self.selected_ids.is_empty() {
            if let Some(first) = self.cached_items.first().map(|e| e.id) {
                self.select_single(first);
            } else {
                self.selected_id = None;
                self.selection_anchor = None;
                self.reveal_password = false;
                self.revealed_custom_fields.clear();
                self.timestamps_expanded = false;
                self.show_item_menu = false;
                self.attachment_preview = None;
            }
        } else {
            if self
                .selected_id
                .is_none_or(|id| !self.selected_ids.contains(&id))
            {
                self.selected_id = self
                    .cached_items
                    .iter()
                    .find(|e| self.selected_ids.contains(&e.id))
                    .map(|e| e.id);
                self.reveal_password = false;
                self.revealed_custom_fields.clear();
                self.timestamps_expanded = false;
                self.show_item_menu = false;
                self.attachment_preview = None;
            }
            if self
                .selection_anchor
                .is_none_or(|id| !visible_ids.contains(&id))
            {
                self.selection_anchor = self.selected_id;
            }
        }
    }

    fn can_navigate_item_list(&self) -> bool {
        self.editor.is_none()
            && !self.show_generator
            && !self.show_new_item_picker
            && !self.show_icon_picker
            && self.attachment_preview.is_none()
            && !self.adding_group
            && self.renaming_sidebar.is_none()
            && self.sidebar_menu.is_none()
            && self.item_context_menu.is_none()
            && self.pending_group_delete.is_none()
            && !self.show_menu
            && !self.show_sort_menu
            && !self.show_item_menu
    }

    fn handle_item_click(
        &mut self,
        id: Uuid,
        modifiers: gpui_kit::Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.editor = None;
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.sidebar_menu = None;
        self.item_context_menu = None;
        self.attachment_preview = None;
        self.generator
            .update(cx, |g, cx| g.set_can_apply(false, cx));
        window.focus(&self.focus_handle, cx);

        let toggle_mod = if cfg!(target_os = "macos") {
            modifiers.platform
        } else {
            modifiers.control
        };

        if modifiers.shift {
            let anchor = self.selection_anchor.or(self.selected_id).unwrap_or(id);
            let anchor_idx = self
                .cached_items
                .iter()
                .position(|e| e.id == anchor)
                .unwrap_or(0);
            let target_idx = self
                .cached_items
                .iter()
                .position(|e| e.id == id)
                .unwrap_or(anchor_idx);
            let (lo, hi) = if anchor_idx <= target_idx {
                (anchor_idx, target_idx)
            } else {
                (target_idx, anchor_idx)
            };
            if !toggle_mod {
                self.selected_ids.clear();
            }
            for item in &self.cached_items[lo..=hi] {
                self.selected_ids.insert(item.id);
            }
            self.selection_anchor = Some(anchor);
            self.selected_id = Some(id);
            self.reveal_password = false;
            self.revealed_custom_fields.clear();
            self.timestamps_expanded = false;
        } else if toggle_mod {
            if self.selected_ids.contains(&id) {
                self.selected_ids.remove(&id);
                if self.selected_id == Some(id) {
                    self.selected_id = self
                        .cached_items
                        .iter()
                        .find(|e| self.selected_ids.contains(&e.id))
                        .map(|e| e.id);
                }
                self.selection_anchor = self.selected_id;
            } else {
                self.selected_ids.insert(id);
                self.selected_id = Some(id);
                self.selection_anchor = Some(id);
            }
            self.reveal_password = false;
            self.revealed_custom_fields.clear();
            self.timestamps_expanded = false;
        } else {
            self.select_single(id);
        }
        cx.notify();
    }

    fn select_delta(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if !self.can_navigate_item_list() || self.cached_items.is_empty() {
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
        let Some(entry_id) = self.cached_items.get(next_idx).map(|e| e.id) else {
            return;
        };
        if extend {
            let anchor = self
                .selection_anchor
                .or(self.selected_id)
                .unwrap_or(entry_id);
            let anchor_idx = self
                .cached_items
                .iter()
                .position(|e| e.id == anchor)
                .unwrap_or(current_idx);
            let (lo, hi) = if anchor_idx <= next_idx {
                (anchor_idx, next_idx)
            } else {
                (next_idx, anchor_idx)
            };
            self.selected_ids.clear();
            for item in &self.cached_items[lo..=hi] {
                self.selected_ids.insert(item.id);
            }
            self.selection_anchor = Some(anchor);
            self.selected_id = Some(entry_id);
            self.reveal_password = false;
            self.revealed_custom_fields.clear();
            self.timestamps_expanded = false;
        } else {
            self.select_single(entry_id);
        }
        self.list_scroll_handle
            .scroll_to_item(next_idx, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn select_all_items(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.can_navigate_item_list()
            || self.cached_items.is_empty()
            || self
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        {
            return;
        }
        self.note_activity();
        self.selected_ids = self.cached_items.iter().map(|e| e.id).collect();
        if self.selected_id.is_none() {
            self.selected_id = self.cached_items.first().map(|e| e.id);
        }
        if self.selection_anchor.is_none() {
            self.selection_anchor = self.selected_id;
        }
        self.reveal_password = false;
        self.revealed_custom_fields.clear();
        self.timestamps_expanded = false;
        self.show_item_menu = false;
        self.attachment_preview = None;
        cx.notify();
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
        self.sync_profile.is_some()
    }

    /// Passive pull (window activation): runs only if the last attempt is older than `min_age`.
    fn request_background_sync(&mut self, min_age: Duration, cx: &mut Context<Self>) {
        if !self.background_sync_enabled() || self.background_sync_blocked() {
            return;
        }
        if self
            .last_sync_attempt
            .is_some_and(|t| t.elapsed().is_ok_and(|age| age < min_age))
        {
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
    /// an in-flight sync/save/reload, or an open editor (its form was seeded from the current entry).
    fn background_sync_blocked(&self) -> bool {
        self.syncing
            || self.saving
            || self.reloading_disk
            || self.save_pending
            || self.editor.is_some()
    }

    /// Detect external modifications to the local `.kdbx` file (e.g. from Dropbox/OneDrive/iCloud/
    /// Syncthing or another KeePass app) and automatically reload / merge them in.
    fn maybe_check_external_disk_change(&mut self, on_activation: bool, cx: &mut Context<Self>) {
        if self.saving
            || self.syncing
            || self.reloading_disk
            || self.save_pending
            || self.editor.is_some()
        {
            return;
        }
        let min_gap = if on_activation {
            DISK_WATCH_ACTIVATION_COOLDOWN
        } else {
            DISK_WATCH_INTERVAL
        };
        if self.last_disk_check.is_some_and(|t| t.elapsed() < min_gap) {
            return;
        }
        self.last_disk_check = Some(Instant::now());

        let current_meta = read_disk_meta(&self.unlocked.path);
        if current_meta.is_none() || current_meta == self.disk_meta {
            return;
        }

        self.reloading_disk = true;
        let path = self.unlocked.path.clone();
        let password =
            SecretString::from(self.unlocked.master_password.expose_secret().to_string());
        let keyfile = self.unlocked.keyfile.clone();
        let known_sha256 = self.unlocked.disk_sha256.clone();
        let failed_sha256 = self.failed_disk_sha256.clone();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let read_and_open =
                        || -> Option<(String, Option<DiskMeta>, Result<Vault, ()>)> {
                            let bytes = std::fs::read(&path).ok()?;
                            let meta = read_disk_meta(&path);
                            let sha = sha256_hex(&bytes);
                            if known_sha256.as_deref() == Some(sha.as_str())
                                || failed_sha256.as_deref() == Some(sha.as_str())
                            {
                                return Some((sha, meta, Err(())));
                            }
                            let opened = Vault::open_bytes(&bytes, &password, keyfile.as_deref())
                                .map_err(|_| ());
                            Some((sha, meta, opened))
                        };

                    let Some((sha, meta, first_try)) = read_and_open() else {
                        return ExternalDiskCheck::Unchanged(current_meta);
                    };
                    if known_sha256.as_deref() == Some(sha.as_str())
                        || failed_sha256.as_deref() == Some(sha.as_str())
                    {
                        return ExternalDiskCheck::Unchanged(meta);
                    }
                    match first_try {
                        Ok(vault) => ExternalDiskCheck::Reloaded {
                            vault,
                            sha256: sha,
                            meta,
                        },
                        Err(()) => {
                            // External sync clients occasionally write non-atomically; retry once
                            // after a brief pause before concluding credentials changed.
                            std::thread::sleep(Duration::from_millis(180));
                            let Some((sha2, meta2, second_try)) = read_and_open() else {
                                return ExternalDiskCheck::Unchanged(meta);
                            };
                            if known_sha256.as_deref() == Some(sha2.as_str())
                                || failed_sha256.as_deref() == Some(sha2.as_str())
                            {
                                return ExternalDiskCheck::Unchanged(meta2);
                            }
                            match second_try {
                                Ok(vault) => ExternalDiskCheck::Reloaded {
                                    vault,
                                    sha256: sha2,
                                    meta: meta2,
                                },
                                Err(()) => ExternalDiskCheck::DecryptFailed {
                                    sha256: sha2,
                                    meta: meta2,
                                },
                            }
                        }
                    }
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.finish_external_disk_reload(outcome, cx);
            });
        })
        .detach();
    }

    fn finish_external_disk_reload(&mut self, outcome: ExternalDiskCheck, cx: &mut Context<Self>) {
        self.reloading_disk = false;
        // If a save or cloud sync began while reading disk, defer to that path's own merge logic.
        if self.saving || self.syncing {
            return;
        }
        match outcome {
            ExternalDiskCheck::Unchanged(meta) => {
                if meta.is_some() {
                    self.disk_meta = meta;
                }
            }
            ExternalDiskCheck::Reloaded {
                mut vault,
                sha256,
                meta,
            } => {
                if self.save_pending || self.usage_dirty {
                    if vault.merge_from(&self.unlocked.vault).is_err() {
                        return;
                    }
                }
                self.unlocked.vault = vault;
                self.unlocked.disk_sha256 = Some(sha256);
                self.disk_meta = meta;
                self.failed_disk_sha256 = None;
                self.refresh_all_caches();
                let msg = match &self.detected_sync_folder {
                    Some(f) => rust_i18n::t!(
                        "workspace.toast.updated_from_folder",
                        provider = f.provider.label()
                    )
                    .into_owned(),
                    None => ts("workspace.toast.reloaded_external"),
                };
                self.show_toast(msg, cx);
            }
            ExternalDiskCheck::DecryptFailed { sha256, meta } => {
                self.failed_disk_sha256 = Some(sha256);
                self.disk_meta = meta;
                self.show_toast(ts("workspace.toast.external_unlock_failed"), cx);
            }
        }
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
        let password =
            SecretString::from(self.unlocked.master_password.expose_secret().to_string());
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
                let summary = i18n::sync_outcome_summary(&res.outcome);
                let token_refreshed = res.refreshed_access_token.is_some()
                    || res.refreshed_refresh_token.is_some()
                    || res.resolved_remote_id.is_some();
                if let Some(mut updated_vault) = res.updated_vault {
                    if self.save_pending {
                        // The user edited while the sync ran (their save was deferred): keep
                        // those edits by merging them on top of the freshly pulled vault; the
                        // deferred save below then writes and pushes the merged result.
                        if let Err(err) = updated_vault.merge_from(&self.unlocked.vault) {
                            self.show_toast(
                                rust_i18n::t!("workspace.toast.sync_merge_failed", error = err)
                                    .into_owned(),
                                cx,
                            );
                        }
                    }
                    self.unlocked.vault = updated_vault;
                    // The sync rewrote the local file with exactly this (pulled / merged) vault.
                    self.unlocked.disk_sha256 = res.state.last_local_sha256.clone();
                    self.disk_meta = read_disk_meta(&self.unlocked.path);
                    self.failed_disk_sha256 = None;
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
                            | SyncBackendConfig::GoogleDrive { access_token, .. }
                            | SyncBackendConfig::OneDrive { access_token, .. } => {
                                *access_token = fresh_token;
                            }
                            SyncBackendConfig::WebDav { .. } => {}
                        }
                    }
                    if let Some(fresh_rt) = res.refreshed_refresh_token {
                        match &mut prof.backend {
                            SyncBackendConfig::Dropbox { refresh_token, .. }
                            | SyncBackendConfig::GoogleDrive { refresh_token, .. }
                            | SyncBackendConfig::OneDrive { refresh_token, .. } => {
                                *refresh_token = fresh_rt;
                            }
                            SyncBackendConfig::WebDav { .. } => {}
                        }
                    }
                    if let Some(remote_id) = res.resolved_remote_id {
                        match &mut prof.backend {
                            SyncBackendConfig::GoogleDrive { file_id, .. }
                                if *file_id != remote_id =>
                            {
                                *file_id = remote_id;
                                state_changed = true;
                            }
                            SyncBackendConfig::OneDrive { item_id, .. }
                                if *item_id != remote_id =>
                            {
                                *item_id = remote_id;
                                state_changed = true;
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
                    self.show_toast(
                        rust_i18n::t!("workspace.toast.sync_summary", summary = summary)
                            .into_owned(),
                        cx,
                    );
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
                    self.show_toast(
                        rust_i18n::t!("workspace.toast.sync_error", error = msg).into_owned(),
                        cx,
                    );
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

    /// Take in a finished save: remember the file's new hash and, if the save had to merge in
    /// changes another app wrote meanwhile, switch to the merged vault (keeping edits made while
    /// the save ran). Returns whether such a merge happened.
    fn adopt_saved(&mut self, mut saved_vault: Vault, report: &SaveReport) -> bool {
        if report.merged_external.is_none() {
            self.unlocked.disk_sha256 = Some(report.sha256.clone());
            self.disk_meta = read_disk_meta(&self.unlocked.path);
            self.failed_disk_sha256 = None;
            return false;
        }
        // Edits made while the save ran go on top of the merged vault. If that fails, keep the
        // in-memory vault and the old hash: the next save merges the file in again.
        if self.save_pending && saved_vault.merge_from(&self.unlocked.vault).is_err() {
            return true;
        }
        self.unlocked.vault = saved_vault;
        self.unlocked.disk_sha256 = Some(report.sha256.clone());
        self.disk_meta = read_disk_meta(&self.unlocked.path);
        self.failed_disk_sha256 = None;
        self.refresh_all_caches();
        true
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

        let mut vault_snapshot = self.unlocked.vault.clone();
        let path = self.unlocked.path.clone();
        let password =
            SecretString::from(self.unlocked.master_password.expose_secret().to_string());
        let keyfile = self.unlocked.keyfile.clone();
        let known_sha256 = self.unlocked.disk_sha256.clone();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    vault_snapshot
                        .save_file_merging(
                            &path,
                            &password,
                            keyfile.as_deref(),
                            known_sha256.as_deref(),
                        )
                        .map(|report| (vault_snapshot, report))
                })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                match res {
                    Ok((saved_vault, report)) => {
                        let merged_external = this.adopt_saved(saved_vault, &report);
                        let done_toast = if merged_external {
                            Some(match done_toast {
                                Some(msg) => {
                                    rust_i18n::t!("workspace.toast.with_merged_external", msg = msg)
                                        .into_owned()
                                }
                                None => ts("workspace.toast.merged_external"),
                            })
                        } else {
                            done_toast
                        };
                        let toast = if let Some(from) = report.upgraded_from {
                            Some(match done_toast {
                                Some(msg) => rust_i18n::t!(
                                    "workspace.toast.with_upgraded_kdbx",
                                    msg = msg,
                                    from = from
                                )
                                .into_owned(),
                                None => rust_i18n::t!("workspace.toast.upgraded_kdbx", from = from)
                                    .into_owned(),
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
                        let err_msg = i18n::vault_error_message(&err);
                        this.show_toast(
                            rust_i18n::t!("workspace.toast.save_failed", error = err_msg)
                                .into_owned(),
                            cx,
                        );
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
        self.record_entries_usage([id], cx);
    }

    /// [`Self::record_entry_usage`] for several entries, refreshing the list at most once.
    pub fn record_entries_usage(
        &mut self,
        ids: impl IntoIterator<Item = Uuid>,
        cx: &mut Context<Self>,
    ) {
        let mut any = false;
        for id in ids {
            any |= self.unlocked.vault.record_entry_usage(id);
        }
        if any {
            self.usage_dirty = true;
            if matches!(
                self.sort,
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
        let mut vault_snapshot = self.unlocked.vault.clone();
        let path = self.unlocked.path.clone();
        let password =
            SecretString::from(self.unlocked.master_password.expose_secret().to_string());
        let keyfile = self.unlocked.keyfile.clone();
        let known_sha256 = self.unlocked.disk_sha256.clone();
        cx.background_executor()
            .spawn(async move {
                let _ = vault_snapshot.save_file_merging(
                    &path,
                    &password,
                    keyfile.as_deref(),
                    known_sha256.as_deref(),
                );
            })
            .detach();
    }

    /// Seal the credentials this vault was unlocked with, for Quick Unlock after locking.
    /// The open vault's path, master password, and keyfile.
    pub fn credentials(&self) -> (&std::path::Path, &SecretString, Option<&std::path::Path>) {
        (
            &self.unlocked.path,
            &self.unlocked.master_password,
            self.unlocked.keyfile.as_deref(),
        )
    }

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

    pub(crate) fn focus_entry_in_list(
        &mut self,
        uuid: Uuid,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let in_trash = self
            .unlocked
            .vault
            .get_entry(uuid)
            .is_ok_and(|d| d.in_trash);
        self.note_activity();
        self.editor = None;
        self.show_generator = false;
        self.attachment_preview = None;
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.sidebar_menu = None;
        self.item_context_menu = None;
        if in_trash {
            self.filter = SidebarFilter::Trash;
            self.query.clear();
        } else if !self.cached_items.iter().any(|e| e.id == uuid) {
            self.filter = SidebarFilter::All;
            self.query.clear();
        }
        self.refresh_items_cache();
        self.select_single(uuid);
        if let Some(window) = window {
            if self.query.is_empty() {
                let placeholder = self.search_placeholder_for_current_scope();
                self.search_placeholder = placeholder.clone();
                self.search_input.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                    s.set_placeholder(placeholder, window, cx);
                });
            }
            if let Some(idx) = self.cached_items.iter().position(|e| e.id == uuid) {
                self.list_scroll_handle
                    .scroll_to_item(idx, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub(crate) fn debug_select_matching(&mut self, needle: &str, cx: &mut Context<Self>) -> bool {
        let lower = needle.to_ascii_lowercase();
        let Some((idx, entry)) = self
            .cached_items
            .iter()
            .enumerate()
            .find(|(_, e)| e.title.to_ascii_lowercase().contains(&lower))
        else {
            eprintln!("keepassz[debug]: no entry matched KEEPASSZ_DEBUG_SELECT={needle:?}");
            return false;
        };
        self.select_single(entry.id);
        self.list_scroll_handle
            .scroll_to_item(idx, ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    #[cfg(debug_assertions)]
    pub(crate) fn debug_apply_initial_view(
        &mut self,
        view: &crate::debug_launch::DebugInitialView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::debug_launch::DebugInitialView;
        match view {
            DebugInitialView::Workspace | DebugInitialView::Settings(_) => {
                let fh = self.focus_handle.clone();
                window.focus(&fh, cx);
            }
            DebugInitialView::Search(query) => {
                if let Some(q) = query {
                    self.query = q.clone();
                    self.search_input
                        .update(cx, |s, cx| s.set_value(q.clone(), window, cx));
                    self.refresh_items_cache();
                }
                self.search_input.update(cx, |s, cx| s.focus(window, cx));
                cx.notify();
            }
            DebugInitialView::NewItem => {
                self.open_new_item_picker(window, cx);
            }
            DebugInitialView::NewItemTemplate(tpl) => {
                self.open_new_editor_for_template(*tpl, window, cx);
            }
            DebugInitialView::Edit => {
                self.open_edit_selected(window, cx);
            }
            DebugInitialView::Generator => {
                self.show_generator = true;
                self.generator.update(cx, |g, cx| {
                    g.set_inline(false, cx);
                    g.set_can_apply(self.editor.is_some(), cx);
                });
                cx.notify();
            }
        }
    }

    fn copy_secret(&mut self, label: &str, value: String, sensitive: bool, cx: &mut Context<Self>) {
        self.note_activity();
        if sensitive {
            if !crate::secret_clipboard::write(&value, cx) {
                self.show_toast(
                    rust_i18n::t!("workspace.toast.could_not_copy", label = label).into_owned(),
                    cx,
                );
                return;
            }
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
        }
        self.clipboard_generation += 1;
        if sensitive && self.clipboard_clear_secs > 0 {
            let secs = self.clipboard_clear_secs;
            let generation = self.clipboard_generation;
            self.copied_secret = Some(value);

            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(secs))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    if this.clipboard_generation == generation {
                        this.clear_copied_secret(cx);
                    }
                });
            })
            .detach();
        } else {
            self.copied_secret = None;
        }
        self.show_toast(
            rust_i18n::t!("workspace.toast.copied", label = label).into_owned(),
            cx,
        );
    }

    /// Empties the clipboard now if it still holds the secret whose clearing is pending. Called
    /// by the clear timer, and on lock and quit, which drop this workspace and with it the timer.
    pub fn clear_copied_secret(&mut self, cx: &mut App) {
        let Some(secret) = self.copied_secret.take() else {
            return;
        };
        crate::secret_clipboard::clear_if_holds(&secret, cx);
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
        let img =
            custom_render_image_from_kdbx_bytes(&bytes, dark, selected, device_px, scale_factor)?;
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
            prompt: Some(tr("workspace.modal.choose_icon_prompt")),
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
                    let bytes = std::fs::read(&path).map_err(|e| {
                        rust_i18n::t!("workspace.toast.could_not_read_file", error = e).into_owned()
                    })?;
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

    fn open_new_item_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An open editor (new or existing item) must be saved or cancelled first; starting another
        // one would silently drop its draft. The `New Item` buttons and menu row show this as
        // disabled, and this also covers `Ctrl+N`.
        if self.editor.is_some() {
            return;
        }
        self.note_activity();
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.sidebar_menu = None;
        self.show_icon_picker = false;
        self.show_generator = false;
        self.attachment_preview = None;
        let preferred_tpl = match &self.filter {
            SidebarFilter::Category(cat) => cat.to_template(),
            _ => EntryTemplate::Login,
        };
        self.new_item_picker_index = EntryTemplate::ALL
            .iter()
            .position(|&t| t == preferred_tpl)
            .unwrap_or(0);
        self.show_new_item_picker = true;
        let fh = self.new_item_picker_focus.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    fn close_new_item_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.show_new_item_picker {
            return;
        }
        self.show_new_item_picker = false;
        let fh = self.focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    fn open_new_editor_for_template(
        &mut self,
        template: EntryTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.is_some() {
            return;
        }
        self.note_activity();
        self.show_new_item_picker = false;
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.sidebar_menu = None;
        self.show_icon_picker = false;
        self.attachment_preview = None;
        let default_group = match &self.filter {
            SidebarFilter::Group(gid) => Some(*gid),
            _ => None,
        };
        let default_tags = match &self.filter {
            SidebarFilter::Tag(tag) => vec![tag.clone()],
            _ => Vec::new(),
        };
        self.open_editor_with(
            None,
            template,
            EntryDraft {
                group_id: default_group,
                tags: default_tags,
                template: Some(template),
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
        self.show_new_item_picker = false;
        self.show_menu = false;
        self.show_icon_picker = false;
        self.attachment_preview = None;
        if self.selected_ids.len() != 1 {
            return;
        }
        let Some(id) = self.selected_id else { return };
        let Ok(detail) = self.unlocked.vault.get_entry(id) else {
            return;
        };
        let orig_builtin = detail.explicit_builtin_icon.clone();
        let orig_custom = detail.custom_icon_id;
        let existing_attachments = detail.attachments;
        let template = detail.template;
        let draft = EntryDraft {
            title: detail.title,
            username: detail.username,
            password: detail.password.expose_secret().to_string(),
            url: detail.url,
            additional_urls: detail.additional_urls,
            totp_uri: detail.totp_uri,
            notes: detail.notes,
            custom_fields: detail.custom_fields,
            tags: detail.tags,
            favorite: detail.favorite,
            group_id: Some(detail.group_id),
            template: Some(template),
            ..Default::default()
        };
        self.open_editor_with(
            Some(id),
            template,
            draft,
            existing_attachments,
            orig_builtin,
            orig_custom,
            window,
            cx,
        );
    }

    fn create_password_input_sub(
        password: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(password, window, |_, state, ev, window, cx| match ev {
            InputEvent::Focus => {
                state.update(cx, |s, cx| s.set_masked(false, window, cx));
            }
            InputEvent::Blur => {
                state.update(cx, |s, cx| s.set_masked(true, window, cx));
            }
            InputEvent::Change => {
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {}
        })
    }

    fn create_username_input_sub(
        username: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(username, window, |this, state, ev, window, cx| {
            this.on_identity_input_event(SuggestTarget::Username, state, ev, window, cx);
        })
    }

    fn create_editor_url_row(
        row_id: u64,
        value: String,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EditorUrlRow {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value)
        });
        let _sub = cx.subscribe_in(&input, window, |_, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        EditorUrlRow {
            row_id,
            input,
            _sub,
        }
    }

    fn create_custom_field_row(
        row_id: u64,
        name: String,
        value: String,
        placeholder: impl Into<SharedString>,
        protected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> CustomFieldRow {
        let placeholder = placeholder.into();
        let value_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(protected)
                .placeholder(placeholder)
                .default_value(value)
        });
        let _sub = cx.subscribe_in(&value_input, window, move |this, state, ev, window, cx| {
            match ev {
                InputEvent::Focus => {
                    let should_unmask = this
                        .editor
                        .as_mut()
                        .and_then(|f| f.custom_fields.iter_mut().find(|r| r.row_id == row_id))
                        .map(|r| {
                            r.focused = true;
                            r.protected
                        })
                        .unwrap_or(false);
                    if should_unmask {
                        state.update(cx, |s, cx| s.set_masked(false, window, cx));
                    }
                }
                InputEvent::Blur => {
                    let should_mask = this
                        .editor
                        .as_mut()
                        .and_then(|f| f.custom_fields.iter_mut().find(|r| r.row_id == row_id))
                        .map(|r| {
                            r.focused = false;
                            r.protected
                        })
                        .unwrap_or(false);
                    if should_mask {
                        state.update(cx, |s, cx| s.set_masked(true, window, cx));
                    }
                }
                InputEvent::Change => {
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {}
            };
            this.on_identity_input_event(SuggestTarget::CustomField(row_id), state, ev, window, cx);
        });
        CustomFieldRow {
            row_id,
            name,
            value: value_input,
            protected,
            focused: false,
            row_bounds: Rc::new(Cell::new(None)),
            opt_bounds: Rc::new(Cell::new(None)),
            _sub,
        }
    }

    /// True if `row_id` is the canonical row for one of `form.template`'s predefined slots.
    /// Deleting such a field would be misleading because empty template slots re-appear on edit.
    fn is_template_owned_custom_field(form: &EditorForm, row_id: u64) -> bool {
        let Some(row) = form.custom_fields.iter().find(|r| r.row_id == row_id) else {
            return false;
        };
        let trimmed = row.name.trim();
        if trimmed.is_empty() || !form.template.owns_custom_field(trimmed) {
            return false;
        }
        // Only protect the first matching row so duplicate imported fields remain deletable.
        form.custom_fields
            .iter()
            .find(|other| same_semantic_field(&other.name, trimmed))
            .is_some_and(|first| first.row_id == row_id)
    }

    fn open_editor_with(
        &mut self,
        editing_id: Option<Uuid>,
        template: EntryTemplate,
        draft: EntryDraft,
        existing_attachments: Vec<keepassz_core::AttachmentInfo>,
        original_explicit_builtin: Option<String>,
        original_custom_icon_id: Option<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let show_username = template.has_username() || !draft.username.trim().is_empty();
        let show_password = template.has_password() || !draft.password.is_empty();
        let has_any_url = !draft.url.trim().is_empty()
            || draft.additional_urls.iter().any(|u| !u.trim().is_empty());
        let show_url = template.has_url() || has_any_url;
        let show_totp = !draft.totp_uri.trim().is_empty();

        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::template_title_placeholder(template))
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
                .placeholder(i18n::template_password_placeholder(template))
                .default_value(draft.password)
        });
        let totp = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("workspace.editor.totp_placeholder"))
                .default_value(draft.totp_uri)
        });

        let mut next_url_row_id = 1u64;
        let mut urls: Vec<EditorUrlRow> = Vec::new();
        if !draft.url.trim().is_empty() {
            let id = next_url_row_id;
            next_url_row_id += 1;
            urls.push(Self::create_editor_url_row(
                id,
                draft.url,
                template.url_placeholder(),
                window,
                cx,
            ));
        }
        for extra in draft.additional_urls {
            if extra.trim().is_empty() {
                continue;
            }
            let id = next_url_row_id;
            next_url_row_id += 1;
            let ph = if urls.is_empty() {
                template.url_placeholder()
            } else {
                "https://another-domain.example.com"
            };
            urls.push(Self::create_editor_url_row(id, extra, ph, window, cx));
        }
        if urls.is_empty() {
            let id = next_url_row_id;
            next_url_row_id += 1;
            urls.push(Self::create_editor_url_row(
                id,
                String::new(),
                template.url_placeholder(),
                window,
                cx,
            ));
        }

        let tag_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("workspace.editor.add_tag_placeholder"))
        });
        let notes = cx.new(|cx| {
            let (min_rows, max_rows) = if template.prominent_notes() {
                (6, 14)
            } else {
                (3, 8)
            };
            TextareaState::new(window, cx)
                .auto_grow(min_rows, max_rows)
                .placeholder(tr("workspace.editor.add_notes_placeholder"))
                .default_value(draft.notes)
        });

        let merged_customs = template.merge_editor_custom_fields(draft.custom_fields);
        let mut custom_fields = Vec::with_capacity(merged_customs.len());
        let mut next_custom_row_id = 1u64;
        let fallback_ph = ts("workspace.editor.custom_field_value_placeholder");
        for row in merged_customs {
            let row_id = next_custom_row_id;
            next_custom_row_id += 1;
            let ph = i18n::custom_field_placeholder(
                template,
                &row.field.name,
                if row.placeholder == "Value" {
                    &fallback_ph
                } else {
                    row.placeholder
                },
            );
            custom_fields.push(Self::create_custom_field_row(
                row_id,
                row.field.name,
                row.field.value,
                ph,
                row.field.protected,
                window,
                cx,
            ));
        }

        let sub_pw = Self::create_password_input_sub(&password, window, cx);
        let sub_username = Self::create_username_input_sub(&username, window, cx);
        let sub_title = cx.subscribe_in(&title, window, |_, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let sub_tag_input =
            cx.subscribe_in(&tag_input, window, |this, state, ev, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    this.commit_editor_tag_input(window, cx);
                }
                InputEvent::Change => {
                    let val = state.read(cx).value();
                    if val.contains(',') || val.contains('、') {
                        this.commit_editor_tag_input(window, cx);
                    } else {
                        cx.notify();
                    }
                }
                InputEvent::Focus => {
                    if let Some(f) = &mut this.editor {
                        f.tag_input_focused = true;
                        cx.notify();
                    }
                }
                InputEvent::Blur => {
                    if let Some(f) = &mut this.editor {
                        f.tag_input_focused = false;
                        cx.notify();
                    }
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
            template,
            favorite: draft.favorite,
            group_id: draft.group_id,
            title,
            username,
            password,
            totp,
            urls,
            next_url_row_id,
            tags: draft.tags,
            tag_input,
            notes,
            custom_fields,
            next_custom_row_id,
            field_options: None,
            attachments,
            next_attachment_row_id,
            original_explicit_builtin,
            original_custom_icon_id,
            icon_choice: EntryIconChoice::Unchanged,
            show_username,
            show_password,
            show_url,
            show_totp,
            show_url_help: false,
            show_group_menu: false,
            show_template_menu: false,
            show_add_field_menu: false,
            show_inline_generator: false,
            tag_input_focused: false,
            identity_pool: Rc::new(self.unlocked.vault.identity_suggestions()),
            identity_suggest: None,
            identity_accepted: None,
            username_bounds: Rc::new(Cell::new(None)),
            _subscriptions: vec![sub_pw, sub_username, sub_title, sub_tag_input],
        });
        cx.notify();
    }

    fn switch_editor_template(
        &mut self,
        new_template: EntryTemplate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.close_field_options(false, window, cx);
        let Some(form) = &self.editor else { return };
        let old_template = form.template;
        if old_template == new_template {
            if let Some(f) = &mut self.editor {
                f.show_template_menu = false;
            }
            cx.notify();
            return;
        }

        let has_username = !form.username.read(cx).value().trim().is_empty();
        let has_password = !form.password.read(cx).value().is_empty();
        let has_url = form
            .urls
            .iter()
            .any(|u| !u.input.read(cx).value().trim().is_empty());

        // Keep every populated custom field plus any non-template custom field; drop unfilled
        // boilerplate slots from the old template before merging slots from `new_template`.
        let retained_customs: Vec<CustomField> = form
            .custom_fields
            .iter()
            .filter_map(|row| {
                let name = row.name.trim().to_string();
                let value = row.value.read(cx).value().to_string();
                if value.trim().is_empty()
                    && (name.is_empty() || old_template.owns_custom_field(&name))
                {
                    return None;
                }
                Some(CustomField {
                    name,
                    value,
                    protected: row.protected,
                })
            })
            .collect();

        let merged = new_template.merge_editor_custom_fields(retained_customs);
        let title_entity = form.title.clone();
        let password_entity = form.password.clone();
        let first_url_entity = form.urls.first().map(|u| u.input.clone());
        let mut next_id = form.next_custom_row_id;
        let mut new_rows = Vec::with_capacity(merged.len());
        let fallback_ph = ts("workspace.editor.custom_field_value_placeholder");
        for item in merged {
            let row_id = next_id;
            next_id += 1;
            let ph = i18n::custom_field_placeholder(
                new_template,
                &item.field.name,
                if item.placeholder == "Value" {
                    &fallback_ph
                } else {
                    item.placeholder
                },
            );
            new_rows.push(Self::create_custom_field_row(
                row_id,
                item.field.name,
                item.field.value,
                ph,
                item.field.protected,
                window,
                cx,
            ));
        }

        title_entity.update(cx, |s, cx| {
            s.set_placeholder(i18n::template_title_placeholder(new_template), window, cx)
        });
        password_entity.update(cx, |s, cx| {
            s.set_placeholder(
                i18n::template_password_placeholder(new_template),
                window,
                cx,
            )
        });
        if let Some(url_entity) = first_url_entity {
            url_entity.update(cx, |s, cx| {
                s.set_placeholder(new_template.url_placeholder(), window, cx)
            });
        }

        if let Some(f) = &mut self.editor {
            f.template = new_template;
            f.show_template_menu = false;
            f.show_group_menu = false;
            f.show_add_field_menu = false;
            f.show_url_help = false;
            f.show_username = new_template.has_username() || has_username;
            f.show_password = new_template.has_password() || has_password;
            f.show_url = new_template.has_url() || has_url;
            if !f.show_password {
                f.show_inline_generator = false;
            }
            f.custom_fields = new_rows;
            f.next_custom_row_id = next_id;
            f.identity_suggest = None;
        }
        cx.notify();
    }

    fn add_editor_custom_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.close_field_options(false, window, cx);
        let row_id = {
            let Some(form) = &mut self.editor else { return };
            let id = form.next_custom_row_id;
            form.next_custom_row_id += 1;
            id
        };
        let row = Self::create_custom_field_row(
            row_id,
            String::new(),
            String::new(),
            tr("workspace.editor.custom_field_value_placeholder"),
            false,
            window,
            cx,
        );
        if let Some(form) = &mut self.editor {
            form.custom_fields.push(row);
        }
        self.open_field_options(row_id, true, window, cx);
    }

    fn open_field_options(
        &mut self,
        row_id: u64,
        is_newly_added: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        let already_same = self
            .editor
            .as_ref()
            .and_then(|f| f.field_options.as_ref())
            .is_some_and(|opts| opts.row_id == row_id);
        if already_same && !is_newly_added {
            self.close_field_options(false, window, cx);
            return;
        }
        if self
            .editor
            .as_ref()
            .is_some_and(|f| f.field_options.is_some())
        {
            self.close_field_options(false, window, cx);
        }

        let Some(current_name) = self.editor.as_ref().and_then(|f| {
            let row = f.custom_fields.iter().find(|r| r.row_id == row_id)?;
            Some(row.name.clone())
        }) else {
            return;
        };

        let name_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(tr("workspace.editor.custom_field_name_placeholder"))
                .default_value(current_name.clone())
        });
        let sub = cx.subscribe_in(
            &name_input,
            window,
            move |this, state, ev, window, cx| match ev {
                InputEvent::Change => {
                    let val = state.read(cx).value().to_string();
                    let update_placeholder = if let Some(f) = &mut this.editor {
                        let tpl = f.template;
                        let fallback = ts("workspace.editor.custom_field_value_placeholder");
                        f.custom_fields
                            .iter_mut()
                            .find(|r| r.row_id == row_id)
                            .map(|r| {
                                r.name = val.clone();
                                let trimmed = val.trim();
                                let ph = i18n::custom_field_placeholder(
                                    tpl,
                                    trimmed,
                                    tpl.placeholder_for_field(trimmed).unwrap_or(&fallback),
                                );
                                (r.value.clone(), ph)
                            })
                    } else {
                        None
                    };
                    if let Some((value_entity, ph)) = update_placeholder {
                        value_entity.update(cx, |s, cx| s.set_placeholder(ph, window, cx));
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.close_field_options(true, window, cx);
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );
        name_input.update(cx, |s, cx| s.focus(window, cx));

        if let Some(f) = &mut self.editor {
            f.show_inline_generator = false;
            f.show_group_menu = false;
            f.show_template_menu = false;
            f.show_add_field_menu = false;
            f.show_url_help = false;
            f.field_options = Some(EditorFieldOptions {
                row_id,
                original_name: current_name,
                name_input,
                is_newly_added,
                _sub: sub,
            });
        }
        cx.notify();
    }

    fn close_field_options(
        &mut self,
        focus_value: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opts = match self.editor.as_mut().and_then(|f| f.field_options.take()) {
            Some(opts) => opts,
            None => return,
        };
        let committed_name = opts.name_input.read(cx).value().trim().to_string();

        let (remove_stub, focus_target, placeholder_update) = {
            let Some(form) = &mut self.editor else {
                return;
            };
            let tpl = form.template;
            if let Some(row) = form
                .custom_fields
                .iter_mut()
                .find(|r| r.row_id == opts.row_id)
            {
                let value_empty = row.value.read(cx).value().trim().is_empty();
                if opts.is_newly_added && committed_name.is_empty() && value_empty {
                    (true, None, None)
                } else {
                    row.name = if committed_name.is_empty() {
                        opts.original_name
                    } else {
                        committed_name
                    };
                    let fallback = ts("workspace.editor.custom_field_value_placeholder");
                    let ph = i18n::custom_field_placeholder(
                        tpl,
                        &row.name,
                        tpl.placeholder_for_field(&row.name).unwrap_or(&fallback),
                    );
                    let value_entity = row.value.clone();
                    (
                        false,
                        focus_value.then(|| value_entity.clone()),
                        Some((value_entity, ph)),
                    )
                }
            } else {
                (false, None, None)
            }
        };

        if remove_stub && let Some(form) = &mut self.editor {
            form.custom_fields.retain(|r| r.row_id != opts.row_id);
        }
        if let Some((value_entity, ph)) = placeholder_update {
            value_entity.update(cx, |s, cx| s.set_placeholder(ph, window, cx));
        }
        if let Some(value_entity) = focus_target {
            value_entity.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// Closes the popovers that a click outside dismisses without losing anything (Field
    /// Options, URL help), as opposed to the generator, which discards its proposal.
    fn close_non_modal_editor_popovers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_field_options(false, window, cx);
        if let Some(f) = &mut self.editor
            && (f.show_url_help || f.identity_suggest.is_some())
        {
            f.show_url_help = false;
            f.identity_suggest = None;
            cx.notify();
        }
    }

    fn delete_editor_custom_field(&mut self, row_id: u64, cx: &mut Context<Self>) {
        self.note_activity();
        let Some(form) = &mut self.editor else { return };
        if Self::is_template_owned_custom_field(form, row_id) {
            return;
        }
        if form
            .field_options
            .as_ref()
            .is_some_and(|opts| opts.row_id == row_id)
        {
            form.field_options = None;
        }
        form.custom_fields.retain(|r| r.row_id != row_id);
        cx.notify();
    }

    fn reorder_editor_custom_field(
        &mut self,
        dragged_row_id: u64,
        target_row_id: u64,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        let Some(form) = &mut self.editor else { return };
        let Some(from_idx) = form
            .custom_fields
            .iter()
            .position(|r| r.row_id == dragged_row_id)
        else {
            return;
        };
        let Some(to_idx) = form
            .custom_fields
            .iter()
            .position(|r| r.row_id == target_row_id)
        else {
            return;
        };
        if from_idx == to_idx {
            return;
        }
        let item = form.custom_fields.remove(from_idx);
        form.custom_fields.insert(to_idx, item);
        cx.notify();
    }

    fn add_editor_url_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        let (row_id, placeholder) = {
            let Some(form) = &mut self.editor else { return };
            form.show_url = true;
            let id = form.next_url_row_id;
            form.next_url_row_id += 1;
            let ph = if form.urls.is_empty() {
                form.template.url_placeholder()
            } else {
                "https://another-domain.example.com"
            };
            (id, ph)
        };
        let row = Self::create_editor_url_row(row_id, String::new(), placeholder, window, cx);
        let focus_input = row.input.clone();
        if let Some(form) = &mut self.editor {
            form.urls.push(row);
        }
        focus_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn remove_editor_url_row(&mut self, row_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        let clear_single = {
            let Some(form) = &mut self.editor else { return };
            if form.urls.len() > 1 {
                form.urls.retain(|u| u.row_id != row_id);
                None
            } else {
                form.show_url = false;
                form.show_url_help = false;
                form.urls.first().map(|u| u.input.clone())
            }
        };
        if let Some(input) = clear_single {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        cx.notify();
    }

    fn pick_editor_attachments(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("workspace.modal.attach_files_prompt")),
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
                                errors.push(
                                    rust_i18n::t!(
                                        "workspace.toast.attachment_exceeds_limit",
                                        name = name,
                                        limit = format_file_size(MAX_ATTACHMENT_BYTES)
                                    )
                                    .into_owned(),
                                );
                                continue;
                            }
                            Err(e) => {
                                errors.push(
                                    rust_i18n::t!(
                                        "workspace.toast.could_not_read_named",
                                        name = name,
                                        error = e
                                    )
                                    .into_owned(),
                                );
                                continue;
                            }
                            Ok(_) => {}
                        }
                        match std::fs::read(&path) {
                            Ok(bytes) => loaded.push((name, bytes)),
                            Err(e) => errors.push(
                                rust_i18n::t!(
                                    "workspace.toast.could_not_read_named",
                                    name = name,
                                    error = e
                                )
                                .into_owned(),
                            ),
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
                        let msg = i18n::t_count(
                            "workspace.toast.attached_files_one",
                            "workspace.toast.attached_files_other",
                            added,
                        );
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
                    this.show_toast(ts("workspace.toast.attachment_unavailable"), cx);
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
                    this.show_toast(
                        rust_i18n::t!("workspace.toast.saved_file", name = name).into_owned(),
                        cx,
                    );
                }
                Err(err) => {
                    this.show_toast(
                        rust_i18n::t!("workspace.toast.failed_save_attachment", error = err)
                            .into_owned(),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    fn open_attachment_preview(&mut self, entry_id: Uuid, name: String, cx: &mut Context<Self>) {
        self.note_activity();
        let Ok(bytes) = self.unlocked.vault.get_attachment_data(entry_id, &name) else {
            self.show_toast(ts("workspace.toast.could_not_load_attachment"), cx);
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
                if this.selected_ids.len() == 1
                    && this.selected_id == Some(entry_id)
                    && this.editor.is_none()
                {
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

    fn add_editor_tag(&mut self, raw: &str, cx: &mut Context<Self>) {
        let trimmed = raw.trim();
        if trimmed.is_empty() || is_internal_tag(trimmed) {
            return;
        }
        // Normalize to existing vault tag casing if an equivalent tag already exists.
        let canonical = self
            .cached_sidebar
            .tags
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(trimmed))
            .map(|t| t.name.clone())
            .unwrap_or_else(|| trimmed.to_string());
        let Some(form) = &mut self.editor else {
            return;
        };
        if !form.tags.iter().any(|t| t.eq_ignore_ascii_case(&canonical)) {
            form.tags.push(canonical);
            cx.notify();
        }
    }

    fn remove_editor_tag(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.note_activity();
        if let Some(form) = &mut self.editor
            && idx < form.tags.len()
        {
            form.tags.remove(idx);
            cx.notify();
        }
    }

    fn commit_editor_tag_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        let raw = match &self.editor {
            Some(form) => form.tag_input.read(cx).value().to_string(),
            None => return,
        };
        if let Some(form) = &self.editor {
            form.tag_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
        for part in raw.split([',', '、']) {
            self.add_editor_tag(part, cx);
        }
        cx.notify();
    }

    fn cancel_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_icon_picker = false;
        self.adding_group = false;
        self.editor = None;
        self.generator
            .update(cx, |g, cx| g.set_can_apply(false, cx));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn save_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.close_field_options(false, window, cx);
        let Some(form) = &self.editor else { return };
        let title = form.title.read(cx).value().trim().to_string();
        if title.is_empty() {
            self.show_toast(ts("workspace.toast.title_required"), cx);
            return;
        }
        let mut tags: Vec<String> = form.tags.clone();
        let pending_tag_text = form.tag_input.read(cx).value().to_string();
        for part in pending_tag_text.split([',', '、']) {
            let trimmed = part.trim();
            if trimmed.is_empty() || is_internal_tag(trimmed) {
                continue;
            }
            let canonical = self
                .cached_sidebar
                .tags
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(trimmed))
                .map(|t| t.name.clone())
                .unwrap_or_else(|| trimmed.to_string());
            if !tags.iter().any(|t| t.eq_ignore_ascii_case(&canonical)) {
                tags.push(canonical);
            }
        }

        let custom_fields: Vec<CustomField> = form
            .custom_fields
            .iter()
            .filter_map(|row| {
                let name = row.name.trim().to_string();
                let value = row.value.read(cx).value().to_string();
                // Omit blank custom fields (including unfilled template slots) so Detail view and
                // other KeePass clients stay free of empty placeholder rows; Edit re-surfaces any
                // missing slots from `form.template`.
                if name.is_empty() || value.trim().is_empty() {
                    return None;
                }
                Some(CustomField {
                    name,
                    value,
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

        let collected_urls: Vec<String> = if form.show_url {
            form.urls
                .iter()
                .map(|row| row.input.read(cx).value().trim().to_string())
                .filter(|u| !u.is_empty())
                .collect()
        } else {
            Vec::new()
        };
        let (primary_url, additional_urls) = match collected_urls.split_first() {
            Some((first, rest)) => (first.clone(), rest.to_vec()),
            None => (String::new(), Vec::new()),
        };

        let draft = EntryDraft {
            title,
            username: if form.show_username {
                form.username.read(cx).value().to_string()
            } else {
                String::new()
            },
            password: if form.show_password {
                form.password.read(cx).value().to_string()
            } else {
                String::new()
            },
            url: primary_url,
            additional_urls,
            totp_uri: if form.show_totp {
                form.totp.read(cx).value().to_string()
            } else {
                String::new()
            },
            notes: form.notes.read(cx).value().to_string(),
            custom_fields,
            attachments: Some(attachments),
            tags,
            favorite: form.favorite,
            group_id: Some(
                form.group_id
                    .unwrap_or_else(|| self.unlocked.vault.root_group_id()),
            ),
            icon_choice: form.icon_choice.clone(),
            template: Some(form.template),
        };
        let editing_id = form.editing_id;

        let result = match editing_id {
            Some(id) => self.unlocked.vault.update_entry(id, draft).map(|()| id),
            None => self.unlocked.vault.add_entry(draft),
        };

        match result {
            Ok(saved_id) => {
                self.select_single(saved_id);
                self.show_icon_picker = false;
                self.adding_group = false;
                self.editor = None;
                self.generator
                    .update(cx, |g, cx| g.set_can_apply(false, cx));
                if matches!(self.filter, SidebarFilter::Trash) {
                    self.set_filter(SidebarFilter::All, window, cx);
                }
                let toast = if editing_id.is_some() {
                    ts("workspace.toast.saved_changes")
                } else {
                    ts("workspace.toast.created_item")
                };
                self.persist_vault(Some(toast), cx);
                window.focus(&self.focus_handle, cx);
            }
            Err(err) => {
                let err_msg = i18n::vault_error_message(&err);
                self.show_toast(
                    rust_i18n::t!("workspace.toast.failed_save_item", error = err_msg).into_owned(),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn confirm_add_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_group_input.read(cx).value().trim().to_string();
        self.adding_group = false;
        self.new_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        if !name.is_empty() {
            let gid = self.unlocked.vault.add_group(name);
            if let Some(form) = &mut self.editor {
                form.group_id = Some(gid);
                form.show_group_menu = false;
            }
            self.persist_vault(Some(ts("workspace.toast.group_created")), cx);
        }
        if self.editor.is_none() {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn toggle_sidebar_collapsed(
        &mut self,
        mutate: impl FnOnce(&mut SidebarCollapsed),
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        mutate(&mut self.sidebar_collapsed);
        cx.emit(WorkspaceEvent::SidebarCollapsedChanged(
            self.sidebar_collapsed,
        ));
        cx.notify();
    }

    fn open_sidebar_menu(
        &mut self,
        target: SidebarMenuTarget,
        x: f32,
        y: f32,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.adding_group = false;
        self.item_context_menu = None;
        self.sidebar_menu = Some(SidebarContextMenu { target, x, y });
        cx.notify();
    }

    fn start_sidebar_rename(
        &mut self,
        target: SidebarRenameTarget,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.sidebar_menu = None;
        self.adding_group = false;
        self.renaming_sidebar = Some(target);
        self.rename_sidebar_input.update(cx, |s, cx| {
            s.set_value(current_name, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        cx.notify();
    }

    fn confirm_sidebar_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.renaming_sidebar.take() else {
            return;
        };
        let new_name = self
            .rename_sidebar_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        self.rename_sidebar_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        window.focus(&self.focus_handle, cx);
        if new_name.is_empty() {
            cx.notify();
            return;
        }
        match target {
            SidebarRenameTarget::Group(gid) => {
                match self.unlocked.vault.rename_group(gid, new_name.clone()) {
                    Ok(()) => {
                        self.persist_vault(
                            Some(
                                rust_i18n::t!("workspace.toast.renamed_group", name = new_name)
                                    .into_owned(),
                            ),
                            cx,
                        );
                        if self.filter == SidebarFilter::Group(gid) {
                            let placeholder = self.search_placeholder_for_current_scope();
                            self.search_placeholder = placeholder.clone();
                            self.search_input.update(cx, |s, cx| {
                                s.set_placeholder(placeholder, window, cx);
                            });
                        }
                    }
                    Err(err) => {
                        self.show_toast(
                            rust_i18n::t!("workspace.toast.could_not_rename_group", error = err)
                                .into_owned(),
                            cx,
                        );
                    }
                }
            }
            SidebarRenameTarget::Tag(old_tag) => {
                if old_tag == new_name {
                    cx.notify();
                    return;
                }
                match self.unlocked.vault.rename_tag(&old_tag, new_name.clone()) {
                    Ok(updated) => {
                        if matches!(&self.filter, SidebarFilter::Tag(t) if t.eq_ignore_ascii_case(&old_tag))
                        {
                            self.filter = SidebarFilter::Tag(new_name.clone());
                            let placeholder = self.search_placeholder_for_current_scope();
                            self.search_placeholder = placeholder.clone();
                            self.search_input.update(cx, |s, cx| {
                                s.set_placeholder(placeholder, window, cx);
                            });
                        }
                        if updated > 0 {
                            self.persist_vault(
                                Some(
                                    rust_i18n::t!("workspace.toast.renamed_tag", name = new_name)
                                        .into_owned(),
                                ),
                                cx,
                            );
                        }
                    }
                    Err(err) => {
                        self.show_toast(
                            rust_i18n::t!("workspace.toast.could_not_rename_tag", error = err)
                                .into_owned(),
                            cx,
                        );
                    }
                }
            }
        }
        cx.notify();
    }

    fn request_delete_group(
        &mut self,
        id: Uuid,
        name: String,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.sidebar_menu = None;
        if count == 0 {
            if let Ok(_) = self.unlocked.vault.delete_group(id, true) {
                if self.filter == SidebarFilter::Group(id) {
                    self.set_filter(SidebarFilter::All, window, cx);
                }
                self.persist_vault(
                    Some(rust_i18n::t!("workspace.toast.deleted_group", name = name).into_owned()),
                    cx,
                );
            }
        } else {
            self.pending_group_delete = Some(PendingGroupDelete { id, name, count });
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn confirm_delete_group(
        &mut self,
        move_to_root: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending_group_delete.take() else {
            return;
        };
        match self.unlocked.vault.delete_group(pending.id, move_to_root) {
            Ok(moved) => {
                if self.filter == SidebarFilter::Group(pending.id) {
                    self.set_filter(SidebarFilter::All, window, cx);
                }
                let toast = if moved == 0 {
                    rust_i18n::t!("workspace.toast.deleted_group", name = pending.name).into_owned()
                } else if move_to_root {
                    if moved == 1 {
                        rust_i18n::t!(
                            "workspace.toast.deleted_group_kept_one",
                            name = pending.name
                        )
                        .into_owned()
                    } else {
                        rust_i18n::t!(
                            "workspace.toast.deleted_group_kept_other",
                            name = pending.name,
                            count = moved
                        )
                        .into_owned()
                    }
                } else if moved == 1 {
                    rust_i18n::t!(
                        "workspace.toast.deleted_group_trashed_one",
                        name = pending.name
                    )
                    .into_owned()
                } else {
                    rust_i18n::t!(
                        "workspace.toast.deleted_group_trashed_other",
                        name = pending.name,
                        count = moved
                    )
                    .into_owned()
                };
                self.persist_vault(Some(toast), cx);
            }
            Err(err) => {
                self.show_toast(
                    rust_i18n::t!("workspace.toast.could_not_delete_group", error = err)
                        .into_owned(),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn handle_entries_drop(
        &mut self,
        ids: &[Uuid],
        target: SidebarDropTarget,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        self.note_activity();
        match target {
            SidebarDropTarget::All => {
                let mut unarchived = 0usize;
                let mut restored = 0usize;
                for &entry_id in ids {
                    let Ok(detail) = self.unlocked.vault.get_entry(entry_id) else {
                        continue;
                    };
                    if detail.in_archive {
                        if self.unlocked.vault.unarchive_entry(entry_id).is_ok() {
                            unarchived += 1;
                        }
                    } else if detail.in_trash
                        && self.unlocked.vault.restore_from_trash(entry_id).is_ok()
                    {
                        restored += 1;
                    }
                }
                let total = unarchived + restored;
                if total > 0 {
                    let toast = if restored == 0 {
                        if unarchived == 1 {
                            ts("workspace.toast.restored_from_archive")
                        } else {
                            rust_i18n::t!(
                                "workspace.toast.restored_from_archive_other",
                                count = unarchived
                            )
                            .into_owned()
                        }
                    } else if total == 1 {
                        ts("workspace.toast.restored_from_trash")
                    } else {
                        rust_i18n::t!("workspace.toast.restored_from_trash_other", count = total)
                            .into_owned()
                    };
                    self.persist_vault(Some(toast), cx);
                }
            }
            SidebarDropTarget::Favorites => {
                let mut changed = 0usize;
                for &entry_id in ids {
                    if let Ok(true) = self.unlocked.vault.set_entry_favorite(entry_id, true) {
                        if let Some(form) = &mut self.editor
                            && form.editing_id == Some(entry_id)
                        {
                            form.favorite = true;
                        }
                        changed += 1;
                    }
                }
                if changed > 0 {
                    let toast = if changed == 1 {
                        ts("workspace.toast.added_to_favorites")
                    } else {
                        rust_i18n::t!("workspace.toast.added_to_favorites_other", count = changed)
                            .into_owned()
                    };
                    self.persist_vault(Some(toast), cx);
                }
            }
            SidebarDropTarget::Group { id: gid, name } => {
                let mut changed = 0usize;
                for &entry_id in ids {
                    if let Ok(true) = self.unlocked.vault.move_entry_to_group(entry_id, gid) {
                        if let Some(form) = &mut self.editor
                            && form.editing_id == Some(entry_id)
                        {
                            form.group_id = Some(gid);
                        }
                        changed += 1;
                    }
                }
                if changed > 0 {
                    let toast = if changed == 1 {
                        rust_i18n::t!("workspace.toast.moved_to_group", name = name).into_owned()
                    } else {
                        rust_i18n::t!(
                            "workspace.toast.moved_to_group_other",
                            count = changed,
                            name = name
                        )
                        .into_owned()
                    };
                    self.persist_vault(Some(toast), cx);
                }
            }
            SidebarDropTarget::Tag(tag) => {
                let mut changed = 0usize;
                for &entry_id in ids {
                    if let Ok(true) = self.unlocked.vault.add_tag_to_entry(entry_id, &tag) {
                        if let Some(form) = &mut self.editor
                            && form.editing_id == Some(entry_id)
                            && !form.tags.iter().any(|t| t.eq_ignore_ascii_case(&tag))
                        {
                            form.tags.push(tag.clone());
                        }
                        changed += 1;
                    }
                }
                if changed > 0 {
                    let toast = if changed == 1 {
                        rust_i18n::t!("workspace.toast.added_tag", tag = tag).into_owned()
                    } else {
                        rust_i18n::t!(
                            "workspace.toast.added_tag_other",
                            count = changed,
                            tag = tag
                        )
                        .into_owned()
                    };
                    self.persist_vault(Some(toast), cx);
                }
            }
            SidebarDropTarget::Archive => {
                self.bulk_archive_entries(ids, cx);
            }
            SidebarDropTarget::Trash => {
                self.bulk_trash_entries(ids, cx);
            }
        }
        cx.notify();
    }

    fn bulk_archive_entries(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        let mut changed = 0usize;
        for &entry_id in ids {
            let Ok(detail) = self.unlocked.vault.get_entry(entry_id) else {
                continue;
            };
            if !detail.in_archive && self.unlocked.vault.archive_entry(entry_id).is_ok() {
                changed += 1;
            }
        }
        if changed > 0 {
            let toast = if changed == 1 {
                ts("workspace.toast.moved_to_archive")
            } else {
                rust_i18n::t!("workspace.toast.moved_to_archive_other", count = changed)
                    .into_owned()
            };
            self.persist_vault(Some(toast), cx);
        }
    }

    fn bulk_unarchive_entries(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        let mut changed = 0usize;
        for &entry_id in ids {
            let Ok(detail) = self.unlocked.vault.get_entry(entry_id) else {
                continue;
            };
            if detail.in_archive && self.unlocked.vault.unarchive_entry(entry_id).is_ok() {
                changed += 1;
            }
        }
        if changed > 0 {
            let toast = if changed == 1 {
                ts("workspace.toast.restored_from_archive")
            } else {
                rust_i18n::t!(
                    "workspace.toast.restored_from_archive_other",
                    count = changed
                )
                .into_owned()
            };
            self.persist_vault(Some(toast), cx);
        }
    }

    fn bulk_trash_entries(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        let mut changed = 0usize;
        for &entry_id in ids {
            let Ok(detail) = self.unlocked.vault.get_entry(entry_id) else {
                continue;
            };
            if !detail.in_trash && self.unlocked.vault.move_to_trash(entry_id).is_ok() {
                changed += 1;
            }
        }
        if changed > 0 {
            let toast = if changed == 1 {
                ts("workspace.toast.moved_to_trash")
            } else {
                rust_i18n::t!("workspace.toast.moved_to_trash_other", count = changed).into_owned()
            };
            self.persist_vault(Some(toast), cx);
        }
    }

    fn bulk_restore_entries(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        let mut changed = 0usize;
        for &entry_id in ids {
            let Ok(detail) = self.unlocked.vault.get_entry(entry_id) else {
                continue;
            };
            if detail.in_trash && self.unlocked.vault.restore_from_trash(entry_id).is_ok() {
                changed += 1;
            }
        }
        if changed > 0 {
            let toast = if changed == 1 {
                ts("workspace.toast.restored_item")
            } else {
                rust_i18n::t!("workspace.toast.restored_from_trash_other", count = changed)
                    .into_owned()
            };
            self.persist_vault(Some(toast), cx);
        }
    }

    fn bulk_delete_permanently(&mut self, ids: &[Uuid], cx: &mut Context<Self>) {
        let mut changed = 0usize;
        for &entry_id in ids {
            if self.unlocked.vault.delete_permanently(entry_id).is_ok() {
                changed += 1;
            }
        }
        if changed > 0 {
            let toast = if changed == 1 {
                ts("workspace.toast.permanently_deleted")
            } else {
                rust_i18n::t!("workspace.toast.permanently_deleted_other", count = changed)
                    .into_owned()
            };
            self.persist_vault(Some(toast), cx);
        }
    }

    fn bulk_remove_tag(&mut self, ids: &[Uuid], tag: &str, cx: &mut Context<Self>) {
        let mut changed = 0usize;
        for &entry_id in ids {
            if let Ok(true) = self.unlocked.vault.remove_tag_from_entry(entry_id, tag) {
                if let Some(form) = &mut self.editor
                    && form.editing_id == Some(entry_id)
                {
                    form.tags.retain(|t| !t.eq_ignore_ascii_case(tag));
                }
                changed += 1;
            }
        }
        if changed > 0 {
            let toast = if changed == 1 {
                rust_i18n::t!("workspace.toast.removed_tag_one", tag = tag).into_owned()
            } else {
                rust_i18n::t!(
                    "workspace.toast.removed_tag_other",
                    tag = tag,
                    count = changed
                )
                .into_owned()
            };
            self.persist_vault(Some(toast), cx);
        }
    }

    fn open_item_context_menu(
        &mut self,
        id: Uuid,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        self.show_menu = false;
        self.show_sort_menu = false;
        self.show_item_menu = false;
        self.sidebar_menu = None;
        self.adding_group = false;
        if !self.selected_ids.contains(&id) {
            self.editor = None;
            self.generator
                .update(cx, |g, cx| g.set_can_apply(false, cx));
            self.select_single(id);
        }
        let ids = {
            let ordered = self.selected_ids_in_order();
            if ordered.is_empty() {
                vec![id]
            } else {
                ordered
            }
        };
        let summaries: Vec<&EntrySummary> = ids
            .iter()
            .filter_map(|eid| self.cached_items.iter().find(|e| e.id == *eid))
            .collect();
        let in_trash = !summaries.is_empty() && summaries.iter().all(|e| e.in_trash);
        let in_archive = !summaries.is_empty() && summaries.iter().all(|e| e.in_archive);
        let common_tags = common_tags_for_entries(summaries.iter().map(|e| e.tags.as_slice()));

        self.item_context_menu = Some(ItemContextMenu {
            ids,
            x,
            y,
            in_trash,
            in_archive,
            common_tags,
            selected_index: None,
            submenu_open: false,
            submenu_index: 0,
        });
        window.focus(&self.item_context_menu_focus, cx);
        cx.notify();
    }

    fn move_item_context_menu_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.item_context_menu else {
            return;
        };
        if menu.submenu_open {
            let tag_len = menu.common_tags.len();
            if tag_len > 0 {
                menu.submenu_index = if delta < 0 {
                    (menu.submenu_index + tag_len - 1) % tag_len
                } else {
                    (menu.submenu_index + 1) % tag_len
                };
            }
        } else {
            let action_len = menu.actions().len();
            if action_len > 0 {
                menu.selected_index = Some(match menu.selected_index {
                    None => {
                        if delta < 0 {
                            action_len - 1
                        } else {
                            0
                        }
                    }
                    Some(i) => {
                        if delta < 0 {
                            (i + action_len - 1) % action_len
                        } else {
                            (i + 1) % action_len
                        }
                    }
                });
                menu.submenu_open = false;
            }
        }
        cx.notify();
    }

    fn close_item_context_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.item_context_menu.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    fn execute_item_context_action(
        &mut self,
        action: ItemMenuAction,
        ids: Vec<Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_activity();
        match action {
            ItemMenuAction::RemoveTagSubmenu => {
                if let Some(menu) = &mut self.item_context_menu {
                    menu.submenu_open = true;
                    menu.submenu_index = 0;
                    cx.notify();
                }
            }
            ItemMenuAction::Archive => {
                self.close_item_context_menu(window, cx);
                self.bulk_archive_entries(&ids, cx);
            }
            ItemMenuAction::Unarchive => {
                self.close_item_context_menu(window, cx);
                self.bulk_unarchive_entries(&ids, cx);
            }
            ItemMenuAction::RemoveSingleTag(tag) => {
                self.close_item_context_menu(window, cx);
                self.bulk_remove_tag(&ids, &tag, cx);
            }
            ItemMenuAction::MoveToTrash => {
                self.close_item_context_menu(window, cx);
                self.bulk_trash_entries(&ids, cx);
            }
            ItemMenuAction::Restore => {
                self.close_item_context_menu(window, cx);
                self.bulk_restore_entries(&ids, cx);
            }
            ItemMenuAction::DeletePermanently => {
                self.close_item_context_menu(window, cx);
                self.bulk_delete_permanently(&ids, cx);
            }
        }
    }

    fn delete_tag_confirmed(&mut self, tag: String, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        self.sidebar_menu = None;
        match self.unlocked.vault.delete_tag(&tag) {
            Ok(updated) => {
                if matches!(&self.filter, SidebarFilter::Tag(t) if t.eq_ignore_ascii_case(&tag)) {
                    self.set_filter(SidebarFilter::All, window, cx);
                }
                if updated > 0 {
                    let msg = if updated == 1 {
                        rust_i18n::t!("workspace.toast.removed_tag_one", tag = tag).into_owned()
                    } else {
                        rust_i18n::t!(
                            "workspace.toast.removed_tag_other",
                            tag = tag,
                            count = updated
                        )
                        .into_owned()
                    };
                    self.persist_vault(Some(msg), cx);
                }
            }
            Err(err) => {
                self.show_toast(
                    rust_i18n::t!("workspace.toast.could_not_delete_tag", error = err).into_owned(),
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn set_sort_field(&mut self, field: SortField, cx: &mut Context<Self>) {
        self.note_activity();
        self.show_sort_menu = false;
        if self.sort != field {
            self.sort = field;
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
            if let Some(folder) = &self.detected_sync_folder {
                let provider = folder.provider.label();
                let label = if self.saving {
                    rust_i18n::t!("workspace.sidebar.folder_saving", provider = provider)
                        .into_owned()
                } else {
                    rust_i18n::t!("workspace.sidebar.folder", provider = provider).into_owned()
                };
                return (label, false);
            }
            let label = if self.saving {
                ts("workspace.sidebar.local_vault_saving")
            } else {
                ts("workspace.sidebar.local_vault")
            };
            return (label, false);
        };
        let backend = i18n::sync_backend_label(prof.backend.kind());
        if self.saving {
            (
                rust_i18n::t!(
                    "workspace.sidebar.backend_saving",
                    backend = backend.as_ref()
                )
                .into_owned(),
                false,
            )
        } else if self.syncing {
            (
                rust_i18n::t!(
                    "workspace.sidebar.backend_syncing",
                    backend = backend.as_ref()
                )
                .into_owned(),
                false,
            )
        } else if self.sync_error.is_some() {
            (
                rust_i18n::t!(
                    "workspace.sidebar.backend_sync_error",
                    backend = backend.as_ref()
                )
                .into_owned(),
                true,
            )
        } else {
            (
                rust_i18n::t!(
                    "workspace.sidebar.backend_synced",
                    backend = backend.as_ref()
                )
                .into_owned(),
                false,
            )
        }
    }

    /// Full-height Left Pane (Enpass-style collapsible sections, always visible, resizable).
    /// Categories and Others items are shown only when non-empty (or actively selected).
    fn render_sidebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sidebar_bg = cx.theme().sidebar;
        let sidebar_border = cx.theme().sidebar_border;
        let muted_fg = cx.theme().muted_foreground;
        let fg = cx.theme().foreground;
        let vault_name = self.unlocked.vault.name().to_string();
        let (sync_subtitle, sync_is_err) = self.sync_status_label();

        let snap = &self.cached_sidebar;
        let collapsed = self.sidebar_collapsed;

        let all_row = self.sidebar_row(
            "nav-all",
            IconName::Inbox,
            &ts("workspace.sidebar.all_items"),
            snap.active_count,
            self.filter == SidebarFilter::All,
            SidebarFilter::All,
            Some(SidebarDropTarget::All),
            cx,
        );
        let fav_row = self.sidebar_row(
            "nav-fav",
            IconName::Star,
            &ts("workspace.sidebar.favorites"),
            snap.favorites_count,
            self.filter == SidebarFilter::Favorites,
            SidebarFilter::Favorites,
            Some(SidebarDropTarget::Favorites),
            cx,
        );

        let category_rows: Vec<_> = snap
            .categories
            .iter()
            .map(|c| {
                let target = SidebarFilter::Category(c.category);
                let active = self.filter == target;
                let label = i18n::category_sidebar_label(c.category);
                self.sidebar_row(
                    &format!("cat-{:?}", c.category),
                    category_icon(c.category),
                    label.as_ref(),
                    c.count,
                    active,
                    target,
                    None,
                    cx,
                )
            })
            .collect();
        let has_categories = !category_rows.is_empty();

        let group_rows: Vec<_> = snap
            .groups
            .iter()
            .map(|g| {
                let is_renaming = self.renaming_sidebar == Some(SidebarRenameTarget::Group(g.id));
                if is_renaming {
                    div()
                        .p_1()
                        .child(Input::new(&self.rename_sidebar_input).small())
                        .into_any_element()
                } else {
                    let target = SidebarFilter::Group(g.id);
                    let active = self.filter == target;
                    self.sidebar_manageable_row(
                        &format!("grp-{}", g.id),
                        IconName::Folder,
                        &g.name,
                        g.count,
                        active,
                        target,
                        SidebarMenuTarget::Group {
                            id: g.id,
                            name: g.name.clone(),
                            count: g.count,
                        },
                        cx,
                    )
                    .into_any_element()
                }
            })
            .collect();

        let has_groups = !group_rows.is_empty();
        let tag_rows: Vec<_> = snap
            .tags
            .iter()
            .map(|t| {
                let is_renaming = matches!(
                    &self.renaming_sidebar,
                    Some(SidebarRenameTarget::Tag(name)) if name.eq_ignore_ascii_case(&t.name)
                );
                if is_renaming {
                    div()
                        .p_1()
                        .child(Input::new(&self.rename_sidebar_input).small())
                        .into_any_element()
                } else {
                    let target = SidebarFilter::Tag(t.name.clone());
                    let active = self.filter == target;
                    self.sidebar_manageable_row(
                        &format!("tag-{}", t.name),
                        IconName::Tag,
                        &t.name,
                        t.count,
                        active,
                        target,
                        SidebarMenuTarget::Tag {
                            name: t.name.clone(),
                            count: t.count,
                        },
                        cx,
                    )
                    .into_any_element()
                }
            })
            .collect();
        let has_tags = !tag_rows.is_empty();

        let show_passkeys = snap.passkeys_count > 0 || self.filter == SidebarFilter::Passkeys;
        let show_totp = snap.totp_count > 0 || self.filter == SidebarFilter::Totp;
        let show_attachments =
            snap.attachments_count > 0 || self.filter == SidebarFilter::Attachments;
        let show_archive = snap.archive_count > 0 || self.filter == SidebarFilter::Archive;
        let show_trash = snap.trash_count > 0 || self.filter == SidebarFilter::Trash;
        let show_others =
            show_passkeys || show_totp || show_attachments || show_archive || show_trash;

        let passkeys_row = show_passkeys.then(|| {
            self.sidebar_row(
                "nav-passkeys",
                IconName::UserRoundKey,
                &ts("workspace.sidebar.passkeys"),
                snap.passkeys_count,
                self.filter == SidebarFilter::Passkeys,
                SidebarFilter::Passkeys,
                None,
                cx,
            )
        });
        let totp_row = show_totp.then(|| {
            self.sidebar_row(
                "nav-totp",
                IconName::Clock,
                &ts("workspace.sidebar.one_time_codes"),
                snap.totp_count,
                self.filter == SidebarFilter::Totp,
                SidebarFilter::Totp,
                None,
                cx,
            )
        });
        let attachments_row = show_attachments.then(|| {
            self.sidebar_row(
                "nav-attachments",
                IconName::Paperclip,
                &ts("workspace.sidebar.attachments"),
                snap.attachments_count,
                self.filter == SidebarFilter::Attachments,
                SidebarFilter::Attachments,
                None,
                cx,
            )
        });
        let archive_row = show_archive.then(|| {
            self.sidebar_row(
                "nav-archive",
                IconName::Archive,
                &ts("workspace.sidebar.archive"),
                snap.archive_count,
                self.filter == SidebarFilter::Archive,
                SidebarFilter::Archive,
                Some(SidebarDropTarget::Archive),
                cx,
            )
        });
        let trash_row = show_trash.then(|| {
            self.sidebar_row(
                "nav-trash",
                IconName::Trash,
                &ts("workspace.sidebar.trash"),
                snap.trash_count,
                self.filter == SidebarFilter::Trash,
                SidebarFilter::Trash,
                Some(SidebarDropTarget::Trash),
                cx,
            )
        });

        let radii = gpui_kit::component::window_corner_radii(window, cx);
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
            // top-left corner has generous breathing room. Whenever window controls live on the
            // top-left (macOS non-fullscreen or left-aligned Linux CSD), they get their own clean
            // top drag strip and `"KeePassZ"` + `⋮` sit one row below.
            .child({
                let top_strip = window_chrome::leading_controls_top_strip(window, cx);
                let has_top_strip = top_strip.is_some();
                div()
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(sidebar_border)
                    .children(top_strip)
                    // Tier 1: quiet brand title + vertical `⋮` menu
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .when(has_top_strip, |el| el.h(px(34.0)))
                            .when(!has_top_strip, |el| el.h(px(44.0)).pt_1())
                            .pl_5()
                            .pr_2p5()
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
                                            this.sidebar_menu = None;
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
                                                crate::palette::palette(cx.theme().is_dark()).danger
                                            } else {
                                                muted_fg
                                            })
                                            .child(SharedString::from(sync_subtitle)),
                                    ),
                            ),
                    ))
            })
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
                    .gap_3()
                    // Primary smart filters
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(all_row)
                            .child(fav_row),
                    )
                    // Categories (100% auto-classified from entry fields)
                    .when(has_categories, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(self.sidebar_section_header(
                                    "sec-categories",
                                    &ts("workspace.sidebar.categories"),
                                    collapsed.categories,
                                    |this, cx| {
                                        this.toggle_sidebar_collapsed(
                                            |s| s.categories = !s.categories,
                                            cx,
                                        );
                                    },
                                    cx,
                                ))
                                .when(!collapsed.categories, |sec| sec.children(category_rows)),
                        )
                    })
                    // Groups (optional KDBX compatibility layer: hidden when empty, rename/delete via menu)
                    .when(has_groups, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(self.sidebar_section_header(
                                    "sec-groups",
                                    &ts("workspace.sidebar.groups"),
                                    collapsed.groups,
                                    |this, cx| {
                                        this.toggle_sidebar_collapsed(|s| s.groups = !s.groups, cx);
                                    },
                                    cx,
                                ))
                                .when(!collapsed.groups, |sec| sec.children(group_rows)),
                        )
                    })
                    // Tags (with rename & delete)
                    .when(has_tags, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(self.sidebar_section_header(
                                    "sec-tags",
                                    &ts("workspace.sidebar.tags"),
                                    collapsed.tags,
                                    |this, cx| {
                                        this.toggle_sidebar_collapsed(|s| s.tags = !s.tags, cx);
                                    },
                                    cx,
                                ))
                                .when(!collapsed.tags, |sec| sec.children(tag_rows)),
                        )
                    })
                    // Others (Enpass-style: Passkeys, One-time Codes, Attachments, Archive, Trash)
                    .when(show_others, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(self.sidebar_section_header(
                                    "sec-others",
                                    &ts("workspace.sidebar.others"),
                                    collapsed.others,
                                    |this, cx| {
                                        this.toggle_sidebar_collapsed(|s| s.others = !s.others, cx);
                                    },
                                    cx,
                                ))
                                .when(!collapsed.others, |sec| {
                                    sec.children(passkeys_row)
                                        .children(totp_row)
                                        .children(attachments_row)
                                        .children(archive_row)
                                        .children(trash_row)
                                }),
                        )
                    }),
            )
    }

    fn sidebar_section_header<F: Fn(&mut Self, &mut Context<Self>) + 'static>(
        &self,
        id: &str,
        label: &str,
        collapsed: bool,
        on_toggle: F,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<F> {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let fg = theme.foreground;
        let sec_group = SharedString::from(format!("sb-sec-{id}"));
        let chevron = if collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };

        div()
            .id(SharedString::from(id.to_string()))
            .group(sec_group.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap_1()
            .px(px(9.0))
            .py_0p5()
            .rounded_md()
            .cursor_pointer()
            .text_color(muted_fg)
            .hover(move |s| s.text_color(fg))
            .on_click(cx.listener(move |this, _, _, cx| {
                on_toggle(this, cx);
            }))
            .child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(15.0))
                    .font_medium()
                    .opacity(0.88)
                    .child(SharedString::from(label.to_string())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.0)
                    .group_hover(sec_group, |s| s.opacity(0.75))
                    .child(Icon::new(chevron).size(px(12.0))),
            )
    }

    fn sidebar_manageable_row(
        &self,
        id: &str,
        icon: IconName,
        label: &str,
        count: usize,
        active: bool,
        target: SidebarFilter,
        menu_target: SidebarMenuTarget,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let sidebar_accent = theme.sidebar_accent;
        let list_hover = theme.list_hover;
        let icon_color = if active { fg } else { muted_fg };
        let row_group = SharedString::from(format!("sb-row-{id}"));
        let menu_target_rc = menu_target.clone();
        let menu_target_btn = menu_target.clone();
        let drop_target = match &menu_target {
            SidebarMenuTarget::Group { id, name, .. } => SidebarDropTarget::Group {
                id: *id,
                name: name.clone(),
            },
            SidebarMenuTarget::Tag { name, .. } => SidebarDropTarget::Tag(name.clone()),
        };
        let menu_open_for_this = self
            .sidebar_menu
            .as_ref()
            .is_some_and(|m| m.target == menu_target);

        div()
            .id(SharedString::from(id.to_string()))
            .group(row_group.clone())
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_2()
            .py_1p5()
            .rounded_md()
            .border_1()
            .border_color(crate::palette::palette(false).transparent)
            .cursor_pointer()
            .text_sm()
            .when(active, |el| el.bg(sidebar_accent))
            .when(!active, |el| el.hover(move |s| s.bg(list_hover)))
            .drag_over::<DraggedEntry>(|style, _, _, cx| {
                let is_dark = cx.theme().is_dark();
                style
                    .bg(crate::palette::palette(is_dark)
                        .teal_tint
                        .opacity(if is_dark { 0.24 } else { 0.14 }))
                    .border_color(cx.theme().primary)
            })
            .on_drop(cx.listener(move |this, drag: &DraggedEntry, window, cx| {
                this.handle_entries_drop(&drag.ids, drop_target.clone(), window, cx);
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set_filter(target.clone(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_sidebar_menu(
                        menu_target_rc.clone(),
                        f32::from(ev.position.x),
                        f32::from(ev.position.y),
                        cx,
                    );
                }),
            )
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
            .child(
                // Fixed-width trailing slot: shows count at rest and swaps cleanly to `⋯` on hover
                // (or while the row's menu is open), keeping label truncation rock-steady.
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_end()
                    .min_w(px(22.0))
                    .h(px(20.0))
                    .flex_shrink_0()
                    .when(count > 0 && !menu_open_for_this, |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(if active { fg } else { muted_fg })
                                .opacity(if active { 0.78 } else { 1.0 })
                                .group_hover(row_group.clone(), |s| s.opacity(0.0))
                                .child(SharedString::from(count.to_string())),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("more-{id}")))
                            .absolute()
                            .right_0()
                            .top_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(20.0))
                            .h(px(20.0))
                            .rounded_md()
                            .cursor_pointer()
                            .text_color(muted_fg)
                            .when(!menu_open_for_this, |el| {
                                el.opacity(0.0).group_hover(row_group, |s| s.opacity(1.0))
                            })
                            .when(menu_open_for_this, |el| el.bg(list_hover).text_color(fg))
                            .hover(move |s| s.bg(list_hover).text_color(fg))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, ev: &gpui_kit::ClickEvent, _, cx| {
                                cx.stop_propagation();
                                let pos = ev.position();
                                this.open_sidebar_menu(
                                    menu_target_btn.clone(),
                                    f32::from(pos.x),
                                    f32::from(pos.y) + 8.0,
                                    cx,
                                );
                            }))
                            .child(Icon::new(IconName::Ellipsis).size(px(14.0))),
                    ),
            )
    }

    fn sidebar_row(
        &self,
        id: &str,
        icon: IconName,
        label: &str,
        count: usize,
        active: bool,
        target: SidebarFilter,
        drop_target: Option<SidebarDropTarget>,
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
            .border_1()
            .border_color(crate::palette::palette(false).transparent)
            .cursor_pointer()
            .text_sm()
            .when(active, |el| el.bg(sidebar_accent))
            .when(!active, |el| el.hover(move |s| s.bg(list_hover)))
            .when_some(drop_target, |el, drop| {
                el.drag_over::<DraggedEntry>(|style, _, _, cx| {
                    let is_dark = cx.theme().is_dark();
                    style
                        .bg(crate::palette::palette(is_dark)
                            .teal_tint
                            .opacity(if is_dark { 0.24 } else { 0.14 }))
                        .border_color(cx.theme().primary)
                })
                .on_drop(cx.listener(
                    move |this, drag: &DraggedEntry, window, cx| {
                        this.handle_entries_drop(&drag.ids, drop.clone(), window, cx);
                    },
                ))
            })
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
        let icon_only_new = visible_w < 460.0;
        let hide_new = visible_w < 250.0;
        // Below this a squeezed search field is just a sliver of border, so drop it. The window
        // is far below its usable size by then.
        let hide_search = visible_w < 330.0;
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let search_focused = self
            .search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let sort_tooltip = rust_i18n::t!(
            "workspace.search.sort_tooltip",
            label = i18n::sort_field_label(self.sort).as_ref()
        )
        .into_owned();
        let p = crate::palette::palette(is_dark);
        let sort_active_bg = p.teal_tint.opacity(if is_dark { 0.24 } else { 0.16 });
        let sort_fg = if self.show_sort_menu {
            if is_dark {
                p.teal_fg_bright
            } else {
                theme.primary
            }
        } else {
            theme.muted_foreground
        };
        let sort_bounds = self.sort_btn_bounds.clone();
        let editing = self.editor.is_some();
        let new_item_disabled = ButtonCustomVariant::new(cx).color(theme.muted_foreground);

        div()
            .flex()
            .items_center()
            .h(px(TOP_BAR_HEIGHT))
            .w_full()
            .overflow_hidden()
            .pl_4()
            .when(!window_chrome::has_trailing_controls(window, cx), |el| {
                // `New Item` wrapper carries 4px padding for its focus ring (12 + 4 = 16px).
                el.pr_3()
            })
            .bg(theme.background)
            .rounded_tr(radii.top_right)
            .border_b_1()
            .border_color(theme.border)
            .child(window_chrome::with_window_drag(
                div().flex_1().min_w(px(8.0)).h_full(),
            ))
            .when(!hide_search, |bar| {
                bar.child(
                    div()
                        // 4px padding around the unified search + sort bar keeps its 3px outer
                        // focus ring inside the `overflow_hidden` clip.
                        .w(px(480.0))
                        .min_w(px(0.0))
                        .max_w(px(560.0))
                        .p(px(4.0))
                        .flex_shrink(1.0)
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .w_full()
                                .h_8()
                                .bg(theme.input_background())
                                .rounded(theme.radius)
                                .border_1()
                                .border_color(if search_focused {
                                    theme.ring
                                } else {
                                    theme.input
                                })
                                .when(search_focused, |el| el.focus_ring_style(window, cx))
                                .child(
                                    div().flex_1().min_w_0().h_full().child(
                                        Input::new(&self.search_input)
                                            .appearance(false)
                                            .h_full()
                                            .cleanable(true)
                                            .prefix(Icon::new(IconName::Search).size_4()),
                                    ),
                                )
                                .child(
                                    div()
                                        .w(px(1.0))
                                        .h(px(16.0))
                                        .flex_shrink_0()
                                        .bg(theme.border),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .flex_shrink_0()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .px(px(2.0))
                                        .child(
                                            canvas(
                                                move |bounds, _, _| {
                                                    sort_bounds.set(Some(bounds));
                                                },
                                                |_, _, _, _| {},
                                            )
                                            .absolute()
                                            .inset_0(),
                                        )
                                        .child(
                                            div()
                                                .rounded(px(4.0))
                                                .when(self.show_sort_menu, |el| {
                                                    el.bg(sort_active_bg)
                                                })
                                                .child(
                                                    Button::new("sort-menu-btn")
                                                        .ghost()
                                                        .xsmall()
                                                        .tab_stop(false)
                                                        .w(px(26.0))
                                                        .h(px(26.0))
                                                        .tooltip(sort_tooltip)
                                                        .icon(
                                                            Icon::new(IconName::ArrowUpDown)
                                                                .size(px(14.5))
                                                                .text_color(sort_fg),
                                                        )
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.note_activity();
                                                            this.show_menu = false;
                                                            this.show_item_menu = false;
                                                            this.show_sort_menu =
                                                                !this.show_sort_menu;
                                                            cx.notify();
                                                        })),
                                                ),
                                        ),
                                ),
                        ),
                )
            })
            .child(window_chrome::with_window_drag(
                div().flex_1().min_w(px(8.0)).h_full(),
            ))
            // A near-zero shrink factor: search (basis 460px) absorbs the squeeze until it is gone,
            // then this gives way (clipped) so the caption-controls reserve is never pushed under
            // the controls in an extremely narrow / highly zoomed window.
            .when(!hide_new, |bar| {
                bar.child(
                    div()
                        .flex_shrink(0.001)
                        .min_w_0()
                        .p(px(4.0))
                        .overflow_hidden()
                        .child(
                            Button::new("toolbar-new-item")
                                .map(|b| {
                                    // Disabled while an editor is open. The stock disabled
                                    // primary is a pale teal; a neutral variant dims to gray so
                                    // the accent stays on live actions (the editor's Save).
                                    if editing {
                                        b.custom(new_item_disabled).disabled(true)
                                    } else {
                                        b.primary()
                                    }
                                })
                                .small()
                                .icon(IconName::Plus)
                                .map(|b| {
                                    let label = tr("workspace.list.new_item");
                                    if icon_only_new {
                                        b.tooltip(label)
                                    } else {
                                        b.label(label)
                                    }
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_new_item_picker(window, cx);
                                })),
                        ),
                )
            })
            .children(window_chrome::trailing_controls_reserve(window, cx))
    }

    fn resume_list_hover(&mut self, cx: &mut Context<Self>) {
        if self.list_hover_pause.take().is_some() {
            cx.notify();
        }
    }

    fn pause_list_hover(&mut self, cx: &mut Context<Self>) {
        const IDLE: Duration = Duration::from_millis(120);
        let deadline = Instant::now() + IDLE;
        // Extend one timer through the gesture and its momentum events.
        if let Some((until, _)) = &mut self.list_hover_pause {
            *until = deadline;
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            let mut delay = IDLE;
            loop {
                cx.background_executor().timer(delay).await;
                let Ok(Some(remaining)) = this.update(cx, |this, cx| {
                    let (until, _) = this.list_hover_pause.as_ref()?;
                    let remaining = until.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        this.resume_list_hover(cx);
                        return None;
                    }
                    Some(remaining)
                }) else {
                    break;
                };
                delay = remaining;
            }
        });
        self.list_hover_pause = Some((deadline, task));
        cx.notify();
    }

    /// Middle Pane: clean virtualized item list (plus tinted search-results bar when searching).
    fn render_item_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let item_count = self.cached_items.len();
        let is_trash = self.filter == SidebarFilter::Trash;
        let query_trimmed = self.query.trim().to_string();
        let is_searching = !query_trimmed.is_empty();
        let has_trash_bar = !is_searching && is_trash && item_count > 0;
        let editing = self.editor.is_some();

        let p = crate::palette::palette(is_dark);
        let search_banner_bg = p.teal_tint.opacity(if is_dark { 0.18 } else { 0.11 });
        let search_banner_fg = p.search_banner_fg;
        let list_top_pad = if is_searching || has_trash_bar {
            px(38.0)
        } else {
            px(8.0)
        };

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.background)
            // Virtualized item rows + vertical scrollbar on scroll.
            .when(item_count == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .p_6()
                        .when(is_searching, |d| d.pt(px(38.0 + 24.0)))
                        .gap_3()
                        .text_center()
                        .child(div().text_sm().text_color(theme.muted_foreground).child(
                            if is_searching {
                                tr("workspace.list.empty_search")
                            } else if is_trash {
                                tr("workspace.list.empty_trash_state")
                            } else {
                                tr("workspace.list.empty_default")
                            },
                        ))
                        .when(!is_trash && !is_searching, |empty| {
                            let is_empty_vault = self.filter == SidebarFilter::All
                                && self.cached_sidebar.active_count == 0;
                            empty.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new("empty-new-item")
                                            .outline()
                                            .small()
                                            .icon(IconName::Plus)
                                            .label(tr("workspace.list.new_item"))
                                            .disabled(editing)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_new_item_picker(window, cx);
                                            })),
                                    )
                                    .when(is_empty_vault, |row| {
                                        row.child(
                                            Button::new("empty-import")
                                                .outline()
                                                .small()
                                                .icon(IconName::FolderOpen)
                                                .label(tr("workspace.list.import_items"))
                                                .disabled(editing)
                                                .on_click(cx.listener(|_, _, _, cx| {
                                                    cx.emit(WorkspaceEvent::OpenSettings(
                                                        SettingsSection::Vault,
                                                    ));
                                                })),
                                        )
                                    }),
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
                                    let muted_fg = theme.muted_foreground;
                                    let list_hover = theme.list_hover;
                                    let hover_enabled = this.list_hover_pause.is_none();
                                    let compact = this.compact_density;
                                    let row_h = EntryRow::slot_height(compact);
                                    let avatar_sz = EntryRow::avatar_size(compact);
                                    let total = this.cached_items.len();
                                    let selected_count = this.selected_ids.len();

                                    range
                                        .filter_map(|ix| {
                                            if ix == total {
                                                let count_label = i18n::t_count(
                                                    "workspace.list.footer_one",
                                                    "workspace.list.footer_other",
                                                    total,
                                                );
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
                                            let is_selected = this.selected_ids.contains(&item.id);
                                            let id = item.id;
                                            let row = EntryRow {
                                                title: item.title.clone().into(),
                                                subtitle: item.subtitle.clone().into(),
                                                icon: item.icon.clone(),
                                                custom_image: this.custom_image_for_entry_icon(
                                                    &item.icon,
                                                    None,
                                                    avatar_sz,
                                                    scale_factor,
                                                    is_dark,
                                                    is_selected,
                                                ),
                                                favorite: item.favorite,
                                                selected: is_selected,
                                                compact,
                                            };
                                            let drag_ids = if is_selected && selected_count > 1 {
                                                this.selected_ids_in_order()
                                            } else {
                                                vec![id]
                                            };
                                            let drag_payload = DraggedEntry {
                                                ids: drag_ids,
                                                row: row.clone(),
                                                width: None,
                                            };
                                            let scroll_handle = this.list_scroll_handle.clone();

                                            Some(
                                                div()
                                                    .h(row_h)
                                                    .px_2()
                                                    .pb_1()
                                                    .child(
                                                        row.render(scale_factor, cx)
                                                            .id(SharedString::from(format!(
                                                                "row-{id}"
                                                            )))
                                                            // The gaps between rows use the arrow, so a
                                                            // moving list would flip the cursor rapidly.
                                                            .when(hover_enabled, |el| el.cursor_pointer())
                                                            .when(hover_enabled && !is_selected, |el| {
                                                                el.hover(move |s| s.bg(list_hover))
                                                            })
                                                            .on_drag(
                                                                drag_payload,
                                                                move |drag, _, _, cx| {
                                                                    let width = scroll_handle
                                                                        .0
                                                                        .borrow()
                                                                        .last_item_size
                                                                        .map(|s| {
                                                                            s.contents.width
                                                                                - px(16.0)
                                                                        });
                                                                    cx.new(|_| DraggedEntry {
                                                                        width,
                                                                        ..drag.clone()
                                                                    })
                                                                },
                                                            )
                                                            .on_mouse_down(
                                                                MouseButton::Right,
                                                                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                                                    cx.stop_propagation();
                                                                    this.open_item_context_menu(
                                                                        id,
                                                                        f32::from(ev.position.x),
                                                                        f32::from(ev.position.y),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                }),
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, ev: &gpui_kit::ClickEvent, window, cx| {
                                                                    this.handle_item_click(
                                                                        id,
                                                                        ev.modifiers(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .into_any_element(),
                                            )
                                        })
                                        .collect()
                                }),
                            )
                            .on_scroll(cx.listener(|this, event: &gpui_kit::ScrollEvent, _, cx| {
                                if event.delta.precise() {
                                    this.pause_list_hover(cx);
                                } else {
                                    this.resume_list_hover(cx);
                                }
                            }))
                            .on_mouse_move(cx.listener(|this, _, _, cx| {
                                this.resume_list_hover(cx);
                            }))
                            .track_scroll(&self.list_scroll_handle)
                            .size_full()
                            .pt(list_top_pad)
                            .pb_2(),
                        )
                        .vertical_scrollbar(&self.list_scroll_handle),
                )
            })
            // Floating top overlays:
            // - Searching: opaque-backed tinted search-results bar (34px tall) + clear `×`
            // - Non-empty Trash: floating Empty Trash pill at top-left
            .when(is_searching, |el| {
                let summary = match item_count {
                    0 => rust_i18n::t!("workspace.search.no_results", query = query_trimmed)
                        .into_owned(),
                    1 => rust_i18n::t!("workspace.search.one_result", query = query_trimmed)
                        .into_owned(),
                    n => rust_i18n::t!(
                        "workspace.search.many_results",
                        count = n,
                        query = query_trimmed
                    )
                    .into_owned(),
                };
                el.child(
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
                                    div().flex_shrink_0().child(
                                        Button::new("clear-search-banner-btn")
                                            .ghost()
                                            .xsmall()
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .tooltip(tr("workspace.search.clear_tooltip"))
                                            .icon(Icon::new(IconName::X).size(px(13.0)))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.clear_search(window, cx);
                                            })),
                                    ),
                                ),
                        ),
                )
            })
            .when(has_trash_bar, |el| {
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
                                .label(tr("workspace.list.empty_trash_btn"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.unlocked.vault.empty_trash();
                                    this.persist_vault(
                                        Some(ts("workspace.toast.trash_emptied")),
                                        cx,
                                    );
                                })),
                        ),
                )
            })
    }

    fn render_right_pane(
        &self,
        scale_factor: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        if self.editor.is_some() {
            return self
                .render_editor(scale_factor, window, cx)
                .into_any_element();
        }
        self.render_detail(scale_factor, window, cx)
            .into_any_element()
    }

    fn render_editor_group_picker(
        &self,
        form: &EditorForm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let list_hover = theme.list_hover;
        let accent = detail_label_color(is_dark);

        let root_id = self.unlocked.vault.root_group_id();
        let selected_group = form.group_id;
        let is_root_selected = selected_group.is_none() || selected_group == Some(root_id);
        let current_group_name = if is_root_selected {
            self.unlocked.vault.name().to_string()
        } else {
            self.cached_sidebar
                .groups
                .iter()
                .find(|g| Some(g.id) == selected_group)
                .map(|g| g.name.clone())
                .unwrap_or_else(|| self.unlocked.vault.name().to_string())
        };

        let show_menu = form.show_group_menu;
        let mut menu_rows: Vec<gpui_kit::AnyElement> = Vec::new();
        if show_menu {
            let root_name = self.unlocked.vault.name().to_string();
            menu_rows.push(
                div()
                    .id("ed-grp-root")
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(fg)
                    .hover(move |s| s.bg(list_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(f) = &mut this.editor {
                            f.group_id = Some(root_id);
                            f.show_group_menu = false;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(
                                Icon::new(IconName::Folder)
                                    .size(px(13.0))
                                    .flex_shrink_0()
                                    .text_color(muted),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .when(is_root_selected, |el| el.font_medium())
                                    .child(SharedString::from(root_name)),
                            ),
                    )
                    .when(is_root_selected, |el| {
                        el.child(
                            Icon::new(IconName::Check)
                                .size(px(13.0))
                                .flex_shrink_0()
                                .text_color(accent),
                        )
                    })
                    .into_any_element(),
            );
            for g in &self.cached_sidebar.groups {
                let gid = g.id;
                let active = selected_group == Some(gid);
                let gname = g.name.clone();
                menu_rows.push(
                    div()
                        .id(SharedString::from(format!("ed-grp-{gid}")))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(move |s| s.bg(list_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(f) = &mut this.editor {
                                f.group_id = Some(gid);
                                f.show_group_menu = false;
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::Folder)
                                        .size(px(13.0))
                                        .flex_shrink_0()
                                        .text_color(muted),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .when(active, |el| el.font_medium())
                                        .child(SharedString::from(gname)),
                                ),
                        )
                        .when(active, |el| {
                            el.child(
                                Icon::new(IconName::Check)
                                    .size(px(13.0))
                                    .flex_shrink_0()
                                    .text_color(accent),
                            )
                        })
                        .into_any_element(),
                );
            }
        }

        let show_template_menu = form.show_template_menu;
        let current_template = form.template;
        let template_rows: Vec<gpui_kit::AnyElement> = if show_template_menu {
            EntryTemplate::ALL
                .into_iter()
                .map(|tpl| {
                    let active = tpl == current_template;
                    div()
                        .id(SharedString::from(format!("ed-tpl-{}", tpl.id())))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(move |s| s.bg(list_hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.switch_editor_template(tpl, window, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(
                                    Icon::new(template_icon(tpl))
                                        .size(px(13.0))
                                        .flex_shrink_0()
                                        .text_color(muted),
                                )
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .when(active, |el| el.font_medium())
                                        .child(i18n::template_label(tpl)),
                                ),
                        )
                        .when(active, |el| {
                            el.child(
                                Icon::new(IconName::Check)
                                    .size(px(13.0))
                                    .flex_shrink_0()
                                    .text_color(accent),
                            )
                        })
                        .into_any_element()
                })
                .collect()
        } else {
            Vec::new()
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("editor-group-trigger")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1p5()
                            .rounded_lg()
                            .bg(theme.secondary)
                            .border_1()
                            .border_color(if show_menu {
                                accent
                            } else {
                                with_alpha(border, 0.75)
                            })
                            .cursor_pointer()
                            .text_xs()
                            .text_color(fg)
                            .hover(move |s| s.bg(list_hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.note_activity();
                                if let Some(f) = &mut this.editor {
                                    f.show_group_menu = !f.show_group_menu;
                                    f.show_template_menu = false;
                                    if !f.show_group_menu {
                                        this.adding_group = false;
                                    }
                                    cx.notify();
                                }
                            }))
                            .child(Icon::new(IconName::Folder).size(px(13.0)).text_color(muted))
                            .child(
                                div()
                                    .font_medium()
                                    .child(SharedString::from(current_group_name)),
                            )
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(12.0))
                                    .text_color(muted),
                            ),
                    )
                    .child(
                        div()
                            .id("editor-template-trigger")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1p5()
                            .rounded_lg()
                            .bg(theme.secondary)
                            .border_1()
                            .border_color(if show_template_menu {
                                accent
                            } else {
                                with_alpha(border, 0.75)
                            })
                            .cursor_pointer()
                            .text_xs()
                            .text_color(fg)
                            .hover(move |s| s.bg(list_hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.note_activity();
                                if let Some(f) = &mut this.editor {
                                    f.show_template_menu = !f.show_template_menu;
                                    f.show_group_menu = false;
                                    this.adding_group = false;
                                    cx.notify();
                                }
                            }))
                            .child(
                                Icon::new(template_icon(current_template))
                                    .size(px(13.0))
                                    .text_color(muted),
                            )
                            .child(
                                div()
                                    .font_medium()
                                    .child(i18n::template_label(current_template)),
                            )
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(12.0))
                                    .text_color(muted),
                            ),
                    ),
            )
            .when(show_template_menu, |el| {
                el.child(
                    grouped_card(theme.popover, border)
                        .w_full()
                        .max_w(px(260.0))
                        .p_1p5()
                        .gap_0p5()
                        .shadow_lg()
                        .occlude()
                        .children(template_rows),
                )
            })
            .when(show_menu, |el| {
                el.child(
                    grouped_card(theme.popover, border)
                        .w_full()
                        .max_w(px(280.0))
                        .p_1p5()
                        .gap_0p5()
                        .shadow_lg()
                        .occlude()
                        .children(menu_rows)
                        .child(div().my_1().child(grouped_divider(border)))
                        .when(!self.adding_group, |menu| {
                            menu.child(
                                div()
                                    .id("ed-grp-new")
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(accent)
                                    .hover(move |s| s.bg(list_hover))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.note_activity();
                                        this.adding_group = true;
                                        this.new_group_input
                                            .update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child(Icon::new(IconName::Plus).size(px(13.0)))
                                    .child(tr("workspace.editor.new_group_ellipsis")),
                            )
                        })
                        .when(self.adding_group, |menu| {
                            menu.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_1p5()
                                    .py_1()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(Input::new(&self.new_group_input).small()),
                                    )
                                    .child(
                                        Button::new("ed-grp-new-ok")
                                            .primary()
                                            .xsmall()
                                            .label(tr("common.add"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.confirm_add_group(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("ed-grp-new-cancel")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::X)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.adding_group = false;
                                                this.new_group_input.update(cx, |s, cx| {
                                                    s.set_value("", window, cx)
                                                });
                                                cx.notify();
                                            })),
                                    ),
                            )
                        }),
                )
            })
    }

    fn render_editor_credentials_card(
        &self,
        form: &EditorForm,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if !form.show_username && !form.show_password && !form.show_totp && !form.show_url {
            return None;
        }
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let border = theme.border;
        let muted = theme.muted_foreground;
        let label_color = detail_label_color(is_dark);

        let pw_val = form.password.read(cx).value();
        let has_pw = !pw_val.is_empty();
        let pw_strength = estimate_strength(pw_val.as_ref());
        let show_gen = form.show_inline_generator;
        let gen_bounds = self.edit_gen_btn_bounds.clone();
        let gen_popover = self.edit_popover_progress.generator.map(|progress| {
            let above = popover_opens_above(
                self.edit_pw_row_bounds.get(),
                GENERATOR_POPOVER_MAX_HEIGHT,
                viewport_h,
            );
            attached_popover(
                "edit-gen-popover",
                above,
                true,
                popover_motion(progress, above).child(self.generator.clone()),
            )
        });

        let mut card = grouped_card(theme.background, border);
        let mut has_prev = false;

        if form.show_username {
            has_prev = true;
            let username_suggest = self.render_identity_suggest(
                form,
                SuggestTarget::Username,
                form.username_bounds.get(),
                viewport_h,
                cx,
            );
            let username_input = self
                .identity_key_capture(SuggestTarget::Username, div(), cx)
                .child(
                    Input::new(&form.username)
                        .appearance(false)
                        .px_0()
                        .py_0()
                        .h(px(24.0))
                        .text_size(px(14.0)),
                );
            card = card.child(
                div().px_4().py_2p5().child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(bounds_tracker(form.username_bounds.clone()))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(label_color)
                                        .child(tr("field.username")),
                                )
                                .child(
                                    Button::new("editor-remove-username")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .tooltip(tr("workspace.editor.remove_username"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.note_activity();
                                            if let Some(f) = &mut this.editor {
                                                f.username.update(cx, |s, cx| {
                                                    s.set_value("", window, cx)
                                                });
                                                f.show_username = false;
                                                f.identity_suggest = None;
                                                cx.notify();
                                            }
                                        })),
                                ),
                        )
                        .child(username_input)
                        .children(username_suggest),
                ),
            );
        }

        if form.show_password {
            if has_prev {
                card = card.child(grouped_divider(border));
            }
            has_prev = true;
            card = card.child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_4()
                    .py_2p5()
                    .child(bounds_tracker(self.edit_pw_row_bounds.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(label_color)
                                    .child(tr("field.password")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .when(has_pw, |row| {
                                        row.child(strength_indicator(pw_strength, muted, is_dark))
                                    })
                                    .child(
                                        Button::new("editor-remove-password")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::X)
                                            .tooltip(tr("workspace.editor.remove_password"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.note_activity();
                                                if let Some(f) = &mut this.editor {
                                                    f.password.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    f.show_password = false;
                                                    f.show_inline_generator = false;
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div().flex_1().min_w_0().child(
                                    Input::new(&form.password)
                                        .appearance(false)
                                        .px_0()
                                        .py_0()
                                        .h(px(24.0))
                                        .text_size(px(14.0)),
                                ),
                            )
                            .child(
                                div()
                                    .relative()
                                    .flex_shrink_0()
                                    .child(
                                        canvas(
                                            move |bounds, _, _| {
                                                gen_bounds.set(Some(bounds));
                                            },
                                            |_, _, _, _| {},
                                        )
                                        .absolute()
                                        .inset_0(),
                                    )
                                    .child(
                                        Button::new("editor-open-gen")
                                            .when(show_gen, |b| b.secondary())
                                            .when(!show_gen, |b| b.ghost())
                                            .xsmall()
                                            .icon(IconName::Sparkles)
                                            .tooltip(tr("workspace.editor.generate_password"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.note_activity();
                                                this.show_generator = false;
                                                let opening = if let Some(f) = &mut this.editor {
                                                    f.show_inline_generator =
                                                        !f.show_inline_generator;
                                                    f.show_inline_generator
                                                } else {
                                                    false
                                                };
                                                if opening {
                                                    this.generator.update(cx, |g, cx| {
                                                        g.set_inline(true, cx);
                                                        g.set_can_apply(true, cx);
                                                        g.regenerate(cx);
                                                    });
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .children(gen_popover),
            );
        }

        if form.show_totp {
            if has_prev {
                card = card.child(grouped_divider(border));
            }
            has_prev = true;
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_4()
                    .py_2p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(label_color)
                                    .child(tr("field.otp")),
                            )
                            .child(
                                Button::new("editor-remove-totp")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .tooltip(tr("workspace.editor.remove_totp"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.note_activity();
                                        if let Some(f) = &mut this.editor {
                                            f.totp.update(cx, |s, cx| s.set_value("", window, cx));
                                            f.show_totp = false;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        Input::new(&form.totp)
                            .appearance(false)
                            .px_0()
                            .py_0()
                            .h(px(24.0))
                            .text_size(px(14.0)),
                    ),
            );
        }

        if form.show_url {
            if has_prev {
                card = card.child(grouped_divider(border));
            }
            let url_count = form.urls.len();
            let show_url_help = form.show_url_help;
            let url_help_bounds = self.edit_url_help_bounds.clone();
            let fg = theme.foreground;

            let header = div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .text_color(label_color)
                                .child(if url_count > 1 {
                                    tr("field.websites")
                                } else {
                                    tr("field.website")
                                }),
                        )
                        .child(
                            div()
                                .relative()
                                .flex_shrink_0()
                                .child(
                                    canvas(
                                        move |bounds, _, _| {
                                            url_help_bounds.set(Some(bounds));
                                        },
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .inset_0(),
                                )
                                .child(
                                    Button::new("editor-url-help")
                                        .when(show_url_help, |b| b.secondary())
                                        .when(!show_url_help, |b| b.ghost())
                                        .xsmall()
                                        .w(px(20.0))
                                        .h(px(20.0))
                                        .tooltip(tr("workspace.editor.url_rules_tooltip"))
                                        .icon(
                                            Icon::new(IconName::CircleQuestionMark)
                                                .size(px(13.0))
                                                .text_color(if show_url_help { fg } else { muted }),
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.note_activity();
                                            this.close_field_options(false, window, cx);
                                            if let Some(f) = &mut this.editor {
                                                f.show_inline_generator = false;
                                                f.show_group_menu = false;
                                                f.show_template_menu = false;
                                                f.show_add_field_menu = false;
                                                f.show_url_help = !f.show_url_help;
                                                cx.notify();
                                            }
                                        })),
                                ),
                        ),
                )
                .when(url_count == 1, |row| {
                    let single_id = form.urls[0].row_id;
                    row.child(
                        Button::new("editor-remove-url")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .tooltip(tr("workspace.editor.remove_website"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove_editor_url_row(single_id, window, cx);
                            })),
                    )
                });

            let mut url_rows_col = div().flex().flex_col().gap_1();
            for (idx, row) in form.urls.iter().enumerate() {
                let row_id = row.row_id;
                let input_entity = row.input.clone();
                if idx > 0 {
                    url_rows_col = url_rows_col.child(
                        div()
                            .h(px(1.0))
                            .w_full()
                            .bg(with_alpha(border, if is_dark { 0.65 } else { 0.8 })),
                    );
                }
                url_rows_col = url_rows_col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&input_entity)
                                    .appearance(false)
                                    .px_0()
                                    .py_0()
                                    .h(px(24.0))
                                    .text_size(px(14.0)),
                            ),
                        )
                        .when(url_count > 1, |r| {
                            r.child(
                                Button::new(SharedString::from(format!("editor-rm-url-{row_id}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::X)
                                    .tooltip(tr("workspace.editor.remove_website"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.remove_editor_url_row(row_id, window, cx);
                                    })),
                            )
                        }),
                );
            }

            let add_url_btn = div()
                .id("editor-add-url-row")
                .flex()
                .items_center()
                .gap_1()
                .self_start()
                .mt_1()
                .py_0p5()
                .cursor_pointer()
                .text_xs()
                .text_color(label_color)
                .hover(|s| s.underline())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.add_editor_url_row(window, cx);
                }))
                .child(Icon::new(IconName::Plus).size(px(12.0)))
                .child(tr("workspace.editor.add_website"));

            let url_help_popover = self.edit_popover_progress.url_help.map(|progress| {
                let above = popover_opens_above(
                    self.edit_url_row_bounds.get(),
                    URL_HELP_MAX_HEIGHT,
                    viewport_h,
                );
                attached_popover(
                    "editor-url-help-popover",
                    above,
                    false,
                    popover_motion(progress, above).child(self.render_url_help_content(cx)),
                )
            });

            card = card.child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_4()
                    .py_2p5()
                    .child(bounds_tracker(self.edit_url_row_bounds.clone()))
                    .child(header)
                    .child(url_rows_col)
                    .child(add_url_btn)
                    .children(url_help_popover),
            );
        }

        Some(card)
    }

    fn render_editor_tags_card(
        &self,
        form: &EditorForm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let label_color = detail_label_color(is_dark);

        let p = crate::palette::palette(is_dark);
        let chip_bg = p.tag_chip;
        let chip_hover_bg = p.tag_chip_hover;
        let suggest_hover_bg = theme.list_hover;

        let tag_query = form.tag_input.read(cx).value().trim().to_lowercase();
        let show_suggestions = form.tag_input_focused || !tag_query.is_empty();
        let suggestions: Vec<String> = if show_suggestions {
            self.cached_sidebar
                .tags
                .iter()
                .filter(|t| {
                    !form
                        .tags
                        .iter()
                        .any(|cur| cur.eq_ignore_ascii_case(&t.name))
                })
                .filter(|t| tag_query.is_empty() || t.name.to_lowercase().contains(&tag_query))
                .take(8)
                .map(|t| t.name.clone())
                .collect()
        } else {
            Vec::new()
        };

        let chips: Vec<_> = form
            .tags
            .iter()
            .enumerate()
            .map(|(idx, tag)| {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_2p5()
                    .pr_1()
                    .py_0p5()
                    .rounded_full()
                    .bg(chip_bg)
                    .text_xs()
                    .text_color(fg)
                    .child(SharedString::from(tag.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("editor-tag-rm-{idx}")))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(16.0))
                            .h(px(16.0))
                            .rounded_full()
                            .cursor_pointer()
                            .text_color(muted)
                            .hover(move |s| s.bg(chip_hover_bg).text_color(fg))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.remove_editor_tag(idx, cx);
                            }))
                            .child(Icon::new(IconName::X).size(px(10.0))),
                    )
            })
            .collect();

        let suggestion_chips: Vec<_> = suggestions
            .into_iter()
            .enumerate()
            .map(|(idx, name)| {
                let name_click = name.clone();
                div()
                    .id(SharedString::from(format!("editor-tag-sug-{idx}")))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |s| s.bg(suggest_hover_bg).text_color(fg))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.note_activity();
                            this.add_editor_tag(&name_click, cx);
                            if let Some(f) = &this.editor {
                                f.tag_input.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            cx.notify();
                        }),
                    )
                    .child(Icon::new(IconName::Plus).size(px(10.0)))
                    .child(SharedString::from(name))
            })
            .collect();

        grouped_card(theme.background, border)
            // Tags row (inline chips + borderless input; suggestions appear only on focus/typing)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .px_4()
                    .py_2p5()
                    .child(
                        div()
                            .text_xs()
                            .text_color(label_color)
                            .child(tr("field.tags")),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .children(chips)
                            .child(
                                div().flex_1().min_w(px(120.0)).child(
                                    Input::new(&form.tag_input)
                                        .appearance(false)
                                        .px_0()
                                        .py_0()
                                        .h(px(22.0))
                                        .text_size(px(13.0)),
                                ),
                            ),
                    )
                    .when(!suggestion_chips.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_1()
                                .pt_1()
                                .children(suggestion_chips),
                        )
                    }),
            )
    }

    fn render_editor_custom_fields_card(
        &self,
        form: &EditorForm,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let border = theme.border;
        let muted = theme.muted_foreground;
        let hover_bg = theme.list_hover;
        let label_color = detail_label_color(is_dark);
        let custom_field_count = form.custom_fields.len();
        let active_opt_row_id = form.field_options.as_ref().map(|o| o.row_id);

        let grip_idle = with_alpha(muted, if is_dark { 0.36 } else { 0.32 });
        let grip_hover = with_alpha(muted, if is_dark { 0.88 } else { 0.78 });

        let mut card = grouped_card(theme.background, border);
        for (idx, row) in form.custom_fields.iter().enumerate() {
            if idx > 0 {
                card = card.child(grouped_divider(border));
            }
            let row_id = row.row_id;
            let value_state = row.value.clone();
            let opt_bounds = row.opt_bounds.clone();
            let is_first = idx == 0;
            let is_last = idx + 1 == custom_field_count;
            let is_opt_open = active_opt_row_id == Some(row_id);
            let row_group: SharedString = format!("cf-row-grp-{row_id}").into();
            let display_name = if row.name.trim().is_empty() {
                ts("workspace.editor.untitled_field")
            } else {
                i18n::custom_field_display_label(&row.name).to_string()
            };
            let is_unnamed = row.name.trim().is_empty();
            let drag_payload = DraggedCustomField {
                row_id,
                from_idx: idx,
                label: display_name.clone(),
            };
            let options_popover = is_opt_open
                .then_some(self.edit_popover_progress.field_options)
                .flatten()
                .and_then(|progress| {
                    let content = self.render_field_options_content(form, row_id, cx)?;
                    let above = popover_opens_above(
                        row.row_bounds.get(),
                        FIELD_OPTIONS_MAX_HEIGHT,
                        viewport_h,
                    );
                    Some(attached_popover(
                        SharedString::from(format!("cf-options-popover-{row_id}")),
                        above,
                        true,
                        popover_motion(progress, above).child(content),
                    ))
                });
            let suggest_target = SuggestTarget::CustomField(row_id);
            let value_suggest = self.render_identity_suggest(
                form,
                suggest_target,
                row.row_bounds.get(),
                viewport_h,
                cx,
            );
            let value_input = self.identity_key_capture(suggest_target, div(), cx).child(
                Input::new(&value_state)
                    .appearance(false)
                    .px_0()
                    .py_0()
                    .h(px(24.0))
                    .text_size(px(14.0)),
            );

            let row_el = div()
                .id(SharedString::from(format!("cf-row-{row_id}")))
                .group(row_group.clone())
                .relative()
                .flex()
                .items_center()
                .gap_2p5()
                .px_4()
                .pt(px(10.0))
                .pb(px(10.0))
                .child(bounds_tracker(row.row_bounds.clone()))
                .when(is_first, |el| el.rounded_tl(px(11.0)).rounded_tr(px(11.0)))
                .when(is_last, |el| el.rounded_bl(px(11.0)).rounded_br(px(11.0)))
                .drag_over::<DraggedCustomField>(move |style, drag, _, cx| {
                    if drag.from_idx == idx {
                        return style;
                    }
                    let dark = cx.theme().is_dark();
                    let tint = crate::palette::palette(dark).teal_tint.opacity(if dark {
                        0.14
                    } else {
                        0.08
                    });
                    let primary = cx.theme().primary;
                    if idx < drag.from_idx {
                        style
                            .pt(px(8.0))
                            .border_t_2()
                            .border_color(primary)
                            .bg(tint)
                    } else {
                        style
                            .pb(px(8.0))
                            .border_b_2()
                            .border_color(primary)
                            .bg(tint)
                    }
                })
                .on_drop(cx.listener(move |this, drag: &DraggedCustomField, _, cx| {
                    this.reorder_editor_custom_field(drag.row_id, row_id, cx);
                }))
                .when(custom_field_count > 1, |el| {
                    let row_group_bars = row_group.clone();
                    let bar = |bar_color, hover_color, grp: SharedString| {
                        div()
                            .w(px(12.0))
                            .h(px(1.5))
                            .rounded_full()
                            .bg(bar_color)
                            .group_hover(grp, move |s| s.bg(hover_color))
                    };
                    el.child(
                        div()
                            .id(SharedString::from(format!("cf-drag-{row_id}")))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(2.5))
                            .w(px(22.0))
                            .h(px(28.0))
                            .rounded_md()
                            .flex_shrink_0()
                            .cursor_grab()
                            .hover(move |s| s.bg(hover_bg))
                            .active(|s| s.cursor_grabbing())
                            .tooltip(|window, cx| {
                                Tooltip::new(tr("workspace.editor.drag_to_reorder"))
                                    .build(window, cx)
                            })
                            .on_drag(drag_payload, |drag, _, _, cx| cx.new(|_| drag.clone()))
                            .child(bar(grip_idle, grip_hover, row_group_bars.clone()))
                            .child(bar(grip_idle, grip_hover, row_group_bars.clone()))
                            .child(bar(grip_idle, grip_hover, row_group_bars)),
                    )
                })
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id(SharedString::from(format!("cf-label-{row_id}")))
                                .self_start()
                                .max_w_full()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(if is_unnamed { muted } else { label_color })
                                .hover(|s| s.underline())
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_field_options(row_id, false, window, cx);
                                }))
                                .child(SharedString::from(display_name)),
                        )
                        .child(value_input)
                        .children(value_suggest),
                )
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    opt_bounds.set(Some(bounds));
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .inset_0(),
                        )
                        .child(
                            Button::new(SharedString::from(format!("cf-opt-{row_id}")))
                                .when(is_opt_open, |b| b.secondary())
                                .when(!is_opt_open, |b| b.ghost())
                                .xsmall()
                                .tooltip(tr("workspace.editor.field_options"))
                                .icon(IconName::Ellipsis)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_field_options(row_id, false, window, cx);
                                })),
                        ),
                )
                .children(options_popover);

            card = card.child(row_el);
        }
        card
    }

    fn render_editor_attachments_card(
        &self,
        form: &EditorForm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;

        let mut card = grouped_card(theme.secondary, border);
        for (idx, att) in form.attachments.iter().enumerate() {
            if idx > 0 {
                card = card.child(grouped_divider(border));
            }
            let row_id = att.row_id;
            let file_icon = match classify_attachment(&att.name) {
                AttachmentKind::Image => IconName::Image,
                AttachmentKind::Text => IconName::FileText,
                AttachmentKind::Binary => IconName::File,
            };
            let size_text = format_file_size(att.size);
            let is_new = att.new_data.is_some();

            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .py_2p5()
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
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(att.name.clone())),
                                    )
                                    .child(div().text_xs().text_color(muted).child(
                                        SharedString::from(if is_new {
                                            rust_i18n::t!(
                                                "workspace.editor.pending_save",
                                                size = size_text
                                            )
                                            .into_owned()
                                        } else {
                                            size_text
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("ed-att-del-{row_id}")))
                            .ghost()
                            .xsmall()
                            .tooltip(tr("workspace.editor.remove_attachment"))
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(f) = &mut this.editor {
                                    f.attachments.retain(|a| a.row_id != row_id);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        card
    }

    fn render_editor_add_bar(
        &self,
        form: &EditorForm,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let accent = detail_label_color(is_dark);
        let hover_bg = theme.list_hover;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;

        #[derive(Clone, Copy)]
        enum MissingStdField {
            Username,
            Password,
            Website,
            Totp,
        }
        let mut missing_std: Vec<(MissingStdField, &'static str, IconName, SharedString)> =
            Vec::new();
        if !form.show_username {
            missing_std.push((
                MissingStdField::Username,
                "username",
                IconName::User,
                tr("field.username"),
            ));
        }
        if !form.show_password {
            missing_std.push((
                MissingStdField::Password,
                "password",
                IconName::KeyRound,
                tr("field.password"),
            ));
        }
        if !form.show_url {
            missing_std.push((
                MissingStdField::Website,
                "website",
                IconName::Globe,
                tr("field.website"),
            ));
        }
        if !form.show_totp {
            missing_std.push((
                MissingStdField::Totp,
                "totp",
                IconName::Clock,
                tr("field.otp"),
            ));
        }
        let single_missing = if missing_std.len() == 1 {
            Some(missing_std[0].clone())
        } else {
            None
        };
        let multi_missing = missing_std.len() > 1;
        let show_add_menu = multi_missing && form.show_add_field_menu;

        let action_btn = |id: &'static str, icon: IconName, label: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_1p5()
                .px_3()
                .py_1p5()
                .rounded_lg()
                .cursor_pointer()
                .text_xs()
                .text_color(accent)
                .hover(move |s| s.bg(hover_bg))
                .child(Icon::new(icon).size(px(13.0)))
                .child(label)
        };

        let activate_std = |kind: MissingStdField,
                            this: &mut Self,
                            window: &mut Window,
                            cx: &mut Context<Self>| {
            this.note_activity();
            if let Some(f) = &mut this.editor {
                f.show_add_field_menu = false;
                match kind {
                    MissingStdField::Username => {
                        f.show_username = true;
                        f.username.update(cx, |s, cx| s.focus(window, cx));
                    }
                    MissingStdField::Password => {
                        f.show_password = true;
                        f.password.update(cx, |s, cx| s.focus(window, cx));
                    }
                    MissingStdField::Website => {
                        f.show_url = true;
                        if let Some(first) = f.urls.first() {
                            first.input.update(cx, |s, cx| s.focus(window, cx));
                        }
                    }
                    MissingStdField::Totp => {
                        f.show_totp = true;
                        f.totp.update(cx, |s, cx| s.focus(window, cx));
                    }
                }
                cx.notify();
            }
        };

        let add_menu_rows: Vec<_> = if show_add_menu {
            missing_std
                .iter()
                .map(|(kind, id_key, icon, label)| {
                    let kind = *kind;
                    let icon = *icon;
                    div()
                        .id(SharedString::from(format!("editor-add-std-{id_key}")))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(fg)
                        .hover(move |s| s.bg(hover_bg))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            activate_std(kind, this, window, cx);
                        }))
                        .child(Icon::new(icon).size(px(13.0)).text_color(muted))
                        .child(label.clone())
                })
                .collect()
        } else {
            Vec::new()
        };

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .when_some(single_missing, |row, (kind, _, icon, label)| {
                        row.child(action_btn("editor-add-single-std", icon, label).on_click(
                            cx.listener(move |this, _, window, cx| {
                                activate_std(kind, this, window, cx);
                            }),
                        ))
                    })
                    .child(
                        action_btn(
                            "editor-add-custom-field",
                            IconName::Plus,
                            tr("workspace.editor.custom_field"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(f) = &mut this.editor {
                                f.show_add_field_menu = false;
                            }
                            this.add_editor_custom_field(window, cx);
                        })),
                    )
                    .when(multi_missing, |row| {
                        row.child(
                            div()
                                .id("editor-add-more-std")
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_3()
                                .py_1p5()
                                .rounded_lg()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(accent)
                                .when(show_add_menu, |el| el.bg(hover_bg))
                                .hover(move |s| s.bg(hover_bg))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.note_activity();
                                    if let Some(f) = &mut this.editor {
                                        f.show_add_field_menu = !f.show_add_field_menu;
                                        cx.notify();
                                    }
                                }))
                                .child(Icon::new(IconName::Plus).size(px(13.0)))
                                .child(tr("workspace.editor.more_fields"))
                                .child(Icon::new(IconName::ChevronDown).size(px(11.5))),
                        )
                    })
                    .child(
                        action_btn(
                            "editor-attach-file",
                            IconName::Paperclip,
                            tr("workspace.editor.attach_file"),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(f) = &mut this.editor {
                                f.show_add_field_menu = false;
                            }
                            this.pick_editor_attachments(cx);
                        })),
                    ),
            )
            .when(show_add_menu, |el| {
                el.child(
                    grouped_card(theme.popover, border)
                        .w_full()
                        .max_w(px(220.0))
                        .p_1p5()
                        .gap_0p5()
                        .shadow_lg()
                        .occlude()
                        .children(add_menu_rows),
                )
            })
    }

    fn render_editor(
        &self,
        scale_factor: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let viewport_h = f32::from(window.viewport_size().height);
        let form = self.editor.as_ref().expect("editor checked");
        let group_picker = self.render_editor_group_picker(form, cx);
        let creds_card = self.render_editor_credentials_card(form, viewport_h, cx);
        let tags_card = self.render_editor_tags_card(form, cx);
        let has_custom_fields = !form.custom_fields.is_empty();
        let custom_fields_card =
            has_custom_fields.then(|| self.render_editor_custom_fields_card(form, viewport_h, cx));
        let has_attachments = !form.attachments.is_empty();
        let attachments_card =
            has_attachments.then(|| self.render_editor_attachments_card(form, cx));
        let add_bar = self.render_editor_add_bar(form, cx);

        let form = self.editor.as_ref().expect("editor checked");
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let label_color = detail_label_color(is_dark);

        let preview_title = form.title.read(cx).value().to_string();
        let preview_url = if form.show_url {
            form.urls
                .iter()
                .map(|r| r.input.read(cx).value().trim().to_string())
                .find(|u| !u.is_empty())
                .unwrap_or_default()
        } else {
            String::new()
        };
        let preview_username = if form.show_username {
            form.username.read(cx).value().to_string()
        } else {
            String::new()
        };
        let preview_has_pw = form.show_password && !form.password.read(cx).value().is_empty();
        let preview_template = form.template;
        let preview_custom_fields: Vec<CustomField> = form
            .custom_fields
            .iter()
            .filter_map(|row| {
                let name = row.name.trim().to_string();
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
                resolve_entry_icon_with_template(
                    None,
                    None,
                    Some(preview_template),
                    &preview_title,
                    &preview_url,
                    &preview_username,
                    preview_has_pw,
                    &preview_custom_fields,
                ),
                None,
            ),
            EntryIconChoice::Unchanged => {
                let resolved = resolve_entry_icon_with_template(
                    form.original_explicit_builtin.as_deref(),
                    form.original_custom_icon_id,
                    Some(preview_template),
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
        let p = crate::palette::palette(is_dark);
        let icon_badge_bg = p.input_bg;
        let title_surface = theme.secondary;

        let is_editing = form.editing_id.is_some();
        let banner_title: SharedString = if is_editing {
            tr("workspace.editor.editing")
        } else {
            SharedString::from(
                rust_i18n::t!(
                    "workspace.editor.new_template",
                    template = i18n::template_label(form.template).as_ref()
                )
                .into_owned(),
            )
        };
        let edit_banner_bg = p.teal_tint.opacity(if is_dark { 0.14 } else { 0.09 });

        let header_actions = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_shrink_0()
            .child(
                Button::new("editor-cancel")
                    .label(tr("common.cancel"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.cancel_editor(window, cx);
                    })),
            )
            .child(
                Button::new("editor-save")
                    .primary()
                    .icon(IconName::Check)
                    .label(tr("common.save"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_editor(window, cx);
                    })),
            );

        let notes_card = grouped_card(theme.secondary, theme.border)
            .px_4()
            .py_3()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .text_color(label_color)
                    .child(tr("field.notes")),
            )
            .child(Textarea::new(&form.notes).appearance(false).px_0().py_0());

        // 1Password-style fixed top Editing bar (matching Search results banner) so Cancel / Save
        // stay stably pinned across all pane widths without ever wrapping against the Hero row.
        let workspace = cx.entity().downgrade();
        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.background)
            // Scrolling is a click outside by other means: close the non-modal popovers rather
            // than let them trail a row that leaves the view.
            .child(scroll_observer(move |window, cx| {
                let _ = workspace.update(cx, |this, cx| {
                    this.close_non_modal_editor_popovers(window, cx);
                });
            }))
            .child(
                div()
                    .h(px(48.0))
                    .flex_shrink_0()
                    .w_full()
                    .bg(theme.background)
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .size_full()
                            .px_7()
                            .bg(edit_banner_bg)
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .text_color(label_color)
                                    .child(banner_title),
                            )
                            .child(header_actions),
                    ),
            )
            .child(
                div()
                    .id("editor-scroll")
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
                            .max_w(px(680.0))
                            .gap_4()
                            // Clean Hero row (icon + full-width title input, never squeezed by buttons)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3p5()
                                    .w_full()
                                    .min_w_0()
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
                                            .px_3()
                                            .py_1p5()
                                            .rounded(px(10.0))
                                            .bg(title_surface)
                                            .border_1()
                                            .border_color(theme.border)
                                            .child(
                                                Input::new(&form.title)
                                                    .appearance(false)
                                                    .px_0()
                                                    .py_0()
                                                    .h(px(28.0))
                                                    .text_size(px(17.5))
                                                    .font_semibold(),
                                            ),
                                    ),
                            )
                            .child(group_picker)
                            .when_some(creds_card, |col, card| col.child(card))
                            .when_some(custom_fields_card, |col, card| col.child(card))
                            .child(notes_card)
                            .child(tags_card)
                            .when_some(attachments_card, |col, card| col.child(card))
                            .child(add_bar)
                            .with_animation(
                                "editor-form-enter",
                                Animation::new(Duration::from_millis(140))
                                    .with_easing(ease_out_cubic),
                                |el, delta| el.opacity(0.65 + 0.35 * delta),
                            ),
                    ),
            )
    }

    fn render_detail(
        &self,
        scale_factor: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let selected_count = self.selected_ids.len();
        let detail: Option<EntryDetail> = (selected_count == 1)
            .then(|| {
                self.selected_id
                    .and_then(|id| self.unlocked.vault.get_entry(id).ok())
            })
            .flatten();

        let root = div()
            .flex()
            .flex_col()
            .size_full()
            .min_w_0()
            .bg(theme.background);

        if selected_count > 1 {
            let count_text =
                rust_i18n::t!("workspace.list.selected_count", count = selected_count).into_owned();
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
                            .text_color(theme.muted_foreground)
                            .opacity(0.45),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .opacity(0.75)
                            .child(SharedString::from(count_text)),
                    ),
            );
        }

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
                    .child(div().text_sm().text_color(theme.muted_foreground).child(
                        if cfg!(target_os = "macos") {
                            tr("workspace.detail.empty_hint_macos")
                        } else {
                            tr("workspace.detail.empty_hint_other")
                        },
                    )),
            );
        };

        let entry_id = entry.id;
        let pw_plain = entry.password.expose_secret().to_string();
        let pw_strength = estimate_strength(&pw_plain);

        let row_colors = DetailRowColors::new(cx);
        let label_color = row_colors.label;
        let p = crate::palette::palette(is_dark);
        let tag_chip_bg = p.tag_chip;
        let tag_chip_hover_bg = p.tag_chip_hover;
        let tag_chip_active_bg = p.tag_chip_active;
        let disambig_features = disambiguated_font_features();
        let tabular_features = tabular_font_features();

        let has_user = !entry.username.is_empty();
        let has_pw = !pw_plain.is_empty();
        let has_totp = entry.totp.is_some();
        let mut all_detail_urls: Vec<String> = Vec::with_capacity(1 + entry.additional_urls.len());
        if !entry.url.is_empty() {
            all_detail_urls.push(entry.url.clone());
        }
        all_detail_urls.extend(entry.additional_urls.iter().cloned());
        let has_url = !all_detail_urls.is_empty();
        let has_primary_creds = has_user || has_pw || has_totp;

        // Separate single-line structured custom fields (border-only card, click-to-copy) from
        // multi-line custom fields (tinted selectable note blocks, like KDBX Notes).
        let (single_custom_fields, multiline_custom_fields): (Vec<_>, Vec<_>) = entry
            .custom_fields
            .iter()
            .enumerate()
            .partition(|(_, cf)| !cf.value.contains('\n'));
        let has_single_custom_fields = !single_custom_fields.is_empty();

        let custom_rows: Vec<_> = single_custom_fields
            .into_iter()
            .map(|(idx, cf)| {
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
                let display_name = i18n::custom_field_display_label(&cf_name);
                let copy_label = display_name.to_string();
                let copy_val = cf_val.clone();
                let has_val = !cf_val.is_empty();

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

                let body = div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .w_full()
                    .min_w_0()
                    .child(div().text_xs().text_color(label_color).child(display_name))
                    .child(value_el);

                let mut row = DetailActionRow::new(format!("cf-{idx}"), row_colors, body);

                if has_val {
                    row = row.primary_action(
                        tr("common.copy"),
                        cx.listener(move |this, _, _, cx| {
                            this.record_entry_usage(entry_id, cx);
                            this.copy_secret(&copy_label, copy_val.clone(), cf_prot, cx);
                        }),
                    );
                    if cf_prot && revealed {
                        row = row.outside_trailing(DetailRowButton::new(
                            format!("cf-rev-{idx}"),
                            IconName::EyeOff,
                            18.0,
                            tr("workspace.detail.hide"),
                            cx.listener(move |this, _, _, cx| {
                                this.note_activity();
                                this.revealed_custom_fields.remove(&reveal_key);
                                cx.notify();
                            }),
                        ));
                    } else if cf_prot {
                        row = row.overlay_button(DetailRowButton::new(
                            format!("cf-rev-{idx}"),
                            IconName::Eye,
                            18.0,
                            tr("workspace.detail.show"),
                            cx.listener(move |this, _, _, cx| {
                                this.note_activity();
                                this.revealed_custom_fields.insert(reveal_key.clone());
                                cx.notify();
                            }),
                        ));
                    }
                }
                row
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
                let display_name = i18n::custom_field_display_label(&cf_name);
                let copy_label = display_name.to_string();
                let copy_val = cf_val.clone();

                let sel_id = {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    entry_id.hash(&mut hasher);
                    cf_name.hash(&mut hasher);
                    cf_val.hash(&mut hasher);
                    SharedString::from(format!("cf-ml-text-{:x}", hasher.finish()))
                };

                let body = if revealed {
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
                };

                let copy_btn = DetailRowButton::new(
                    format!("cf-ml-copy-{idx}"),
                    IconName::Copy,
                    if hide_in_header { 15.0 } else { 16.0 },
                    tr("common.copy"),
                    cx.listener(move |this, _, _, cx| {
                        this.record_entry_usage(entry_id, cx);
                        this.copy_secret(&copy_label, copy_val.clone(), cf_prot, cx);
                    }),
                );

                let card = DetailNoteCard::new(
                    format!("cf-ml-{idx}"),
                    display_name,
                    row_colors,
                    body,
                    copy_btn,
                );
                if hide_in_header {
                    card.header_hide_button(DetailRowButton::new(
                        format!("cf-ml-rev-{idx}"),
                        IconName::EyeOff,
                        15.0,
                        tr("workspace.detail.hide"),
                        cx.listener(move |this, _, _, cx| {
                            this.note_activity();
                            this.revealed_custom_fields.remove(&reveal_key);
                            cx.notify();
                        }),
                    ))
                } else if cf_prot {
                    card.overlay_extra_button(DetailRowButton::new(
                        format!("cf-ml-rev-{idx}"),
                        IconName::Eye,
                        16.0,
                        tr("workspace.detail.show"),
                        cx.listener(move |this, _, _, cx| {
                            this.note_activity();
                            this.revealed_custom_fields.insert(reveal_key.clone());
                            cx.notify();
                        }),
                    ))
                } else {
                    card
                }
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
                        .w(px(HERO_ACTION_BOX))
                        .h(px(HERO_ACTION_BOX))
                        .tooltip(tr("common.edit"))
                        .icon(Icon::new(IconName::Pencil).size(px(HERO_ACTION_GLYPH)))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.show_item_menu = false;
                            this.open_edit_selected(window, cx);
                        })),
                )
                .child(
                    Button::new("detail-fav")
                        .ghost()
                        .w(px(HERO_ACTION_BOX))
                        .h(px(HERO_ACTION_BOX))
                        .tooltip(if entry.favorite {
                            tr("workspace.detail.remove_from_favorites")
                        } else {
                            tr("workspace.detail.add_to_favorites")
                        })
                        .icon(
                            Icon::new(if entry.favorite {
                                IconName::StarFill
                            } else {
                                IconName::Star
                            })
                            .size(px(HERO_ACTION_GLYPH))
                            .when(entry.favorite, |i| {
                                i.text_color(favorite_star_color(is_dark, false))
                            }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Ok(fav) = this.unlocked.vault.toggle_favorite(entry_id) {
                                let msg = if fav {
                                    ts("workspace.toast.added_to_favorites")
                                } else {
                                    ts("workspace.toast.removed_from_favorites")
                                };
                                this.persist_vault(Some(msg), cx);
                            }
                        })),
                )
                .child(
                    Button::new("detail-more")
                        .when(self.show_item_menu, |b| b.secondary())
                        .when(!self.show_item_menu, |b| b.ghost())
                        .w(px(HERO_ACTION_BOX))
                        .h(px(HERO_ACTION_BOX))
                        .tooltip(tr("workspace.detail.more_actions"))
                        .icon(Icon::new(IconName::Ellipsis).size(px(HERO_ACTION_GLYPH)))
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
                        .w(px(HERO_ACTION_BOX))
                        .h(px(HERO_ACTION_BOX))
                        .tooltip(tr("workspace.detail.unarchive"))
                        .icon(Icon::new(IconName::RotateCcw).size(px(HERO_ACTION_GLYPH)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.unlocked.vault.unarchive_entry(entry_id).is_ok() {
                                this.persist_vault(
                                    Some(ts("workspace.toast.restored_from_archive")),
                                    cx,
                                );
                            }
                        })),
                )
                .child(
                    Button::new("detail-more-arch")
                        .when(self.show_item_menu, |b| b.secondary())
                        .when(!self.show_item_menu, |b| b.ghost())
                        .w(px(HERO_ACTION_BOX))
                        .h(px(HERO_ACTION_BOX))
                        .tooltip(tr("workspace.detail.more_actions"))
                        .icon(Icon::new(IconName::Ellipsis).size(px(HERO_ACTION_GLYPH)))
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
                        .w(px(HERO_ACTION_BOX))
                        .h(px(HERO_ACTION_BOX))
                        .tooltip(tr("common.restore"))
                        .icon(Icon::new(IconName::RotateCcw).size(px(HERO_ACTION_GLYPH)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.unlocked.vault.restore_from_trash(entry_id).is_ok() {
                                this.persist_vault(Some(ts("workspace.toast.restored_item")), cx);
                            }
                        })),
                )
                .child(
                    Button::new("detail-delete-forever")
                        .ghost()
                        .w(px(HERO_ACTION_BOX))
                        .h(px(HERO_ACTION_BOX))
                        .tooltip(tr("workspace.detail.delete_permanently"))
                        .icon(Icon::new(IconName::Trash).size(px(HERO_ACTION_GLYPH)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.unlocked.vault.delete_permanently(entry_id).is_ok() {
                                this.persist_vault(
                                    Some(ts("workspace.toast.permanently_deleted")),
                                    cx,
                                );
                            }
                        })),
                )
            });

        // Width the title block must keep before the header actions wrap below it: the title's
        // one-line width (so a short title never collides with the actions), capped at
        // `HERO_TITLE_MIN_TEXT_W` so a long title gets ellipsized rather than pushing them down.
        let hero_min_w = {
            let title_w = hero_title_width(&entry.title, window);
            px(HERO_ICON + HERO_GAP + (title_w.ceil() + 1.0).min(HERO_TITLE_MIN_TEXT_W))
        };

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
                        // *below* the title, so the icon + title never move. The title block's zero
                        // basis + min width (see `hero_min_w`) decides when that happens: short
                        // titles keep the actions inline as long as they don't collide, long ones
                        // only wrap in a near-minimum-width pane.
                        // The actions are laid out at their visible glyph height (the 32px hit boxes
                        // overflow it symmetrically, so inline centering is unchanged); a wrapped
                        // row then sits `HERO_ACTIONS_ROW_GAP` below the title and keeps the usual
                        // hero-to-content gap below its icons, instead of floating in ~50px of space.
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_end()
                                .gap_x_3()
                                .gap_y(px(HERO_ACTIONS_ROW_GAP))
                                .w_full()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(HERO_GAP))
                                        .flex_1()
                                        .flex_basis(px(0.0))
                                        .min_w(hero_min_w)
                                        .child(render_entry_icon(
                                            &entry.icon,
                                            &entry.title,
                                            HERO_ICON,
                                            scale_factor,
                                            is_dark,
                                            false,
                                            self.custom_image_for_entry_icon(
                                                &entry.icon,
                                                entry.custom_icon_id,
                                                HERO_ICON,
                                                scale_factor,
                                                is_dark,
                                                false,
                                            ),
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(px(HERO_TITLE_SIZE))
                                                .line_height(px(24.5))
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .overflow_hidden()
                                                .line_clamp(2)
                                                .text_ellipsis()
                                                .child(SharedString::from(entry.title.clone())),
                                        ),
                                )
                                .child(header_actions.my(px(
                                    -(HERO_ACTION_BOX - HERO_ACTION_GLYPH) / 2.0,
                                ))),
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
                                    let mut card = DetailRowCard::new(theme.border, theme.background);
                                    if has_user {
                                        let user = entry.username.clone();
                                        let body = div()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .w_full()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(label_color)
                                                    .child(tr("field.username")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.0))
                                                    .line_height(px(20.0))
                                                    .font_features(disambig_features.clone())
                                                    .text_color(theme.foreground)
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .child(SharedString::from(
                                                        entry.username.clone(),
                                                    )),
                                            );
                                        card = card.row(
                                            DetailActionRow::new("username", row_colors, body)
                                                .primary_action(
                                                    tr("common.copy"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.record_entry_usage(entry_id, cx);
                                                        let label =
                                                            ts("workspace.detail.label_username");
                                                        this.copy_secret(
                                                            &label,
                                                            user.clone(),
                                                            false,
                                                            cx,
                                                        );
                                                    }),
                                                ),
                                        );
                                    }
                                    if has_pw {
                                        let pw = pw_plain.clone();
                                        let revealed = self.reveal_password;
                                        let pw_value_el = if revealed {
                                            let runs = password_highlights(&pw_plain, is_dark);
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
                                                .child(SharedString::from(MASKED_SECRET_BULLETS))
                                                .into_any_element()
                                        };
                                        let body = div()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .w_full()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(label_color)
                                                    .child(tr("field.password")),
                                            )
                                            .child(pw_value_el);
                                        let row =
                                            DetailActionRow::new("password", row_colors, body)
                                                .primary_action(
                                                    tr("common.copy"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.record_entry_usage(entry_id, cx);
                                                        let label =
                                                            ts("workspace.detail.label_password");
                                                        this.copy_secret(
                                                            &label,
                                                            pw.clone(),
                                                            true,
                                                            cx,
                                                        );
                                                    }),
                                                );
                                        let row = if revealed {
                                            row.outside_trailing(DetailRowButton::new(
                                                "toggle-pw-reveal",
                                                IconName::EyeOff,
                                                18.0,
                                                tr("workspace.detail.hide"),
                                                cx.listener(|this, _, _, cx| {
                                                    this.note_activity();
                                                    this.reveal_password = false;
                                                    cx.notify();
                                                }),
                                            ))
                                        } else {
                                            row.idle_right(strength_indicator(
                                                pw_strength,
                                                theme.muted_foreground,
                                                is_dark,
                                            ))
                                            .overlay_button(DetailRowButton::new(
                                                "toggle-pw-reveal",
                                                IconName::Eye,
                                                18.0,
                                                tr("workspace.detail.show"),
                                                cx.listener(|this, _, _, cx| {
                                                    this.note_activity();
                                                    this.reveal_password = true;
                                                    cx.notify();
                                                }),
                                            ))
                                        };
                                        card = card.row(row);
                                    }
                                    if let Some(totp) = entry.totp.clone() {
                                        let code = totp.code.clone();
                                        let frac = if totp.period_secs > 0 {
                                            (totp.remaining_secs as f32 / totp.period_secs as f32)
                                                .clamp(0.0, 1.0)
                                        } else {
                                            0.0
                                        };
                                        let urgent = totp.remaining_secs <= 5;
                                        let accent = if urgent {
                                            p.totp_urgent
                                        } else {
                                            theme.primary
                                        };
                                        let body = div()
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .w_full()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(label_color)
                                                    .child(tr("field.otp")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(19.0))
                                                    .line_height(px(24.0))
                                                    .font_features(tabular_features.clone())
                                                    .text_color(theme.foreground)
                                                    .child(SharedString::from(totp.formatted)),
                                            );
                                        let countdown = div()
                                            .flex()
                                            .flex_col()
                                            .justify_center()
                                            .items_end()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_features(tabular_features.clone())
                                                    .text_color(if urgent {
                                                        accent
                                                    } else {
                                                        theme.muted_foreground
                                                    })
                                                    .child(SharedString::from(format!(
                                                        "{}s",
                                                        totp.remaining_secs
                                                    ))),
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
                                                            .w(relative(frac))
                                                            .bg(accent),
                                                    ),
                                            );
                                        card = card.row(
                                            DetailActionRow::new("totp", row_colors, body)
                                                .fade_width(16.0)
                                                .primary_action(
                                                    tr("common.copy"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.record_entry_usage(entry_id, cx);
                                                        let label =
                                                            ts("workspace.detail.label_totp");
                                                        this.copy_secret(
                                                            &label,
                                                            code.clone(),
                                                            true,
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .inline_trailing(countdown),
                                        );
                                    }
                                    el.child(card)
                                })
                                // Single-line Custom Fields Card (credit cards, finance, identity, etc.)
                                .when(has_single_custom_fields, |el| {
                                    el.child(
                                        DetailRowCard::new(theme.border, theme.background)
                                            .rows(custom_rows),
                                    )
                                })
                                // Website(s) (flat open section: primary click = Open, overlay button = Copy URL)
                                .when(has_url, |el| {
                                    let url_rows: Vec<_> = all_detail_urls
                                        .iter()
                                        .enumerate()
                                        .map(|(url_idx, raw_url)| {
                                            let url_open = raw_url.clone();
                                            let url_copy = raw_url.clone();
                                            let (scheme, host_rest) = split_url_scheme(raw_url);
                                            let scheme = scheme.to_string();
                                            let host_rest = host_rest.to_string();
                                            let row_key = if url_idx == 0 {
                                                "website".to_string()
                                            } else {
                                                format!("website-{url_idx}")
                                            };
                                            let label: SharedString = if url_idx == 0 {
                                                tr("field.website")
                                            } else {
                                                SharedString::from(
                                                    rust_i18n::t!(
                                                        "workspace.detail.website_numbered",
                                                        index = url_idx + 1
                                                    )
                                                    .into_owned(),
                                                )
                                            };
                                            let body = div()
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .w_full()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(label_color)
                                                        .child(label),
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
                                                                        theme.muted_foreground,
                                                                    )
                                                                    .child(SharedString::from(
                                                                        scheme,
                                                                    )),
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
                                                                    detail_row_group(&row_key),
                                                                    |s| s.underline(),
                                                                )
                                                                .child(SharedString::from(
                                                                    host_rest,
                                                                )),
                                                        ),
                                                );

                                            DetailActionRow::new(row_key, row_colors, body)
                                                .standalone_rounded()
                                                .compact_vertical(true)
                                                .primary_action(
                                                    tr("common.open"),
                                                    cx.listener(move |this, _, _, cx| {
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
                                                        let _ = crate::ui_helpers::open_browser_url(&target, cx);
                                                    }),
                                                )
                                                .overlay_button(DetailRowButton::new(
                                                    format!("copy-url-{url_idx}"),
                                                    IconName::Copy,
                                                    17.0,
                                                    tr("workspace.detail.copy_url"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.record_entry_usage(entry_id, cx);
                                                        let label = ts(
                                                            "workspace.detail.label_website_url",
                                                        );
                                                        this.copy_secret(
                                                            &label,
                                                            url_copy.clone(),
                                                            false,
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                        })
                                        .collect();

                                    el.child(div().flex().flex_col().gap_1().children(url_rows))
                                })
                                // Passkey (clean open flat section)
                                .when_some(entry.passkey.clone(), |el, pk| {
                                    let username = if pk.username.is_empty() {
                                        ts("field.passkey")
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
                                                    .bg(p.teal_tint.opacity(0.14))
                                                    .text_color(label_color)
                                                    .child(
                                                        Icon::new(IconName::UserRoundKey)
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
                                                            .child(tr("field.passkey")),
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
                                // Notes (tinted bordered card signalling multi-line selectable user notes)
                                .when(!entry.notes.is_empty(), |el| {
                                    let notes_copy = entry.notes.clone();
                                    let body = div()
                                        .text_size(px(14.0))
                                        .line_height(px(21.0))
                                        .text_color(theme.foreground)
                                        .child(SelectableText::new(
                                            notes_el_id,
                                            SharedString::from(entry.notes.clone()),
                                        ));
                                    el.child(DetailNoteCard::new(
                                        "notes",
                                        tr("field.notes"),
                                        row_colors,
                                        body,
                                        DetailRowButton::new(
                                            "copy-notes",
                                            IconName::Copy,
                                            16.0,
                                            tr("workspace.detail.copy_notes"),
                                            cx.listener(move |this, _, _, cx| {
                                                this.record_entry_usage(entry_id, cx);
                                                let label = ts("workspace.detail.label_notes");
                                                this.copy_secret(
                                                    &label,
                                                    notes_copy.clone(),
                                                    false,
                                                    cx,
                                                );
                                            }),
                                        ),
                                    ))
                                })
                                // Attachments (KDBX4 binaries: click to preview image/text in-memory
                                // or save binary files; hover overlay exposes Preview + Save As)
                                .when(!entry.attachments.is_empty(), |el| {
                                    let att_rows: Vec<_> = entry
                                        .attachments
                                        .iter()
                                        .enumerate()
                                        .map(|(idx, att)| {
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

                                            let body = div()
                                                .flex()
                                                .items_center()
                                                .gap_3()
                                                .w_full()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex()
                                                        .flex_shrink_0()
                                                        .items_center()
                                                        .justify_center()
                                                        .w(px(30.0))
                                                        .h(px(30.0))
                                                        .rounded_lg()
                                                        .bg(p.teal_tint.opacity(if is_dark {
                                                            0.16
                                                        } else {
                                                            0.11
                                                        }))
                                                        .text_color(label_color)
                                                        .child(Icon::new(file_icon).size_4()),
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
                                                                .text_color(theme.foreground)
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
                                                                .text_color(theme.muted_foreground)
                                                                .child(SharedString::from(
                                                                    size_label,
                                                                )),
                                                        ),
                                                );

                                            let row = DetailActionRow::new(
                                                format!("att-{idx}"),
                                                row_colors,
                                                body,
                                            );

                                            if previewable {
                                                row.primary_action(
                                                    tr("workspace.detail.preview"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.open_attachment_preview(
                                                            entry_id,
                                                            att_name_primary.clone(),
                                                            cx,
                                                        );
                                                    }),
                                                )
                                                .overlay_button(DetailRowButton::new(
                                                    format!("att-save-{idx}"),
                                                    IconName::Download,
                                                    17.0,
                                                    tr("workspace.detail.save_as"),
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.save_attachment_as(
                                                            entry_id,
                                                            att_name_save.clone(),
                                                            cx,
                                                        );
                                                    }),
                                                ))
                                            } else {
                                                row.primary_icon(IconName::Download)
                                                    .primary_action(
                                                        tr("common.save"),
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.save_attachment_as(
                                                                entry_id,
                                                                att_name_primary.clone(),
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                            }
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
                                                    .child(tr("field.attachments")),
                                            )
                                            .child(
                                                DetailRowCard::new(theme.border, theme.background)
                                                    .rows(att_rows),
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
                                                    .child(tr("field.tags")),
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
                                                    rust_i18n::t!(
                                                        "workspace.detail.last_edited",
                                                        time = format_local_ts(lm)
                                                    )
                                                    .into_owned(),
                                                    created,
                                                ),
                                                (None, Some(cr)) => (
                                                    rust_i18n::t!(
                                                        "workspace.detail.created",
                                                        time = format_local_ts(cr)
                                                    )
                                                    .into_owned(),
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
                                                                    s.bg(row_colors.active_surface)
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
                                                                                    rust_i18n::t!(
                                                                                        "workspace.detail.edited",
                                                                                        time = format_local_ts(ts)
                                                                                    )
                                                                                    .into_owned(),
                                                                                ),
                                                                            )
                                                                    },
                                                                ),
                                                            )
                                                            .when(
                                                                hidden_history_count > 0,
                                                                |col| {
                                                                    let label = i18n::t_count(
                                                                        "workspace.detail.earlier_edits_one",
                                                                        "workspace.detail.earlier_edits_other",
                                                                        hidden_history_count,
                                                                    );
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
                                                                            rust_i18n::t!(
                                                                                "workspace.detail.created",
                                                                                time = format_local_ts(ts)
                                                                            )
                                                                            .into_owned(),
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
        self.menu_item_enabled(id, icon, label, shortcut, true, on_click, cx)
    }

    /// `menu_item` that can be shown disabled: dimmed, no hover, and clicks leave the menu open.
    fn menu_item_enabled<F>(
        &self,
        id: &str,
        icon: IconName,
        label: &str,
        shortcut: Option<&str>,
        enabled: bool,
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
            .when(enabled, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_menu = false;
                        on_click(this, window, cx);
                    }))
            })
            .when(!enabled, |el| el.opacity(0.5))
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
            ts("settings.sync.syncing")
        } else if self.sync_profile.is_some() {
            ts("menu.sync_now")
        } else if self.detected_sync_folder.is_some() {
            ts("workspace.app_menu.sync_settings")
        } else {
            ts("workspace.app_menu.setup_sync")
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

        let m_new = self.menu_item_enabled(
            "menu-new-item",
            IconName::Plus,
            &ts("menu.new_item"),
            Some(if cfg!(target_os = "macos") {
                "⌘N"
            } else {
                "Ctrl+N"
            }),
            self.editor.is_none(),
            |this, window, cx| this.open_new_item_picker(window, cx),
            cx,
        );
        let m_gen = self.menu_item(
            "menu-generator",
            IconName::Sparkles,
            &ts("menu.password_generator"),
            Some(if cfg!(target_os = "macos") {
                "⌘G"
            } else {
                "Ctrl+G"
            }),
            |this, _, cx| {
                this.note_activity();
                if let Some(form) = &mut this.editor {
                    form.show_inline_generator = false;
                }
                this.show_generator = true;
                this.generator.update(cx, |g, cx| {
                    g.set_inline(false, cx);
                    g.set_can_apply(this.editor.is_some(), cx);
                });
                cx.notify();
            },
            cx,
        );
        let m_sync = self.menu_item(
            "menu-sync",
            sync_icon,
            &sync_label,
            Some(if cfg!(target_os = "macos") {
                "⇧⌘S"
            } else {
                "Ctrl+Shift+S"
            }),
            |this, _, cx| this.trigger_sync(cx),
            cx,
        );
        let m_settings = self.menu_item(
            "menu-settings",
            IconName::Settings,
            &ts("menu.settings"),
            Some(if cfg!(target_os = "macos") {
                "⌘,"
            } else {
                "Ctrl+,"
            }),
            |this, _, cx| {
                this.note_activity();
                cx.emit(WorkspaceEvent::OpenSettings(SettingsSection::General));
            },
            cx,
        );
        let m_theme = self.menu_item(
            "menu-theme",
            if is_dark {
                IconName::Sun
            } else {
                IconName::Moon
            },
            &if is_dark {
                ts("workspace.app_menu.switch_to_light")
            } else {
                ts("workspace.app_menu.switch_to_dark")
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
            &ts("menu.lock_vault"),
            Some(if cfg!(target_os = "macos") {
                "⌘L"
            } else {
                "Ctrl+L"
            }),
            |_, _, cx| cx.emit(WorkspaceEvent::Lock),
            cx,
        );
        let m_quit = self.menu_item(
            "menu-quit",
            IconName::LogOut,
            &ts("menu.quit_app"),
            Some(if cfg!(target_os = "macos") {
                "⌘Q"
            } else {
                "Ctrl+Q"
            }),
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

    /// Modal backdrop behind the Edit screen's Password Generator popover (attached to the
    /// Password row): a click outside discards the proposed password.
    fn render_edit_generator_backdrop(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("edit-gen-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(f) = &mut this.editor {
                        f.show_inline_generator = false;
                        cx.notify();
                    }
                }),
            )
    }

    /// Field Options for one custom field: rename, sensitivity, suggested names, and delete.
    /// Changes apply as they're made (the editor's Save commits them), so there is no Done:
    /// Enter or picking a suggestion moves on to the value, and Esc or a click outside closes
    /// the popover while that click still lands on what it was aimed at.
    fn render_field_options_content(
        &self,
        form: &EditorForm,
        row_id: u64,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let opts = form.field_options.as_ref().filter(|o| o.row_id == row_id)?;
        let row = form.custom_fields.iter().find(|r| r.row_id == row_id)?;
        let protected = row.protected;
        let trigger_bounds = row.opt_bounds.clone();
        let can_delete = !Self::is_template_owned_custom_field(form, row_id);
        let name_input = opts.name_input.clone();
        let query = name_input.read(cx).value().trim().to_lowercase();

        // Suggest common field names not already used by another field on this entry.
        let used_other_names: Vec<String> = form
            .custom_fields
            .iter()
            .filter(|r| r.row_id != row_id)
            .map(|r| r.name.clone())
            .collect();
        let suggestions: Vec<(&'static str, bool, SharedString)> = CUSTOM_FIELD_SUGGESTIONS
            .iter()
            .copied()
            .filter(|(label, _)| {
                !used_other_names
                    .iter()
                    .any(|used| same_semantic_field(used, label))
            })
            .filter_map(|(label, default_protected)| {
                let display = i18n::custom_field_display_label(label);
                let display_lower = display.to_lowercase();
                let matches = query.is_empty()
                    || ((label.to_lowercase().contains(&query) || display_lower.contains(&query))
                        && !label.eq_ignore_ascii_case(&query)
                        && display_lower != query);
                matches.then_some((label, default_protected, display))
            })
            .take(8)
            .collect();

        let theme = cx.theme();
        let border = theme.border;
        let popover_bg = theme.popover;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let hover_bg = theme.list_hover;
        let danger = theme.danger;

        let suggestion_chips: Vec<_> = suggestions
            .into_iter()
            .enumerate()
            .map(|(idx, (label, default_protected, display))| {
                div()
                    .id(SharedString::from(format!("cf-opt-sug-{idx}")))
                    .flex()
                    .items_center()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .text_xs()
                    .text_color(muted)
                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.note_activity();
                            let update_entities = if let Some(f) = &mut this.editor {
                                let name_ent =
                                    f.field_options.as_ref().map(|o| o.name_input.clone());
                                let tpl = f.template;
                                let fallback =
                                    ts("workspace.editor.custom_field_value_placeholder");
                                let row_upd = f
                                    .custom_fields
                                    .iter_mut()
                                    .find(|r| r.row_id == row_id)
                                    .map(|r| {
                                        r.name = label.to_string();
                                        r.protected = default_protected;
                                        let ph = i18n::custom_field_placeholder(
                                            tpl,
                                            label,
                                            tpl.placeholder_for_field(label).unwrap_or(&fallback),
                                        );
                                        (r.value.clone(), ph, !r.focused && default_protected)
                                    });
                                Some((name_ent, row_upd))
                            } else {
                                None
                            };
                            if let Some((name_ent, row_upd)) = update_entities {
                                if let Some(ne) = name_ent {
                                    ne.update(cx, |s, cx| s.set_value(label, window, cx));
                                }
                                if let Some((val_ent, ph, should_mask)) = row_upd {
                                    val_ent.update(cx, |s, cx| {
                                        s.set_placeholder(ph, window, cx);
                                        s.set_masked(should_mask, window, cx);
                                    });
                                }
                            }
                            // A suggestion completes the name, like picking from autocomplete.
                            this.close_field_options(true, window, cx);
                        }),
                    )
                    .child(display)
            })
            .collect();

        let sensitive_row = popover_switch_row(
            "cf-opt-sensitive",
            tr("workspace.editor.sensitive"),
            protected,
            muted,
            cx.listener(move |this, next: &bool, window, cx| {
                this.note_activity();
                let next_prot = *next;
                let value_ent = this.editor.as_mut().and_then(|f| {
                    let r = f.custom_fields.iter_mut().find(|r| r.row_id == row_id)?;
                    r.protected = next_prot;
                    Some((r.value.clone(), !r.focused && next_prot))
                });
                if let Some((ent, should_mask)) = value_ent {
                    ent.update(cx, |s, cx| s.set_masked(should_mask, window, cx));
                }
                cx.notify();
            }),
        );

        Some(
            popover_surface(popover_bg, border)
                .id("cf-field-options-popover")
                .w(px(FIELD_OPTIONS_WIDTH))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    // The row's `⋯` button toggles the popover on its own click.
                    if trigger_bounds
                        .get()
                        .is_some_and(|b| b.contains(&ev.position))
                    {
                        return;
                    }
                    this.close_field_options(false, window, cx);
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            popover_row()
                                .child(
                                    popover_label(tr("workspace.editor.field_name"), muted)
                                        .w(px(POPOVER_LABEL_WIDTH)),
                                )
                                .child(div().flex_1().min_w_0().child(Input::new(&name_input))),
                        )
                        .when(!suggestion_chips.is_empty(), |col| {
                            col.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_1()
                                    .pl(px(POPOVER_CONTROL_INDENT))
                                    .pb_2()
                                    .children(suggestion_chips),
                            )
                        })
                        .child(grouped_divider(border))
                        .child(sensitive_row),
                )
                .when(can_delete, |el| {
                    el.child(
                        div().flex().items_center().pt_1().child(
                            Button::new("cf-opt-delete")
                                .outline()
                                .child(
                                    div()
                                        .text_color(danger)
                                        .child(tr("workspace.editor.delete_field")),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_editor_custom_field(row_id, cx);
                                })),
                        ),
                    )
                })
                .into_any_element(),
        )
    }

    /// Browser autofill URL matching rules behind the `?` beside the Website label. Purely
    /// informational, so a click outside closes it while still landing where it was aimed.
    fn render_url_help_content(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let border = theme.border;
        let popover_bg = theme.popover;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let trigger_bounds = self.edit_url_help_bounds.clone();

        let bullet = |title: SharedString, detail: SharedString| {
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(div().text_xs().font_medium().text_color(fg).child(title))
                .child(div().text_xs().text_color(muted).child(detail))
        };

        popover_surface(popover_bg, border)
            .id("editor-url-help-content")
            .w(px(URL_HELP_WIDTH))
            .gap_2p5()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .on_mouse_down_out(cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                // The `?` button toggles the popover on its own click.
                if trigger_bounds
                    .get()
                    .is_some_and(|b| b.contains(&ev.position))
                {
                    return;
                }
                if let Some(f) = &mut this.editor
                    && f.show_url_help
                {
                    f.show_url_help = false;
                    cx.notify();
                }
            }))
            .child(window_chrome::closable_header(
                cx,
                div()
                    .text_sm()
                    .font_semibold()
                    .text_color(fg)
                    .child(tr("workspace.editor.url_help.title")),
                Button::new("editor-url-help-close")
                    .ghost()
                    .xsmall()
                    .icon(IconName::X)
                    .tooltip(tr("common.close"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(f) = &mut this.editor {
                            f.show_url_help = false;
                            cx.notify();
                        }
                    })),
            ))
            .child(bullet(
                tr("workspace.editor.url_help.subdomains_title"),
                tr("workspace.editor.url_help.subdomains_desc"),
            ))
            .child(bullet(
                tr("workspace.editor.url_help.extra_title"),
                tr("workspace.editor.url_help.extra_desc"),
            ))
            .child(bullet(
                tr("workspace.editor.url_help.scheme_title"),
                tr("workspace.editor.url_help.scheme_desc"),
            ))
            .child(bullet(
                tr("workspace.editor.url_help.wildcards_title"),
                tr("workspace.editor.url_help.wildcards_desc"),
            ))
    }

    /// Sort popover menu anchored directly beneath the top bar's Search | Sort button.
    fn render_sort_menu(
        &self,
        progress: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let popover = theme.popover;
        let hover = theme.list_hover;
        let fg = theme.foreground;
        let check_color = if theme.is_dark() {
            crate::palette::palette(true).teal_fg_bright
        } else {
            theme.primary
        };

        let menu_w = 200.0_f32;
        let viewport_w = f32::from(window.viewport_size().width);
        let (left_x, top_y) = if let Some(b) = self.sort_btn_bounds.get() {
            let right_edge = f32::from(b.right()) + 1.0;
            let x = (right_edge - menu_w).clamp(8.0, (viewport_w - menu_w - 8.0).max(8.0));
            let y = f32::from(b.bottom()) + 6.0;
            (x, y)
        } else {
            let sidebar_w = self.sidebar_width(cx);
            (sidebar_w + 16.0, TOP_BAR_HEIGHT + 4.0)
        };
        let slide_y = -6.0 * (1.0 - progress);

        let current_field = self.sort;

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
                    .child(i18n::sort_field_label(field))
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
                    .children(field_rows),
            )
    }

    /// Item-level `⋯` More Actions popover (keeps destructive Move to Trash safely away from Edit).
    fn render_item_menu(&self, progress: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let popover = theme.popover;
        let hover = theme.list_hover;
        let danger_fg = crate::palette::palette(theme.is_dark()).danger;

        let Some(entry) = (self.selected_ids.len() == 1)
            .then(|| {
                self.selected_id
                    .and_then(|id| self.unlocked.vault.get_entry(id).ok())
            })
            .flatten()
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
                &ts("workspace.detail.edit_item"),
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
                &ts("workspace.sidebar.archive"),
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    if this.unlocked.vault.archive_entry(entry_id).is_ok() {
                        this.persist_vault(Some(ts("workspace.toast.moved_to_archive")), cx);
                    }
                },
                cx,
            )
        });

        // The previous version (with the passkey) stays in the entry history.
        let m_remove_passkey = has_passkey.then(|| {
            self.menu_item(
                "imenu-remove-passkey",
                IconName::UserRoundKey,
                &ts("workspace.detail.remove_passkey"),
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    if let Ok(true) = this.unlocked.vault.remove_passkey(entry_id) {
                        this.persist_vault(Some(ts("workspace.toast.removed_passkey")), cx);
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
                &ts("workspace.detail.copy_username"),
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    this.record_entry_usage(entry_id, cx);
                    let label = ts("workspace.detail.label_username");
                    this.copy_secret(&label, u.clone(), false, cx);
                },
                cx,
            )
        });
        let m_copy_pw = (!pw.is_empty()).then(|| {
            let p = pw.clone();
            self.menu_item(
                "imenu-copy-pw",
                IconName::KeyRound,
                &ts("workspace.detail.copy_password"),
                None,
                move |this, _, cx| {
                    this.show_item_menu = false;
                    this.record_entry_usage(entry_id, cx);
                    let label = ts("workspace.detail.label_password");
                    this.copy_secret(&label, p.clone(), true, cx);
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
                                    this.persist_vault(
                                        Some(ts("workspace.toast.moved_to_trash")),
                                        cx,
                                    );
                                }
                            }))
                            .child(Icon::new(IconName::Trash).size_4().text_color(danger_fg))
                            .child(tr("workspace.detail.move_to_trash")),
                    ),
            )
            .into_any_element()
    }

    /// Context / `⋯` popover menu for a sidebar Group or Tag row (Rename / Delete).
    fn render_sidebar_context_menu(
        &self,
        menu: &SidebarContextMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let border = theme.border;
        let popover = theme.popover;
        let hover = theme.list_hover;
        let danger_fg = crate::palette::palette(theme.is_dark()).danger;

        let vp = window.viewport_size();
        let menu_w = 184.0f32;
        let menu_h = 84.0f32;
        let left_x = menu
            .x
            .clamp(8.0, (f32::from(vp.width) - menu_w - 8.0).max(8.0));
        let top_y = menu
            .y
            .clamp(8.0, (f32::from(vp.height) - menu_h - 8.0).max(8.0));

        let (rename_row, delete_row) = match &menu.target {
            SidebarMenuTarget::Group { id, name, count } => {
                let id_ren = *id;
                let name_ren = name.clone();
                let id_del = *id;
                let name_del = name.clone();
                let count_del = *count;
                let ren = self
                    .menu_item(
                        "sbmenu-rename-group",
                        IconName::Pencil,
                        &ts("workspace.sidebar.rename_group"),
                        None,
                        move |this, window, cx| {
                            this.start_sidebar_rename(
                                SidebarRenameTarget::Group(id_ren),
                                name_ren.clone(),
                                window,
                                cx,
                            );
                        },
                        cx,
                    )
                    .into_any_element();
                let del = div()
                    .id("sbmenu-delete-group")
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.request_delete_group(id_del, name_del.clone(), count_del, window, cx);
                    }))
                    .child(Icon::new(IconName::Trash).size_4().text_color(danger_fg))
                    .child(tr("workspace.sidebar.delete_group"))
                    .into_any_element();
                (ren, del)
            }
            SidebarMenuTarget::Tag { name, .. } => {
                let name_ren = name.clone();
                let name_del = name.clone();
                let ren = self
                    .menu_item(
                        "sbmenu-rename-tag",
                        IconName::Pencil,
                        &ts("workspace.sidebar.rename_tag"),
                        None,
                        move |this, window, cx| {
                            this.start_sidebar_rename(
                                SidebarRenameTarget::Tag(name_ren.clone()),
                                name_ren.clone(),
                                window,
                                cx,
                            );
                        },
                        cx,
                    )
                    .into_any_element();
                let del = div()
                    .id("sbmenu-delete-tag")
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
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.delete_tag_confirmed(name_del.clone(), window, cx);
                    }))
                    .child(Icon::new(IconName::Trash).size_4().text_color(danger_fg))
                    .child(tr("workspace.sidebar.delete_tag"))
                    .into_any_element();
                (ren, del)
            }
        };

        div()
            .id("sidebar-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_menu = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .absolute()
                    .top(px(top_y))
                    .left(px(left_x))
                    .w(px(menu_w))
                    .p_1p5()
                    .rounded_xl()
                    .bg(popover)
                    .border_1()
                    .border_color(border)
                    .shadow_xl()
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(rename_row)
                    .child(div().h(px(1.0)).my_1().bg(border))
                    .child(delete_row),
            )
    }

    fn render_item_context_menu(
        &self,
        menu: &ItemContextMenu,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let popover = theme.popover;
        let hover = theme.list_hover;
        let danger_fg = crate::palette::palette(theme.is_dark()).danger;

        let actions = menu.actions();
        let has_header = menu.ids.len() > 1;
        let header_h = if has_header { 24.0 } else { 0.0 };
        let row_h = 32.0f32;
        let divider_h = 9.0f32;
        let menu_w = 216.0f32;
        let menu_h = 12.0 + header_h + (actions.len() as f32) * row_h + divider_h;

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let left_x = menu.x.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));
        let top_y = menu.y.clamp(8.0, (vp_h - menu_h - 8.0).max(8.0));

        let submenu_row_idx = actions
            .iter()
            .position(|a| matches!(a, ItemMenuAction::RemoveTagSubmenu));
        let show_submenu = menu.submenu_open && menu.common_tags.len() > 1;

        let header_el = has_header.then(|| {
            let label =
                rust_i18n::t!("workspace.list.selected_count", count = menu.ids.len()).into_owned();
            div()
                .px_2p5()
                .py_1()
                .text_xs()
                .font_medium()
                .text_color(muted)
                .child(SharedString::from(label))
        });

        let ids_for_keys = menu.ids.clone();
        let actions_for_keys = actions.clone();
        let common_tags_for_keys = menu.common_tags.clone();

        let mut rows: Vec<AnyElement> = Vec::with_capacity(actions.len() + 1);
        for (idx, action) in actions.iter().enumerate() {
            let is_danger = matches!(
                action,
                ItemMenuAction::MoveToTrash | ItemMenuAction::DeletePermanently
            );
            if is_danger {
                rows.push(div().h(px(1.0)).my_1().bg(border).into_any_element());
            }
            let is_highlighted = menu.selected_index == Some(idx);
            let is_submenu_trigger = matches!(action, ItemMenuAction::RemoveTagSubmenu);
            let (row_id, icon, label): (SharedString, IconName, String) = match action {
                ItemMenuAction::Archive => (
                    "ctx-item-archive".into(),
                    IconName::Archive,
                    ts("workspace.sidebar.archive"),
                ),
                ItemMenuAction::Unarchive => (
                    "ctx-item-unarchive".into(),
                    IconName::RotateCcw,
                    ts("workspace.detail.unarchive"),
                ),
                ItemMenuAction::RemoveSingleTag(tag) => (
                    "ctx-item-remove-single-tag".into(),
                    IconName::Tag,
                    rust_i18n::t!("workspace.list.remove_named_tag", tag = tag).into_owned(),
                ),
                ItemMenuAction::RemoveTagSubmenu => (
                    "ctx-item-remove-tag-sub".into(),
                    IconName::Tag,
                    ts("workspace.list.remove_tag"),
                ),
                ItemMenuAction::MoveToTrash => (
                    "ctx-item-trash".into(),
                    IconName::Trash,
                    ts("workspace.detail.move_to_trash"),
                ),
                ItemMenuAction::Restore => (
                    "ctx-item-restore".into(),
                    IconName::RotateCcw,
                    ts("common.restore"),
                ),
                ItemMenuAction::DeletePermanently => (
                    "ctx-item-delete-forever".into(),
                    IconName::Trash,
                    ts("workspace.detail.delete_permanently"),
                ),
            };
            let action_click = action.clone();
            let ids_click = menu.ids.clone();
            let text_col = if is_danger { danger_fg } else { fg };
            let icon_col = if is_danger { danger_fg } else { muted };

            rows.push(
                div()
                    .id(row_id)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(text_col)
                    .when(is_highlighted, |el| el.bg(hover))
                    .hover(move |s| s.bg(hover))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered && let Some(m) = &mut this.item_context_menu {
                            let changed = m.selected_index != Some(idx)
                                || m.submenu_open != is_submenu_trigger;
                            m.selected_index = Some(idx);
                            m.submenu_open = is_submenu_trigger;
                            if is_submenu_trigger {
                                m.submenu_index = 0;
                            }
                            if changed {
                                cx.notify();
                            }
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.execute_item_context_action(
                            action_click.clone(),
                            ids_click.clone(),
                            window,
                            cx,
                        );
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Icon::new(icon)
                                    .size_4()
                                    .flex_shrink_0()
                                    .text_color(icon_col),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(label)),
                            ),
                    )
                    .when(is_submenu_trigger, |el| {
                        el.child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(muted),
                        )
                    })
                    .into_any_element(),
            );
        }

        let submenu_el = show_submenu.then(|| {
            let sub_w = 196.0f32;
            let sub_h = (12.0 + (menu.common_tags.len() as f32) * row_h).min(280.0);
            let sub_left = if left_x + menu_w + sub_w + 8.0 <= vp_w {
                left_x + menu_w - 2.0
            } else {
                (left_x - sub_w + 2.0).max(8.0)
            };
            let trigger_y = top_y + 6.0 + header_h + (submenu_row_idx.unwrap_or(0) as f32) * row_h;
            let sub_top = trigger_y.clamp(8.0, (vp_h - sub_h - 8.0).max(8.0));

            let tag_rows: Vec<AnyElement> = menu
                .common_tags
                .iter()
                .enumerate()
                .map(|(t_idx, tag)| {
                    let tag_click = tag.clone();
                    let ids_click = menu.ids.clone();
                    let is_sub_hl = menu.submenu_index == t_idx;
                    div()
                        .id(SharedString::from(format!("ctx-sub-tag-{t_idx}")))
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .text_sm()
                        .text_color(fg)
                        .when(is_sub_hl, |el| el.bg(hover))
                        .hover(move |s| s.bg(hover))
                        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                            if *hovered
                                && let Some(m) = &mut this.item_context_menu
                                && m.submenu_index != t_idx
                            {
                                m.submenu_index = t_idx;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.close_item_context_menu(window, cx);
                            this.bulk_remove_tag(&ids_click, &tag_click, cx);
                        }))
                        .child(
                            Icon::new(IconName::Tag)
                                .size_4()
                                .flex_shrink_0()
                                .text_color(muted),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(format!("#{tag}"))),
                        )
                        .into_any_element()
                })
                .collect();

            let scrollable = menu.common_tags.len() > 8;
            let list = div().flex().flex_col().gap_0p5().children(tag_rows);
            let body: AnyElement = if scrollable {
                list.max_h(px(266.0))
                    .overflow_y_scrollbar()
                    .into_any_element()
            } else {
                list.into_any_element()
            };
            div()
                .id("item-context-submenu")
                .absolute()
                .top(px(sub_top))
                .left(px(sub_left))
                .w(px(sub_w))
                .max_h(px(280.0))
                .p_1p5()
                .rounded_xl()
                .bg(popover)
                .border_1()
                .border_color(border)
                .shadow_xl()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(body)
        });

        div()
            .id("item-context-menu-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_item_context_menu(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.close_item_context_menu(window, cx);
                }),
            )
            .child(
                div()
                    .id("item-context-menu")
                    .track_focus(&self.item_context_menu_focus)
                    .absolute()
                    .top(px(top_y))
                    .left(px(left_x))
                    .w(px(menu_w))
                    .p_1p5()
                    .rounded_xl()
                    .bg(popover)
                    .border_1()
                    .border_color(border)
                    .shadow_xl()
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                        let key = ev.keystroke.key.as_str();
                        match key {
                            "escape" => {
                                cx.stop_propagation();
                                if let Some(m) = &mut this.item_context_menu
                                    && m.submenu_open
                                {
                                    m.submenu_open = false;
                                    cx.notify();
                                    return;
                                }
                                this.close_item_context_menu(window, cx);
                            }
                            "down" => {
                                cx.stop_propagation();
                                this.move_item_context_menu_selection(1, cx);
                            }
                            "up" => {
                                cx.stop_propagation();
                                this.move_item_context_menu_selection(-1, cx);
                            }
                            "right" => {
                                cx.stop_propagation();
                                if let Some(m) = &mut this.item_context_menu
                                    && !m.submenu_open
                                    && m.selected_index.is_some_and(|i| {
                                        matches!(
                                            actions_for_keys.get(i),
                                            Some(ItemMenuAction::RemoveTagSubmenu)
                                        )
                                    })
                                {
                                    m.submenu_open = true;
                                    m.submenu_index = 0;
                                    cx.notify();
                                }
                            }
                            "left" => {
                                cx.stop_propagation();
                                if let Some(m) = &mut this.item_context_menu
                                    && m.submenu_open
                                {
                                    m.submenu_open = false;
                                    cx.notify();
                                }
                            }
                            "enter" | "space" => {
                                cx.stop_propagation();
                                let Some(m) = this.item_context_menu.clone() else {
                                    return;
                                };
                                if m.submenu_open {
                                    if let Some(tag) = common_tags_for_keys.get(m.submenu_index) {
                                        this.close_item_context_menu(window, cx);
                                        this.bulk_remove_tag(&ids_for_keys, tag, cx);
                                    }
                                } else if let Some(action) =
                                    m.selected_index.and_then(|i| actions_for_keys.get(i))
                                {
                                    this.execute_item_context_action(
                                        action.clone(),
                                        ids_for_keys.clone(),
                                        window,
                                        cx,
                                    );
                                }
                            }
                            _ => {}
                        }
                    }))
                    .children(header_el)
                    .children(rows),
            )
            .children(submenu_el)
    }

    /// Confirmation modal when deleting a non-empty group.
    fn render_delete_group_modal(
        &self,
        pending: &PendingGroupDelete,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let modal_bg = theme.popover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let danger_fg = crate::palette::palette(theme.is_dark()).danger;
        let body_text = i18n::t_count(
            "workspace.modal.delete_group_body_one",
            "workspace.modal.delete_group_body_other",
            pending.count,
        );

        div()
            .id("delete-group-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(crate::palette::palette(theme.is_dark()).scrim)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pending_group_delete = None;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(400.0))
                    .p_5()
                    .rounded_xl()
                    .bg(modal_bg)
                    .border_1()
                    .border_color(border)
                    .shadow_xl()
                    .occlude()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div().text_base().font_semibold().text_color(fg).child(
                                    SharedString::from(
                                        rust_i18n::t!(
                                            "workspace.modal.delete_group_title",
                                            name = pending.name
                                        )
                                        .into_owned(),
                                    ),
                                ),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(SharedString::from(body_text)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                Button::new("del-grp-keep-root")
                                    .primary()
                                    .w_full()
                                    .label(tr("workspace.modal.delete_group_keep"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_delete_group(true, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("del-grp-move-trash")
                                    .outline()
                                    .w_full()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(danger_fg)
                                            .child(tr("workspace.modal.delete_group_trash")),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirm_delete_group(false, window, cx);
                                    })),
                            )
                            .child(
                                Button::new("del-grp-cancel")
                                    .ghost()
                                    .w_full()
                                    .label(tr("common.cancel"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pending_group_delete = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    fn render_new_item_picker_modal(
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
        let card_bg = theme.secondary;
        let primary = theme.primary;
        let active_idx = self.new_item_picker_index;
        let active_bg = crate::palette::palette(is_dark)
            .teal_tint
            .opacity(if is_dark { 0.18 } else { 0.10 });
        let idle_border = with_alpha(border, 0.72);

        let rows: Vec<_> = EntryTemplate::ALL
            .chunks(2)
            .enumerate()
            .map(|(row_idx, pair)| {
                let cells: Vec<_> = pair
                    .iter()
                    .enumerate()
                    .map(|(col_idx, &tpl)| {
                        let idx = row_idx * 2 + col_idx;
                        let is_active = idx == active_idx;
                        div()
                            .id(SharedString::from(format!("new-tpl-{}", tpl.id())))
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .py_2p5()
                            .rounded_lg()
                            .cursor_pointer()
                            .border_1()
                            .when(is_active, |el| el.bg(active_bg).border_color(primary))
                            .when(!is_active, |el| {
                                el.bg(card_bg)
                                    .border_color(idle_border)
                                    .hover(move |s| s.bg(hover_bg))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_new_editor_for_template(tpl, window, cx);
                            }))
                            .child(render_template_icon_tile(tpl, 36.0, scale_factor, is_dark))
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
                                            .font_semibold()
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(i18n::template_label(tpl)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(i18n::template_description(tpl)),
                                    ),
                            )
                    })
                    .collect();

                div().flex().items_stretch().gap_2p5().children(cells)
            })
            .collect();

        div()
            .id("new-item-picker-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(crate::palette::palette(is_dark).scrim.opacity(progress))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_new_item_picker(window, cx);
                }),
            )
            .child(
                div()
                    .id("new-item-picker-modal")
                    .track_focus(&self.new_item_picker_focus)
                    .relative()
                    .top(px(14.0 * (1.0 - progress)))
                    .opacity(progress)
                    .w_full()
                    .max_w(px(580.0))
                    .rounded_xl()
                    .bg(modal_bg)
                    .border_1()
                    .border_color(border)
                    .shadow_lg()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        let key = ev.keystroke.key.as_str();
                        let len = EntryTemplate::ALL.len();
                        match key {
                            "escape" => {
                                cx.stop_propagation();
                                this.close_new_item_picker(window, cx);
                            }
                            "enter" | "space" => {
                                cx.stop_propagation();
                                let tpl = EntryTemplate::ALL[this.new_item_picker_index % len];
                                this.open_new_editor_for_template(tpl, window, cx);
                            }
                            "right" => {
                                cx.stop_propagation();
                                this.new_item_picker_index = (this.new_item_picker_index + 1) % len;
                                cx.notify();
                            }
                            "left" => {
                                cx.stop_propagation();
                                this.new_item_picker_index =
                                    (this.new_item_picker_index + len - 1) % len;
                                cx.notify();
                            }
                            "down" => {
                                cx.stop_propagation();
                                this.new_item_picker_index = (this.new_item_picker_index + 2) % len;
                                cx.notify();
                            }
                            "up" => {
                                cx.stop_propagation();
                                this.new_item_picker_index =
                                    (this.new_item_picker_index + len - 2) % len;
                                cx.notify();
                            }
                            "tab" => {
                                cx.stop_propagation();
                                if ev.keystroke.modifiers.shift {
                                    this.new_item_picker_index =
                                        (this.new_item_picker_index + len - 1) % len;
                                } else {
                                    this.new_item_picker_index =
                                        (this.new_item_picker_index + 1) % len;
                                }
                                cx.notify();
                            }
                            _ => {}
                        }
                    }))
                    .flex()
                    .flex_col()
                    .child(
                        window_chrome::closable_header(
                            cx,
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_base()
                                        .font_semibold()
                                        .text_color(fg)
                                        .child(tr("workspace.list.new_item")),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(tr("workspace.modal.new_item_subtitle")),
                                ),
                            Button::new("new-item-picker-close")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .tooltip(tr("common.close"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_new_item_picker(window, cx);
                                })),
                        )
                        .px_5()
                        .pt_4()
                        .pb_3(),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2p5()
                            .px_5()
                            .pb_5()
                            .children(rows),
                    ),
            )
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

        let render_section = |heading: SharedString, kind: EntryIconKind| {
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
                            el.bg(crate::palette::palette(is_dark)
                                .teal_tint
                                .opacity(if is_dark { 0.20 } else { 0.12 }))
                                .border_color(primary)
                        })
                        .when(!is_active, |el| {
                            el.border_color(crate::palette::palette(false).transparent)
                                .hover(move |s| s.bg(hover_bg))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_builtin_entry_icon(id, cx);
                        }))
                        .child(render_builtin_entry_icon(
                            spec,
                            42.0,
                            scale_factor,
                            is_dark,
                            false,
                        ))
                        .child(
                            div()
                                .w_full()
                                .text_center()
                                .text_size(px(10.5))
                                .text_color(if is_active { fg } else { muted })
                                .truncate()
                                .child(if kind == EntryIconKind::Category {
                                    i18n::icon_category_label(spec.id, spec.label)
                                } else {
                                    SharedString::from(spec.label)
                                }),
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

        let services_section = render_section(
            tr("workspace.modal.icon_picker_services"),
            EntryIconKind::Service,
        );
        let categories_section = render_section(
            tr("workspace.modal.icon_picker_categories"),
            EntryIconKind::Category,
        );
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
            .bg(crate::palette::palette(is_dark).scrim.opacity(progress))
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
                        window_chrome::closable_header(
                            cx,
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(fg)
                                .child(tr("workspace.modal.icon_picker_title")),
                            Button::new("icon-picker-close")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_icon_picker = false;
                                    cx.notify();
                                })),
                        )
                        .px_5()
                        .pt_4()
                        .pb_3(),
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
                                        .child(tr("workspace.modal.icon_picker_empty")),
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
                                    .label(tr("workspace.modal.icon_picker_upload"))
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
                                                .label(tr("workspace.modal.icon_picker_reset"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.reset_entry_icon_to_auto(cx);
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("icon-picker-done")
                                            .secondary()
                                            .small()
                                            .label(tr("common.close"))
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
                    .child(img(image.clone()).w(px(disp_w)).h(px(disp_h)).rounded_md())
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
                    .child(SelectableText::new(
                        sel_id,
                        SharedString::from(text.clone()),
                    ))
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
            .bg(crate::palette::palette(cx.theme().is_dark()).scrim)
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
                        window_chrome::closable_header(
                            cx,
                            div()
                                .flex()
                                .items_center()
                                .gap_2p5()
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
                            Button::new("att-preview-close")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.attachment_preview = None;
                                    cx.notify();
                                })),
                        )
                        .gap_3()
                        .px_5()
                        .py_3p5()
                        .border_b_1()
                        .border_color(border),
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
                                            .label(tr("workspace.detail.save_as"))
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
                                                .label(tr("workspace.detail.copy_text"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let label = ts(
                                                        "workspace.detail.label_attachment_text",
                                                    );
                                                    this.copy_secret(&label, txt.clone(), true, cx);
                                                })),
                                        )
                                    }),
                            )
                            .child(
                                Button::new("att-preview-done")
                                    .secondary()
                                    .small()
                                    .label(tr("common.close"))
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
                    return AttachmentPreviewContent::Error(
                        rust_i18n::t!("workspace.modal.preview_decode_error", error = e)
                            .into_owned(),
                    );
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
                return AttachmentPreviewContent::Error(ts("workspace.modal.preview_binary_text"));
            }
            match String::from_utf8(bytes) {
                Ok(text) => AttachmentPreviewContent::Text(text),
                Err(e) => AttachmentPreviewContent::Text(
                    String::from_utf8_lossy(e.as_bytes()).into_owned(),
                ),
            }
        }
        AttachmentKind::Binary => {
            AttachmentPreviewContent::Error(ts("workspace.modal.preview_unavailable"))
        }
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

    #[test]
    fn common_tags_computes_case_insensitive_sorted_intersection() {
        use super::common_tags_for_entries;

        let empty: Vec<Vec<String>> = vec![];
        assert!(common_tags_for_entries(empty.iter().map(|v| v.as_slice())).is_empty());

        let single = vec![vec![
            "Work".to_string(),
            "aws".to_string(),
            "work".to_string(),
        ]];
        assert_eq!(
            common_tags_for_entries(single.iter().map(|v| v.as_slice())),
            vec!["aws", "Work"]
        );

        let multi = vec![
            vec!["Work".to_string(), "finance".to_string(), "ops".to_string()],
            vec![
                "work".to_string(),
                "OPS".to_string(),
                "personal".to_string(),
            ],
            vec!["ops".to_string(), "WORK".to_string()],
        ];
        assert_eq!(
            common_tags_for_entries(multi.iter().map(|v| v.as_slice())),
            vec!["ops", "Work"]
        );

        let disjoint = vec![vec!["a".to_string()], vec!["b".to_string()]];
        assert!(common_tags_for_entries(disjoint.iter().map(|v| v.as_slice())).is_empty());
    }

    #[test]
    fn item_context_menu_actions_adapt_to_view_and_common_tags() {
        use super::{ItemContextMenu, ItemMenuAction};
        use uuid::Uuid;

        let make = |in_trash, in_archive, common_tags: Vec<&str>| ItemContextMenu {
            ids: vec![Uuid::new_v4()],
            x: 0.0,
            y: 0.0,
            in_trash,
            in_archive,
            common_tags: common_tags.into_iter().map(String::from).collect(),
            selected_index: None,
            submenu_open: false,
            submenu_index: 0,
        };

        assert_eq!(
            make(false, false, vec![]).actions(),
            vec![ItemMenuAction::Archive, ItemMenuAction::MoveToTrash]
        );
        assert_eq!(
            make(false, false, vec!["work"]).actions(),
            vec![
                ItemMenuAction::Archive,
                ItemMenuAction::RemoveSingleTag("work".into()),
                ItemMenuAction::MoveToTrash,
            ]
        );
        assert_eq!(
            make(false, true, vec!["a", "b"]).actions(),
            vec![
                ItemMenuAction::Unarchive,
                ItemMenuAction::RemoveTagSubmenu,
                ItemMenuAction::MoveToTrash,
            ]
        );
        assert_eq!(
            make(true, false, vec![]).actions(),
            vec![ItemMenuAction::Restore, ItemMenuAction::DeletePermanently]
        );
    }
}

fn format_local_ts(ts: NaiveDateTime) -> String {
    DateTime::<Utc>::from_naive_utc_and_offset(ts, Utc)
        .with_timezone(&Local)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

impl Render for VaultWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let desired_placeholder = self.search_placeholder_for_current_scope();
        if self.search_placeholder != desired_placeholder {
            self.search_placeholder = desired_placeholder.clone();
            self.search_input.update(cx, |s, cx| {
                s.set_placeholder(desired_placeholder, window, cx)
            });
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
        let show_edit_gen = self
            .editor
            .as_ref()
            .is_some_and(|f| f.show_inline_generator);
        let edit_gen_presence = Presence::new("edit-gen-popover-presence", show_edit_gen)
            .transition(Transition::new(Duration::from_millis(140)).easing(Easing::EaseOut))
            .sample(window, cx);
        // Field Options and the URL help close at once: a click outside them lands on whatever
        // it was aimed at, so a fading leftover would only be in the way.
        let show_field_options = self
            .editor
            .as_ref()
            .is_some_and(|f| f.field_options.is_some());
        let field_options_presence = Presence::new("field-options-presence", show_field_options)
            .transition(Transition::new(Duration::from_millis(140)).easing(Easing::EaseOut))
            .sample(window, cx);
        let show_url_help = self.editor.as_ref().is_some_and(|f| f.show_url_help);
        let url_help_presence = Presence::new("url-help-presence", show_url_help)
            .transition(Transition::new(Duration::from_millis(140)).easing(Easing::EaseOut))
            .sample(window, cx);
        self.edit_popover_progress = EditPopoverProgress {
            generator: edit_gen_presence
                .should_render()
                .then_some(edit_gen_presence.progress),
            field_options: show_field_options.then_some(field_options_presence.progress),
            url_help: show_url_help.then_some(url_help_presence.progress),
        };
        let new_item_picker_presence =
            Presence::new("new-item-picker-presence", self.show_new_item_picker)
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
                this.open_new_item_picker(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleGenerator, window, cx| {
                this.note_activity();
                this.show_menu = false;
                this.show_sort_menu = false;
                // Row-attached popovers paint above everything, including this modal.
                this.close_non_modal_editor_popovers(window, cx);
                if let Some(form) = &mut this.editor {
                    form.show_inline_generator = false;
                }
                this.show_generator = !this.show_generator;
                if this.show_generator {
                    this.generator.update(cx, |g, cx| {
                        g.set_inline(false, cx);
                        g.set_can_apply(this.editor.is_some(), cx);
                    });
                }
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
                if this.item_context_menu.is_some() {
                    this.move_item_context_menu_selection(-1, cx);
                } else if this.show_new_item_picker {
                    let len = EntryTemplate::ALL.len();
                    this.new_item_picker_index = (this.new_item_picker_index + len - 2) % len;
                    cx.notify();
                } else {
                    this.select_delta(-1, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| {
                if this.item_context_menu.is_some() {
                    this.move_item_context_menu_selection(1, cx);
                } else if this.show_new_item_picker {
                    let len = EntryTemplate::ALL.len();
                    this.new_item_picker_index = (this.new_item_picker_index + 2) % len;
                    cx.notify();
                } else {
                    this.select_delta(1, false, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ExtendSelectPrev, _, cx| {
                this.select_delta(-1, true, cx);
            }))
            .on_action(cx.listener(|this, _: &ExtendSelectNext, _, cx| {
                this.select_delta(1, true, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAllItems, window, cx| {
                this.select_all_items(window, cx);
            }))
            .on_action(cx.listener(|this, _: &CancelEdit, window, cx| {
                if this.pending_group_delete.is_some() {
                    this.pending_group_delete = None;
                    cx.notify();
                } else if this.item_context_menu.is_some() {
                    this.close_item_context_menu(window, cx);
                } else if this.sidebar_menu.is_some() {
                    this.sidebar_menu = None;
                    cx.notify();
                } else if this.renaming_sidebar.is_some() {
                    this.renaming_sidebar = None;
                    cx.notify();
                } else if this.attachment_preview.is_some() {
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
                } else if this.show_new_item_picker {
                    this.close_new_item_picker(window, cx);
                } else if this.show_icon_picker {
                    this.show_icon_picker = false;
                    cx.notify();
                } else if this.show_generator {
                    this.show_generator = false;
                    cx.notify();
                } else if this.adding_group {
                    this.adding_group = false;
                    cx.notify();
                } else if this
                    .editor
                    .as_ref()
                    .is_some_and(|f| f.field_options.is_some())
                {
                    this.close_field_options(false, window, cx);
                } else if this.editor.as_ref().is_some_and(|f| f.show_url_help) {
                    if let Some(f) = &mut this.editor {
                        f.show_url_help = false;
                    }
                    cx.notify();
                } else if this
                    .editor
                    .as_ref()
                    .is_some_and(|f| f.show_inline_generator)
                {
                    if let Some(f) = &mut this.editor {
                        f.show_inline_generator = false;
                    }
                    cx.notify();
                } else if this.editor.as_ref().is_some_and(|f| f.show_group_menu) {
                    if let Some(f) = &mut this.editor {
                        f.show_group_menu = false;
                    }
                    cx.notify();
                } else if this.editor.as_ref().is_some_and(|f| f.show_template_menu) {
                    if let Some(f) = &mut this.editor {
                        f.show_template_menu = false;
                    }
                    cx.notify();
                } else if this.editor.as_ref().is_some_and(|f| f.show_add_field_menu) {
                    if let Some(f) = &mut this.editor {
                        f.show_add_field_menu = false;
                    }
                    cx.notify();
                } else if this.editor.is_some() {
                    this.cancel_editor(window, cx);
                } else if this.selected_ids.len() > 1
                    && let Some(id) = this
                        .selected_id
                        .or_else(|| this.cached_items.first().map(|e| e.id))
                {
                    this.select_single(id);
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
                            .child(
                                self.sidebar_pane
                                    .clone()
                                    .cached(StyleRefinement::default().size_full()),
                            ),
                    )
                    .child(
                        resizable_panel()
                            .size_range(
                                px(LIST_PANE_MIN_WIDTH + DETAIL_PANE_MIN_WIDTH)..Pixels::MAX,
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .size_full()
                                    .min_w_0()
                                    // Placeholder for the top bar, which is overlaid at the
                                    // workspace root (below) so it tracks the *visible* width.
                                    .child(div().h(px(TOP_BAR_HEIGHT)).flex_shrink_0())
                                    .when_some(
                                        self.unlocked.import_report.as_ref(),
                                        |pane, report| {
                                            pane.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .px_4()
                                                    .py_2()
                                                    .flex_shrink_0()
                                                    .bg(cx.theme().secondary)
                                                    .text_sm()
                                                    .child(
                                                        Icon::new(IconName::Check)
                                                            .size_4()
                                                            .text_color(cx.theme().primary),
                                                    )
                                                    .child(div().flex_1().min_w_0().child(
                                                        SelectableText::new(
                                                            "migration-summary",
                                                            import_summary(report),
                                                        ),
                                                    ))
                                                    .child(
                                                        Button::new("dismiss-import")
                                                            .ghost()
                                                            .small()
                                                            .icon(IconName::X)
                                                            .on_click(cx.listener(
                                                                |this, _, _, cx| {
                                                                    this.unlocked.import_report =
                                                                        None;
                                                                    cx.notify();
                                                                },
                                                            )),
                                                    ),
                                            )
                                        },
                                    )
                                    .child(
                                        div().flex_1().min_h_0().min_w_0().child(
                                            h_resizable("workspace-inner")
                                                .with_state(&self.inner_resizable)
                                                .child(
                                                    resizable_panel()
                                                        .size(px(LIST_PANE_DEFAULT_WIDTH))
                                                        .size_range(
                                                            px(LIST_PANE_MIN_WIDTH)
                                                                ..px(LIST_PANE_MAX_WIDTH),
                                                        )
                                                        .child(self.items_pane.clone()),
                                                )
                                                .child(
                                                    resizable_panel()
                                                        .size_range(
                                                            px(DETAIL_PANE_MIN_WIDTH)..Pixels::MAX,
                                                        )
                                                        .child(self.detail_pane.clone().cached(
                                                            StyleRefinement::default().size_full(),
                                                        )),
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
            // Animated sort popover menu anchored below the top bar's Search | Sort control
            .when(sort_menu_presence.should_render(), |el| {
                el.child(self.render_sort_menu(sort_menu_presence.progress, window, cx))
            })
            // Modal backdrop for the generator popover attached to Edit's Password row (Field
            // Options and the URL help are attached to their rows and need none)
            .when(show_edit_gen, |el| {
                el.child(self.render_edit_generator_backdrop(cx))
            })
            // Animated item-level `⋯` more actions menu
            .when(item_menu_presence.should_render(), |el| {
                el.child(self.render_item_menu(item_menu_presence.progress, cx))
            })
            // Sidebar group/tag context menu
            .when_some(self.sidebar_menu.as_ref(), |el, menu| {
                el.child(self.render_sidebar_context_menu(menu, window, cx))
            })
            // Item list right-click context menu
            .when_some(self.item_context_menu.as_ref(), |el, menu| {
                el.child(self.render_item_context_menu(menu, window, cx))
            })
            // Confirmation modal when deleting a non-empty group
            .when_some(self.pending_group_delete.as_ref(), |el, pending| {
                el.child(self.render_delete_group_modal(pending, cx))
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
                        .bg(crate::palette::palette(cx.theme().is_dark())
                            .scrim
                            .opacity(p))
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
            // Animated centered New Item template picker modal overlay
            .when(new_item_picker_presence.should_render(), |el| {
                el.child(self.render_new_item_picker_modal(
                    new_item_picker_presence.progress,
                    scale_factor,
                    cx,
                ))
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
