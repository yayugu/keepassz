use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
};
use gpui_kit::{
    Context, EventEmitter, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Render, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use keepassz_core::{
    PassphraseOptions, PasswordOptions, estimate_strength, generate_passphrase, generate_password,
};

use crate::ui_helpers::strength_badge;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GeneratorMode {
    Password,
    Passphrase,
}

pub enum GeneratorEvent {
    Close,
    Copy(String),
    UsePassword(String),
}

pub struct GeneratorDrawer {
    mode: GeneratorMode,
    pw_opts: PasswordOptions,
    phrase_opts: PassphraseOptions,
    current: String,
    can_apply: bool,
}

impl EventEmitter<GeneratorEvent> for GeneratorDrawer {}

impl GeneratorDrawer {
    pub fn new(can_apply: bool) -> Self {
        let pw_opts = PasswordOptions::default();
        let current = generate_password(&pw_opts);
        Self {
            mode: GeneratorMode::Password,
            pw_opts,
            phrase_opts: PassphraseOptions::default(),
            current,
            can_apply,
        }
    }

    pub fn set_can_apply(&mut self, can_apply: bool, cx: &mut Context<Self>) {
        self.can_apply = can_apply;
        cx.notify();
    }

    pub fn regenerate(&mut self, cx: &mut Context<Self>) {
        self.current = match self.mode {
            GeneratorMode::Password => generate_password(&self.pw_opts),
            GeneratorMode::Passphrase => generate_passphrase(&self.phrase_opts),
        };
        cx.notify();
    }
}

impl Render for GeneratorDrawer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let strength = estimate_strength(&self.current);
        let generated = self.current.clone();
        let is_pw = self.mode == GeneratorMode::Password;

        // Centered modal card so narrow viewports are never crushed by a side strip.
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(420.0))
            .bg(theme.background)
            .border_1()
            .border_color(theme.border)
            .rounded_xl()
            .shadow_xl()
            .p_5()
            .gap_4()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_base()
                            .font_semibold()
                            .child(Icon::new(IconName::Sparkles).size_4())
                            .child("Password Generator"),
                    )
                    .child(
                        Button::new("gen-close")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(GeneratorEvent::Close);
                            })),
                    ),
            )
            // Generated output box
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3p5()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.secondary)
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .font_weight(crate::theme::MONO_FONT_WEIGHT)
                            .text_sm()
                            .text_color(theme.foreground)
                            .min_w_0()
                            .child(SharedString::from(generated.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(strength_badge(strength))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(format!(
                                        "{} chars",
                                        generated.chars().count()
                                    ))),
                            ),
                    ),
            )
            // Action buttons
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("gen-regenerate")
                            .outline()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label("Regenerate")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.regenerate(cx);
                            })),
                    )
                    .child({
                        let pw = generated.clone();
                        Button::new("gen-copy")
                            .primary()
                            .small()
                            .icon(IconName::Copy)
                            .label("Copy")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(GeneratorEvent::Copy(pw.clone()));
                            }))
                    })
                    .when(self.can_apply, |el| {
                        let pw = generated.clone();
                        el.child(
                            Button::new("gen-apply")
                                .success()
                                .small()
                                .icon(IconName::Check)
                                .label("Use")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(GeneratorEvent::UsePassword(pw.clone()));
                                })),
                        )
                    }),
            )
            // Mode selector
            .child(
                div()
                    .flex()
                    .gap_1()
                    .p_1()
                    .rounded_lg()
                    .bg(theme.secondary)
                    .child(
                        div().flex_1().child(
                            Button::new("gen-mode-pw")
                                .w_full()
                                .small()
                                .when(is_pw, |b| b.primary())
                                .when(!is_pw, |b| b.ghost())
                                .label("Random")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mode = GeneratorMode::Password;
                                    this.regenerate(cx);
                                })),
                        ),
                    )
                    .child(
                        div().flex_1().child(
                            Button::new("gen-mode-phrase")
                                .w_full()
                                .small()
                                .when(!is_pw, |b| b.primary())
                                .when(is_pw, |b| b.ghost())
                                .label("Passphrase")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mode = GeneratorMode::Passphrase;
                                    this.regenerate(cx);
                                })),
                        ),
                    ),
            )
            // Options
            .when(is_pw, |el| {
                let len = self.pw_opts.length;
                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_sm().child("Length"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Button::new("len-minus")
                                                .outline()
                                                .xsmall()
                                                .label("-")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pw_opts.length = this
                                                        .pw_opts
                                                        .length
                                                        .saturating_sub(2)
                                                        .max(8);
                                                    this.regenerate(cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .w(px(32.0))
                                                .text_center()
                                                .text_sm()
                                                .font_medium()
                                                .child(SharedString::from(len.to_string())),
                                        )
                                        .child(
                                            Button::new("len-plus")
                                                .outline()
                                                .xsmall()
                                                .label("+")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pw_opts.length =
                                                        (this.pw_opts.length + 2).min(64);
                                                    this.regenerate(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            Checkbox::new("gen-upper")
                                .label("Uppercase (A-Z)")
                                .checked(self.pw_opts.uppercase)
                                .on_change(cx.listener(|this, v, _, cx| {
                                    this.pw_opts.uppercase = *v;
                                    this.regenerate(cx);
                                })),
                        )
                        .child(
                            Checkbox::new("gen-lower")
                                .label("Lowercase (a-z)")
                                .checked(self.pw_opts.lowercase)
                                .on_change(cx.listener(|this, v, _, cx| {
                                    this.pw_opts.lowercase = *v;
                                    this.regenerate(cx);
                                })),
                        )
                        .child(
                            Checkbox::new("gen-digits")
                                .label("Digits (0-9)")
                                .checked(self.pw_opts.digits)
                                .on_change(cx.listener(|this, v, _, cx| {
                                    this.pw_opts.digits = *v;
                                    this.regenerate(cx);
                                })),
                        )
                        .child(
                            Checkbox::new("gen-symbols")
                                .label("Symbols (!@#$...)")
                                .checked(self.pw_opts.symbols)
                                .on_change(cx.listener(|this, v, _, cx| {
                                    this.pw_opts.symbols = *v;
                                    this.regenerate(cx);
                                })),
                        )
                        .child(
                            Checkbox::new("gen-ambig")
                                .label("Exclude ambiguous (0, O, 1, l, I)")
                                .checked(self.pw_opts.exclude_ambiguous)
                                .on_change(cx.listener(|this, v, _, cx| {
                                    this.pw_opts.exclude_ambiguous = *v;
                                    this.regenerate(cx);
                                })),
                        ),
                )
            })
            .when(!is_pw, |el| {
                let words = self.phrase_opts.word_count;
                let sep = self.phrase_opts.separator.clone();
                let sep_buttons: Vec<_> = [("-", "-"), (".", "."), ("_", "_"), (" ", "Space")]
                    .into_iter()
                    .map(|(val, label)| {
                        let active = sep == val;
                        let val_s = val.to_string();
                        Button::new(SharedString::from(format!("sep-{label}")))
                            .xsmall()
                            .when(active, |b| b.primary())
                            .when(!active, |b| b.outline())
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.phrase_opts.separator = val_s.clone();
                                this.regenerate(cx);
                            }))
                    })
                    .collect();

                el.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_sm().child("Words"))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Button::new("words-minus")
                                                .outline()
                                                .xsmall()
                                                .label("-")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.phrase_opts.word_count = this
                                                        .phrase_opts
                                                        .word_count
                                                        .saturating_sub(1)
                                                        .max(3);
                                                    this.regenerate(cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .w(px(32.0))
                                                .text_center()
                                                .text_sm()
                                                .font_medium()
                                                .child(SharedString::from(words.to_string())),
                                        )
                                        .child(
                                            Button::new("words-plus")
                                                .outline()
                                                .xsmall()
                                                .label("+")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.phrase_opts.word_count =
                                                        (this.phrase_opts.word_count + 1).min(10);
                                                    this.regenerate(cx);
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_sm().child("Separator"))
                                .child(div().flex().gap_1().children(sep_buttons)),
                        )
                        .child(
                            Checkbox::new("phrase-cap")
                                .label("Capitalize words")
                                .checked(self.phrase_opts.capitalize)
                                .on_change(cx.listener(|this, v, _, cx| {
                                    this.phrase_opts.capitalize = *v;
                                    this.regenerate(cx);
                                })),
                        )
                        .child(
                            Checkbox::new("phrase-num")
                                .label("Include a number")
                                .checked(self.phrase_opts.include_number)
                                .on_change(cx.listener(|this, v, _, cx| {
                                    this.phrase_opts.include_number = *v;
                                    this.regenerate(cx);
                                })),
                        ),
                )
            })
    }
}
