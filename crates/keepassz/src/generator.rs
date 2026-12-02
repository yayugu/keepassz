use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    slider::{SliderEvent, SliderState},
    switch::Switch,
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, Styled as _, StyledText, Subscription,
    Window, deferred, div, prelude::FluentBuilder as _, px,
};
use keepassz_core::{
    PassphraseOptions, PasswordOptions, estimate_strength, generate_passphrase, generate_password,
};

use crate::theme::{MONO_FONT_WEIGHT, detail_label_color, tabular_font_features};
use crate::ui_helpers::{
    accent_slider, grouped_card, grouped_divider, password_highlights, strength_bar,
};

const OPTION_ROW_HEIGHT: f32 = 40.0;

const SEPARATOR_CHOICES: [(&str, &str); 4] = [
    ("-", "Hyphen (-)"),
    (".", "Period (.)"),
    ("_", "Underscore (_)"),
    (" ", "Space"),
];

fn separator_label(sep: &str) -> &'static str {
    SEPARATOR_CHOICES
        .iter()
        .find_map(|(val, label)| (*val == sep).then_some(*label))
        .unwrap_or("Hyphen (-)")
}

pub enum GeneratorEvent {
    Close,
    Copy(String),
    UsePassword(String),
}

pub struct GeneratorDrawer {
    pronounceable: bool,
    pw_opts: PasswordOptions,
    phrase_opts: PassphraseOptions,
    current: String,
    can_apply: bool,
    inline: bool,
    show_separator_menu: bool,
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
            pronounceable: false,
            pw_opts,
            phrase_opts,
            current,
            can_apply,
            inline: false,
            show_separator_menu: false,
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
        self.show_separator_menu = false;
        cx.notify();
    }

    pub fn regenerate(&mut self, cx: &mut Context<Self>) {
        self.current = if self.pronounceable {
            generate_passphrase(&self.phrase_opts)
        } else {
            generate_password(&self.pw_opts)
        };
        cx.notify();
    }

    fn render_switch_row(
        id: &'static str,
        label: &'static str,
        checked: bool,
        label_fg: Hsla,
        on_click: impl Fn(&bool, &mut Window, &mut gpui_kit::App) + 'static,
    ) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .h(px(OPTION_ROW_HEIGHT))
            .px_1()
            .child(
                div()
                    .text_sm()
                    .font_medium()
                    .text_color(label_fg)
                    .child(label),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .child(Switch::new(id).checked(checked).on_click(on_click)),
            )
    }

    fn render_separator_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let list_hover = theme.list_hover;
        let accent = detail_label_color(is_dark);
        let current_sep = self.phrase_opts.separator.clone();
        let current_label = separator_label(&current_sep);
        let menu_open = self.show_separator_menu;

        let menu_items: Vec<_> = SEPARATOR_CHOICES
            .into_iter()
            .map(|(val, label)| {
                let active = current_sep == val;
                let val_s = val.to_string();
                div()
                    .id(SharedString::from(format!("gen-sep-opt-{label}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(fg)
                    .hover(move |s| s.bg(list_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.phrase_opts.separator = val_s.clone();
                            this.show_separator_menu = false;
                            this.regenerate(cx);
                        }),
                    )
                    .child(label)
                    .when(active, |el| {
                        el.child(
                            Icon::new(IconName::Check)
                                .size(px(14.0))
                                .flex_shrink_0()
                                .text_color(accent),
                        )
                    })
            })
            .collect();

        div()
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .h(px(OPTION_ROW_HEIGHT))
            .px_1()
            .child(
                div()
                    .text_sm()
                    .font_medium()
                    .text_color(muted_fg)
                    .child("Separator"),
            )
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(
                        div()
                            .id("gen-sep-trigger")
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(30.0))
                            .px_3()
                            .rounded_lg()
                            .bg(theme.secondary)
                            .border_1()
                            .border_color(if menu_open { accent } else { border })
                            .cursor_pointer()
                            .text_sm()
                            .text_color(fg)
                            .hover(move |s| s.bg(list_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.show_separator_menu = !this.show_separator_menu;
                                    cx.notify();
                                }),
                            )
                            .child(current_label)
                            .child(
                                Icon::new(IconName::ChevronDown)
                                    .size(px(13.0))
                                    .text_color(muted_fg),
                            ),
                    )
                    .when(menu_open, |el| {
                        el.child(
                            deferred(
                                grouped_card(theme.popover, border)
                                    .absolute()
                                    .right_0()
                                    .top(px(34.0))
                                    .w(px(172.0))
                                    .p_1()
                                    .gap_0p5()
                                    .shadow_lg()
                                    .occlude()
                                    .children(menu_items),
                            )
                            .with_priority(2),
                        )
                    }),
            )
    }

    fn render_options(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let primary = theme.primary;
        let pronounceable = self.pronounceable;

        let slider_label = if pronounceable { "Words" } else { "Length" };
        let slider_value = if pronounceable {
            self.phrase_opts.word_count
        } else {
            self.pw_opts.length
        };
        let slider_state = if pronounceable {
            &self.words_slider
        } else {
            &self.length_slider
        };

        // Borderless 1Password-style hairline rows directly on the modal surface;
        // `Pronounceable` sits at the top so everything that depends on it follows below.
        let mut rows = div()
            .flex()
            .flex_col()
            .w_full()
            .child(Self::render_switch_row(
                "gen-pronounceable",
                "Pronounceable",
                pronounceable,
                muted_fg,
                cx.listener(|this, v: &bool, _, cx| {
                    this.pronounceable = *v;
                    this.show_separator_menu = false;
                    this.regenerate(cx);
                }),
            ))
            .child(grouped_divider(border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .h(px(OPTION_ROW_HEIGHT))
                    .px_1()
                    .child(
                        div()
                            .text_sm()
                            .font_medium()
                            .text_color(muted_fg)
                            .flex_shrink_0()
                            .child(slider_label),
                    )
                    .child(div().flex_1().min_w_0().child(accent_slider(
                        slider_state,
                        is_dark,
                        primary,
                        window,
                        cx,
                    )))
                    .child(
                        div()
                            .w(px(28.0))
                            .text_right()
                            .text_sm()
                            .font_medium()
                            .text_color(fg)
                            .font_features(tabular_font_features())
                            .child(SharedString::from(slider_value.to_string())),
                    ),
            );

        if !pronounceable {
            rows = rows
                .child(grouped_divider(border))
                .child(Self::render_switch_row(
                    "gen-upper",
                    "Uppercase",
                    self.pw_opts.uppercase,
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
                    self.pw_opts.lowercase,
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
                    self.pw_opts.digits,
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
                    self.pw_opts.symbols,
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
                    self.pw_opts.exclude_ambiguous,
                    muted_fg,
                    cx.listener(|this, v: &bool, _, cx| {
                        this.pw_opts.exclude_ambiguous = *v;
                        this.regenerate(cx);
                    }),
                ));
        } else {
            rows = rows
                .child(grouped_divider(border))
                .child(self.render_separator_row(cx))
                .child(grouped_divider(border))
                .child(Self::render_switch_row(
                    "phrase-cap",
                    "Capitalize words",
                    self.phrase_opts.capitalize,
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
                    self.phrase_opts.include_number,
                    muted_fg,
                    cx.listener(|this, v: &bool, _, cx| {
                        this.phrase_opts.include_number = *v;
                        this.regenerate(cx);
                    }),
                ));
        }

        rows
    }
}

impl Render for GeneratorDrawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_dark = theme.is_dark();
        let fg = theme.foreground;
        let strength = estimate_strength(&self.current);
        let generated = self.current.clone();
        let highlights = password_highlights(&generated, is_dark);
        let is_popover = self.inline;
        let surface_bg = if is_popover {
            theme.popover
        } else {
            theme.background
        };

        div()
            .flex()
            .flex_col()
            .w_full()
            .when(is_popover, |el| {
                el.w(px(360.0))
                    .p_4()
                    .gap_3()
                    .bg(surface_bg)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(12.0))
                    .shadow_xl()
            })
            .when(!is_popover, |el| {
                el.max_w(px(400.0))
                    .p_5()
                    .gap_3p5()
                    .bg(surface_bg)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(px(14.0))
                    .shadow_xl()
            })
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.show_separator_menu {
                        this.show_separator_menu = false;
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            // Header (standalone modal only; popover is dismissed via Cancel / Esc / outside click)
            .when(!is_popover, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_base()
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
            // Syntax-colored password box + slim strength bar directly underneath
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        grouped_card(theme.secondary, theme.border)
                            .px_3p5()
                            .py_3()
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
                                            .line_height(px(23.0))
                                            .text_color(fg)
                                            .child(
                                                StyledText::new(SharedString::from(
                                                    generated.clone(),
                                                ))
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
                            ),
                    )
                    .child(strength_bar(strength, is_dark)),
            )
            // Borderless uniform-height options stack
            .child(self.render_options(window, cx))
            // Medium-size footer actions:
            // - Edit popover: Cancel / Use (1Password-style, no Copy)
            // - Standalone modal: Copy Password (or Copy / Use Password if editor is open via Ctrl+G)
            .child(if is_popover {
                let pw_use = generated;
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("gen-cancel")
                            .outline()
                            .label("Cancel")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(GeneratorEvent::Close);
                            })),
                    )
                    .child(
                        Button::new("gen-apply")
                            .primary()
                            .icon(IconName::Check)
                            .label("Use")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(GeneratorEvent::UsePassword(pw_use.clone()));
                            })),
                    )
                    .into_any_element()
            } else if self.can_apply {
                let pw_copy = generated.clone();
                let pw_use = generated;
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("gen-copy")
                            .outline()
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
                    .pt_1()
                    .child(
                        Button::new("gen-copy")
                            .primary()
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
