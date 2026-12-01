use gpui_kit::assets::IconName;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{Icon, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Background, ClickEvent, Div, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, hsla, linear_color_stop, linear_gradient, px, rgb,
};

use crate::theme::detail_label_color;
use crate::ui_helpers::{composite_over, with_alpha};

/// Shared color tokens for interactive detail rows and note cards.
///
/// Computing opaque `hover_surface` and `active_surface` once and applying those
/// exact colors to the row background, the fade gradient's opaque end, and the
/// right action strip guarantees seamless visual matching with zero alpha seams.
#[derive(Clone, Copy, Debug)]
pub struct DetailRowColors {
    pub hover_surface: Hsla,
    pub active_surface: Hsla,
    pub action_fg: Hsla,
    pub divider: Hsla,
    pub border: Hsla,
    pub note_surface: Hsla,
    pub label: Hsla,
}

impl DetailRowColors {
    pub fn from_theme(theme: &Theme) -> Self {
        let is_dark = theme.is_dark();
        let row_hover_bg = hsla(0.475, 0.55, 0.44, if is_dark { 0.14 } else { 0.08 });
        let row_active_bg = hsla(0.475, 0.62, 0.44, if is_dark { 0.28 } else { 0.19 });
        let hover_surface = composite_over(theme.background, row_hover_bg);
        let active_surface = composite_over(hover_surface, row_active_bg);
        let action_fg = if is_dark {
            rgb(0x5ec2b3).into()
        } else {
            theme.primary
        };
        Self {
            hover_surface,
            active_surface,
            action_fg,
            divider: hsla(0.475, 0.35, 0.50, if is_dark { 0.22 } else { 0.18 }),
            border: theme.border,
            note_surface: theme.secondary,
            label: detail_label_color(is_dark),
        }
    }
}

/// Returns the GPUI hover group name used by `DetailActionRow` for `key`.
///
/// Useful when row body content needs to react to row hover (e.g. underlining
/// a URL when hovering anywhere on the Website row).
pub fn detail_row_group(key: &str) -> SharedString {
    SharedString::from(format!("drow-grp-{key}"))
}

/// Left-to-right gradient fading from transparent `surface` to opaque `surface`.
///
/// Using the same RGB with `alpha = 0.0` at the left stop prevents dark
/// interpolation fringing on light backgrounds.
pub fn left_fade_gradient(surface: Hsla) -> Background {
    linear_gradient(
        90.0,
        linear_color_stop(with_alpha(surface, 0.0), 0.0),
        linear_color_stop(surface, 1.0),
    )
}

/// Icon button specification used inside `DetailActionRow` and `DetailNoteCard`.
pub struct DetailRowButton {
    id: SharedString,
    icon: IconName,
    icon_size: f32,
    tooltip: SharedString,
    on_click: Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>,
}

impl DetailRowButton {
    pub fn new(
        id: impl Into<SharedString>,
        icon: IconName,
        icon_size: f32,
        tooltip: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            icon,
            icon_size,
            tooltip: tooltip.into(),
            on_click: Box::new(on_click),
        }
    }

    fn into_button(self, button_size: f32) -> Button {
        Button::new(self.id)
            .ghost()
            .w(px(button_size))
            .h(px(button_size))
            .tooltip(self.tooltip)
            .icon(Icon::new(self.icon).size(px(self.icon_size)))
            .on_click(self.on_click)
    }
}

const CARD_OUTER_RADIUS: f32 = 12.0;
const CARD_INNER_RADIUS: f32 = 11.0;
const STANDALONE_RADIUS: f32 = 8.0;

/// Unified interactive row for the entry detail pane (`Username`, `Password`,
/// `One-Time Password`, single-line `Custom Fields`, `Website`, `Attachments`).
///
/// All hover/active surface syncing, transparent-to-opaque left fade caps,
/// corner radii clipping, non-occluding overlay secondary buttons (`Show`,
/// `Copy URL`, `Save As…`), clickable inline trailing accessories (TOTP
/// countdown), and in-flow outside trailing buttons (`Hide` when revealed)
/// live in this single component.
pub struct DetailActionRow {
    key: SharedString,
    colors: DetailRowColors,
    border_bottom: bool,
    top_radius: f32,
    bottom_radius: f32,
    compact_vertical: bool,
    body: AnyElement,
    primary_label: Option<SharedString>,
    primary_icon: Option<IconName>,
    on_primary_click: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>>,
    idle_right: Option<AnyElement>,
    overlay_button: Option<DetailRowButton>,
    inline_trailing: Option<AnyElement>,
    outside_trailing: Option<DetailRowButton>,
    fade_width: f32,
}

impl DetailActionRow {
    pub fn new(key: impl Into<SharedString>, colors: DetailRowColors, body: impl IntoElement) -> Self {
        Self {
            key: key.into(),
            colors,
            border_bottom: false,
            top_radius: 0.0,
            bottom_radius: 0.0,
            compact_vertical: false,
            body: body.into_any_element(),
            primary_label: None,
            primary_icon: None,
            on_primary_click: None,
            idle_right: None,
            overlay_button: None,
            inline_trailing: None,
            outside_trailing: None,
            fade_width: 20.0,
        }
    }

    pub fn border_bottom(mut self, enabled: bool) -> Self {
        self.border_bottom = enabled;
        self
    }

    pub fn corner_radii(mut self, top: f32, bottom: f32) -> Self {
        self.top_radius = top;
        self.bottom_radius = bottom;
        self
    }

    pub fn standalone_rounded(self) -> Self {
        self.corner_radii(STANDALONE_RADIUS, STANDALONE_RADIUS)
    }

    pub fn compact_vertical(mut self, enabled: bool) -> Self {
        self.compact_vertical = enabled;
        self
    }

    pub fn fade_width(mut self, width_px: f32) -> Self {
        self.fade_width = width_px;
        self
    }

    pub fn primary_action(
        mut self,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.primary_label = Some(label.into());
        self.on_primary_click = Some(Box::new(on_click));
        self
    }

    pub fn primary_icon(mut self, icon: IconName) -> Self {
        self.primary_icon = Some(icon);
        self
    }

    /// Element shown on the right only while idle (fades out on row hover),
    /// e.g. the password strength indicator while masked.
    pub fn idle_right(mut self, el: impl IntoElement) -> Self {
        self.idle_right = Some(el.into_any_element());
        self
    }

    /// Secondary icon button placed inside the hover overlay to the right of
    /// the primary action label (`Show`, `Copy URL`, `Save As…`).
    pub fn overlay_button(mut self, button: DetailRowButton) -> Self {
        self.overlay_button = Some(button);
        self
    }

    /// Always-visible trailing accessory inside the primary click target
    /// (e.g. TOTP countdown timer), so clicking it also triggers primary action.
    pub fn inline_trailing(mut self, el: impl IntoElement) -> Self {
        self.inline_trailing = Some(el.into_any_element());
        self
    }

    /// Always-visible in-flow trailing button outside the primary click target
    /// (e.g. `Hide` when a secret is revealed), so long text wraps before it
    /// and never gets obscured behind it.
    pub fn outside_trailing(mut self, button: DetailRowButton) -> Self {
        self.outside_trailing = Some(button);
        self
    }
}

impl IntoElement for DetailActionRow {
    type Element = Div;

    fn into_element(self) -> Self::Element {
        let colors = self.colors;
        let row_group = detail_row_group(&self.key);
        let primary_group = SharedString::from(format!("drow-act-{}", self.key));
        let primary_id = SharedString::from(format!("drow-btn-{}", self.key));
        let clickable = self.on_primary_click.is_some();
        let has_overlay_btn = self.overlay_button.is_some();
        let has_outside = self.outside_trailing.is_some();
        let has_inline = self.inline_trailing.is_some();
        let variant_tag = if has_outside {
            "out"
        } else if has_overlay_btn {
            "ovb"
        } else if has_inline {
            "inl"
        } else {
            "std"
        };
        let fade_id = SharedString::from(format!("drow-fade-{}-{variant_tag}", self.key));
        let strip_id = SharedString::from(format!("drow-strip-{}-{variant_tag}", self.key));
        let outside_id = SharedString::from(format!("drow-out-{}", self.key));

        let top_r = px(self.top_radius);
        let bot_r = px(self.bottom_radius);
        let strip_touches_right = !has_outside && !has_inline;

        let v_pad = if self.compact_vertical {
            px(8.0)
        } else {
            px(10.0)
        };
        let body_pr = if has_outside || has_inline {
            px(8.0)
        } else {
            px(16.0)
        };
        let strip_pr = if has_overlay_btn {
            px(6.0)
        } else if has_outside {
            px(8.0)
        } else if has_inline {
            px(12.0)
        } else {
            px(16.0)
        };

        let hover_surface = colors.hover_surface;
        let active_surface = colors.active_surface;
        let action_fg = colors.action_fg;
        let divider_color = colors.divider;

        let content_col = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .w_full()
                    .pl_4()
                    .pr(body_pr)
                    .py(v_pad)
                    .child(self.body),
            )
            .when_some(self.idle_right, |col, idle_el| {
                col.child(
                    div()
                        .absolute()
                        .right_4()
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .opacity(1.0)
                        .group_hover(row_group.clone(), |s| s.opacity(0.0))
                        .child(idle_el),
                )
            })
            .when(clickable, |col| {
                col.when_some(self.primary_label, |col, primary_label| {
                    let primary_icon = self.primary_icon;
                    let overlay_button = self.overlay_button;
                    let fade_width = self.fade_width;
                    let primary_group_fade = primary_group.clone();
                    let primary_group_strip = primary_group.clone();

                    // Both `fade_cap` and `action_strip` set `.cursor_pointer()` so GPUI's
                    // `Interactivity::should_insert_hitbox` allocates a hitbox for them;
                    // without a hitbox, GPUI skips `paint_mouse_listeners` and `.group_active`
                    // silently never fires.
                    let fade_cap = div()
                        .id(fade_id)
                        .w(px(fade_width))
                        .h_full()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .bg(left_fade_gradient(hover_surface))
                        .group_active(primary_group_fade, move |s| {
                            s.bg(left_fade_gradient(active_surface))
                        });

                    #[cfg(test)]
                    let fade_cap = fade_cap.debug_selector({
                        let key = self.key.clone();
                        move || format!("drow-fade:{key}")
                    });

                    let action_strip = div()
                        .id(strip_id)
                        .flex()
                        .items_center()
                        .h_full()
                        .pl_1()
                        .pr(strip_pr)
                        .when(strip_touches_right, |el| {
                            el.rounded_tr(top_r).rounded_br(bot_r)
                        })
                        .when(has_overlay_btn, |el| el.gap_2())
                        .cursor_pointer()
                        .bg(hover_surface)
                        .group_active(primary_group_strip, move |s| s.bg(active_surface))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .text_sm()
                                .font_semibold()
                                .text_color(action_fg)
                                .when_some(primary_icon, |el, icon| {
                                    el.child(Icon::new(icon).size(px(15.0)).text_color(action_fg))
                                })
                                .child(primary_label),
                        )
                        .when_some(overlay_button, |el, btn| {
                            let btn_wrap = div()
                                .flex()
                                .items_center()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(btn.into_button(34.0));

                            #[cfg(test)]
                            let btn_wrap = btn_wrap.debug_selector({
                                let key = self.key.clone();
                                move || format!("drow-ov-btn:{key}")
                            });

                            el.child(div().w(px(1.0)).h(px(22.0)).bg(divider_color))
                                .child(btn_wrap)
                        });

                    #[cfg(test)]
                    let action_strip = action_strip.debug_selector({
                        let key = self.key.clone();
                        move || format!("drow-strip:{key}")
                    });

                    let overlay = div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_stretch()
                        .opacity(0.0)
                        .group_hover(row_group.clone(), |s| s.opacity(1.0))
                        .child(fade_cap)
                        .child(action_strip);

                    #[cfg(test)]
                    let overlay = overlay.debug_selector({
                        let key = self.key.clone();
                        move || format!("drow-overlay:{key}")
                    });

                    col.child(overlay)
                })
            });

        let primary_clickable = div()
            .id(primary_id)
            .group(primary_group)
            .relative()
            .flex()
            .items_stretch()
            .flex_1()
            .min_w_0()
            .rounded_tl(top_r)
            .rounded_bl(bot_r)
            .when(!has_outside, |el| el.rounded_tr(top_r).rounded_br(bot_r))
            .when_some(self.on_primary_click, |el, on_click| {
                el.cursor_pointer()
                    .active(move |s| s.bg(active_surface))
                    .on_click(on_click)
            })
            .child(content_col)
            .when_some(self.inline_trailing, |el, trailing| {
                let trailing_wrap = div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .pr_4()
                    .child(trailing);

                #[cfg(test)]
                let trailing_wrap = trailing_wrap.debug_selector({
                    let key = self.key.clone();
                    move || format!("drow-inline:{key}")
                });

                el.child(trailing_wrap)
            });

        #[cfg(test)]
        let primary_clickable = primary_clickable.debug_selector({
            let key = self.key.clone();
            move || format!("drow-primary:{key}")
        });

        let outer = div()
            .relative()
            .group(row_group.clone())
            .flex()
            .items_stretch()
            .w_full()
            .rounded_tl(top_r)
            .rounded_tr(top_r)
            .rounded_bl(bot_r)
            .rounded_br(bot_r)
            .when(self.border_bottom, |el| {
                el.border_b_1().border_color(colors.border)
            })
            .when(clickable, |el| el.hover(move |s| s.bg(hover_surface)))
            .child(primary_clickable)
            .when_some(self.outside_trailing, |row, btn| {
                // Separate outer bg wrapper (responds to `group_active` when primary area is
                // clicked) from inner mouse-down stopper (prevents clicking Hide itself from
                // activating or triggering the row). `.cursor_default()` guarantees GPUI
                // allocates a hitbox so `group_active` listeners register.
                let trailing_wrap = div()
                    .id(outside_id)
                    .flex()
                    .items_stretch()
                    .flex_shrink_0()
                    .rounded_tr(top_r)
                    .rounded_br(bot_r)
                    .cursor_default()
                    .when(clickable, |el| {
                        el.group_active(row_group.clone(), move |s| s.bg(active_surface))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .pr_1p5()
                            .h_full()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(
                                div()
                                    .w(px(1.0))
                                    .h(px(22.0))
                                    .bg(divider_color)
                                    .opacity(0.0)
                                    .group_hover(row_group.clone(), |s| s.opacity(1.0)),
                            )
                            .child(
                                div()
                                    .opacity(0.72)
                                    .group_hover(row_group.clone(), |s| s.opacity(1.0))
                                    .child(btn.into_button(34.0)),
                            ),
                    );

                #[cfg(test)]
                let trailing_wrap = trailing_wrap.debug_selector({
                    let key = self.key.clone();
                    move || format!("drow-outside:{key}")
                });

                row.child(trailing_wrap)
            });

        #[cfg(test)]
        let outer = outer.debug_selector({
            let key = self.key.clone();
            move || format!("drow-outer:{key}")
        });

        outer
    }
}

/// Bordered rounded card containing stacked `DetailActionRow`s.
///
/// Automatically sets `border_bottom` and inner corner radii (`11px` inside the
/// `12px` outer radius + `1px` border) on the first and last rows so hover and
/// active backgrounds never bleed outside the card's rounded corners.
pub struct DetailRowCard {
    border: Hsla,
    background: Hsla,
    rows: Vec<DetailActionRow>,
}

impl DetailRowCard {
    pub fn new(border: Hsla, background: Hsla) -> Self {
        Self {
            border,
            background,
            rows: Vec::new(),
        }
    }

    pub fn row(mut self, row: DetailActionRow) -> Self {
        self.rows.push(row);
        self
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = DetailActionRow>) -> Self {
        self.rows.extend(rows);
        self
    }
}

impl IntoElement for DetailRowCard {
    type Element = Div;

    fn into_element(self) -> Self::Element {
        let count = self.rows.len();
        let styled_rows = self.rows.into_iter().enumerate().map(|(i, row)| {
            let is_first = i == 0;
            let is_last = i + 1 == count;
            row.border_bottom(!is_last).corner_radii(
                if is_first { CARD_INNER_RADIUS } else { 0.0 },
                if is_last { CARD_INNER_RADIUS } else { 0.0 },
            )
        });

        div()
            .flex()
            .flex_col()
            .w_full()
            .rounded(px(CARD_OUTER_RADIUS))
            .border_1()
            .border_color(self.border)
            .bg(self.background)
            .children(styled_rows)
    }
}

/// Tinted multi-line detail card shared by KDBX `Notes` and multi-line custom fields.
///
/// When `header_hide` is provided (revealed protected multi-line field), the Hide
/// button sits in-flow in the header row alongside a hover-only Copy button so
/// revealed text is never obscured. Otherwise, action buttons float in the
/// top-right corner on hover with a short transparent-to-opaque fade cap.
pub struct DetailNoteCard {
    key: SharedString,
    label: SharedString,
    colors: DetailRowColors,
    body: AnyElement,
    copy_button: DetailRowButton,
    overlay_extra_button: Option<DetailRowButton>,
    header_hide_button: Option<DetailRowButton>,
}

impl DetailNoteCard {
    pub fn new(
        key: impl Into<SharedString>,
        label: impl Into<SharedString>,
        colors: DetailRowColors,
        body: impl IntoElement,
        copy_button: DetailRowButton,
    ) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            colors,
            body: body.into_any_element(),
            copy_button,
            overlay_extra_button: None,
            header_hide_button: None,
        }
    }

    pub fn overlay_extra_button(mut self, button: DetailRowButton) -> Self {
        self.overlay_extra_button = Some(button);
        self
    }

    pub fn header_hide_button(mut self, button: DetailRowButton) -> Self {
        self.header_hide_button = Some(button);
        self
    }
}

impl IntoElement for DetailNoteCard {
    type Element = Div;

    fn into_element(self) -> Self::Element {
        let colors = self.colors;
        let card_group = SharedString::from(format!("dnote-grp-{}", self.key));
        let note_surface = colors.note_surface;

        let card = div()
            .relative()
            .group(card_group.clone())
            .flex()
            .flex_col()
            .gap_1()
            .px_4()
            .py_3()
            .rounded_xl()
            .border_1()
            .border_color(colors.border)
            .bg(note_surface);

        if let Some(hide_btn) = self.header_hide_button {
            card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_xs().text_color(colors.label).child(self.label))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .opacity(0.0)
                                    .group_hover(card_group.clone(), |s| s.opacity(1.0))
                                    .child(self.copy_button.into_button(28.0)),
                            )
                            .child(
                                div()
                                    .opacity(0.72)
                                    .group_hover(card_group, |s| s.opacity(1.0))
                                    .child(hide_btn.into_button(28.0)),
                            ),
                    ),
            )
            .child(self.body)
        } else {
            card.child(div().text_xs().text_color(colors.label).child(self.label))
                .child(self.body)
                .child(
                    div()
                        .absolute()
                        .top_1p5()
                        .right_2()
                        .h(px(30.0))
                        .flex()
                        .items_stretch()
                        .opacity(0.0)
                        .group_hover(card_group, |s| s.opacity(1.0))
                        .child(
                            div()
                                .w(px(18.0))
                                .h_full()
                                .flex_shrink_0()
                                .bg(left_fade_gradient(note_surface)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_0p5()
                                .h_full()
                                .bg(note_surface)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .when_some(self.overlay_extra_button, |el, btn| {
                                    el.child(btn.into_button(30.0))
                                })
                                .child(self.copy_button.into_button(30.0)),
                        ),
                )
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::{
        Background, Bounds, Context, IntoElement, Modifiers, MouseButton, Pixels, Point, Render,
        ScaledPixels, TestAppContext, VisualTestContext, Window, div, hsla, point, px,
    };

    use super::*;

    fn test_colors() -> DetailRowColors {
        DetailRowColors {
            hover_surface: hsla(0.475, 0.30, 0.92, 1.0),
            active_surface: hsla(0.475, 0.45, 0.80, 1.0),
            action_fg: hsla(0.475, 0.70, 0.35, 1.0),
            divider: hsla(0.475, 0.35, 0.50, 0.20),
            border: hsla(0.0, 0.0, 0.85, 1.0),
            note_surface: hsla(0.0, 0.0, 0.95, 1.0),
            label: hsla(0.0, 0.0, 0.45, 1.0),
        }
    }

    struct RowHarness {
        colors: DetailRowColors,
        primary_clicks: Rc<Cell<usize>>,
        overlay_clicks: Rc<Cell<usize>>,
        outside_clicks: Rc<Cell<usize>>,
        with_overlay_btn: bool,
        with_outside_btn: bool,
        with_inline_trailing: bool,
    }

    impl Render for RowHarness {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let primary_clicks = self.primary_clicks.clone();
            let mut row = DetailActionRow::new(
                "test",
                self.colors,
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_xs().child("Password"))
                    .child(div().text_sm().child("very-long-secret-value-for-testing")),
            )
            .primary_action("Copy", move |_, _, _| {
                primary_clicks.set(primary_clicks.get() + 1);
            });

            if self.with_overlay_btn {
                let overlay_clicks = self.overlay_clicks.clone();
                row = row.overlay_button(DetailRowButton::new(
                    "test-show",
                    IconName::Eye,
                    18.0,
                    "Show",
                    move |_, _, _| {
                        overlay_clicks.set(overlay_clicks.get() + 1);
                    },
                ));
            }
            if self.with_outside_btn {
                let outside_clicks = self.outside_clicks.clone();
                row = row.outside_trailing(DetailRowButton::new(
                    "test-hide",
                    IconName::EyeOff,
                    18.0,
                    "Hide",
                    move |_, _, _| {
                        outside_clicks.set(outside_clicks.get() + 1);
                    },
                ));
            }
            if self.with_inline_trailing {
                row = row.inline_trailing(div().w(px(40.0)).h(px(20.0)).child("19s"));
            }

            div().w(px(420.0)).p_4().child(row)
        }
    }

    fn bounds_match(quad: Bounds<ScaledPixels>, logical: Bounds<Pixels>, scale: f32) -> bool {
        let eps = 1.0;
        let expected = logical.scale(scale);
        (quad.origin.x - expected.origin.x).0.abs() < eps
            && (quad.origin.y - expected.origin.y).0.abs() < eps
            && (quad.size.width - expected.size.width).0.abs() < eps
            && (quad.size.height - expected.size.height).0.abs() < eps
    }

    fn quad_background_for(
        cx: &mut VisualTestContext,
        selector: &'static str,
    ) -> Option<Background> {
        let bounds = cx.debug_bounds(selector)?;
        cx.update(|window, _| {
            let scale = window.scale_factor();
            window
                .painted_quads()
                .into_iter()
                .rev()
                .find(|q| bounds_match(q.bounds, bounds, scale))
                .map(|q| q.background)
        })
    }

    fn selector_center(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug_bounds for {selector}"))
            .center()
    }

    fn selector_bounds(cx: &mut VisualTestContext, selector: &'static str) -> Bounds<Pixels> {
        cx.debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing debug_bounds for {selector}"))
    }

    fn move_mouse(cx: &mut VisualTestContext, pos: Point<Pixels>) {
        cx.simulate_mouse_move(pos, None, Modifiers::default());
        let _ = cx.refresh();
    }

    fn mouse_down(cx: &mut VisualTestContext, pos: Point<Pixels>) {
        cx.simulate_mouse_down(pos, MouseButton::Left, Modifiers::default());
        let _ = cx.refresh();
    }

    fn mouse_up(cx: &mut VisualTestContext, pos: Point<Pixels>) {
        cx.simulate_mouse_up(pos, MouseButton::Left, Modifiers::default());
        let _ = cx.refresh();
    }

    fn setup_harness(
        cx: &mut TestAppContext,
        with_overlay_btn: bool,
        with_outside_btn: bool,
        with_inline_trailing: bool,
    ) -> (
        VisualTestContext,
        DetailRowColors,
        Rc<Cell<usize>>,
        Rc<Cell<usize>>,
        Rc<Cell<usize>>,
    ) {
        cx.update(|cx| {
            gpui_kit::init(cx);
        });
        let colors = test_colors();
        let primary_clicks = Rc::new(Cell::new(0));
        let overlay_clicks = Rc::new(Cell::new(0));
        let outside_clicks = Rc::new(Cell::new(0));
        let window = cx.add_window({
            let primary_clicks = primary_clicks.clone();
            let overlay_clicks = overlay_clicks.clone();
            let outside_clicks = outside_clicks.clone();
            move |_, _| RowHarness {
                colors,
                primary_clicks,
                overlay_clicks,
                outside_clicks,
                with_overlay_btn,
                with_outside_btn,
                with_inline_trailing,
            }
        });
        let mut visual_cx = VisualTestContext::from_window(window.into(), cx);
        let _ = visual_cx.refresh();
        (
            visual_cx,
            colors,
            primary_clicks,
            overlay_clicks,
            outside_clicks,
        )
    }

    #[gpui_kit::test]
    fn active_color_syncs_across_row_fade_and_strip_on_click(cx: &mut TestAppContext) {
        let (mut cx, colors, primary_clicks, overlay_clicks, _) =
            setup_harness(cx, true, false, false);

        let primary_bounds = selector_bounds(&mut cx, "drow-primary:test");
        let fade_center = selector_center(&mut cx, "drow-fade:test");
        let strip_bounds = selector_bounds(&mut cx, "drow-strip:test");
        let ov_btn_center = selector_center(&mut cx, "drow-ov-btn:test");

        let left_text_pt = point(primary_bounds.origin.x + px(24.0), primary_bounds.center().y);
        let copy_label_pt = point(strip_bounds.origin.x + px(14.0), strip_bounds.center().y);

        // 0. While idle (not hovered), neither the row nor the overlay paints hover_surface.
        assert_ne!(
            quad_background_for(&mut cx, "drow-outer:test"),
            Some(Background::from(colors.hover_surface))
        );
        assert_ne!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.hover_surface))
        );

        // 1. Hovering the row paints hover_surface across outer row, fade cap, and action strip.
        move_mouse(&mut cx, left_text_pt);
        assert_eq!(
            quad_background_for(&mut cx, "drow-outer:test"),
            Some(Background::from(colors.hover_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.hover_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.hover_surface))
        );

        // 2. Pressing on left text updates primary row, fade cap, AND action strip to active_surface.
        mouse_down(&mut cx, left_text_pt);
        assert_eq!(
            quad_background_for(&mut cx, "drow-primary:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.active_surface))
        );
        mouse_up(&mut cx, left_text_pt);
        assert_eq!(primary_clicks.get(), 1);

        // 3. After mouse up, fade cap and action strip return to hover_surface.
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.hover_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.hover_surface))
        );

        // 4. Pressing directly on "Copy" inside the action strip ALSO turns everything active and copies.
        move_mouse(&mut cx, copy_label_pt);
        mouse_down(&mut cx, copy_label_pt);
        assert_eq!(
            quad_background_for(&mut cx, "drow-primary:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.active_surface))
        );
        mouse_up(&mut cx, copy_label_pt);
        assert_eq!(primary_clicks.get(), 2);
        assert_eq!(overlay_clicks.get(), 0);

        // 4b. Pressing directly on the left fade cap ALSO activates everything and copies.
        move_mouse(&mut cx, fade_center);
        mouse_down(&mut cx, fade_center);
        assert_eq!(
            quad_background_for(&mut cx, "drow-primary:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.active_surface))
        );
        mouse_up(&mut cx, fade_center);
        assert_eq!(primary_clicks.get(), 3);

        // 5. Hovering the secondary "Show" button keeps the overlay opaque (does not vanish!),
        //    and clicking it fires ONLY Show without flashing the row active or triggering Copy.
        move_mouse(&mut cx, ov_btn_center);
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.hover_surface))
        );
        mouse_down(&mut cx, ov_btn_center);
        assert_ne!(
            quad_background_for(&mut cx, "drow-primary:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.hover_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.hover_surface))
        );
        mouse_up(&mut cx, ov_btn_center);
        assert_eq!(overlay_clicks.get(), 1);
        assert_eq!(primary_clicks.get(), 3);
    }

    #[gpui_kit::test]
    fn outside_trailing_hide_button_stays_independent_of_primary_click(cx: &mut TestAppContext) {
        let (mut cx, colors, primary_clicks, _, outside_clicks) =
            setup_harness(cx, false, true, false);

        let outside_center = selector_center(&mut cx, "drow-outside:test");
        let primary_bounds = selector_bounds(&mut cx, "drow-primary:test");
        let left_pt = point(primary_bounds.origin.x + px(24.0), primary_bounds.center().y);

        // Clicking outside Hide button does NOT activate primary row, Hide backdrop, or copy.
        move_mouse(&mut cx, outside_center);
        mouse_down(&mut cx, outside_center);
        assert_ne!(
            quad_background_for(&mut cx, "drow-primary:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_ne!(
            quad_background_for(&mut cx, "drow-outside:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.hover_surface))
        );
        mouse_up(&mut cx, outside_center);
        assert_eq!(outside_clicks.get(), 1);
        assert_eq!(primary_clicks.get(), 0);

        // Clicking primary region activates row + fade + strip + Hide backdrop uniformly and fires Copy.
        move_mouse(&mut cx, left_pt);
        mouse_down(&mut cx, left_pt);
        assert_eq!(
            quad_background_for(&mut cx, "drow-primary:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-outside:test"),
            Some(Background::from(colors.active_surface))
        );
        mouse_up(&mut cx, left_pt);
        assert_eq!(primary_clicks.get(), 1);
        assert_eq!(outside_clicks.get(), 1);
    }

    #[gpui_kit::test]
    fn card_rows_match_inner_corner_radii_without_bleeding(cx: &mut TestAppContext) {
        struct CardHarness {
            colors: DetailRowColors,
        }

        impl Render for CardHarness {
            fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                let row0 = DetailActionRow::new("r0", self.colors, div().child("Username"))
                    .primary_action("Copy", |_, _, _| {});
                let row1 = DetailActionRow::new("r1", self.colors, div().child("Password"))
                    .primary_action("Copy", |_, _, _| {})
                    .outside_trailing(DetailRowButton::new(
                        "card-hide",
                        IconName::EyeOff,
                        18.0,
                        "Hide",
                        |_, _, _| {},
                    ));
                let card = DetailRowCard::new(self.colors.border, hsla(0.0, 0.0, 1.0, 1.0))
                    .row(row0)
                    .row(row1);
                div().w(px(420.0)).p_4().child(card)
            }
        }

        cx.update(|cx| {
            gpui_kit::init(cx);
        });
        let colors = test_colors();
        let window = cx.add_window(move |_, _| CardHarness { colors });
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let _ = cx.refresh();

        let quad_radii_for = |cx: &mut VisualTestContext, selector: &'static str| {
            let bounds = cx.debug_bounds(selector)?;
            cx.update(|window, _| {
                let scale = window.scale_factor();
                window
                    .painted_quads()
                    .into_iter()
                    .rev()
                    .find(|q| bounds_match(q.bounds, bounds, scale))
                    .map(|q| {
                        (
                            q.corner_radii.top_left.0 / scale,
                            q.corner_radii.top_right.0 / scale,
                            q.corner_radii.bottom_right.0 / scale,
                            q.corner_radii.bottom_left.0 / scale,
                        )
                    })
            })
        };

        // Top row (r0): active primary and right action strip both round top corners to 11px, bottom 0px.
        let r0_pt = selector_center(&mut cx, "drow-primary:r0");
        move_mouse(&mut cx, r0_pt);
        mouse_down(&mut cx, r0_pt);
        assert_eq!(
            quad_radii_for(&mut cx, "drow-primary:r0"),
            Some((CARD_INNER_RADIUS, CARD_INNER_RADIUS, 0.0, 0.0))
        );
        assert_eq!(
            quad_radii_for(&mut cx, "drow-strip:r0"),
            Some((0.0, CARD_INNER_RADIUS, 0.0, 0.0))
        );
        mouse_up(&mut cx, r0_pt);

        // Bottom row (r1, with Hide): primary rounds bottom-left to 11px, Hide backdrop rounds bottom-right to 11px.
        let r1_bounds = selector_bounds(&mut cx, "drow-primary:r1");
        let r1_pt = point(r1_bounds.origin.x + px(24.0), r1_bounds.center().y);
        move_mouse(&mut cx, r1_pt);
        mouse_down(&mut cx, r1_pt);
        assert_eq!(
            quad_background_for(&mut cx, "drow-outside:r1"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_radii_for(&mut cx, "drow-primary:r1"),
            Some((0.0, 0.0, 0.0, CARD_INNER_RADIUS))
        );
        assert_eq!(
            quad_radii_for(&mut cx, "drow-outside:r1"),
            Some((0.0, 0.0, CARD_INNER_RADIUS, 0.0))
        );
        mouse_up(&mut cx, r1_pt);
    }

    #[gpui_kit::test]
    fn inline_trailing_totp_accessory_activates_whole_row_and_copies(cx: &mut TestAppContext) {
        let (mut cx, colors, primary_clicks, _, _) = setup_harness(cx, false, false, true);

        let inline_center = selector_center(&mut cx, "drow-inline:test");
        move_mouse(&mut cx, inline_center);
        mouse_down(&mut cx, inline_center);
        assert_eq!(
            quad_background_for(&mut cx, "drow-primary:test"),
            Some(Background::from(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-fade:test"),
            Some(left_fade_gradient(colors.active_surface))
        );
        assert_eq!(
            quad_background_for(&mut cx, "drow-strip:test"),
            Some(Background::from(colors.active_surface))
        );
        mouse_up(&mut cx, inline_center);
        assert_eq!(primary_clicks.get(), 1);
    }
}
