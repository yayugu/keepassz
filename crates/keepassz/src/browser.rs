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
    prelude::FluentBuilder as _, px,
};
use keepassz_core::browser::{
    BrowserHost, BrowserServer, CallContext, ErrorCode, HostReply, HostRequest, HostResult,
    PasskeyAccount, socket_path,
};
use keepassz_core::passkey::PasskeyError;
use secrecy::SecretString;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::brand_icon::render_outline_padlock;
use crate::i18n::{tr, ts};
use crate::ui_helpers::monogram_badge;

actions!(
    keepassz_browser,
    [
        PromptConfirm,
        PromptCancel,
        PromptSelectPrev,
        PromptSelectNext
    ]
);

const ERROR_SHAKE_DURATION_MS: u64 = 320;
const ERROR_SHAKE_CYCLES: f32 = 3.0;
const ERROR_SHAKE_AMPLITUDE_PX: f32 = 8.0;

pub struct BrowserCall {
    pub request: HostRequest,
    pub ctx: CallContext,
    pub reply: mpsc::Sender<HostResult>,
}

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
        // A dropped sender means the prompt was discarded (vault locked or integration disabled).
        rx.recv().unwrap_or(Err(ErrorCode::ActionCancelledOrDenied))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserServerStatus {
    Disabled,
    Listening(PathBuf),
    Error(String),
}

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

#[derive(Debug, Clone)]
pub struct PendingPasskey {
    pub op: PasskeyOp,
    pub rp_id: String,
    pub chosen: Option<Uuid>,
    pub verification_required: bool,
}

impl PendingPasskey {
    pub fn is_register(&self) -> bool {
        matches!(self.op, PasskeyOp::Register { .. })
    }

    pub fn reason(&self) -> String {
        if self.is_register() {
            rust_i18n::t!("browser_prompt.passkey_reason_save", rp_id = &self.rp_id).into_owned()
        } else {
            rust_i18n::t!("browser_prompt.passkey_reason_signin", rp_id = &self.rp_id).into_owned()
        }
    }
}

pub fn passkey_error(e: PasskeyError) -> HostResult {
    Ok(HostReply::Passkey(json!({ "errorCode": e.code() })))
}

#[derive(Debug, Clone)]
pub enum PromptKind {
    Associate {
        browser: String,
        suggested_name: String,
        id_key: String,
    },
    ChoosePasskey {
        pending: PendingPasskey,
        accounts: Vec<PasskeyAccount>,
    },
    VerifyPassword {
        pending: PendingPasskey,
    },
}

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
    Deny,
    ChoosePasskey(Uuid),
    Password(SecretString),
}

pub struct BrowserPromptView {
    focus_handle: FocusHandle,
    kind: PromptKind,
    vault_name: String,
    name_input: Option<Entity<InputState>>,
    password_input: Option<Entity<InputState>>,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = Vec::new();
        let name_input = match &kind {
            PromptKind::Associate { suggested_name, .. } => Some(Self::create_focused_input(
                tr("browser_prompt.name_placeholder"),
                Some(suggested_name.clone()),
                false,
                &mut subs,
                window,
                cx,
            )),
            _ => None,
        };
        let password_input = match &kind {
            PromptKind::VerifyPassword { .. } => Some(Self::create_focused_input(
                tr("browser_prompt.master_password_placeholder"),
                None,
                true,
                &mut subs,
                window,
                cx,
            )),
            _ => None,
        };
        let focus_handle = cx.focus_handle();
        if name_input.is_none() && password_input.is_none() {
            window.focus(&focus_handle, cx);
        }
        Self {
            focus_handle,
            kind,
            vault_name,
            name_input,
            password_input,
            selected: 0,
            error: None,
            error_gen: 0,
            _subscriptions: subs,
        }
    }

    fn create_focused_input(
        placeholder: SharedString,
        initial_value: Option<String>,
        masked: bool,
        subs: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(placeholder);
            if masked {
                state = state.masked(true);
            }
            if let Some(value) = initial_value {
                state.set_value(value, window, cx);
            }
            state
        });
        subs.push(cx.subscribe_in(&input, window, |this, _, ev, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.confirm(cx);
            }
        }));
        input.update(cx, |s, cx| s.focus(window, cx));
        input
    }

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
        };
        cx.emit(decision);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        cx.emit(PromptDecision::Deny);
    }

    fn header(
        icon: IconName,
        accent: (Hsla, Hsla),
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
                    .bg(accent.0)
                    .text_color(accent.1)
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

    fn render_associate_body(
        &self,
        browser: &str,
        accent: (Hsla, Hsla),
        muted: Hsla,
    ) -> gpui_kit::AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(Self::header(
                IconName::Plug,
                accent,
                ts("browser_prompt.pair_title"),
                rust_i18n::t!(
                    "browser_prompt.pair_subtitle",
                    browser = browser_label(browser),
                    vault = &self.vault_name
                )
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
                                .child(tr("browser_prompt.pairing_name")),
                        )
                        .child(Input::new(&input)),
                )
            })
            .into_any_element()
    }

    fn render_passkey_chooser_body(
        &self,
        pending: &PendingPasskey,
        accounts: &[PasskeyAccount],
        accent: (Hsla, Hsla),
        transparent: Hsla,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let row_hover = theme.list_hover;
        let row_active = theme.list_active;
        let row_active_border = theme.list_active_border;
        let is_dark = theme.is_dark();
        let selected = self.selected;

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(Self::header(
                IconName::UserRoundKey,
                accent,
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
                            .when(is_sel, |d| d.bg(row_active).border_color(row_active_border))
                            .when(!is_sel, |d| {
                                d.border_color(transparent).hover(move |s| s.bg(row_hover))
                            })
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(PromptDecision::ChoosePasskey(id));
                            }))
                            .child(monogram_badge(&a.title, 32.0, is_dark))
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
            )
            .into_any_element()
    }

    fn render_verify_password_body(
        &self,
        pending: &PendingPasskey,
        accent: (Hsla, Hsla),
        danger: Hsla,
        muted: Hsla,
    ) -> gpui_kit::AnyElement {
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

        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(Self::header(
                IconName::Lock,
                accent,
                ts("browser_prompt.verify_title"),
                subtitle,
                muted,
            ))
            .when_some(self.password_input.clone(), |b, input| {
                let field = div().relative().child(Input::new(&input).mask_toggle());
                let field = if self.error_gen > 0 {
                    field
                        .with_animation(
                            SharedString::from(format!("verify-shake-{}", self.error_gen)),
                            Animation::new(std::time::Duration::from_millis(
                                ERROR_SHAKE_DURATION_MS,
                            )),
                            |el, delta| {
                                let offset = (delta * std::f32::consts::TAU * ERROR_SHAKE_CYCLES)
                                    .sin()
                                    * ERROR_SHAKE_AMPLITUDE_PX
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
                        .text_color(danger)
                        .child(SharedString::from(err)),
                )
            })
            .into_any_element()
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
        let p = crate::palette::palette(theme.is_dark());

        let (body, cancel_label, confirm_label) = match &self.kind {
            PromptKind::Associate { browser, .. } => (
                self.render_associate_body(browser, p.browser_associate, muted),
                tr("common.cancel"),
                tr("common.connect"),
            ),
            PromptKind::ChoosePasskey { pending, accounts } => (
                self.render_passkey_chooser_body(
                    pending,
                    accounts,
                    p.browser_access,
                    p.transparent,
                    cx,
                ),
                tr("common.cancel"),
                tr("browser_prompt.sign_in"),
            ),
            PromptKind::VerifyPassword { pending } => (
                self.render_verify_password_body(pending, p.browser_associate, p.danger, muted),
                tr("common.cancel"),
                tr("browser_prompt.verify"),
            ),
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
                            .child("KeePassZ Browser"),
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
                                    .primary()
                                    .label(confirm_label)
                                    .on_click(cx.listener(|this, _, _, cx| this.confirm(cx))),
                            ),
                    ),
            )
    }
}

pub enum BrowserStep {
    Done(HostResult),
    Prompt(PromptKind),
    Verify(PendingPasskey),
}
