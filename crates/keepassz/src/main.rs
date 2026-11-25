use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName,
    button::Button,
    input::{Input, InputEvent, InputState},
};
use gpui_kit::base::StyledExt as _;
use gpui_kit::{
    AppContext as _, Bounds, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, WindowBounds, WindowOptions, div, prelude::FluentBuilder as _, px, size,
};
use keepassz_core::{EntryDraft, EntrySummary, Vault};
use uuid::Uuid;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(1160.0), px(740.0)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| KeePassZApp::new(window, cx)),
            )
            .expect("failed to open KeePassZ window");
        });
}

struct KeePassZApp {
    vault: Vault,
    search_input: Entity<InputState>,
    query: String,
    selected_id: Option<Uuid>,
    reveal_password: bool,
    _subscriptions: Vec<Subscription>,
}

impl KeePassZApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut vault = Vault::new("Personal");
        let first_id = vault.add_entry(EntryDraft {
            title: "GitHub".into(),
            username: "yayugu".into(),
            password: "demo-github-password".into(),
            url: "https://github.com".into(),
            notes: "KeePassZ repository & OSS account.".into(),
            tags: vec!["Developer".into()],
        });
        vault.add_entry(EntryDraft {
            title: "Cloud Storage (Dropbox)".into(),
            username: "yayugu@example.com".into(),
            password: "demo-dropbox-password".into(),
            url: "https://www.dropbox.com".into(),
            notes: "KDBX sync backend.".into(),
            tags: vec!["Sync".into()],
        });
        vault.add_entry(EntryDraft {
            title: "Mail".into(),
            username: "yayugu@example.com".into(),
            password: "demo-mail-password".into(),
            url: "https://mail.example.com".into(),
            notes: String::new(),
            tags: vec!["Personal".into()],
        });

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search items..."));
        let sub = cx.subscribe_in(&search_input, window, |this, state, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = state.read(cx).value().to_string();
                let items = this.vault.search_entries(&this.query);
                if !items.iter().any(|e| Some(e.id) == this.selected_id) {
                    this.selected_id = items.first().map(|e| e.id);
                    this.reveal_password = false;
                }
                cx.notify();
            }
        });

        Self {
            vault,
            search_input,
            query: String::new(),
            selected_id: Some(first_id),
            reveal_password: false,
            _subscriptions: vec![sub],
        }
    }

    fn render_sidebar(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .w(px(220.0))
            .h_full()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .p_3()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .text_base()
                    .font_semibold()
                    .child(Icon::new(IconName::Folder).size_4())
                    .child(SharedString::from(self.vault.name().to_string())),
            )
            .child(
                div()
                    .mt_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(sidebar_item("All Items", self.vault.len(), true, cx))
                    .child(sidebar_item("Favorites", 0, false, cx))
                    .child(sidebar_item("Trash", 0, false, cx)),
            )
    }

    fn render_item_list(&self, items: &[EntrySummary], cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let selected_id = self.selected_id;

        div()
            .flex()
            .flex_col()
            .w(px(300.0))
            .h_full()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                div()
                    .p_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(Input::new(&self.search_input)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .p_2()
                    .gap_1()
                    .children(items.iter().map(|item| {
                        let is_selected = Some(item.id) == selected_id;
                        let id = item.id;
                        div()
                            .id(SharedString::from(id.to_string()))
                            .flex()
                            .flex_col()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .cursor_pointer()
                            .when(is_selected, |el| el.bg(theme.list_active))
                            .when(!is_selected, |el| el.hover(|s| s.bg(theme.list_hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_id = Some(id);
                                this.reveal_password = false;
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .text_color(theme.foreground)
                                    .child(SharedString::from(item.title.clone())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(item.username.clone())),
                            )
                    })),
            )
    }

    fn render_detail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let detail = self
            .selected_id
            .and_then(|id| self.vault.get_entry(id).ok());

        let container = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .bg(theme.background)
            .p_6()
            .gap_4();

        let Some(entry) = detail else {
            return container
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child("Select an item to view details");
        };

        let password_display = if self.reveal_password {
            use secrecy::ExposeSecret as _;
            entry.password.expose_secret().to_string()
        } else {
            "••••••••••••".to_string()
        };

        container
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
                            .text_color(theme.foreground)
                            .child(SharedString::from(entry.title)),
                    )
                    .child(
                        Button::new("toggle-reveal")
                            .outline()
                            .label(if self.reveal_password {
                                "Hide Password"
                            } else {
                                "Reveal Password"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reveal_password = !this.reveal_password;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .child(detail_row("Username", &entry.username, true, cx))
                    .child(detail_row("Password", &password_display, !entry.url.is_empty(), cx))
                    .when(!entry.url.is_empty(), |el| {
                        el.child(detail_row("Website", &entry.url, false, cx))
                    }),
            )
            .when(!entry.notes.is_empty(), |el| {
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_3()
                        .rounded_lg()
                        .border_1()
                        .border_color(theme.border)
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
                                .child(SharedString::from(entry.notes)),
                        ),
                )
            })
    }
}

fn sidebar_item(label: &str, count: usize, active: bool, cx: &Context<KeePassZApp>) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .py_1p5()
        .rounded_md()
        .text_sm()
        .when(active, |el| el.bg(theme.sidebar_accent).font_medium())
        .child(SharedString::from(label.to_string()))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(count.to_string())),
        )
}

fn detail_row(
    label: &str,
    value: &str,
    bottom_border: bool,
    cx: &Context<KeePassZApp>,
) -> impl IntoElement {
    let theme = cx.theme();
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .px_4()
        .py_3()
        .when(bottom_border, |el| el.border_b_1().border_color(theme.border))
        .child(
            div()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(label.to_string())),
        )
        .child(
            div()
                .text_sm()
                .text_color(theme.foreground)
                .child(SharedString::from(value.to_string())),
        )
}

impl Render for KeePassZApp {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.vault.search_entries(&self.query);
        div()
            .flex()
            .flex_row()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_sidebar(cx))
            .child(self.render_item_list(&items, cx))
            .child(self.render_detail(cx))
    }
}
