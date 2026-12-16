//! Desktop side of KeePassXC-Browser integration: bridges the core IPC server (worker
//! threads) to the GPUI thread, and renders the prompts (connect a browser, delete an item,
//! choose a passkey account, verify the user with the master password).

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
    Animation, AnimationExt as _, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, actions, div,
    hsla, prelude::FluentBuilder as _, px,
};
use keepassz_core::browser::{
    BrowserHost, BrowserServer, CallContext, ClientInfo, ErrorCode, ExtensionKind, HostReply,
    HostRequest, HostResult, PasskeyAccount, socket_path,
};
use keepassz_core::passkey::PasskeyError;
use secrecy::SecretString;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::brand_icon::render_outline_padlock;
use crate::i18n::{tr, ts};
use crate::ui_helpers::avatar_badge;

actions!(
    keepassz_browser,
    [
        PromptConfirm,
        PromptCancel,
        PromptSelectPrev,
        PromptSelectNext
    ]
);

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

/// Bind the IPC socket. Calls arrive on the returned receiver.
pub fn start_server() -> Result<(BrowserServer, async_channel::Receiver<BrowserCall>), String> {
    let (tx, rx) = async_channel::unbounded();
    let path = socket_path();
    match BrowserServer::start(&path, Arc::new(GuiHost { tx })) {
        Ok(server) => Ok((server, rx)),
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            Err(ts("browser_prompt.server_already_running"))
        }
        Err(e) => Err(rust_i18n::t!("browser_prompt.server_start_failed", error = e).into_owned()),
    }
}

/// A WebAuthn operation from the extension.
#[derive(Debug, Clone)]
pub enum PasskeyOp {
    Register {
        public_key: Value,
        origin: String,
        related_origins: Vec<String>,
        group_name: String,
        target_entry_uuid: Option<Uuid>,
    },
    Get {
        public_key: Value,
        origin: String,
        related_origins: Vec<String>,
        keys: Vec<(String, String)>,
    },
}

/// A passkey request waiting for the user (account choice and/or user verification).
#[derive(Debug, Clone)]
pub struct PendingPasskey {
    pub op: PasskeyOp,
    pub rp_id: String,
    /// Account picked in the chooser (`Get` only).
    pub chosen: Option<Uuid>,
    /// The RP requires user verification.
    pub verification_required: bool,
}

impl PendingPasskey {
    pub fn is_register(&self) -> bool {
        matches!(self.op, PasskeyOp::Register { .. })
    }

    /// Reason shown by the OS authentication dialog (where the OS lets us set one).
    pub fn reason(&self) -> String {
        if self.is_register() {
            rust_i18n::t!("browser_prompt.passkey_reason_save", rp_id = &self.rp_id).into_owned()
        } else {
            rust_i18n::t!("browser_prompt.passkey_reason_signin", rp_id = &self.rp_id).into_owned()
        }
    }
}

/// Browser reply for a passkey error (`{"errorCode": n}`, mapped by the extension).
pub fn passkey_error(e: PasskeyError) -> HostResult {
    Ok(HostReply::Passkey(json!({ "errorCode": e.code() })))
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
    /// Several passkeys can sign in to the site: pick one.
    ChoosePasskey {
        pending: PendingPasskey,
        accounts: Vec<PasskeyAccount>,
    },
    /// The site requires user verification and no OS authenticator is available: re-enter
    /// the master password.
    VerifyPassword {
        pending: PendingPasskey,
    },
}

/// A prompt plus every browser request waiting for its answer.
pub struct PendingPrompt {
    pub kind: PromptKind,
    pub replies: Vec<mpsc::Sender<HostResult>>,
    /// Connection that asked (names the extension in the prompt).
    pub client: ClientInfo,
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
    ChoosePasskey(Uuid),
    Password(SecretString),
}

pub struct BrowserPromptView {
    focus_handle: FocusHandle,
    kind: PromptKind,
    vault_name: String,
    extension: ExtensionKind,
    name_input: Option<Entity<InputState>>,
    password_input: Option<Entity<InputState>>,
    /// Highlighted account in the passkey chooser.
    selected: usize,
    error: Option<String>,
    error_gen: u64,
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
        extension: ExtensionKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = Vec::new();
        let mut name_input = None;
        if let PromptKind::Associate { suggested_name, .. } = &kind {
            let suggested = suggested_name.clone();
            let input = cx.new(|cx| {
                let mut s =
                    InputState::new(window, cx).placeholder(tr("browser_prompt.name_placeholder"));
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
        let mut password_input = None;
        if let PromptKind::VerifyPassword { .. } = &kind {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder(tr("browser_prompt.master_password_placeholder"))
            });
            subs.push(cx.subscribe_in(&input, window, |this, _, ev, _, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.confirm(cx);
                }
            }));
            input.update(cx, |s, cx| s.focus(window, cx));
            password_input = Some(input);
        }
        let focus_handle = cx.focus_handle();
        if name_input.is_none() && password_input.is_none() {
            window.focus(&focus_handle, cx);
        }
        Self {
            focus_handle,
            kind,
            vault_name,
            extension,
            name_input,
            password_input,
            selected: 0,
            error: None,
            error_gen: 0,
            _subscriptions: subs,
        }
    }

    /// Keep the prompt open and show why the answer was rejected (wrong master password).
    pub fn show_error(&mut self, message: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.error = Some(message.to_string());
        self.error_gen += 1;
        if let Some(input) = &self.password_input {
            input.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let PromptKind::ChoosePasskey { accounts, .. } = &self.kind {
            let n = accounts.len() as isize;
            if n > 0 {
                self.selected = (self.selected as isize + delta).rem_euclid(n) as usize;
                cx.notify();
            }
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
            PromptKind::ChoosePasskey { accounts, .. } => match accounts.get(self.selected) {
                Some(a) => PromptDecision::ChoosePasskey(a.entry_id),
                None => return,
            },
            PromptKind::VerifyPassword { .. } => {
                let pw = self
                    .password_input
                    .as_ref()
                    .map(|i| i.read(cx).value().to_string())
                    .unwrap_or_default();
                PromptDecision::Password(SecretString::from(pw))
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
        ts("browser_prompt.generic_browser")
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
        let (cancel_label, confirm_label, destructive): (SharedString, SharedString, bool) =
            match &self.kind {
                PromptKind::Associate { browser, .. } => {
                    body = body
                        .child(Self::header(
                            IconName::Plug,
                            0.58,
                            ts("browser_prompt.associate_title"),
                            match self.extension.display_name() {
                                Some(extension) => rust_i18n::t!(
                                    "browser_prompt.associate_subtitle",
                                    browser = browser_label(browser),
                                    extension = extension,
                                    vault = &self.vault_name
                                ),
                                None => rust_i18n::t!(
                                    "browser_prompt.associate_subtitle_unknown",
                                    browser = browser_label(browser),
                                    vault = &self.vault_name
                                ),
                            }
                            .into_owned(),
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
                                            .child(tr("browser_prompt.connection_name")),
                                    )
                                    .child(Input::new(&input)),
                            )
                        });
                    (tr("common.cancel"), tr("common.connect"), false)
                }
                PromptKind::DeleteEntry { title, .. } => {
                    body = body.child(Self::header(
                        IconName::Trash,
                        0.0,
                        rust_i18n::t!("browser_prompt.delete_title", title = title).into_owned(),
                        ts("browser_prompt.delete_subtitle"),
                        muted,
                    ));
                    (
                        tr("common.cancel"),
                        tr("browser_prompt.move_to_trash"),
                        true,
                    )
                }
                PromptKind::ChoosePasskey { pending, accounts } => {
                    let theme = cx.theme();
                    let row_hover = theme.list_hover;
                    let row_active = theme.list_active;
                    let row_active_border = theme.list_active_border;
                    let selected = self.selected;
                    body = body
                        .child(Self::header(
                            IconName::UserRoundKey,
                            0.42,
                            rust_i18n::t!(
                                "browser_prompt.choose_passkey_title",
                                rp_id = &pending.rp_id
                            )
                            .into_owned(),
                            rust_i18n::t!(
                                "browser_prompt.choose_passkey_subtitle",
                                vault = &self.vault_name
                            )
                            .into_owned(),
                            muted,
                        ))
                        .child(
                            div()
                                .id("passkey-accounts")
                                .flex()
                                .flex_col()
                                .gap_1()
                                .max_h(px(260.0))
                                .overflow_y_scroll()
                                .children(accounts.iter().enumerate().map(|(i, a)| {
                                    let primary = if a.username.is_empty() {
                                        a.title.clone()
                                    } else {
                                        a.username.clone()
                                    };
                                    let secondary = if a.username.is_empty() {
                                        pending.rp_id.clone()
                                    } else {
                                        a.title.clone()
                                    };
                                    let id = a.entry_id;
                                    let is_sel = i == selected;
                                    div()
                                        .id(SharedString::from(format!("passkey-acct-{i}")))
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .border_1()
                                        .cursor_pointer()
                                        .when(is_sel, |d| {
                                            d.bg(row_active).border_color(row_active_border)
                                        })
                                        .when(!is_sel, |d| {
                                            d.border_color(hsla(0.0, 0.0, 0.0, 0.0))
                                                .hover(move |s| s.bg(row_hover))
                                        })
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(PromptDecision::ChoosePasskey(id));
                                        }))
                                        .child(avatar_badge(&a.title, 32.0, cx.theme().is_dark()))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_col()
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_medium()
                                                        .truncate()
                                                        .child(SharedString::from(primary)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(muted)
                                                        .truncate()
                                                        .child(SharedString::from(secondary)),
                                                ),
                                        )
                                })),
                        );
                    (tr("common.cancel"), tr("browser_prompt.sign_in"), false)
                }
                PromptKind::VerifyPassword { pending } => {
                    let subtitle = if pending.is_register() {
                        rust_i18n::t!(
                            "browser_prompt.verify_subtitle_save",
                            rp_id = &pending.rp_id,
                            vault = &self.vault_name
                        )
                        .into_owned()
                    } else {
                        rust_i18n::t!(
                            "browser_prompt.verify_subtitle_signin",
                            rp_id = &pending.rp_id,
                            vault = &self.vault_name
                        )
                        .into_owned()
                    };
                    body = body
                        .child(Self::header(
                            IconName::Lock,
                            0.58,
                            ts("browser_prompt.verify_title"),
                            subtitle,
                            muted,
                        ))
                        .when_some(self.password_input.clone(), |b, input| {
                            let field = div().relative().child(Input::new(&input).mask_toggle());
                            let field = if self.error_gen > 0 {
                                field
                                    .with_animation(
                                        SharedString::from(format!(
                                            "verify-shake-{}",
                                            self.error_gen
                                        )),
                                        Animation::new(std::time::Duration::from_millis(320)),
                                        |el, delta| {
                                            let offset = (delta * std::f32::consts::TAU * 3.0)
                                                .sin()
                                                * 8.0
                                                * (1.0 - delta);
                                            el.left(px(offset))
                                        },
                                    )
                                    .into_any_element()
                            } else {
                                field.into_any_element()
                            };
                            b.child(field)
                        })
                        .when_some(self.error.clone(), |b, err| {
                            b.child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(hsla(0.0, 0.80, 0.56, 1.0))
                                    .child(SharedString::from(err)),
                            )
                        });
                    (tr("common.cancel"), tr("browser_prompt.verify"), false)
                }
            };

        div()
            .key_context("KeePassZBrowserPrompt")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &PromptConfirm, _, cx| this.confirm(cx)))
            .on_action(cx.listener(|this, _: &PromptCancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &PromptSelectPrev, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &PromptSelectNext, _, cx| this.move_selection(1, cx)))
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
                            .child(render_outline_padlock(14.0, muted))
                            .child(match self.extension.display_name() {
                                Some(name) => SharedString::from(name),
                                None => tr("browser_prompt.generic_extension"),
                            }),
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
                                    .label(confirm_label)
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
    /// Verify the user (OS authentication, else the master password), then finish.
    Verify(PendingPasskey),
}
