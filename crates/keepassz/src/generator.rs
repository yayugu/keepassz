use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    slider::{Slider, SliderEvent, SliderState},
    switch::Switch,
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, Styled as _, StyledText, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use keepassz_core::{
    PassphraseOptions, PasswordOptions, estimate_strength, generate_passphrase, generate_password,
};

use crate::theme::{MONO_FONT_WEIGHT, tabular_font_features};
use crate::ui_helpers::{
    grouped_card, grouped_divider, password_highlights, segmented_option, segmented_track,
    strength_bar, strength_color,
};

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
    inline: bool,
    length_slider: Entity<SliderState>,
    words_slider: Entity<SliderState>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<GeneratorEvent> for GeneratorDrawer {}

impl GeneratorDrawer {
    pub fn new(can_apply: bool, cx: &mut Context<Self>) -> Self {
        let pw_opts = PasswordOptions::default();
        let phrase_opts = PassphraseOptions::default();
        let current = generate_password(&pw_opts);

        let length_slider = cx.new(|_| {
            SliderState::new()
                .min(8.0)
                .max(64.0)
                .step(1.0)
                .default_value(pw_opts.length as f32)
        });
        let words_slider = cx.new(|_| {
            SliderState::new()
                .min(3.0)
                .max(10.0)
                .step(1.0)
                .default_value(phrase_opts.word_count as f32)
        });

        let sub_len = cx.subscribe(&length_slider, |this, _, ev: &SliderEvent, cx| {
            let val = match ev {
                SliderEvent::Change(v) | SliderEvent::Release(v) => v.end(),
            };
            let next = (val.round() as usize).clamp(8, 64);
            if next != this.pw_opts.length {
                this.pw_opts.length = next;
                this.regenerate(cx);
            }
        });

        let sub_words = cx.subscribe(&words_slider, |this, _, ev: &SliderEvent, cx| {
            let val = match ev {
                SliderEvent::Change(v) | SliderEvent::Release(v) => v.end(),
            };
            let next = (val.round() as usize).clamp(3, 10);
            if next != this.phrase_opts.word_count {
                this.phrase_opts.word_count = next;
                this.regenerate(cx);
            }
        });

        Self {
            mode: GeneratorMode::Password,
            pw_opts,
            phrase_opts,
            current,
            can_apply,
            inline: false,
            length_slider,
            words_slider,
            _subscriptions: vec![sub_len, sub_words],
        }
    }

    pub fn set_can_apply(&mut self, can_apply: bool, cx: &mut Context<Self>) {
        self.can_apply = can_apply;
        cx.notify();
    }

    pub fn set_inline(&mut self, inline: bool, cx: &mut Context<Self>) {
        self.inline = inline;
        cx.notify();
    }

    pub fn regenerate(&mut self, cx: &mut Context<Self>) {
        self.current = match self.mode {
            GeneratorMode::Password => generate_password(&self.pw_opts),
            GeneratorMode::Passphrase => generate_passphrase(&self.phrase_opts),
        };
        cx.notify();
    }

    fn render_switch_row(
        id: &'static str,
        label: &'static str,
        hint: Option<&'static str>,
        checked: bool,
        compact: bool,
        fg: Hsla,
        muted_fg: Hsla,
        on_click: impl Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3p5()
            .when(compact, |el| el.py_1p5())
            .when(!compact, |el| el.py_2())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap_1p5()
                    .min_w_0()
                    .child(div().text_xs().font_medium().text_color(fg).child(label))
                    .when_some(hint, |el, h| {
                        el.child(div().text_xs().text_color(muted_fg).child(h))
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(Switch::new(id).small().checked(checked).on_click(on_click)),
            )
    }

    fn render_random_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let len = self.pw_opts.length;
        let compact = self.inline;

        grouped_card(theme.secondary, border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3p5()
                    .when(compact, |el| el.py_2())
                    .when(!compact, |el| el.py_2p5())
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .flex_shrink_0()
                            .child("Length"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .child(Slider::new(&self.length_slider)),
                    )
                    .child(
                        div()
                            .w(px(26.0))
                            .text_right()
                            .text_xs()
                            .font_semibold()
                            .text_color(fg)
                            .font_features(tabular_font_features())
                            .child(SharedString::from(len.to_string())),
                    ),
            )
            .child(grouped_divider(border))
            .child(Self::render_switch_row(
                "gen-upper",
                "Uppercase",
                Some("A–Z"),
                self.pw_opts.uppercase,
                compact,
                fg,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.pw_opts.uppercase = *v;
                    this.regenerate(cx);
                }),
            ))
            .child(grouped_divider(border))
            .child(Self::render_switch_row(
                "gen-lower",
                "Lowercase",
                Some("a–z"),
                self.pw_opts.lowercase,
                compact,
                fg,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.pw_opts.lowercase = *v;
                    this.regenerate(cx);
                }),
            ))
            .child(grouped_divider(border))
            .child(Self::render_switch_row(
                "gen-digits",
                "Numbers",
                Some("0–9"),
                self.pw_opts.digits,
                compact,
                fg,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.pw_opts.digits = *v;
                    this.regenerate(cx);
                }),
            ))
            .child(grouped_divider(border))
            .child(Self::render_switch_row(
                "gen-symbols",
                "Symbols",
                Some("!@#$…"),
                self.pw_opts.symbols,
                compact,
                fg,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.pw_opts.symbols = *v;
                    this.regenerate(cx);
                }),
            ))
            .child(grouped_divider(border))
            .child(Self::render_switch_row(
                "gen-ambig",
                "Exclude ambiguous",
                Some("0 O 1 l I"),
                self.pw_opts.exclude_ambiguous,
                compact,
                fg,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.pw_opts.exclude_ambiguous = *v;
                    this.regenerate(cx);
                }),
            ))
    }

    fn render_passphrase_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let words = self.phrase_opts.word_count;
        let sep = self.phrase_opts.separator.clone();
        let compact = self.inline;

        let sep_options: Vec<_> = [("-", "-"), (".", "."), ("_", "_"), (" ", "Space")]
            .into_iter()
            .map(|(val, label)| {
                let active = sep == val;
                let val_s = val.to_string();
                segmented_option(
                    format!("sep-{label}"),
                    label,
                    None,
                    active,
                    false,
                    is_dark,
                    fg,
                    muted_fg,
                    cx.listener(move |this, _, _, cx| {
                        this.phrase_opts.separator = val_s.clone();
                        this.regenerate(cx);
                    }),
                )
            })
            .collect();

        grouped_card(theme.secondary, border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3p5()
                    .when(compact, |el| el.py_2())
                    .when(!compact, |el| el.py_2p5())
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .flex_shrink_0()
                            .child("Words"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .py_1()
                            .child(Slider::new(&self.words_slider)),
                    )
                    .child(
                        div()
                            .w(px(26.0))
                            .text_right()
                            .text_xs()
                            .font_semibold()
                            .text_color(fg)
                            .font_features(tabular_font_features())
                            .child(SharedString::from(words.to_string())),
                    ),
            )
            .child(grouped_divider(border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3p5()
                    .when(compact, |el| el.py_1p5())
                    .when(!compact, |el| el.py_2())
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(fg)
                            .child("Separator"),
                    )
                    .child(segmented_track(is_dark).children(sep_options)),
            )
            .child(grouped_divider(border))
            .child(Self::render_switch_row(
                "phrase-cap",
                "Capitalize words",
                None,
                self.phrase_opts.capitalize,
                compact,
                fg,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.phrase_opts.capitalize = *v;
                    this.regenerate(cx);
                }),
            ))
            .child(grouped_divider(border))
            .child(Self::render_switch_row(
                "phrase-num",
                "Include a number",
                None,
                self.phrase_opts.include_number,
                compact,
                fg,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.phrase_opts.include_number = *v;
                    this.regenerate(cx);
                }),
            ))
    }
}

impl Render for GeneratorDrawer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let strength = estimate_strength(&self.current);
        let generated = self.current.clone();
        let is_pw = self.mode == GeneratorMode::Password;
        let highlights = password_highlights(&generated, is_dark);
        let char_count = generated.chars().count();
        let surface_bg = if self.inline {
            theme.popover
        } else {
            theme.background
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .when(self.inline, |el| {
                el.p_3()
                    .gap_2p5()
                    .bg(surface_bg)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(10.0))
            })
            .when(!self.inline, |el| {
                el.max_w(px(400.0))
                    .p_4()
                    .gap_3p5()
                    .bg(surface_bg)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(14.0))
                    .shadow_xl()
            })
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            // Header
            .when(!self.inline, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .text_color(fg)
                                .child("Password Generator"),
                        )
                        .child(
                            Button::new("gen-close")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .tooltip("Close (Esc)")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(GeneratorEvent::Close);
                                })),
                        ),
                )
            })
            // Mode selector (restrained segmented control — no primary teal flood)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        segmented_track(is_dark)
                            .flex_1()
                            .child(segmented_option(
                                "gen-mode-pw",
                                "Random",
                                None,
                                is_pw,
                                true,
                                is_dark,
                                fg,
                                muted_fg,
                                cx.listener(|this, _, _, cx| {
                                    if this.mode != GeneratorMode::Password {
                                        this.mode = GeneratorMode::Password;
                                        this.regenerate(cx);
                                    }
                                }),
                            ))
                            .child(segmented_option(
                                "gen-mode-phrase",
                                "Passphrase",
                                None,
                                !is_pw,
                                true,
                                is_dark,
                                fg,
                                muted_fg,
                                cx.listener(|this, _, _, cx| {
                                    if this.mode != GeneratorMode::Passphrase {
                                        this.mode = GeneratorMode::Passphrase;
                                        this.regenerate(cx);
                                    }
                                }),
                            )),
                    )
                    .when(self.inline, |el| {
                        el.child(
                            Button::new("gen-close-inline")
                                .ghost()
                                .xsmall()
                                .icon(IconName::X)
                                .tooltip("Close (Esc)")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(GeneratorEvent::Close);
                                })),
                        )
                    }),
            )
            // Hero syntax-colored password preview with integrated regenerate button & slim strength bar
            .child(
                grouped_card(theme.secondary, theme.border)
                    .p_3()
                    .gap_2p5()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(theme.mono_font_family.clone())
                                    .font_weight(MONO_FONT_WEIGHT)
                                    .text_size(px(15.0))
                                    .line_height(px(22.0))
                                    .text_color(fg)
                                    .child(
                                        StyledText::new(SharedString::from(generated.clone()))
                                            .with_highlights(highlights),
                                    ),
                            )
                            .child(
                                Button::new("gen-regenerate")
                                    .ghost()
                                    .xsmall()
                                    .flex_shrink_0()
                                    .icon(IconName::RefreshCw)
                                    .tooltip("Regenerate")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.regenerate(cx);
                                    })),
                            ),
                    )
                    .child(strength_bar(strength, is_dark))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded_full()
                                            .bg(strength_color(strength)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted_fg)
                                            .child(SharedString::from(strength.label())),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted_fg)
                                    .font_features(tabular_font_features())
                                    .child(SharedString::from(format!("{char_count} chars"))),
                            ),
                    ),
            )
            // Grouped options card
            .child(if is_pw {
                self.render_random_options(cx).into_any_element()
            } else {
                self.render_passphrase_options(cx).into_any_element()
            })
            // Footer actions: single primary CTA
            .child(if self.can_apply {
                let pw_copy = generated.clone();
                let pw_use = generated;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("gen-copy")
                            .outline()
                            .small()
                            .icon(IconName::Copy)
                            .label("Copy")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(GeneratorEvent::Copy(pw_copy.clone()));
                            })),
                    )
                    .child(
                        div().flex_1().child(
                            Button::new("gen-apply")
                                .primary()
                                .small()
                                .w_full()
                                .icon(IconName::Check)
                                .label("Use Password")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(GeneratorEvent::UsePassword(pw_use.clone()));
                                })),
                        ),
                    )
                    .into_any_element()
            } else {
                let pw_copy = generated;
                div()
                    .flex()
                    .items_center()
                    .child(
                        Button::new("gen-copy")
                            .primary()
                            .small()
                            .w_full()
                            .icon(IconName::Copy)
                            .label("Copy Password")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(GeneratorEvent::Copy(pw_copy.clone()));
                            })),
                    )
                    .into_any_element()
            })
    }
}
