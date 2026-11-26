//! Desktop side of KeePassXC-Browser integration: bridges the core IPC server (worker
//! threads) to the GPUI thread, and renders the confirmation prompts (connect a browser,
//! allow a site to use logins, update a login, create a group, delete an item).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc;

use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, actions, div, hsla, prelude::FluentBuilder as _, px,
};
use keepassz_core::browser::{
    BrowserHost, BrowserServer, CallContext, ErrorCode, HostRequest, HostResult, socket_path,
};
use uuid::Uuid;

actions!(keepassz_browser, [PromptConfirm, PromptCancel]);

/// A request from a browser connection waiting for the GPUI thread.
pub struct BrowserCall {
    pub request: HostRequest,
    pub ctx: CallContext,
    pub reply: mpsc::Sender<HostResult>,
}

/// `BrowserHost` that forwards every call to the GPUI thread and blocks the worker until the
/// UI answers (possibly after the user responds to a prompt).
struct GuiHost {
    tx: async_channel::Sender<BrowserCall>,
}

impl BrowserHost for GuiHost {
    fn call(&self, request: HostRequest, ctx: &CallContext) -> HostResult {
        let (reply, rx) = mpsc::channel();
        let call = BrowserCall {
            request,
            ctx: ctx.clone(),
            reply,
        };
        if self.tx.send_blocking(call).is_err() {
            return Err(ErrorCode::DatabaseNotOpened);
        }
        // A dropped sender means the prompt was discarded (vault locked, integration off).
        rx.recv().unwrap_or(Err(ErrorCode::ActionCancelledOrDenied))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserServerStatus {
    Disabled,
    Listening(PathBuf),
    Error(String),
}

impl BrowserServerStatus {
    pub fn describe(&self) -> (String, bool) {
        match self {
            BrowserServerStatus::Disabled => ("Browser integration is turned off.".into(), false),
            BrowserServerStatus::Listening(_) => (
                "Ready — KeePassXC-Browser can connect while KeePassZ is running.".into(),
                false,
            ),
            BrowserServerStatus::Error(e) => (e.clone(), true),
        }
    }
}

/// Bind the IPC socket. Calls arrive on the returned receiver.
pub fn start_server() -> Result<(BrowserServer, async_channel::Receiver<BrowserCall>), String> {
    let (tx, rx) = async_channel::unbounded();
    let path = socket_path();
    match BrowserServer::start(&path, Arc::new(GuiHost { tx })) {
        Ok(server) => Ok((server, rx)),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            Err("Another KeePassZ window is already handling browser requests.".into())
        }
        Err(e) => Err(format!("Could not start browser integration: {e}")),
    }
}

/// What the user is asked to decide.
#[derive(Debug, Clone)]
pub enum PromptKind {
    Associate {
        browser: String,
        suggested_name: String,
        id_key: String,
    },
    DeleteEntry {
        id: Uuid,
        title: String,
    },
}

/// A prompt plus every browser request waiting for its answer.
pub struct PendingPrompt {
    pub kind: PromptKind,
    pub replies: Vec<mpsc::Sender<HostResult>>,
}

impl PendingPrompt {
    pub fn answer(self, result: HostResult) {
        for r in self.replies {
            let _ = r.send(result.clone());
        }
    }
}

#[derive(Debug, Clone)]
pub enum PromptDecision {
    Associate { name: String },
    Confirm,
    Deny,
}

pub struct BrowserPromptView {
    focus_handle: FocusHandle,
    kind: PromptKind,
    vault_name: String,
    name_input: Option<Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PromptDecision> for BrowserPromptView {}

impl Focusable for BrowserPromptView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BrowserPromptView {
    pub fn new(
        kind: PromptKind,
        vault_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = Vec::new();
        let mut name_input = None;
        if let PromptKind::Associate { suggested_name, .. } = &kind {
            let suggested = suggested_name.clone();
            let input = cx.new(|cx| {
                let mut s = InputState::new(window, cx).placeholder("e.g. chrome-laptop");
                s.set_value(suggested, window, cx);
                s
            });
            subs.push(cx.subscribe_in(&input, window, |this, _, ev, _, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.confirm(cx);
                }
            }));
            input.update(cx, |s, cx| s.focus(window, cx));
            name_input = Some(input);
        }
        let focus_handle = cx.focus_handle();
        if name_input.is_none() {
            window.focus(&focus_handle, cx);
        }
        Self {
            focus_handle,
            kind,
            vault_name,
            name_input,
            _subscriptions: subs,
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let decision = match &self.kind {
            PromptKind::Associate { .. } => {
                let name = self
                    .name_input
                    .as_ref()
                    .map(|i| i.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                if name.is_empty() {
                    return;
                }
                PromptDecision::Associate { name }
            }
            _ => PromptDecision::Confirm,
        };
        cx.emit(decision);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(PromptDecision::Deny);
    }

    fn header(
        icon: IconName,
        tint: f32,
        title: String,
        subtitle: String,
        muted: Hsla,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_start()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .w(px(40.0))
                    .h(px(40.0))
                    .rounded_xl()
                    .bg(hsla(tint, 0.75, 0.52, 0.16))
                    .text_color(hsla(tint, 0.80, 0.56, 1.0))
                    .child(Icon::new(icon).size_5()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_base()
                            .font_semibold()
                            .child(SharedString::from(title)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(SharedString::from(subtitle)),
                    ),
            )
    }
}

fn browser_label(browser: &str) -> String {
    if browser.trim().is_empty() {
        "A browser".to_string()
    } else {
        browser.to_string()
    }
}

impl Render for BrowserPromptView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let bg = theme.background;
        let border = theme.border;
        let muted = theme.muted_foreground;
        let fg = theme.foreground;

        let mut body = div().flex().flex_col().gap_4();
        let (cancel_label, confirm_label, destructive): (&str, String, bool) = match &self.kind {
            PromptKind::Associate { browser, .. } => {
                body = body
                    .child(Self::header(
                        IconName::Plug,
                        0.58,
                        "Connect browser extension?".into(),
                        format!(
                            "{} wants to connect to “{}” through KeePassXC-Browser. Connected browsers can request logins for the websites you visit.",
                            browser_label(browser),
                            self.vault_name
                        ),
                        muted,
                    ))
                    .when_some(self.name_input.clone(), |b, input| {
                        b.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(muted)
                                        .child("Connection name"),
                                )
                                .child(Input::new(&input)),
                        )
                    });
                ("Cancel", "Connect".to_string(), false)
            }
            PromptKind::DeleteEntry { title, .. } => {
                body = body.child(Self::header(
                    IconName::Trash,
                    0.0,
                    format!("Move “{title}” to Trash?"),
                    "The browser extension asked to delete this item. You can restore it from Trash."
                        .into(),
                    muted,
                ));
                ("Cancel", "Move to Trash".to_string(), true)
            }
        };

        div()
            .key_context("KeePassZBrowserPrompt")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &PromptConfirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &PromptCancel, _, cx| this.cancel(cx)))
            .flex()
            .flex_col()
            .gap_5()
            .w_full()
            .max_w(px(460.0))
            .p_5()
            .rounded_2xl()
            .bg(bg)
            .border_1()
            .border_color(border)
            .shadow_2xl()
            .text_color(fg)
            .child(body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .text_color(muted)
                            .child(Icon::new(IconName::Shield).size_3())
                            .child("KeePassXC-Browser"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("bp-cancel")
                                    .outline()
                                    .label(cancel_label)
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                            )
                            .child(
                                Button::new("bp-confirm")
                                    .when(destructive, |b| b.danger())
                                    .when(!destructive, |b| b.primary())
                                    .label(SharedString::from(confirm_label))
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                            ),
                    ),
            )
    }
}

/// Outcome of handling a browser request on the GPUI thread.
pub enum BrowserStep {
    Done(HostResult),
    Prompt(PromptKind),
}
