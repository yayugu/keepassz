use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, actions, div, hsla, prelude::FluentBuilder as _, px, relative,
    uniform_list,
};
use keepassz_core::{
    AppConfig, EntryDetail, EntryDraft, EntrySummary, SidebarFilter, SidebarSnapshot, SortOrder,
    SyncBackendConfig, SyncProfile, SyncState, build_backend, estimate_strength, sync_vault,
};
use secrecy::{ExposeSecret as _, SecretString};
use uuid::Uuid;

use crate::generator::{GeneratorDrawer, GeneratorEvent};
use crate::settings_view::SettingsSection;
use crate::ui_helpers::{avatar_badge, strength_badge};
use crate::unlock::UnlockedVault;

actions!(
    keepassz,
    [
        FocusSearch,
        NewItem,
        ToggleGenerator,
        OpenSettings,
        CloseSettings,
        LockVault,
        SaveItem,
        SyncNow,
        CancelEdit,
        SelectPrev,
        SelectNext,
    ]
);

pub enum WorkspaceEvent {
    Lock,
    ToggleTheme,
    OpenSettings(SettingsSection),
    SyncProfileChanged,
    SyncStatusChanged,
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
    _subscriptions: Vec<Subscription>,
}

pub struct VaultWorkspace {
    unlocked: UnlockedVault,
    clipboard_clear_secs: u64,
    auto_lock_minutes: u64,
    compact_density: bool,
    last_activity: Instant,

    focus_handle: FocusHandle,
    list_scroll_handle: UniformListScrollHandle,
    filter: SidebarFilter,
    sort: SortOrder,
    search_input: Entity<InputState>,
    query: String,
    selected_id: Option<Uuid>,
    reveal_password: bool,

    // Cached snapshots so render() stays O(visible rows) even on 500+ entry vaults
    cached_sidebar: SidebarSnapshot,
    cached_items: Vec<EntrySummary>,

    // Responsive sidebar override (None = auto based on window width)
    sidebar_override: Option<bool>,

    editor: Option<EditorForm>,
    adding_group: bool,
    new_group_input: Entity<InputState>,
    generator: Entity<GeneratorDrawer>,
    show_generator: bool,

    // Background save state (prevents Argon2 save from blocking UI thread)
    saving: bool,
    save_pending: bool,

    sync_profile: Option<SyncProfile>,
    syncing: bool,
    sync_error: Option<String>,
    status_toast: Option<String>,
    toast_generation: u64,
    clipboard_generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<WorkspaceEvent> for VaultWorkspace {}

impl Focusable for VaultWorkspace {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VaultWorkspace {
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

        let cached_sidebar = unlocked.vault.sidebar_snapshot();
        let cached_items = unlocked
            .vault
            .list_entries(&SidebarFilter::All, "", SortOrder::TitleAsc);
        let initial_selected = cached_items.first().map(|e| e.id);

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search vault... (Ctrl+K)"));
        let sub_search = cx.subscribe_in(&search_input, window, |this, state, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.note_activity();
                this.query = state.read(cx).value().to_string();
                this.refresh_items_cache();
                cx.notify();
            }
        });

        let new_group_input = cx.new(|cx| InputState::new(window, cx).placeholder("New group name"));
        let sub_group = cx.subscribe_in(&new_group_input, window, |this, _, ev, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm_add_group(window, cx);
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
            list_scroll_handle: UniformListScrollHandle::new(),
            filter: SidebarFilter::All,
            sort: SortOrder::TitleAsc,
            search_input,
            query: String::new(),
            selected_id: initial_selected,
            reveal_password: false,
            cached_sidebar,
            cached_items,
            sidebar_override: None,
            editor: None,
            adding_group: false,
            new_group_input,
            generator,
            show_generator: false,
            saving: false,
            save_pending: false,
            sync_profile,
            syncing: false,
            sync_error: None,
            status_toast: None,
            toast_generation: 0,
            clipboard_generation: 0,
            _subscriptions: vec![sub_search, sub_group, sub_gen],
        };
        if should_auto_sync {
            this.trigger_sync(cx);
        }
        this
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

    fn refresh_all_caches(&mut self) {
        self.cached_sidebar = self.unlocked.vault.sidebar_snapshot();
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
        }
    }

    fn select_delta(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.editor.is_some() || self.show_generator || self.adding_group {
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
            self.list_scroll_handle
                .scroll_to_item(next_idx, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    pub fn trigger_sync(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        if self.syncing {
            return;
        }
        let Some(profile) = self.sync_profile.clone() else {
            cx.emit(WorkspaceEvent::OpenSettings(SettingsSection::Sync));
            return;
        };

        self.syncing = true;
        self.sync_error = None;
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
                this.syncing = false;
                match result {
                    Ok(res) => {
                        let summary = res.outcome.summary();
                        if let Some(updated_vault) = res.updated_vault {
                            this.unlocked.vault = updated_vault;
                            this.refresh_all_caches();
                        }
                        if let Some(prof) = &mut this.sync_profile {
                            prof.state = res.state.clone();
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
                        this.sync_error = None;
                        cx.emit(WorkspaceEvent::SyncProfileChanged);
                        cx.emit(WorkspaceEvent::SyncStatusChanged);
                        this.show_toast(format!("Sync: {summary}"), cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.sync_error = Some(msg.clone());
                        cx.emit(WorkspaceEvent::SyncStatusChanged);
                        this.show_toast(format!("Sync error: {msg}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves an in-memory snapshot of the vault on a background thread so Argon2 encryption
    /// never freezes the UI thread, even on 500+ entry vaults.
    fn persist_vault(&mut self, done_toast: Option<String>, cx: &mut Context<Self>) {
        self.note_activity();
        self.refresh_all_caches();
        if self.saving {
            self.save_pending = true;
            cx.notify();
            return;
        }
        self.saving = true;
        cx.notify();

        let vault_snapshot = self.unlocked.vault.clone();
        let path = self.unlocked.path.clone();
        let password = SecretString::from(self.unlocked.master_password.expose_secret().to_string());
        let keyfile = self.unlocked.keyfile.clone();

        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { vault_snapshot.save_file(&path, &password, keyfile.as_deref()) })
                .await;

            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                if this.save_pending {
                    this.save_pending = false;
                    this.persist_vault(done_toast, cx);
                    return;
                }
                match res {
                    Ok(()) => {
                        if let Some(msg) = done_toast {
                            this.show_toast(msg, cx);
                        }
                        if this.sync_profile.as_ref().is_some_and(|p| p.auto_sync) {
                            this.trigger_sync(cx);
                        }
                    }
                    Err(err) => {
                        this.show_toast(format!("Save failed: {err}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn show_toast(&mut self, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.toast_generation += 1;
        let generation = self.toast_generation;
        self.status_toast = Some(msg.into());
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

    fn open_new_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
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
            window,
            cx,
        );
    }

    fn open_edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.note_activity();
        let Some(id) = self.selected_id else { return };
        let Ok(detail) = self.unlocked.vault.get_entry(id) else {
            return;
        };
        let draft = EntryDraft {
            title: detail.title,
            username: detail.username,
            password: detail.password.expose_secret().to_string(),
            url: detail.url,
            totp_uri: detail.totp_uri,
            notes: detail.notes,
            tags: detail.tags,
            favorite: detail.favorite,
            group_id: Some(detail.group_id),
        };
        self.open_editor_with(Some(id), draft, window, cx);
    }

    fn open_editor_with(
        &mut self,
        editing_id: Option<Uuid>,
        draft: EntryDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("e.g. GitHub")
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

        let sub_pw = cx.subscribe_in(&password, window, |_, _, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });

        title.update(cx, |s, cx| s.focus(window, cx));
        self.generator.update(cx, |g, cx| g.set_can_apply(true, cx));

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
            _subscriptions: vec![sub_pw],
        });
        cx.notify();
    }

    fn cancel_editor(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.editor = None;
        self.generator
            .update(cx, |g, cx| g.set_can_apply(false, cx));
        cx.notify();
    }

    fn save_editor(&mut self, cx: &mut Context<Self>) {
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

        let draft = EntryDraft {
            title,
            username: form.username.read(cx).value().to_string(),
            password: form.password.read(cx).value().to_string(),
            url: form.url.read(cx).value().to_string(),
            totp_uri: form.totp.read(cx).value().to_string(),
            notes: form.notes.read(cx).value().to_string(),
            tags,
            favorite: form.favorite,
            group_id: form.group_id,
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
                self.editor = None;
                self.generator
                    .update(cx, |g, cx| g.set_can_apply(false, cx));
                if matches!(self.filter, SidebarFilter::Trash) {
                    self.filter = SidebarFilter::All;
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
            self.filter = SidebarFilter::Group(gid);
            self.persist_vault(Some("Group created".into()), cx);
        }
        self.adding_group = false;
        self.new_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn cycle_sort(&mut self, cx: &mut Context<Self>) {
        self.note_activity();
        self.sort = match self.sort {
            SortOrder::TitleAsc => SortOrder::TitleDesc,
            SortOrder::TitleDesc => SortOrder::ModifiedDesc,
            SortOrder::ModifiedDesc => SortOrder::TitleAsc,
        };
        self.refresh_items_cache();
        cx.notify();
    }

    fn render_toolbar(
        &self,
        narrow: bool,
        very_narrow: bool,
        sidebar_visible: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let vault_name = self.unlocked.vault.name().to_string();
        let sync_subtitle = if self.saving {
            "Saving...".to_string()
        } else if self.syncing {
            "Syncing...".to_string()
        } else if self.sync_error.is_some() {
            "Sync error".to_string()
        } else if let Some(prof) = &self.sync_profile {
            format!("{} • Synced", prof.backend.kind().label())
        } else {
            "Local only".to_string()
        };
        let sync_configured = self.sync_profile.is_some();

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(52.0))
            .px_3()
            .gap_2p5()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.sidebar_border)
            .min_w_0()
            // Left: sidebar toggle + brand & vault name
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .when(!narrow, |el| el.w(px(208.0)))
                    .child(
                        Button::new("toolbar-toggle-sidebar")
                            .ghost()
                            .small()
                            .icon(if sidebar_visible {
                                IconName::PanelLeftClose
                            } else {
                                IconName::PanelLeftOpen
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.note_activity();
                                this.sidebar_override = Some(!sidebar_visible);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded_md()
                            .flex_shrink_0()
                            .bg(hsla(0.60, 0.80, 0.56, 0.16))
                            .text_color(hsla(0.60, 0.85, 0.62, 1.0))
                            .child(Icon::new(IconName::Shield).size_4()),
                    )
                    .when(!very_narrow, |el| {
                        el.child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .max_w(px(140.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .child(SharedString::from(vault_name)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_color(if self.sync_error.is_some() {
                                            hsla(0.0, 0.80, 0.58, 1.0)
                                        } else {
                                            theme.muted_foreground
                                        })
                                        .child(SharedString::from(sync_subtitle)),
                                ),
                        )
                    }),
            )
            // Center: global search
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.0))
                    .max_w(px(460.0))
                    .child(
                        Input::new(&self.search_input)
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).size_4()),
                    ),
            )
            // Right: primary & utility actions (compact on narrower viewports so nothing clips)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .child({
                        let b = Button::new("toolbar-new-item")
                            .primary()
                            .small()
                            .icon(IconName::Plus);
                        if narrow {
                            b
                        } else {
                            b.label("New Item")
                        }
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.open_new_editor(window, cx);
                        }))
                    })
                    .child({
                        let icon = if self.syncing {
                            IconName::LoaderCircle
                        } else if self.sync_error.is_some() {
                            IconName::CloudOff
                        } else if sync_configured {
                            IconName::CloudCheck
                        } else {
                            IconName::Cloud
                        };
                        let b = Button::new("toolbar-sync").outline().small().icon(icon);
                        if narrow {
                            b
                        } else {
                            b.label(if self.syncing { "Syncing..." } else { "Sync" })
                        }
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_sync(cx);
                        }))
                    })
                    .child({
                        let b = Button::new("toolbar-generator")
                            .when(self.show_generator, |b| b.secondary())
                            .when(!self.show_generator, |b| b.outline())
                            .small()
                            .icon(IconName::Sparkles);
                        if narrow {
                            b
                        } else {
                            b.label("Generator")
                        }
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.note_activity();
                            this.show_generator = !this.show_generator;
                            cx.notify();
                        }))
                    })
                    .child(
                        Button::new("toolbar-settings")
                            .ghost()
                            .small()
                            .icon(IconName::Settings)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.note_activity();
                                cx.emit(WorkspaceEvent::OpenSettings(SettingsSection::General));
                            })),
                    )
                    .child(
                        Button::new("toolbar-theme")
                            .ghost()
                            .small()
                            .icon(if is_dark { IconName::Sun } else { IconName::Moon })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.note_activity();
                                cx.emit(WorkspaceEvent::ToggleTheme);
                            })),
                    )
                    .child({
                        let b = Button::new("toolbar-lock")
                            .ghost()
                            .small()
                            .icon(IconName::Lock);
                        if narrow {
                            b
                        } else {
                            b.label("Lock")
                        }
                        .on_click(cx.listener(|_, _, _, cx| {
                            cx.emit(WorkspaceEvent::Lock);
                        }))
                    }),
            )
    }

    fn render_sidebar(
        &self,
        width: gpui_kit::Pixels,
        is_overlay: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let sidebar_bg = cx.theme().sidebar;
        let sidebar_border = cx.theme().sidebar_border;
        let muted_fg = cx.theme().muted_foreground;

        let snap = &self.cached_sidebar;
        let all_row = self.sidebar_row(
            "nav-all",
            IconName::Inbox,
            "All Items",
            snap.active_count,
            self.filter == SidebarFilter::All,
            SidebarFilter::All,
            is_overlay,
            cx,
        );
        let fav_row = self.sidebar_row(
            "nav-fav",
            IconName::Star,
            "Favorites",
            snap.favorites_count,
            self.filter == SidebarFilter::Favorites,
            SidebarFilter::Favorites,
            is_overlay,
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
                    is_overlay,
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
                    is_overlay,
                    cx,
                )
            })
            .collect();
        let trash_row = self.sidebar_row(
            "nav-trash",
            IconName::Trash,
            "Trash",
            snap.trash_count,
            self.filter == SidebarFilter::Trash,
            SidebarFilter::Trash,
            is_overlay,
            cx,
        );
        let has_tags = !tag_rows.is_empty();

        div()
            .flex()
            .flex_col()
            .justify_between()
            .w(width)
            .flex_shrink_0()
            .h_full()
            .bg(sidebar_bg)
            .border_r_1()
            .border_color(sidebar_border)
            .when(is_overlay, |el| el.shadow_xl())
            .p_3()
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if is_overlay {
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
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
                                    .px_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(muted_fg)
                                            .child("GROUPS"),
                                    )
                                    .child(
                                        Button::new("add-group-btn")
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Plus)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.note_activity();
                                                this.adding_group = !this.adding_group;
                                                if this.adding_group {
                                                    this.new_group_input
                                                        .update(cx, |s, cx| s.focus(window, cx));
                                                }
                                                cx.notify();
                                            })),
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
                    }),
            )
            // Bottom Trash section
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(sidebar_border)
                    .child(trash_row),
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
        close_overlay_on_pick: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let sidebar_accent = theme.sidebar_accent;
        let list_hover = theme.list_hover;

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
            .when(active, |el| el.bg(sidebar_accent).font_medium())
            .when(!active, |el| el.hover(move |s| s.bg(list_hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.note_activity();
                this.filter = target.clone();
                this.editor = None;
                if close_overlay_on_pick {
                    this.sidebar_override = Some(false);
                }
                this.refresh_items_cache();
                cx.notify();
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
                            .text_color(muted_fg),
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
                        .text_color(muted_fg)
                        .child(SharedString::from(count.to_string())),
                )
            })
    }

    fn render_item_list(
        &self,
        width: gpui_kit::Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let item_count = self.cached_items.len();
        let sort_icon = match self.sort {
            SortOrder::TitleAsc => IconName::ArrowDownAZ,
            SortOrder::TitleDesc => IconName::ArrowDownZA,
            SortOrder::ModifiedDesc => IconName::ArrowUpDown,
        };
        let sort_label = match self.sort {
            SortOrder::TitleAsc => "A-Z",
            SortOrder::TitleDesc => "Z-A",
            SortOrder::ModifiedDesc => "Recent",
        };
        let is_trash = self.filter == SidebarFilter::Trash;

        div()
            .flex()
            .flex_col()
            .w(width)
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.background)
            // List header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(format!(
                                "{} {}",
                                item_count,
                                if item_count == 1 { "item" } else { "items" }
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(is_trash && item_count > 0, |el| {
                                el.child(
                                    Button::new("empty-trash-btn")
                                        .danger()
                                        .xsmall()
                                        .label("Empty")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.unlocked.vault.empty_trash();
                                            this.persist_vault(Some("Trash emptied".into()), cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("sort-cycle-btn")
                                    .ghost()
                                    .xsmall()
                                    .icon(sort_icon)
                                    .label(sort_label)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cycle_sort(cx);
                                    })),
                            ),
                    ),
            )
            // Virtualized item rows (smooth at 500+ / 5,000+ entries) or empty state
            .when(item_count == 0, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .p_6()
                        .gap_3()
                        .text_center()
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child(if !self.query.is_empty() {
                                    "No matching items"
                                } else if is_trash {
                                    "Trash is empty"
                                } else {
                                    "No items yet"
                                }),
                        )
                        .when(!is_trash && self.query.is_empty(), |empty| {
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
                    uniform_list(
                        "entry-uniform-list",
                        item_count,
                        cx.processor(|this, range: Range<usize>, _window, cx| {
                            let theme = cx.theme();
                            let fg = theme.foreground;
                            let muted_fg = theme.muted_foreground;
                            let list_active = theme.list_active;
                            let list_hover = theme.list_hover;
                            let compact = this.compact_density;
                            let row_h = if compact { px(48.0) } else { px(60.0) };
                            let avatar_sz = if compact { 28.0 } else { 34.0 };
                            let selected_id = this.selected_id;

                            range
                                .filter_map(|ix| this.cached_items.get(ix))
                                .map(|item| {
                                    let is_selected = Some(item.id) == selected_id;
                                    let id = item.id;
                                    let subtitle = if !item.username.is_empty() {
                                        item.username.clone()
                                    } else {
                                        item.url.clone()
                                    };

                                    div().h(row_h).px_2().pb_1().child(
                                        div()
                                            .id(SharedString::from(format!("row-{id}")))
                                            .flex()
                                            .items_center()
                                            .size_full()
                                            .gap_2p5()
                                            .px_2p5()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .when(is_selected, |el| el.bg(list_active))
                                            .when(!is_selected, |el| {
                                                el.hover(move |s| s.bg(list_hover))
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.note_activity();
                                                this.selected_id = Some(id);
                                                this.reveal_password = false;
                                                this.editor = None;
                                                this.generator
                                                    .update(cx, |g, cx| g.set_can_apply(false, cx));
                                                cx.notify();
                                            }))
                                            .child(avatar_badge(&item.title, avatar_sz))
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
                                                                    .font_medium()
                                                                    .text_color(fg)
                                                                    .overflow_hidden()
                                                                    .whitespace_nowrap()
                                                                    .text_ellipsis()
                                                                    .child(SharedString::from(
                                                                        item.title.clone(),
                                                                    )),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex()
                                                                    .items_center()
                                                                    .gap_1()
                                                                    .flex_shrink_0()
                                                                    .when(item.has_totp, |b| {
                                                                        b.child(
                                                                            Icon::new(
                                                                                IconName::Clock,
                                                                            )
                                                                            .size_3()
                                                                            .text_color(muted_fg),
                                                                        )
                                                                    })
                                                                    .when(item.favorite, |b| {
                                                                        b.child(
                                                                            Icon::new(
                                                                                IconName::StarFill,
                                                                            )
                                                                            .size_3()
                                                                            .text_color(hsla(
                                                                                0.12, 0.90, 0.52,
                                                                                1.0,
                                                                            )),
                                                                        )
                                                                    }),
                                                            ),
                                                    )
                                                    .when(!subtitle.is_empty(), |sub| {
                                                        sub.child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(muted_fg)
                                                                .overflow_hidden()
                                                                .whitespace_nowrap()
                                                                .text_ellipsis()
                                                                .child(SharedString::from(
                                                                    subtitle,
                                                                )),
                                                        )
                                                    }),
                                            ),
                                    )
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.list_scroll_handle)
                    .flex_1()
                    .h_full()
                    .py_1p5(),
                )
            })
    }

    fn render_right_pane(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.editor.is_some() {
            return self.render_editor(cx).into_any_element();
        }
        self.render_detail(cx).into_any_element()
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> impl IntoElement {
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

        div()
            .id("editor-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .p_6()
            .gap_4()
            // Editor header
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pb_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xl()
                            .font_semibold()
                            .child(if is_editing { "Edit Item" } else { "New Item" }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("editor-cancel")
                                    .outline()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_editor(cx);
                                    })),
                            )
                            .child(
                                Button::new("editor-save")
                                    .primary()
                                    .small()
                                    .icon(IconName::Check)
                                    .label("Save")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_editor(cx);
                                    })),
                            ),
                    ),
            )
            // Fields
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(640.0))
                    .gap_3()
                    .child(field_block("Title", Input::new(&form.title), cx))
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
                            .child(div().flex().flex_wrap().gap_1p5().children(group_buttons)),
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
                    .child(field_block(
                        "Tags (comma-separated)",
                        Input::new(&form.tags),
                        cx,
                    ))
                    .child(field_block("Notes", Textarea::new(&form.notes), cx)),
            )
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let detail: Option<EntryDetail> = self
            .selected_id
            .and_then(|id| self.unlocked.vault.get_entry(id).ok());

        let container = div()
            .id("detail-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .p_6()
            .gap_5();

        let Some(entry) = detail else {
            return container
                .items_center()
                .justify_center()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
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
        let pw_display = if self.reveal_password {
            pw_plain.clone()
        } else if pw_plain.is_empty() {
            String::new()
        } else {
            "••••••••••••".to_string()
        };

        container
            // Header (wraps gracefully on narrower windows)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .pb_4()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .min_w_0()
                            .flex_1()
                            .child(avatar_badge(&entry.title, 44.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(entry.title.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(if entry.in_trash {
                                                "Trash".to_string()
                                            } else if entry.group_name.is_empty() {
                                                self.unlocked.vault.name().to_string()
                                            } else {
                                                entry.group_name.clone()
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .flex_shrink_0()
                            .when(!entry.in_trash, |el| {
                                el.child(
                                    Button::new("detail-fav")
                                        .ghost()
                                        .small()
                                        .icon(if entry.favorite {
                                            IconName::StarFill
                                        } else {
                                            IconName::Star
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Ok(fav) =
                                                this.unlocked.vault.toggle_favorite(entry_id)
                                            {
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
                                    Button::new("detail-edit")
                                        .outline()
                                        .small()
                                        .icon(IconName::Pencil)
                                        .label("Edit")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_edit_selected(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("detail-trash")
                                        .ghost()
                                        .small()
                                        .icon(IconName::Trash)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.unlocked.vault.move_to_trash(entry_id).is_ok() {
                                                this.persist_vault(
                                                    Some("Moved to Trash".into()),
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                            })
                            .when(entry.in_trash, |el| {
                                el.child(
                                    Button::new("detail-restore")
                                        .outline()
                                        .small()
                                        .icon(IconName::RotateCcw)
                                        .label("Restore")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this
                                                .unlocked
                                                .vault
                                                .restore_from_trash(entry_id)
                                                .is_ok()
                                            {
                                                this.persist_vault(
                                                    Some("Restored item".into()),
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("detail-delete-forever")
                                        .danger()
                                        .small()
                                        .icon(IconName::Trash)
                                        .label("Delete")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this
                                                .unlocked
                                                .vault
                                                .delete_permanently(entry_id)
                                                .is_ok()
                                            {
                                                this.persist_vault(
                                                    Some("Permanently deleted".into()),
                                                    cx,
                                                );
                                            }
                                        })),
                                )
                            }),
                    ),
            )
            // Credentials Card
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .max_w(px(680.0))
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    // Username
                    .child({
                        let user = entry.username.clone();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_4()
                            .py_3()
                            .border_b_1()
                            .border_color(theme.border)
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
                                            .text_color(theme.muted_foreground)
                                            .child("Username"),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.foreground)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(if user.is_empty() {
                                                "—".to_string()
                                            } else {
                                                user.clone()
                                            })),
                                    ),
                            )
                            .when(!user.is_empty(), |row| {
                                row.child(
                                    Button::new("copy-username")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Copy)
                                        .label("Copy")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_secret("username", user.clone(), false, cx);
                                        })),
                                )
                            })
                    })
                    // Password
                    .child({
                        let pw = pw_plain.clone();
                        let has_below = entry.totp.is_some() || !entry.url.is_empty();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_4()
                            .py_3()
                            .when(has_below, |r| r.border_b_1().border_color(theme.border))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child("Password"),
                                            )
                                            .when(!pw.is_empty(), |el| {
                                                el.child(strength_badge(pw_strength))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.foreground)
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .child(SharedString::from(if pw_display.is_empty() {
                                                "—".to_string()
                                            } else {
                                                pw_display
                                            })),
                                    ),
                            )
                            .when(!pw.is_empty(), |row| {
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .flex_shrink_0()
                                        .child(
                                            Button::new("toggle-pw-reveal")
                                                .ghost()
                                                .xsmall()
                                                .icon(if self.reveal_password {
                                                    IconName::EyeOff
                                                } else {
                                                    IconName::Eye
                                                })
                                                .label(if self.reveal_password {
                                                    "Hide"
                                                } else {
                                                    "Reveal"
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.note_activity();
                                                    this.reveal_password = !this.reveal_password;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            Button::new("copy-password")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Copy)
                                                .label("Copy")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.copy_secret(
                                                        "password",
                                                        pw.clone(),
                                                        true,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                )
                            })
                    })
                    // TOTP with live countdown progress bar
                    .when_some(entry.totp.clone(), |card, totp| {
                        let code = totp.code.clone();
                        let has_url = !entry.url.is_empty();
                        let frac = if totp.period_secs > 0 {
                            (totp.remaining_secs as f32 / totp.period_secs as f32).clamp(0.0, 1.0)
                        } else {
                            0.0
                        };
                        let urgent = totp.remaining_secs <= 5;
                        let accent = if urgent {
                            hsla(0.04, 0.85, 0.56, 1.0)
                        } else {
                            hsla(0.60, 0.82, 0.58, 1.0)
                        };
                        let accent_bg = if urgent {
                            hsla(0.04, 0.80, 0.54, 0.16)
                        } else {
                            hsla(0.60, 0.78, 0.54, 0.16)
                        };

                        card.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .px_4()
                                .py_3()
                                .when(has_url, |r| r.border_b_1().border_color(theme.border))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(theme.muted_foreground)
                                                        .child("One-Time Password"),
                                                )
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded_full()
                                                        .bg(accent_bg)
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(accent)
                                                        .child(SharedString::from(format!(
                                                            "{}s",
                                                            totp.remaining_secs
                                                        ))),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xl()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(SharedString::from(totp.formatted)),
                                        )
                                        .child(
                                            div()
                                                .w(px(140.0))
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
                                        ),
                                )
                                .child(
                                    Button::new("copy-totp")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Copy)
                                        .label("Copy")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_secret("TOTP code", code.clone(), true, cx);
                                        })),
                                ),
                        )
                    })
                    // Website (with Open in Browser + Copy)
                    .when(!entry.url.is_empty(), |card| {
                        let url_copy = entry.url.clone();
                        let url_open = entry.url.clone();
                        card.child(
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
                                        .flex_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Website"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1p5()
                                                .min_w_0()
                                                .text_sm()
                                                .text_color(theme.link)
                                                .child(
                                                    Icon::new(IconName::Globe)
                                                        .size_3p5()
                                                        .flex_shrink_0(),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .child(SharedString::from(
                                                            entry.url.clone(),
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .flex_shrink_0()
                                        .child(
                                            Button::new("open-url")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::ExternalLink)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.note_activity();
                                                    let target = if url_open.starts_with("http://")
                                                        || url_open.starts_with("https://")
                                                    {
                                                        url_open.clone()
                                                    } else {
                                                        format!("https://{url_open}")
                                                    };
                                                    cx.open_url(&target);
                                                })),
                                        )
                                        .child(
                                            Button::new("copy-url")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Copy)
                                                .label("Copy")
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.copy_secret(
                                                        "website URL",
                                                        url_copy.clone(),
                                                        false,
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    }),
            )
            // Tags
            .when(!entry.tags.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1p5()
                        .w_full()
                        .max_w(px(680.0))
                        .children(entry.tags.iter().map(|tag| {
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_2p5()
                                .py_1()
                                .rounded_full()
                                .bg(theme.secondary)
                                .border_1()
                                .border_color(theme.border)
                                .text_xs()
                                .text_color(theme.foreground)
                                .child(Icon::new(IconName::Tag).size_3())
                                .child(SharedString::from(tag.clone()))
                        })),
                )
            })
            // Notes
            .when(!entry.notes.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_w(px(680.0))
                        .gap_1p5()
                        .p_4()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.secondary)
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Notes"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.foreground)
                                .child(SharedString::from(entry.notes.clone())),
                        ),
                )
            })
            // Timestamps footer
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .pt_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .when_some(entry.last_modified, |el, ts| {
                        el.child(SharedString::from(format!(
                            "Last modified: {}",
                            ts.format("%Y-%m-%d %H:%M UTC")
                        )))
                    })
                    .when_some(entry.created, |el, ts| {
                        el.child(SharedString::from(format!(
                            "Created: {}",
                            ts.format("%Y-%m-%d %H:%M UTC")
                        )))
                    }),
            )
    }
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
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let vw = window.viewport_size().width;
        let very_narrow = vw < px(700.0);
        let narrow = vw < px(920.0);
        let medium = vw < px(1140.0);

        let sidebar_visible = self.sidebar_override.unwrap_or(!narrow);
        let sidebar_is_overlay = sidebar_visible && narrow;
        let sidebar_width = if medium { px(198.0) } else { px(220.0) };
        let list_width = if very_narrow {
            px(216.0)
        } else if narrow {
            px(244.0)
        } else if medium {
            px(264.0)
        } else {
            px(292.0)
        };

        div()
            .key_context("KeePassZWorkspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.note_activity();
                this.search_input.update(cx, |s, cx| s.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &NewItem, window, cx| {
                this.open_new_editor(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleGenerator, _, cx| {
                this.note_activity();
                this.show_generator = !this.show_generator;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.note_activity();
                cx.emit(WorkspaceEvent::OpenSettings(SettingsSection::General));
            }))
            .on_action(cx.listener(|_, _: &LockVault, _, cx| {
                cx.emit(WorkspaceEvent::Lock);
            }))
            .on_action(cx.listener(|this, _: &SaveItem, _, cx| {
                if this.editor.is_some() {
                    this.save_editor(cx);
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
                if this.show_generator {
                    this.show_generator = false;
                    cx.notify();
                } else if this.editor.is_some() {
                    this.cancel_editor(cx);
                } else if this.adding_group {
                    this.adding_group = false;
                    cx.notify();
                } else if this.sidebar_override == Some(true) {
                    this.sidebar_override = Some(false);
                    cx.notify();
                }
            }))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(self.render_toolbar(narrow, very_narrow, sidebar_visible, cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .when(sidebar_visible && !sidebar_is_overlay, |el| {
                        el.child(self.render_sidebar(sidebar_width, false, cx))
                    })
                    .child(self.render_item_list(list_width, cx))
                    .child(self.render_right_pane(cx))
                    // Narrow-viewport overlay sidebar drawer
                    .when(sidebar_is_overlay, |el| {
                        el.child(
                            div()
                                .id("sidebar-backdrop")
                                .absolute()
                                .inset_0()
                                .flex()
                                .bg(hsla(0.0, 0.0, 0.0, 0.35))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.sidebar_override = Some(false);
                                        cx.notify();
                                    }),
                                )
                                .child(self.render_sidebar(px(236.0), true, cx)),
                        )
                    }),
            )
            // Centered Password Generator modal overlay
            .when(self.show_generator, |el| {
                el.child(
                    div()
                        .id("generator-backdrop")
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .bg(hsla(0.0, 0.0, 0.0, 0.48))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_generator = false;
                                cx.notify();
                            }),
                        )
                        .child(self.generator.clone()),
                )
            })
            // Subtle bottom-right status toast
            .when_some(self.status_toast.clone(), |el, msg| {
                el.child(
                    div()
                        .absolute()
                        .bottom_4()
                        .right_4()
                        .px_3p5()
                        .py_2()
                        .rounded_lg()
                        .bg(fg)
                        .text_color(bg)
                        .text_xs()
                        .font_medium()
                        .shadow_md()
                        .child(SharedString::from(msg)),
                )
            })
    }
}
