use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::{
    LogicalStyledExt as _, Popup, Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack,
    StyledExt as _,
};
use gpui_kit::component::Icon;
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::switch::Switch;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Anchor, App, Axis, Bounds, ClickEvent, DispatchPhase, Div, ElementId, Entity, HighlightStyle,
    HitboxBehavior, Hsla, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    Pixels, Rgba, ScrollEvent, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, hsla, px, relative, rgb,
};
use keepassz_core::PasswordStrength;

use crate::entry_icon::build_apple_squircle_gpui_path;

/// Short anti-double-click cooldown after launching the browser for OAuth, before the button
/// re-enables so the user can reopen the sign-in page if the browser missed the URL or closed it.
pub const OAUTH_RETRY_COOLDOWN: Duration = Duration::from_millis(1500);

/// Open an external HTTP(S) URL in the user's default browser.
///
/// - **macOS**: uses `/usr/bin/open` (LaunchServices) instead of GPUI's deprecated
///   `NSWorkspace.openURL:` so launch errors are surfaced instead of silently dropped.
/// - **Linux / Windows**: uses GPUI's `cx.open_url` (passes an `xdg_activation_v1` focus token
///   on Wayland and `ShellExecuteW` on Windows).
pub fn open_browser_url(url: &str, cx: &mut App) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        keepassz_core::open_in_browser(url).map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "macos"))]
    {
        cx.open_url(url);
        Ok(())
    }
}

/// Semantic color for a password strength level, shared across detail rings and strength bars.
pub fn strength_color(strength: PasswordStrength) -> Hsla {
    match strength {
        PasswordStrength::Empty => hsla(0.0, 0.0, 0.55, 0.7),
        PasswordStrength::Weak => hsla(0.0, 0.78, 0.55, 1.0),
        PasswordStrength::Fair => hsla(0.08, 0.85, 0.52, 1.0),
        PasswordStrength::Good => hsla(0.24, 0.62, 0.46, 1.0),
        PasswordStrength::Strong => hsla(0.39, 0.65, 0.44, 1.0),
        PasswordStrength::Fantastic => hsla(0.39, 0.72, 0.42, 1.0),
    }
}

/// Subtle, low-noise password strength indicator for detail & edit views (muted label + tiny colored ring).
/// Placed on the right side of the Password row (like 1Password) when not hovered.
pub fn strength_indicator(strength: PasswordStrength, muted_fg: Hsla) -> impl IntoElement {
    let dot = strength_color(strength);

    div()
        .flex()
        .items_center()
        .gap_1p5()
        .flex_shrink_0()
        .child(
            div()
                .text_xs()
                .text_color(muted_fg)
                .child(crate::i18n::strength_label(strength)),
        )
        .child(
            div()
                .w(px(11.0))
                .h(px(11.0))
                .rounded_full()
                .border_2()
                .border_color(dot),
        )
}

/// Slim 1Password-style horizontal strength bar (3px tall) for password generator previews.
pub fn strength_bar(strength: PasswordStrength, dark: bool) -> impl IntoElement {
    let ratio = match strength {
        PasswordStrength::Empty => 0.0,
        PasswordStrength::Weak => 0.22,
        PasswordStrength::Fair => 0.44,
        PasswordStrength::Good => 0.66,
        PasswordStrength::Strong => 0.84,
        PasswordStrength::Fantastic => 1.0,
    };
    let track_bg = if dark {
        hsla(0.0, 0.0, 1.0, 0.08)
    } else {
        hsla(0.0, 0.0, 0.0, 0.07)
    };
    let fill = strength_color(strength);

    div()
        .w_full()
        .h(px(3.0))
        .rounded_full()
        .bg(track_bg)
        .when(ratio > 0.0, |el| {
            el.child(div().h_full().w(relative(ratio)).rounded_full().bg(fill))
        })
}

/// Subtle neutral track for segmented controls.
/// Uses a clean neutral recessed track so active selection stays calm without burning the accent color.
pub fn segmented_track(dark: bool) -> Div {
    let track_bg: Hsla = if dark {
        rgb(0x1b1c20).into()
    } else {
        rgb(0xedeff3).into()
    };

    div()
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(9.0))
        .bg(track_bg)
}

/// Single tab option inside `segmented_track`.
/// Uses an opaque active surface (avoiding translucent-on-translucent border seams).
pub fn segmented_option(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    active: bool,
    equal_width: bool,
    dark: bool,
    fg: Hsla,
    muted_fg: Hsla,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (active_bg, hover_bg): (Hsla, Hsla) = if dark {
        (rgb(0x32353f).into(), hsla(0.0, 0.0, 1.0, 0.04))
    } else {
        (rgb(0xffffff).into(), hsla(0.0, 0.0, 0.0, 0.03))
    };

    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .h(px(26.0))
        .px_3()
        .rounded(px(6.0))
        .cursor_pointer()
        .text_xs()
        .whitespace_nowrap()
        .when(equal_width, |el| el.flex_1())
        .when(active, |el| {
            el.bg(active_bg)
                .text_color(fg)
                .font_medium()
                .when(!dark, |el| el.shadow_xs())
        })
        .when(!active, |el| {
            el.text_color(muted_fg)
                .hover(move |s| s.bg(hover_bg).text_color(fg))
        })
        .when_some(icon, |el, ic| {
            el.child(Icon::new(ic).size(px(13.0)).flex_shrink_0())
        })
        .child(label.into())
        .on_click(on_click)
}

#[derive(Default)]
struct SliderThumbPointer {
    hovered: bool,
    pressed: bool,
}

/// Range slider that applies the accent color strictly to the active filled portion,
/// keeping the remaining track neutral gray and the thumb a clean neutral white circle
/// at rest, with clear hover and mouse-down/drag visual feedback on the thumb.
pub fn accent_slider(
    state: &Entity<SliderState>,
    dark: bool,
    accent: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let percentage = state.read(cx).percentage();
    let entity_id = state.entity_id();
    let pointer = window.use_keyed_state(
        ElementId::from(("accent-slider-pointer", entity_id)),
        cx,
        |_, _| SliderThumbPointer::default(),
    );
    let (hovered, pressed) = {
        let p = pointer.read(cx);
        (p.hovered, p.pressed)
    };

    let track_bg: Hsla = if dark {
        hsla(0.0, 0.0, 1.0, 0.14)
    } else {
        hsla(0.0, 0.0, 0.0, 0.12)
    };
    let thumb_bg: Hsla = rgb(0xffffff).into();
    let thumb_border: Hsla = if pressed {
        accent
    } else if dark {
        hsla(0.0, 0.0, 0.0, 0.35)
    } else {
        hsla(0.0, 0.0, 0.0, 0.18)
    };
    let thumb_size = if pressed { 18.0 } else { 16.0 };
    let thumb_top = -(thumb_size - 4.0) / 2.0;
    let thumb_half = thumb_size / 2.0;
    let halo_width = if pressed {
        3.0
    } else if hovered {
        2.0
    } else {
        0.0
    };
    let halo_color = if pressed {
        with_alpha(accent, 0.28)
    } else {
        with_alpha(
            if dark {
                hsla(0.0, 0.0, 1.0, 1.0)
            } else {
                hsla(0.0, 0.0, 0.0, 1.0)
            },
            0.12,
        )
    };

    let set_pressed = |pointer: Entity<SliderThumbPointer>, value: bool| {
        move |event: &gpui_kit::MouseDownEvent, window: &mut Window, cx: &mut App| {
            if event.button != MouseButton::Left {
                return;
            }
            let changed = pointer.update(cx, |p, cx| {
                if p.pressed != value {
                    p.pressed = value;
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            if changed {
                window.refresh();
            }
        }
    };
    let clear_pressed = |pointer: Entity<SliderThumbPointer>| {
        move |_: &gpui_kit::MouseUpEvent, window: &mut Window, cx: &mut App| {
            let changed = pointer.update(cx, |p, cx| {
                if p.pressed {
                    p.pressed = false;
                    cx.notify();
                    true
                } else {
                    false
                }
            });
            if changed {
                window.refresh();
            }
        }
    };

    div()
        .flex()
        .flex_1()
        .w_full()
        .items_center()
        .when(pressed, |el| el.cursor_grabbing())
        .when(!pressed, |el| el.cursor_pointer())
        .capture_any_mouse_down(set_pressed(pointer.clone(), true))
        .capture_any_mouse_up(clear_pressed(pointer.clone()))
        .on_mouse_up_out(MouseButton::Left, clear_pressed(pointer.clone()))
        .child(
            BaseSlider::new(state)
                .axis(Axis::Horizontal)
                .flex()
                .flex_1()
                .w_full()
                .items_center()
                .justify_center()
                .child(
                    SliderTrack::new(state)
                        .axis(Axis::Horizontal)
                        .flex()
                        .items_center()
                        .h_6()
                        .w_full()
                        .flex_shrink_0()
                        .child(
                            SliderIndicator::new(state)
                                .relative()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(track_bg)
                                .child(
                                    div()
                                        .absolute()
                                        .h_full()
                                        .inset_s(relative(percentage.start), cx)
                                        .inset_e(relative(1.0 - percentage.end), cx)
                                        .rounded_full()
                                        .bg(accent),
                                )
                                .child(
                                    SliderThumb::new(state)
                                        .axis(Axis::Horizontal)
                                        .absolute()
                                        .top(px(thumb_top))
                                        .inset_s(relative(percentage.end), cx)
                                        .ms(-px(thumb_half), cx)
                                        .size(px(thumb_size))
                                        .rounded_full()
                                        .bg(thumb_bg)
                                        .border_1()
                                        .border_color(thumb_border)
                                        .shadow_xs()
                                        .on_hover({
                                            let pointer = pointer.clone();
                                            move |entered, window, cx| {
                                                let entered = *entered;
                                                let changed = pointer.update(cx, |p, cx| {
                                                    if p.hovered != entered {
                                                        p.hovered = entered;
                                                        cx.notify();
                                                        true
                                                    } else {
                                                        false
                                                    }
                                                });
                                                if changed {
                                                    window.refresh();
                                                }
                                            }
                                        })
                                        .when(halo_width > 0.0, |el| {
                                            el.child(
                                                div()
                                                    .flex_none()
                                                    .absolute()
                                                    .top(-px(halo_width + 1.0))
                                                    .left(-px(halo_width + 1.0))
                                                    .right(-px(halo_width + 1.0))
                                                    .bottom(-px(halo_width + 1.0))
                                                    .rounded_full()
                                                    .border(px(halo_width))
                                                    .border_color(halo_color),
                                            )
                                        }),
                                ),
                        ),
                ),
        )
}

/// Grouped container card with 12px radius matching Detail's visual rhythm.
pub fn grouped_card(bg: Hsla, border: Hsla) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(12.0))
        .bg(bg)
        .border_1()
        .border_color(border)
}

/// Hairline separator between rows inside a `grouped_card`.
pub fn grouped_divider(border: Hsla) -> Div {
    div().h(px(1.0)).w_full().bg(with_alpha(border, 0.72))
}

/// Quiet section label placed above a `grouped_card` in Settings.
pub fn settings_group_label(title: impl Into<SharedString>, muted_fg: Hsla) -> Div {
    div()
        .px_1()
        .text_xs()
        .font_medium()
        .text_color(muted_fg)
        .child(title.into())
}

/// Two-column horizontal setting row (left title + optional description, right control).
pub fn setting_row(
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    control: impl IntoElement,
    fg: Hsla,
    muted_fg: Hsla,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .px_4()
        .py_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_medium()
                        .text_color(fg)
                        .child(title.into()),
                )
                .when_some(description, |el, desc| {
                    el.child(div().text_xs().text_color(muted_fg).child(desc))
                }),
        )
        .child(div().flex_shrink_0().child(control))
}

/// Height of one option row inside an editor popover (Password Generator, Field Options).
pub const POPOVER_ROW_HEIGHT: f32 = 40.0;
/// Label column of popover rows whose control fills the rest of the row (sliders, inputs).
/// 86px starts those controls where the generator's right-aligned 218px charset bar starts.
pub const POPOVER_LABEL_WIDTH: f32 = 86.0;
const POPOVER_ROW_INSET: f32 = 4.0;
const POPOVER_ROW_GAP: f32 = 16.0;
/// Left indent that lines secondary content (e.g. suggestion chips) up with the control column.
pub const POPOVER_CONTROL_INDENT: f32 = POPOVER_ROW_INSET + POPOVER_LABEL_WIDTH + POPOVER_ROW_GAP;
/// Gap between a popover and the row it is attached to.
const POPOVER_GAP: f32 = 8.0;
/// Distance gpui-kit's `Popup` keeps from the window edge.
const POPOVER_WINDOW_MARGIN: f32 = 8.0;

/// Floating surface shared by the editor popovers; callers set the width.
pub fn popover_surface(bg: Hsla, border: Hsla) -> Div {
    div()
        .flex()
        .flex_col()
        .p_4()
        .gap_3()
        .bg(bg)
        .border_1()
        .border_color(border)
        .rounded(px(12.0))
        .shadow_xl()
}

/// Borderless option row inside a popover: muted label on the left, control on the right.
pub fn popover_row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(POPOVER_ROW_GAP))
        .h(px(POPOVER_ROW_HEIGHT))
        .px(px(POPOVER_ROW_INSET))
}

pub fn popover_label(label: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .flex_shrink_0()
        .text_sm()
        .font_medium()
        .text_color(color)
        .child(label.into())
}

pub fn popover_switch_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    label_color: Hsla,
    on_click: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    popover_row()
        .justify_between()
        .child(popover_label(label, label_color))
        .child(
            div()
                .flex_shrink_0()
                .child(Switch::new(id).checked(checked).on_click(on_click)),
        )
}

/// Paints nothing; records the window bounds of the `.relative()` element it is a child of.
pub fn bounds_tracker(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    canvas(move |bounds, _, _| cell.set(Some(bounds)), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

/// Calls `on_scroll` for each wheel/touchpad scroll over the `.relative()` element it is a child
/// of, but not over a popover covering it. Listens in the capture phase because gpui-kit's
/// scroll areas stop scroll events from bubbling once they've consumed them.
pub fn scroll_observer(on_scroll: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                    on_scroll(window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Whether a popover about `height` tall attached to `anchor` should open above it: only when
/// it doesn't fit below and there is more room above.
pub fn popover_opens_above(anchor: Option<Bounds<Pixels>>, height: f32, viewport_h: f32) -> bool {
    let Some(b) = anchor else { return false };
    let below = viewport_h - f32::from(b.bottom()) - POPOVER_GAP - POPOVER_WINDOW_MARGIN;
    let above = f32::from(b.top()) - POPOVER_GAP - POPOVER_WINDOW_MARGIN;
    below < height && above > below
}

/// Enter/exit motion for an attached popover: fades in while sliding 6px toward its row.
pub fn popover_motion(progress: f32, above: bool) -> Div {
    let slide = 6.0 * (1.0 - progress);
    div()
        .relative()
        .top(px(if above { slide } else { -slide }))
        .opacity(progress)
}

/// Attaches `content` to the `.relative()` element it is a child of, beneath it or (`above`)
/// over it, never covering it. `align_right` lines the right edges up (triggers on the right),
/// otherwise the left edges. The popover is deferred, so scroll clipping doesn't apply and it
/// may cross into neighbouring panes, and its position is tracked within the frame, so it
/// follows the element while the editor scrolls.
pub fn attached_popover(
    id: impl Into<ElementId>,
    above: bool,
    align_right: bool,
    content: impl IntoElement,
) -> Popup {
    let anchor = match (above, align_right) {
        (false, false) => Anchor::TopLeft,
        (false, true) => Anchor::TopRight,
        (true, false) => Anchor::BottomLeft,
        (true, true) => Anchor::BottomRight,
    };
    Popup::new(id, div())
        .absolute()
        .inset_0()
        .anchor(anchor)
        .offset(px(POPOVER_GAP))
        .content(content)
}

/// Three-tier typography classification for detail-pane field values:
/// - `Normal`: standard `Inter` (names, brands, URLs, notes)
/// - `Disambiguated`: `Inter` with OpenType `ss02` (+ `tnum` when numeric) for usernames, codes,
///   expiration dates, masked card numbers, and non-protected IDs where `1/l/I` or `0/O` matter
/// - `ProtectedMono`: bundled `Cascadia Mono` Light (300) for revealed protected secrets
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldFontTier {
    Normal,
    Disambiguated { tabular: bool },
    ProtectedMono,
}

/// Determine whether a custom field represents a payment card number suitable for 1Password-style
/// partial middle masking (`4532 •••• •••• 3333`) instead of opaque full masking.
pub fn is_card_number_field(name: &str, value: &str) -> bool {
    keepassz_core::is_card_number_field(name, value)
}

/// Format a payment card number for display:
/// - Masked (1Password style): keeps first 4 and last 4 digits visible and masks middle digits in
///   4-character groups (`4532 •••• •••• 3333`).
/// - Revealed: formats digits in clean 4-digit groups (`4532 1111 2222 3333`).
/// Note: copying always uses the raw value stored in KDBX.
pub fn format_card_number(value: &str, revealed: bool) -> String {
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 13 {
        return value.to_string();
    }
    if revealed {
        return group_chunks(&digits, 4);
    }
    let first = &digits[..4];
    let last = &digits[digits.len() - 4..];
    let mid_len = digits.len() - 8;
    let bullets = "•".repeat(mid_len);
    let mid_grouped = group_chunks(&bullets, 4);
    format!("{first} {mid_grouped} {last}")
}

fn group_chunks(s: &str, chunk_chars: usize) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / chunk_chars);
    for (idx, ch) in s.chars().enumerate() {
        if idx > 0 && idx % chunk_chars == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// Consistent opaque bullet mask for non-card protected secrets (matches 1Password's fixed 10 dots
/// so neither passwords nor short CVVs leak exact character lengths).
pub const MASKED_SECRET_BULLETS: &str = "••••••••••";

/// Pick the display font tier for a custom field in the detail pane.
pub fn classify_custom_field_tier(
    name: &str,
    value: &str,
    protected: bool,
    revealed: bool,
) -> FieldFontTier {
    if protected {
        if is_card_number_field(name, value) && !revealed {
            return FieldFontTier::Disambiguated { tabular: true };
        }
        return if revealed {
            FieldFontTier::ProtectedMono
        } else {
            FieldFontTier::Normal
        };
    }

    let trimmed = value.trim();
    let has_digit = trimmed.chars().any(|c| c.is_ascii_digit());
    let looks_numeric_code = has_digit
        && trimmed.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, ' ' | '-' | '/' | '.' | ':' | '+' | '(' | ')')
        });
    if looks_numeric_code {
        return FieldFontTier::Disambiguated { tabular: true };
    }

    let lower = name.to_ascii_lowercase();
    let looks_like_id = has_digit
        || lower.contains("id")
        || lower.contains("user")
        || lower.contains("login")
        || lower.contains("email")
        || lower.contains("key")
        || lower.contains("code")
        || lower.contains("account")
        || lower.contains("license");
    if looks_like_id {
        FieldFontTier::Disambiguated { tabular: false }
    } else {
        FieldFontTier::Normal
    }
}

/// Composite a translucent `overlay` over an opaque `base` color in sRGB and return the blended `Hsla`.
/// Used so floating row-hover overlays match the exact surface tint of their row while staying
/// semi-transparent (`with_alpha(surface, alpha)`).
pub fn composite_over(base: Hsla, overlay: Hsla) -> Hsla {
    let b: Rgba = base.into();
    let f: Rgba = overlay.into();
    let a = f.a.clamp(0.0, 1.0);
    let inv = 1.0 - a;
    Rgba {
        r: f.r * a + b.r * inv,
        g: f.g * a + b.g * inv,
        b: f.b * a + b.b * inv,
        a: 1.0,
    }
    .into()
}

/// Return a copy of `color` with its alpha channel replaced.
pub fn with_alpha(mut color: Hsla, alpha: f32) -> Hsla {
    color.a = alpha.clamp(0.0, 1.0);
    color
}

/// Format a byte count into a compact human-readable file size (`512 B`, `14.2 KB`, `2.4 MB`).
pub fn format_file_size(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MB {
        if b < 10.0 * KB {
            format!("{:.1} KB", b / KB)
        } else {
            format!("{:.0} KB", b / KB)
        }
    } else if b < GB {
        format!("{:.1} MB", b / MB)
    } else {
        format!("{:.2} GB", b / GB)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentKind {
    Image,
    Text,
    Binary,
}

/// Maximum attachment byte size offered for in-memory preview (images up to 15 MiB, text up to 512 KiB).
pub const MAX_IMAGE_PREVIEW_BYTES: usize = 15 * 1024 * 1024;
pub const MAX_TEXT_PREVIEW_BYTES: usize = 512 * 1024;

/// Classify an attachment filename by extension for icon choice and in-memory previewability.
pub fn classify_attachment(name: &str) -> AttachmentKind {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" => AttachmentKind::Image,
        "txt" | "md" | "markdown" | "json" | "yaml" | "yml" | "toml" | "xml" | "csv" | "tsv"
        | "ini" | "cfg" | "conf" | "env" | "log" | "pem" | "key" | "pub" | "crt" | "cer"
        | "asc" | "gpg" | "ssh" | "ppk" | "ovpn" | "sh" | "ps1" | "bat" | "sql" | "html"
        | "htm" | "css" | "js" | "ts" | "rs" | "py" | "svg" => AttachmentKind::Text,
        _ => AttachmentKind::Binary,
    }
}

pub fn is_previewable_attachment(name: &str, size: usize) -> bool {
    match classify_attachment(name) {
        AttachmentKind::Image => size > 0 && size <= MAX_IMAGE_PREVIEW_BYTES,
        AttachmentKind::Text => size <= MAX_TEXT_PREVIEW_BYTES,
        AttachmentKind::Binary => false,
    }
}

/// Split a URL into `(scheme_prefix, display_rest)` so `https://` can be rendered in muted color
/// while the host/path stands out in the link accent color (like 1Password).
pub fn split_url_scheme(url: &str) -> (&str, &str) {
    if let Some(pos) = url.find("://") {
        let split = pos + 3;
        (&url[..split], &url[split..])
    } else {
        ("", url)
    }
}

/// Build 1Password-inspired syntax color highlights for a revealed password:
/// ASCII digits get a crisp blue/teal tint, punctuation/symbols get a warm amber/coral tint,
/// and letters inherit the default foreground color.
pub fn password_highlights(password: &str, dark: bool) -> Vec<(Range<usize>, HighlightStyle)> {
    let digit_color: Hsla = if dark {
        rgb(0x66b8ff).into()
    } else {
        rgb(0x0b66c3).into()
    };
    let symbol_color: Hsla = if dark {
        rgb(0xf29b68).into()
    } else {
        rgb(0xc4511a).into()
    };

    let mut runs: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut cur_kind: Option<u8> = None;
    let mut cur_start: usize = 0;

    let flush = |runs: &mut Vec<(Range<usize>, HighlightStyle)>,
                 kind: Option<u8>,
                 start: usize,
                 end: usize| {
        if let Some(k) = kind
            && end > start
        {
            let color = if k == 1 { digit_color } else { symbol_color };
            runs.push((
                start..end,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
        }
    };

    for (idx, ch) in password.char_indices() {
        let kind = if ch.is_ascii_digit() {
            Some(1)
        } else if ch.is_ascii_punctuation() || (!ch.is_alphanumeric() && !ch.is_whitespace()) {
            Some(2)
        } else {
            None
        };
        if kind != cur_kind {
            flush(&mut runs, cur_kind, cur_start, idx);
            cur_kind = kind;
            cur_start = idx;
        }
    }
    flush(&mut runs, cur_kind, cur_start, password.len());
    runs
}

/// Tasteful, legible color for password strength pills (used in editor & generator).
pub fn strength_badge(strength: PasswordStrength) -> impl IntoElement {
    let (bg, fg) = match strength {
        PasswordStrength::Empty => (hsla(0.0, 0.0, 0.5, 0.16), hsla(0.0, 0.0, 0.55, 1.0)),
        PasswordStrength::Weak => (hsla(0.0, 0.78, 0.55, 0.18), hsla(0.0, 0.80, 0.56, 1.0)),
        PasswordStrength::Fair => (hsla(0.08, 0.85, 0.52, 0.18), hsla(0.08, 0.85, 0.52, 1.0)),
        PasswordStrength::Good => (hsla(0.14, 0.80, 0.48, 0.18), hsla(0.13, 0.82, 0.48, 1.0)),
        PasswordStrength::Strong => (hsla(0.38, 0.65, 0.46, 0.18), hsla(0.39, 0.70, 0.46, 1.0)),
        PasswordStrength::Fantastic => (hsla(0.42, 0.72, 0.46, 0.20), hsla(0.42, 0.75, 0.46, 1.0)),
    };

    div()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(bg)
        .text_xs()
        .font_medium()
        .text_color(fg)
        .child(crate::i18n::strength_label(strength))
}

/// Deterministic monogram avatar badge (similar to 1Password's clean entry icons).
pub fn avatar_badge(title: &str, size_px: f32, dark: bool) -> impl IntoElement {
    avatar_badge_styled(title, size_px, false, dark)
}

/// High-contrast avatar badge variant for active/selected list rows.
pub fn avatar_badge_selected(title: &str, size_px: f32) -> impl IntoElement {
    avatar_badge_styled(title, size_px, true, true)
}

fn avatar_badge_styled(title: &str, size_px: f32, selected: bool, dark: bool) -> impl IntoElement {
    let initials = extract_initials(title);
    let (bg, fg) = if selected {
        (hsla(0.0, 0.0, 1.0, 0.22), hsla(0.0, 0.0, 1.0, 1.0))
    } else {
        palette_for_title(title, dark)
    };
    let single_wide =
        initials.chars().count() == 1 && initials.chars().next().is_some_and(is_wide_script);
    let font_px = if single_wide {
        (size_px * 0.44).clamp(12.0, 22.0)
    } else {
        (size_px * 0.40).clamp(11.0, 20.0)
    };

    div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    if let Some(path) = build_apple_squircle_gpui_path(
                        f32::from(bounds.origin.x),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                    ) {
                        window.paint_path(path, bg);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(
            div()
                .text_color(fg)
                .text_size(px(font_px))
                .font_semibold()
                .child(SharedString::from(initials)),
        )
}

fn is_wide_script(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF // Hiragana & Katakana
            | 0x31F0..=0x31FF // Katakana Phonetic Extensions
            | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
            | 0x4E00..=0x9FFF // CJK Unified Ideographs
            | 0xAC00..=0xD7AF // Hangul Syllables
            | 0xF900..=0xFAFF // CJK Compatibility Ideographs
            | 0xFF66..=0xFF9F // Halfwidth Katakana
    )
}

fn extract_initials(title: &str) -> String {
    let words: Vec<String> = title
        .split_whitespace()
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect();

    let Some(first_word) = words.first() else {
        return title
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_string());
    };

    let mut first_chars = first_word.chars();
    let first = first_chars.next().unwrap();

    // Wide CJK / Kana / Hangul characters read best as a single balanced glyph.
    if is_wide_script(first) {
        return first.to_string();
    }

    // For Latin/numeric titles, prefer the first char of the second word only when it is
    // non-CJK (avoids awkward mixed monograms like "Aマ" for "ANA マイレージクラブ");
    // otherwise fall back to the second character of the first word.
    let second = words
        .get(1)
        .and_then(|w| w.chars().next())
        .filter(|c| !is_wide_script(*c))
        .or_else(|| first_chars.next().filter(|c| !is_wide_script(*c)));

    let mut out = String::new();
    out.extend(first.to_uppercase());
    if let Some(ch) = second {
        if first.is_ascii_alphabetic() && ch.is_ascii_alphabetic() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn palette_for_title(title: &str, dark: bool) -> (Hsla, Hsla) {
    let hash: usize = title.bytes().fold(5381usize, |acc, b| {
        acc.wrapping_mul(33).wrapping_add(b as usize)
    });
    if dark {
        let palettes: [(Hsla, Hsla); 7] = [
            (hsla(0.58, 0.65, 0.56, 0.22), hsla(0.58, 0.85, 0.76, 1.0)), // Blue
            (hsla(0.41, 0.58, 0.48, 0.22), hsla(0.41, 0.72, 0.70, 1.0)), // Emerald
            (hsla(0.76, 0.58, 0.60, 0.22), hsla(0.76, 0.80, 0.78, 1.0)), // Violet
            (hsla(0.08, 0.76, 0.54, 0.22), hsla(0.08, 0.90, 0.74, 1.0)), // Amber
            (hsla(0.95, 0.68, 0.58, 0.22), hsla(0.95, 0.84, 0.76, 1.0)), // Rose
            (hsla(0.51, 0.64, 0.48, 0.22), hsla(0.51, 0.78, 0.72, 1.0)), // Cyan
            (hsla(0.65, 0.60, 0.60, 0.22), hsla(0.65, 0.82, 0.78, 1.0)), // Indigo
        ];
        palettes[hash % palettes.len()]
    } else {
        let palettes: [(Hsla, Hsla); 7] = [
            (hsla(0.58, 0.70, 0.52, 0.16), hsla(0.58, 0.72, 0.40, 1.0)), // Blue
            (hsla(0.41, 0.62, 0.45, 0.16), hsla(0.41, 0.66, 0.32, 1.0)), // Emerald
            (hsla(0.76, 0.58, 0.56, 0.16), hsla(0.76, 0.58, 0.42, 1.0)), // Violet
            (hsla(0.07, 0.78, 0.52, 0.16), hsla(0.07, 0.76, 0.40, 1.0)), // Amber
            (hsla(0.95, 0.68, 0.54, 0.16), hsla(0.95, 0.68, 0.42, 1.0)), // Rose
            (hsla(0.51, 0.68, 0.46, 0.16), hsla(0.51, 0.70, 0.34, 1.0)), // Cyan
            (hsla(0.65, 0.62, 0.56, 0.16), hsla(0.65, 0.62, 0.42, 1.0)), // Indigo
        ];
        palettes[hash % palettes.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FieldFontTier, classify_custom_field_tier, extract_initials, format_card_number,
        is_card_number_field, password_highlights, popover_opens_above, split_url_scheme,
    };
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn popovers_open_above_only_when_below_is_short_and_above_is_roomier() {
        let row_at = |top: f32| Some(Bounds::new(point(px(0.), px(top)), size(px(400.), px(60.))));
        // Plenty of room below.
        assert!(!popover_opens_above(row_at(200.), 240., 760.));
        // Near the bottom with room above.
        assert!(popover_opens_above(row_at(600.), 240., 760.));
        // Short below but even shorter above: stay below and let the window edge clamp it.
        assert!(!popover_opens_above(row_at(80.), 700., 760.));
        // Not measured yet (first frame of a new row).
        assert!(!popover_opens_above(None, 240., 760.));
    }

    #[test]
    fn extracts_clean_monograms_across_scripts() {
        assert_eq!(extract_initials("GitHub"), "Gi");
        assert_eq!(extract_initials("1Password Test"), "1T");
        assert_eq!(extract_initials("Amazon JP"), "Aj");
        assert_eq!(extract_initials("三井住友カード (NL Gold)"), "三");
        assert_eq!(extract_initials("楽天カード VISA"), "楽");
        assert_eq!(extract_initials("ANA マイレージクラブ"), "An");
        assert_eq!(extract_initials("(Test) Vault"), "Tv");
        assert_eq!(extract_initials("   "), "?");
    }

    #[test]
    fn detects_and_formats_card_numbers_like_1password() {
        assert!(is_card_number_field("Card Number", "4532-1111-2222-3333"));
        assert!(is_card_number_field("カード番号", "3528000012345678"));
        assert!(!is_card_number_field("CVV", "412"));
        assert!(!is_card_number_field("Recovery Key", "4532-1111-2222-3333"));
        assert!(!is_card_number_field("Card Number", "not-a-number-1234"));

        assert_eq!(
            format_card_number("4532-1111-2222-3333", false),
            "4532 •••• •••• 3333"
        );
        assert_eq!(
            format_card_number("4532-1111-2222-3333", true),
            "4532 1111 2222 3333"
        );
        assert_eq!(
            format_card_number("378282246310005", false),
            "3782 •••• ••• 0005"
        );
    }

    #[test]
    fn classifies_three_tier_field_fonts() {
        assert_eq!(
            classify_custom_field_tier("Cardholder", "YAYUGU TARO", false, true),
            FieldFontTier::Normal
        );
        assert_eq!(
            classify_custom_field_tier("Expiration", "08/29", false, true),
            FieldFontTier::Disambiguated { tabular: true }
        );
        assert_eq!(
            classify_custom_field_tier("Member ID", "ab12cd", false, true),
            FieldFontTier::Disambiguated { tabular: false }
        );
        assert_eq!(
            classify_custom_field_tier("Card Number", "4532-1111-2222-3333", true, false),
            FieldFontTier::Disambiguated { tabular: true }
        );
        assert_eq!(
            classify_custom_field_tier("Card Number", "4532-1111-2222-3333", true, true),
            FieldFontTier::ProtectedMono
        );
        assert_eq!(
            classify_custom_field_tier("CVV", "412", true, true),
            FieldFontTier::ProtectedMono
        );
    }

    #[test]
    fn splits_url_schemes_cleanly() {
        assert_eq!(
            split_url_scheme("https://my.1password.com/app"),
            ("https://", "my.1password.com/app")
        );
        assert_eq!(
            split_url_scheme("http://localhost:8765"),
            ("http://", "localhost:8765")
        );
        assert_eq!(split_url_scheme("github.com"), ("", "github.com"));
    }

    #[test]
    fn highlights_password_digits_and_symbols() {
        let runs = password_highlights("aB12!@c", false);
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].0, 2..4); // "12"
        assert_eq!(runs[1].0, 4..6); // "!@"
    }

    #[test]
    fn formats_file_sizes_and_classifies_attachments() {
        use super::{
            AttachmentKind, classify_attachment, composite_over, format_file_size,
            is_previewable_attachment, with_alpha,
        };
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(24 * 1024), "24 KB");
        assert_eq!(format_file_size(2 * 1024 * 1024 + 512 * 1024), "2.5 MB");

        assert_eq!(classify_attachment("qr.PNG"), AttachmentKind::Image);
        assert_eq!(classify_attachment("id_ed25519.pub"), AttachmentKind::Text);
        assert_eq!(classify_attachment("backup.pem"), AttachmentKind::Text);
        assert_eq!(classify_attachment("archive.zip"), AttachmentKind::Binary);
        assert!(is_previewable_attachment("codes.txt", 128));
        assert!(!is_previewable_attachment("archive.zip", 128));

        let base: gpui_kit::Hsla = gpui_kit::rgb(0x1e1f22).into();
        let tint = gpui_kit::hsla(0.475, 0.55, 0.44, 0.14);
        let blended = with_alpha(composite_over(base, tint), 0.84);
        assert!((blended.a - 0.84).abs() < 1e-5);
    }
}
