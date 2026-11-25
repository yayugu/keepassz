use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use gpui_kit::{
    AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, actions, div, hsla,
    prelude::FluentBuilder as _, px,
};
use keepassz_core::{
    AppConfig, EntryDetail, EntryDraft, EntrySummary, SidebarFilter, SortOrder, SyncBackendConfig,
    SyncProfile, build_backend, estimate_strength, sync_vault,
};
use secrecy::{ExposeSecret as _, SecretString};
use uuid::Uuid;

use crate::generator::{GeneratorDrawer, GeneratorEvent};
use crate::sync_drawer::{SyncDrawer, SyncDrawerEvent};
use crate::ui_helpers::{avatar_badge, strength_badge};
use crate::unlock::UnlockedVault;

actions!(
    keepassz,
    [
        FocusSearch,
        NewItem,
        ToggleGenerator,
        LockVault,
        SaveItem,
        SyncNow,
        CancelEdit
    ]
);

pub enum WorkspaceEvent {
    Lock,
    ToggleTheme,
    SyncProfileChanged,
    OAuthAppUpdated {
        dropbox_app_key: String,
        google_client_id: String,
        google_client_secret: String,
    },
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
    focus_handle: FocusHandle,
    filter: SidebarFilter,
    sort: SortOrder,
    search_input: Entity<InputState>,
    query: String,
    selected_id: Option<Uuid>,
    reveal_password: bool,
    editor: Option<EditorForm>,
    adding_group: bool,
    new_group_input: Entity<InputState>,
    generator: Entity<GeneratorDrawer>,
    show_generator: bool,
    sync_profile: Option<SyncProfile>,
    sync_drawer: Entity<SyncDrawer>,
    show_sync_drawer: bool,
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
        let initial_selected = unlocked
            .vault
            .list_entries(&SidebarFilter::All, "", SortOrder::TitleAsc)
            .first()
            .map(|e| e.id);

        let default_file_name = unlocked
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Personal.kdbx")
            .to_string();

        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search vault..."));
        let sub_search = cx.subscribe_in(&search_input, window, |this, state, ev, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.query = state.read(cx).value().to_string();
                this.sync_selection();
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

        let sync_drawer = cx.new(|cx| {
            SyncDrawer::new(
                sync_profile.as_ref(),
                app_config,
                &default_file_name,
                window,
                cx,
            )
        });
        let sub_sync = cx.subscribe_in(&sync_drawer, window, |this, drawer, ev, _, cx| match ev {
            SyncDrawerEvent::Close => {
                this.show_sync_drawer = false;
                cx.notify();
            }
            SyncDrawerEvent::Save { sync_now } => {
                if let Some(profile) = drawer.update(cx, |d, _| d.take_profile()) {
                    this.sync_profile = Some(profile.clone());
                    this.sync_error = None;
                    this.sync_drawer.update(cx, |d, cx| {
                        d.set_status(true, false, Some(profile.state.clone()), None, cx);
                    });
                    cx.emit(WorkspaceEvent::SyncProfileChanged);
                    if *sync_now {
                        this.trigger_sync(cx);
                    } else {
                        this.show_toast("Saved sync settings", cx);
                    }
                    cx.notify();
                }
            }
            SyncDrawerEvent::Disconnect => {
                this.sync_profile = None;
                this.sync_error = None;
                this.sync_drawer
                    .update(cx, |d, cx| d.set_status(false, false, None, None, cx));
                cx.emit(WorkspaceEvent::SyncProfileChanged);
                this.show_toast("Sync disconnected", cx);
                cx.notify();
            }
            SyncDrawerEvent::OAuthAppUpdated {
                dropbox_app_key,
                google_client_id,
                google_client_secret,
            } => {
                cx.emit(WorkspaceEvent::OAuthAppUpdated {
                    dropbox_app_key: dropbox_app_key.clone(),
                    google_client_id: google_client_id.clone(),
                    google_client_secret: google_client_secret.clone(),
                });
            }
        });

        // 1-second timer to keep live TOTP countdown codes ticking.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = this
                    .update(cx, |this, cx| {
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
            focus_handle,
            filter: SidebarFilter::All,
            sort: SortOrder::TitleAsc,
            search_input,
            query: String::new(),
            selected_id: initial_selected,
            reveal_password: false,
            editor: None,
            adding_group: false,
            new_group_input,
            generator,
            show_generator: false,
            sync_profile,
            sync_drawer,
            show_sync_drawer: false,
            syncing: false,
            sync_error: None,
            status_toast: None,
            toast_generation: 0,
            clipboard_generation: 0,
            _subscriptions: vec![sub_search, sub_group, sub_gen, sub_sync],
        };
        if should_auto_sync {
            this.trigger_sync(cx);
        }
        this
    }

    pub fn sync_profile_snapshot(&self) -> (PathBuf, Option<SyncProfile>) {
        (self.unlocked.path.clone(), self.sync_profile.clone())
    }

    pub fn trigger_sync(&mut self, cx: &mut Context<Self>) {
        if self.syncing {
            return;
        }
        let Some(profile) = self.sync_profile.clone() else {
            self.show_sync_drawer = true;
            self.show_generator = false;
            cx.notify();
            return;
        };

        self.syncing = true;
        self.sync_error = None;
        self.sync_drawer.update(cx, |d, cx| {
            d.set_status(true, true, Some(profile.state.clone()), None, cx);
        });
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
                            this.sync_selection();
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
                        this.sync_drawer.update(cx, |d, cx| {
                            d.set_status(true, false, Some(res.state), None, cx);
                        });
                        cx.emit(WorkspaceEvent::SyncProfileChanged);
                        this.show_toast(format!("Sync: {summary}"), cx);
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        this.sync_error = Some(msg.clone());
                        let state = this.sync_profile.as_ref().map(|p| p.state.clone());
                        this.sync_drawer.update(cx, |d, cx| {
                            d.set_status(true, false, state, Some(msg.clone()), cx);
                        });
                        this.show_toast(format!("Sync error: {msg}"), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn persist_vault(&mut self, cx: &mut Context<Self>) -> bool {
        match self.unlocked.vault.save_file(
            &self.unlocked.path,
            &self.unlocked.master_password,
            self.unlocked.keyfile.as_deref(),
        ) {
            Ok(()) => {
                if self.sync_profile.as_ref().is_some_and(|p| p.auto_sync) {
                    self.trigger_sync(cx);
                }
                true
            }
            Err(err) => {
                self.show_toast(format!("Save failed: {err}"), cx);
                false
            }
        }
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

    fn current_items(&self) -> Vec<EntrySummary> {
        self.unlocked
            .vault
            .list_entries(&self.filter, &self.query, self.sort)
    }

    fn sync_selection(&mut self) {
        let items = self.current_items();
        if !items.iter().any(|e| Some(e.id) == self.selected_id) {
            self.selected_id = items.first().map(|e| e.id);
            self.reveal_password = false;
        }
    }

    fn open_new_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let default_group = match &self.filter {
            SidebarFilter::Group(gid) => Some(*gid),
            _ => None,
        };
        self.open_editor_with(None, EntryDraft {
            group_id: default_group,
            ..Default::default()
        }, window, cx);
    }

    fn open_edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        self.editor = None;
        self.generator
            .update(cx, |g, cx| g.set_can_apply(false, cx));
        cx.notify();
    }

    fn save_editor(&mut self, cx: &mut Context<Self>) {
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
                if self.persist_vault(cx) {
                    self.show_toast(
                        if editing_id.is_some() {
                            "Saved changes to vault"
                        } else {
                            "Created item & saved vault"
                        },
                        cx,
                    );
                }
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
            self.sync_selection();
            if self.persist_vault(cx) {
                self.show_toast("Group created", cx);
            }
        }
        self.adding_group = false;
        self.new_group_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn cycle_sort(&mut self, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            SortOrder::TitleAsc => SortOrder::TitleDesc,
            SortOrder::TitleDesc => SortOrder::ModifiedDesc,
            SortOrder::ModifiedDesc => SortOrder::TitleAsc,
        };
        cx.notify();
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let vault_name = self.unlocked.vault.name().to_string();
        let sync_subtitle = if self.syncing {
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
            .px_4()
            .gap_3()
            .bg(theme.sidebar)
            .border_b_1()
            .border_color(theme.sidebar_border)
            // Left: brand & vault name
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .w(px(204.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(28.0))
                            .h(px(28.0))
                            .rounded_md()
                            .bg(hsla(0.58, 0.72, 0.50, 0.16))
                            .text_color(hsla(0.58, 0.78, 0.48, 1.0))
                            .child(Icon::new(IconName::Shield).size_4()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .child(SharedString::from(vault_name)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if self.sync_error.is_some() {
                                        hsla(0.0, 0.80, 0.55, 1.0)
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(SharedString::from(sync_subtitle)),
                            ),
                    ),
            )
            // Center: global search
            .child(
                div()
                    .flex_1()
                    .max_w(px(460.0))
                    .child(
                        Input::new(&self.search_input)
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).size_4()),
                    ),
            )
            // Right: primary & utility actions
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("toolbar-new-item")
                            .primary()
                            .small()
                            .icon(IconName::Plus)
                            .label("New Item")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_new_editor(window, cx);
                            })),
                    )
                    .child(
                        Button::new("toolbar-sync")
                            .when(self.show_sync_drawer, |b| b.secondary())
                            .when(!self.show_sync_drawer, |b| b.outline())
                            .small()
                            .icon(if self.sync_error.is_some() {
                                IconName::CloudOff
                            } else if sync_configured {
                                IconName::CloudCheck
                            } else {
                                IconName::Cloud
                            })
                            .label(if self.syncing { "Syncing..." } else { "Sync" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.sync_profile.is_some() {
                                    this.trigger_sync(cx);
                                } else {
                                    this.show_sync_drawer = !this.show_sync_drawer;
                                    if this.show_sync_drawer {
                                        this.show_generator = false;
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                    .when(sync_configured, |el| {
                        el.child(
                            Button::new("toolbar-sync-settings")
                                .ghost()
                                .small()
                                .icon(IconName::Settings)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_sync_drawer = !this.show_sync_drawer;
                                    if this.show_sync_drawer {
                                        this.show_generator = false;
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("toolbar-generator")
                            .when(self.show_generator, |b| b.secondary())
                            .when(!self.show_generator, |b| b.outline())
                            .small()
                            .icon(IconName::Sparkles)
                            .label("Generator")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_generator = !this.show_generator;
                                if this.show_generator {
                                    this.show_sync_drawer = false;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("toolbar-theme")
                            .ghost()
                            .small()
                            .icon(if is_dark { IconName::Sun } else { IconName::Moon })
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(WorkspaceEvent::ToggleTheme);
                            })),
                    )
                    .child(
                        Button::new("toolbar-lock")
                            .ghost()
                            .small()
                            .icon(IconName::Lock)
                            .label("Lock")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(WorkspaceEvent::Lock);
                            })),
                    ),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sidebar_bg = cx.theme().sidebar;
        let sidebar_border = cx.theme().sidebar_border;
        let muted_fg = cx.theme().muted_foreground;

        let active_count = self.unlocked.vault.active_count();
        let fav_count = self.unlocked.vault.favorites_count();
        let trash_count = self.unlocked.vault.trash_count();
        let groups = self.unlocked.vault.groups();
        let tags = self.unlocked.vault.tags();

        let all_row = self.sidebar_row(
            "nav-all",
            IconName::Inbox,
            "All Items",
            active_count,
            self.filter == SidebarFilter::All,
            SidebarFilter::All,
            cx,
        );
        let fav_row = self.sidebar_row(
            "nav-fav",
            IconName::Star,
            "Favorites",
            fav_count,
            self.filter == SidebarFilter::Favorites,
            SidebarFilter::Favorites,
            cx,
        );
        let group_rows: Vec<_> = groups
            .into_iter()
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
        let tag_rows: Vec<_> = tags
            .into_iter()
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
        let trash_row = self.sidebar_row(
            "nav-trash",
            IconName::Trash,
            "Trash",
            trash_count,
            self.filter == SidebarFilter::Trash,
            SidebarFilter::Trash,
            cx,
        );
        let has_tags = !tag_rows.is_empty();

        div()
            .flex()
            .flex_col()
            .justify_between()
            .w(px(220.0))
            .h_full()
            .bg(sidebar_bg)
            .border_r_1()
            .border_color(sidebar_border)
            .p_3()
            .child(
                div()
                    .flex()
                    .flex_col()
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
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        div()
            .id(SharedString::from(id.to_string()))
            .flex()
            .items_center()
            .justify_between()
            .px_2()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .when(active, |el| el.bg(theme.sidebar_accent).font_medium())
            .when(!active, |el| el.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter = target.clone();
                this.editor = None;
                this.sync_selection();
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(icon)
                            .size_4()
                            .text_color(theme.muted_foreground),
                    )
                    .child(SharedString::from(label.to_string())),
            )
            .when(count > 0, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(count.to_string())),
                )
            })
    }

    fn render_item_list(&self, items: &[EntrySummary], cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let selected_id = self.selected_id;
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
            .w(px(300.0))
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
                                items.len(),
                                if items.len() == 1 { "item" } else { "items" }
                            ))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .when(is_trash && !items.is_empty(), |el| {
                                el.child(
                                    Button::new("empty-trash-btn")
                                        .danger()
                                        .xsmall()
                                        .label("Empty")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.unlocked.vault.empty_trash();
                                            this.sync_selection();
                                            if this.persist_vault(cx) {
                                                this.show_toast("Trash emptied", cx);
                                            }
                                            cx.notify();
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
            // Item rows or empty state
            .child(
                div()
                    .id("entry-list-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .p_2()
                    .gap_1()
                    .when(items.is_empty(), |el| {
                        el.items_center().justify_center().p_6().child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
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
                    .children(items.iter().map(|item| {
                        let is_selected = Some(item.id) == selected_id;
                        let id = item.id;
                        let subtitle = if !item.username.is_empty() {
                            item.username.clone()
                        } else {
                            item.url.clone()
                        };

                        div()
                            .id(SharedString::from(format!("row-{id}")))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .px_2p5()
                            .py_2()
                            .rounded_md()
                            .cursor_pointer()
                            .when(is_selected, |el| el.bg(theme.list_active))
                            .when(!is_selected, |el| el.hover(|s| s.bg(theme.list_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_id = Some(id);
                                this.reveal_password = false;
                                this.editor = None;
                                this.generator
                                    .update(cx, |g, cx| g.set_can_apply(false, cx));
                                cx.notify();
                            }))
                            .child(avatar_badge(&item.title, 34.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_medium()
                                                    .text_color(theme.foreground)
                                                    .child(SharedString::from(item.title.clone())),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1()
                                                    .when(item.has_totp, |b| {
                                                        b.child(
                                                            Icon::new(IconName::Clock)
                                                                .size_3()
                                                                .text_color(theme.muted_foreground),
                                                        )
                                                    })
                                                    .when(item.favorite, |b| {
                                                        b.child(
                                                            Icon::new(IconName::Star)
                                                                .size_3()
                                                                .text_color(hsla(
                                                                    0.12, 0.90, 0.50, 1.0,
                                                                )),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(!subtitle.is_empty(), |sub| {
                                        sub.child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(SharedString::from(subtitle)),
                                        )
                                    }),
                            )
                    })),
            )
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

        div()
            .id("editor-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .p_6()
            .gap_4()
            // Editor header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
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
                    .max_w(px(640.0))
                    .gap_3()
                    .child(field_block("Title", Input::new(&form.title), cx))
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
                                            .child(Input::new(&form.password).mask_toggle()),
                                    )
                                    .child(
                                        Button::new("editor-open-gen")
                                            .outline()
                                            .icon(IconName::Sparkles)
                                            .label("Generate")
                                            .on_click(cx.listener(|this, _, _, cx| {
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
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb_4()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(avatar_badge(&entry.title, 44.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_semibold()
                                            .text_color(theme.foreground)
                                            .child(SharedString::from(entry.title.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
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
                            .gap_2()
                            .when(!entry.in_trash, |el| {
                                el.child(
                                    Button::new("detail-fav")
                                        .ghost()
                                        .small()
                                        .icon(IconName::Star)
                                        .label(if entry.favorite { "Starred" } else { "Favorite" })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Ok(fav) =
                                                this.unlocked.vault.toggle_favorite(entry_id)
                                            {
                                                if this.persist_vault(cx) {
                                                    this.show_toast(
                                                        if fav {
                                                            "Added to Favorites"
                                                        } else {
                                                            "Removed from Favorites"
                                                        },
                                                        cx,
                                                    );
                                                }
                                                this.sync_selection();
                                                cx.notify();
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
                                                this.sync_selection();
                                                if this.persist_vault(cx) {
                                                    this.show_toast("Moved to Trash", cx);
                                                }
                                                cx.notify();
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
                                                this.sync_selection();
                                                if this.persist_vault(cx) {
                                                    this.show_toast("Restored item", cx);
                                                }
                                                cx.notify();
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("detail-delete-forever")
                                        .danger()
                                        .small()
                                        .icon(IconName::Trash)
                                        .label("Delete Permanently")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this
                                                .unlocked
                                                .vault
                                                .delete_permanently(entry_id)
                                                .is_ok()
                                            {
                                                this.sync_selection();
                                                if this.persist_vault(cx) {
                                                    this.show_toast("Permanently deleted", cx);
                                                }
                                                cx.notify();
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
                            .px_4()
                            .py_3()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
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
                            .px_4()
                            .py_3()
                            .when(has_below, |r| r.border_b_1().border_color(theme.border))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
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
                    // TOTP
                    .when_some(entry.totp.clone(), |card, totp| {
                        let code = totp.code.clone();
                        let has_url = !entry.url.is_empty();
                        card.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .px_4()
                                .py_3()
                                .when(has_url, |r| r.border_b_1().border_color(theme.border))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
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
                                                        .bg(hsla(0.58, 0.72, 0.50, 0.14))
                                                        .text_xs()
                                                        .text_color(hsla(0.58, 0.75, 0.45, 1.0))
                                                        .child(SharedString::from(format!(
                                                            "{}s",
                                                            totp.remaining_secs
                                                        ))),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_lg()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(SharedString::from(totp.formatted)),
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
                    // Website
                    .when(!entry.url.is_empty(), |card| {
                        let url = entry.url.clone();
                        card.child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .px_4()
                                .py_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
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
                                                .text_sm()
                                                .text_color(hsla(0.58, 0.78, 0.48, 1.0))
                                                .child(Icon::new(IconName::Globe).size_3p5())
                                                .child(SharedString::from(url.clone())),
                                        ),
                                )
                                .child(
                                    Button::new("copy-url")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Copy)
                                        .label("Copy")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.copy_secret("website URL", url.clone(), false, cx);
                                        })),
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let items = self.current_items();

        div()
            .key_context("KeePassZWorkspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.search_input.update(cx, |s, cx| s.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &NewItem, window, cx| {
                this.open_new_editor(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleGenerator, _, cx| {
                this.show_generator = !this.show_generator;
                cx.notify();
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
            .on_action(cx.listener(|this, _: &CancelEdit, _, cx| {
                if this.show_sync_drawer {
                    this.show_sync_drawer = false;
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
            .child(self.render_toolbar(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sidebar(cx))
                    .child(self.render_item_list(&items, cx))
                    .child(self.render_right_pane(cx))
                    .when(self.show_generator, |el| el.child(self.generator.clone()))
                    .when(self.show_sync_drawer, |el| el.child(self.sync_drawer.clone())),
            )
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
