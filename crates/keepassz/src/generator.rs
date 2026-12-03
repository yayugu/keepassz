use gpui_kit::assets::IconName;
use gpui_kit::base::{StyledExt as _, Toggle, ToggleGroup};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, ThemeStyled as _,
    button::{Button, ButtonVariants as _},
    slider::{SliderEvent, SliderState},
    switch::Switch,
    tooltip::Tooltip,
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Window, deferred, div,
    hsla, prelude::FluentBuilder as _, px,
};
use keepassz_core::{
    PassphraseOptions, PasswordOptions, estimate_strength, generate_passphrase, generate_password,
};

use crate::theme::{MONO_FONT_WEIGHT, detail_label_color, tabular_font_features};
use crate::ui_helpers::{
    accent_slider, grouped_card, grouped_divider, password_highlights, strength_bar,
};

const OPTION_ROW_HEIGHT: f32 = 40.0;

/// Character sets offered as one segmented bar. The short label doubles as a sample of
/// what the set adds; the long name goes to the tooltip and screen readers.
#[derive(Clone, Copy)]
enum Charset {
    Upper,
    Lower,
    Digits,
    Symbols,
}

const CHARSETS: [(Charset, &str, &str); 4] = [
    (Charset::Upper, "A-Z", "Uppercase letters"),
    (Charset::Lower, "a-z", "Lowercase letters"),
    (Charset::Digits, "0-9", "Numbers"),
    (Charset::Symbols, "!@#", "Symbols"),
];

const CHARSET_SEGMENT_WIDTH: f32 = 54.0;
const CHARSET_BAR_HEIGHT: f32 = 30.0;
const CHARSET_BAR_RADIUS: f32 = 8.0;

/// Bar-local `(left, width)` of segment `i` including the 1px outline/divider lines on each
/// side, so an overlay drawn there traces that segment's whole perimeter.
fn charset_segment_edges(i: usize) -> (f32, f32) {
    let left = if i == 0 {
        0.0
    } else {
        1.0 + i as f32 * CHARSET_SEGMENT_WIDTH
    };
    let right = 2.0 + (i + 1) as f32 * CHARSET_SEGMENT_WIDTH;
    (left, right - left)
}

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
    charset_focus: [FocusHandle; CHARSETS.len()],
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
            charset_focus: std::array::from_fn(|_| cx.focus_handle()),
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

    fn charset_enabled(&self, set: Charset) -> bool {
        match set {
            Charset::Upper => self.pw_opts.uppercase,
            Charset::Lower => self.pw_opts.lowercase,
            Charset::Digits => self.pw_opts.digits,
            Charset::Symbols => self.pw_opts.symbols,
        }
    }

    fn set_charset(&mut self, set: Charset, enabled: bool, cx: &mut Context<Self>) {
        let enabled_count = CHARSETS
            .iter()
            .filter(|(s, _, _)| self.charset_enabled(*s))
            .count();
        // The last enabled set stays on: an empty pool has nothing to generate from.
        if !enabled && enabled_count == 1 && self.charset_enabled(set) {
            return;
        }
        let flag = match set {
            Charset::Upper => &mut self.pw_opts.uppercase,
            Charset::Lower => &mut self.pw_opts.lowercase,
            Charset::Digits => &mut self.pw_opts.digits,
            Charset::Symbols => &mut self.pw_opts.symbols,
        };
        if *flag != enabled {
            *flag = enabled;
            self.regenerate(cx);
        }
    }

    /// GNOME Secrets-style segmented multi-toggle: one row instead of four switches.
    fn render_charset_row(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let list_hover = theme.list_hover;
        let teal = |alpha: f32| hsla(0.475, 0.65, 0.44, alpha);
        // Dark: the teal tint alone reads as ON. Light: the same tint is barely distinct
        // from white (~1.2:1) and hides the dividers, so ON segments also get a primary
        // outline around their whole perimeter (Material 2 toggle-button style).
        let (on_bg, on_hover, on_fg, track_bg, on_outline) = if theme.is_dark() {
            (
                teal(0.24),
                teal(0.32),
                hsla(0.475, 0.72, 0.70, 1.0),
                Some(theme.secondary),
                None,
            )
        } else {
            (
                teal(0.08),
                teal(0.14),
                theme.primary,
                None,
                Some(theme.primary),
            )
        };
        let clear = hsla(0.0, 0.0, 0.0, 0.0);
        let radius = px(CHARSET_BAR_RADIUS);
        // Segments sit inside the 1px outline ring.
        let inner_radius = px(CHARSET_BAR_RADIUS - 1.0);
        let last = CHARSETS.len() - 1;
        let enabled = CHARSETS.map(|(set, _, _)| self.charset_enabled(set));
        let enabled_count = enabled.iter().filter(|on| **on).count();
        let view = cx.entity();

        let segments = CHARSETS
            .into_iter()
            .enumerate()
            .map(|(i, (set, sample, name))| {
                let on = enabled[i];
                let locked = on && enabled_count == 1;
                let (bg, hover_bg, fg) = if on {
                    (on_bg, on_hover, on_fg)
                } else {
                    (clear, list_hover, muted_fg)
                };
                let tooltip = if locked {
                    "At least one character set is required"
                } else {
                    name
                };
                let view = view.clone();
                Toggle::new(("gen-charset", i))
                    .pressed(on)
                    .disabled(locked)
                    .track_focus(&self.charset_focus[i])
                    .accessibility_label(name)
                    .on_change(move |pressed, _, _, cx| {
                        view.update(cx, |this, cx| this.set_charset(set, pressed, cx));
                    })
                    .tooltip(move |window, cx| Tooltip::new(tooltip).build(window, cx))
                    .w(px(CHARSET_SEGMENT_WIDTH))
                    .h_full()
                    .bg(bg)
                    .text_sm()
                    .when(on, |el| el.font_semibold())
                    .when(!on, |el| el.font_medium())
                    .text_color(fg)
                    .when(!locked, |el| {
                        el.cursor_pointer().hover(move |s| s.bg(hover_bg))
                    })
                    .when(i > 0, |el| el.border_l_1().border_color(border))
                    .when(i == 0, |el| {
                        el.rounded_tl(inner_radius).rounded_bl(inner_radius)
                    })
                    .when(i == last, |el| {
                        el.rounded_tr(inner_radius).rounded_br(inner_radius)
                    })
                    .child(sample)
            });

        // Decorative layers traced over segment `i`'s perimeter. They are siblings painted
        // after the segments because GPUI paints a div's own border after its children.
        let edge_layer = |i: usize| {
            let (left, width) = charset_segment_edges(i);
            div()
                .absolute()
                .top_0()
                .left(px(left))
                .w(px(width))
                .h(px(CHARSET_BAR_HEIGHT))
                .when(i == 0, |el| el.rounded_tl(radius).rounded_bl(radius))
                .when(i == last, |el| el.rounded_tr(radius).rounded_br(radius))
        };
        let on_outlines = on_outline.into_iter().flat_map(|color| {
            (0..CHARSETS.len())
                .filter(|&i| enabled[i])
                .map(move |i| edge_layer(i).border_1().border_color(color))
        });
        let focus_ring = window
            .last_input_was_keyboard()
            .then(|| (0..CHARSETS.len()).find(|&i| self.charset_focus[i].is_focused(window)))
            .flatten()
            .map(|i| edge_layer(i).focus_ring_style(window, cx));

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
                    .text_color(muted_fg)
                    .child("Characters"),
            )
            .child(
                ToggleGroup::new("gen-charsets")
                    .aria_label("Characters")
                    .relative()
                    .flex()
                    .flex_shrink_0()
                    .h(px(CHARSET_BAR_HEIGHT))
                    // Reserves the 1px ring the outline layer paints into.
                    .p(px(1.0))
                    .rounded(radius)
                    .when_some(track_bg, |el, bg| el.bg(bg))
                    .children(segments)
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .border_1()
                            .border_color(border),
                    )
                    .children(on_outlines)
                    .children(focus_ring),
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
                .child(self.render_charset_row(window, cx));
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
