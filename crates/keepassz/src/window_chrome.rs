//! Integrated window chrome (inline titlebar drag regions & native-feel caption controls).
//!
//! - **Windows**: Sets `TitlebarOptions { appears_transparent: true, .. }` so GPUI hides the OS
//!   titlebar while keeping native Windows 11 DWM rounded corners, shadow, resize borders,
//!   Aero Snap, Snap Layouts (`HTMAXBUTTON`), double-click maximize (`HTCAPTION`), and system menu.
//! - **Linux**: Requests `WindowDecorations::Client` so GNOME (Mutter), KDE (KWin), Hyprland,
//!   and XWayland all render the same clean inline header without a redundant system titlebar.
//!   Outer shadow, 1px frame border, rounded corners, 8-way resize borders, and tiled/maximized
//!   flattening are handled by `gpui-kit`'s `WindowBorder` root wrapper. Caption buttons share
//!   the same full-height flat Fluent aesthetic as Windows, follow the OS `button-layout`
//!   (`cx.button_layout()`) filtered by compositor `wm_capabilities` (`window.window_controls()`),
//!   and clip their outer corner to `window_corner_radii` so hover fills never spill past rounded
//!   floating corners. Drag regions also support left-drag move, double-click maximize/restore,
//!   and right-click native window menu (`window.show_window_menu`).
//! - **macOS**: All helpers remain no-ops so macOS keeps its native chrome untouched.

#[cfg(target_os = "linux")]
use std::cell::Cell;
#[cfg(target_os = "linux")]
use std::rc::Rc;

#[cfg(any(target_os = "linux", test))]
use gpui_kit::WindowControls;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, window_corner_radii};
use gpui_kit::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, WindowButton,
    WindowControlArea, WindowDecorations, div, hsla, px, rgb,
};
#[cfg(target_os = "linux")]
use gpui_kit::{Decorations, MouseButton, MouseMoveEvent, WindowButtonLayout};

/// Shared height of the top header bar across Workspace, Unlock/Setup, and Settings screens.
pub const TOP_BAR_HEIGHT: f32 = 52.0;

/// Full-height flat caption button width (`46px` × 3 = `138px`), unified across Windows & Linux.
pub const CONTROL_BUTTON_WIDTH: f32 = 46.0;

/// Whether KeePassZ renders an integrated frameless titlebar on the current target OS.
pub const INTEGRATED_CHROME: bool = cfg!(any(target_os = "windows", target_os = "linux"));

/// `TitlebarOptions` passed to `gpui_kit::open_window`.
///
/// Always keeps `"KeePassZ"` as the OS window title (for taskbar / Alt-Tab / Task Manager)
/// while hiding the native top chrome on Windows and Linux.
pub fn titlebar_options() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("KeePassZ".into()),
        appears_transparent: INTEGRATED_CHROME,
        ..Default::default()
    }
}

/// Preferred `WindowDecorations` passed to `WindowOptions`.
///
/// On Linux we explicitly request client-side decorations so KDE (KWin) and XWayland match
/// GNOME (Mutter) and render the integrated inline header instead of stacking a system bar.
pub fn window_decorations() -> Option<WindowDecorations> {
    #[cfg(target_os = "linux")]
    {
        Some(WindowDecorations::Client)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Whether this window is currently rendering custom inline caption controls.
///
/// On Linux, if the compositor/X11 server forced server-side decorations (`Decorations::Server`),
/// we skip custom controls to avoid duplicate close/maximize buttons.
pub fn uses_inline_controls(window: &Window) -> bool {
    if !INTEGRATED_CHROME {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        matches!(window.window_decorations(), Decorations::Client { .. })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        true
    }
}

/// Filter a side's button slots against compositor `WindowControls` capabilities.
#[cfg(any(target_os = "linux", test))]
fn filter_supported_buttons(
    slots: &[Option<WindowButton>],
    supported: WindowControls,
) -> Vec<WindowButton> {
    slots
        .iter()
        .flatten()
        .copied()
        .filter(|btn| match btn {
            WindowButton::Minimize => supported.minimize,
            WindowButton::Maximize => supported.maximize,
            WindowButton::Close => true,
        })
        .collect()
}

/// Resolve the active `(left, right)` caption button lists for the current platform and window.
fn resolved_buttons(window: &Window, cx: &App) -> (Vec<WindowButton>, Vec<WindowButton>) {
    if !uses_inline_controls(window) {
        return (Vec::new(), Vec::new());
    }

    let supported = window.window_controls();

    #[cfg(target_os = "windows")]
    {
        let _ = cx;
        let mut right = Vec::with_capacity(3);
        if supported.minimize {
            right.push(WindowButton::Minimize);
        }
        if supported.maximize {
            right.push(WindowButton::Maximize);
        }
        right.push(WindowButton::Close);
        (Vec::new(), right)
    }

    #[cfg(target_os = "linux")]
    {
        let layout = cx
            .button_layout()
            .unwrap_or_else(WindowButtonLayout::linux_default);
        (
            filter_supported_buttons(&layout.left, supported),
            filter_supported_buttons(&layout.right, supported),
        )
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = (supported, cx);
        (Vec::new(), Vec::new())
    }
}

/// Compute horizontal space reserved for a side's caption buttons (`0.0` if no buttons on that side).
fn controls_reserve_width(count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    CONTROL_BUTTON_WIDTH * count as f32
}

/// Mark a non-interactive header element as a window drag region.
///
/// - **Windows**: Tags `WindowControlArea::Drag` (`HTCAPTION`), giving native drag, Aero Snap,
///   double-click maximize, and right-click system menu.
/// - **Linux**: Tags `WindowControlArea::Drag` and attaches drag-on-move (`start_window_move`),
///   double-click maximize/restore (`zoom_window`), and right-click OS window menu
///   (`show_window_menu`). Deferring `start_window_move` until pointer movement ensures double-clicks
///   are never swallowed by a compositor move grab.
///
/// IMPORTANT: Do NOT wrap interactive controls (`Button`, `Input`) inside a `Drag` region —
/// `gpui-component` buttons do not call `cx.stop_propagation()` on mouse-down, so a drag region
/// would hijack clicks. Apply this only to spacers or non-interactive title containers.
pub fn with_window_drag<E: InteractiveElement>(el: E) -> E {
    #[cfg(target_os = "windows")]
    {
        el.window_control_area(WindowControlArea::Drag)
    }
    #[cfg(target_os = "linux")]
    {
        let should_move = Rc::new(Cell::new(false));
        let should_move_down = should_move.clone();
        let should_move_up = should_move.clone();
        let should_move_move = should_move;

        el.window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, move |ev, window, cx| {
                if !uses_inline_controls(window) || window.default_prevented() {
                    should_move_down.set(false);
                    return;
                }
                if ev.click_count >= 2 {
                    should_move_down.set(false);
                    if window.window_controls().maximize {
                        window.zoom_window();
                        cx.stop_propagation();
                    }
                } else {
                    should_move_down.set(true);
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, _| {
                should_move_up.set(false);
            })
            .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
                if ev.pressed_button != Some(MouseButton::Left) {
                    should_move_move.set(false);
                    return;
                }
                if should_move_move.replace(false) && uses_inline_controls(window) {
                    cx.stop_active_drag(window);
                    window.start_window_move();
                }
            })
            .on_mouse_down(MouseButton::Right, |ev, window, cx| {
                if uses_inline_controls(window) && window.window_controls().window_menu {
                    window.show_window_menu(ev.position);
                    cx.stop_propagation();
                }
            })
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        el
    }
}

/// Whether the left side of the top bar currently holds floating window controls.
pub fn has_leading_controls(window: &Window, cx: &App) -> bool {
    !resolved_buttons(window, cx).0.is_empty()
}

/// Whether the right side of the top bar currently holds floating window controls.
pub fn has_trailing_controls(window: &Window, cx: &App) -> bool {
    !resolved_buttons(window, cx).1.is_empty()
}

/// Left-side reserve inside a 52px top bar so leading header elements never collide with
/// left-aligned window controls. Returns `None` when no leading controls are present so flex
/// containers with `gap_*` never insert a phantom gap.
pub fn leading_controls_reserve(window: &Window, cx: &App) -> Option<AnyElement> {
    let (left, _) = resolved_buttons(window, cx);
    let width = controls_reserve_width(left.len());
    (width > 0.0).then(|| {
        div()
            .mr_3()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .into_any_element()
    })
}

/// Right-side reserve inside a 52px top bar so header actions never collide with right-aligned
/// caption controls. Returns `None` when no trailing controls are present so flex containers
/// with `gap_*` never insert a phantom gap.
pub fn trailing_controls_reserve(window: &Window, cx: &App) -> Option<AnyElement> {
    let (_, right) = resolved_buttons(window, cx);
    let width = controls_reserve_width(right.len());
    (width > 0.0).then(|| {
        div()
            .ml_3()
            .w(px(width))
            .h_full()
            .flex_shrink_0()
            .into_any_element()
    })
}

/// Floating top caption controls (`Minimize`, `Maximize/Restore`, `Close`).
///
/// Rendered at the root (`KeePassZRoot`) above screens, modals, and reveal animations so window
/// controls stay accessible and optically aligned with every screen's 52px header bar.
/// Uses the same crisp, borderless full-height Fluent style on both Windows and Linux.
pub fn render_window_controls(window: &Window, cx: &App) -> Vec<AnyElement> {
    let (left_buttons, right_buttons) = resolved_buttons(window, cx);
    if left_buttons.is_empty() && right_buttons.is_empty() {
        return Vec::new();
    }

    let theme = cx.theme();
    let is_dark = theme.is_dark();
    let is_active = window.is_window_active();
    let is_maximized = window.is_maximized();
    let radii = window_corner_radii(window, cx);

    let fg = if is_active {
        let mut c = theme.foreground;
        c.a = 0.88;
        c
    } else {
        let mut c = theme.muted_foreground;
        c.a = 0.65;
        c
    };
    let fg_hover = theme.foreground;

    let neutral_hover_bg = if is_dark {
        hsla(0.0, 0.0, 1.0, 0.08)
    } else {
        hsla(0.0, 0.0, 0.0, 0.055)
    };
    let neutral_active_bg = if is_dark {
        hsla(0.0, 0.0, 1.0, 0.045)
    } else {
        hsla(0.0, 0.0, 0.0, 0.03)
    };

    // Exact Windows 11 Fluent close button accent
    let close_hover_bg: Hsla = rgb(0xc42b1c).into();
    let close_active_bg: Hsla = rgb(0xb2271a).into();
    let close_hover_fg: Hsla = rgb(0xffffff).into();

    let make_button =
        move |side: &'static str, btn: WindowButton, round_tl: Pixels, round_tr: Pixels| {
            let (id, icon, area, hover_bg, active_bg, hover_fg) = match btn {
                WindowButton::Minimize => (
                    if side == "left" {
                        "win-ctrl-left-min"
                    } else {
                        "win-ctrl-min"
                    },
                    IconName::WindowMinimize,
                    WindowControlArea::Min,
                    neutral_hover_bg,
                    neutral_active_bg,
                    fg_hover,
                ),
                WindowButton::Maximize => (
                    if side == "left" {
                        "win-ctrl-left-max"
                    } else {
                        "win-ctrl-max"
                    },
                    if is_maximized {
                        IconName::WindowRestore
                    } else {
                        IconName::WindowMaximize
                    },
                    WindowControlArea::Max,
                    neutral_hover_bg,
                    neutral_active_bg,
                    fg_hover,
                ),
                WindowButton::Close => (
                    if side == "left" {
                        "win-ctrl-left-close"
                    } else {
                        "win-ctrl-close"
                    },
                    IconName::WindowClose,
                    WindowControlArea::Close,
                    close_hover_bg,
                    close_active_bg,
                    close_hover_fg,
                ),
            };

            let el = div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(CONTROL_BUTTON_WIDTH))
                .h_full()
                .flex_shrink_0()
                .rounded_tl(round_tl)
                .rounded_tr(round_tr)
                .text_color(fg)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .active(move |s| s.bg(active_bg).text_color(hover_fg));

            #[cfg(target_os = "windows")]
            let el = el.window_control_area(area);

            #[cfg(target_os = "linux")]
            let el = {
                let _ = area;
                el.on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    match btn {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => window.remove_window(),
                    }
                })
            };

            #[cfg(not(any(target_os = "windows", target_os = "linux")))]
            let _ = area;

            el.child(Icon::new(icon).size(px(15.0)))
        };

    let mut strips = Vec::with_capacity(2);

    // 51px height stops 1px above the 52px header's bottom hairline border so button hover fills
    // never overwrite the separator line.
    if !left_buttons.is_empty() {
        let strip = div()
            .id("win-caption-controls-left")
            .absolute()
            .top_0()
            .left_0()
            .h(px(TOP_BAR_HEIGHT - 1.0))
            .flex()
            .items_center()
            .flex_shrink_0()
            .occlude()
            .children(left_buttons.into_iter().enumerate().map(|(idx, btn)| {
                let tl = if idx == 0 { radii.top_left } else { px(0.0) };
                make_button("left", btn, tl, px(0.0))
            }));
        strips.push(strip.into_any_element());
    }

    if !right_buttons.is_empty() {
        let last = right_buttons.len() - 1;
        let strip = div()
            .id("win-caption-controls")
            .absolute()
            .top_0()
            .right_0()
            .h(px(TOP_BAR_HEIGHT - 1.0))
            .flex()
            .items_center()
            .flex_shrink_0()
            .occlude()
            .children(right_buttons.into_iter().enumerate().map(|(idx, btn)| {
                let tr = if idx == last {
                    radii.top_right
                } else {
                    px(0.0)
                };
                make_button("right", btn, px(0.0), tr)
            }));
        strips.push(strip.into_any_element());
    }

    strips
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_buttons_by_compositor_capabilities() {
        let slots = [
            Some(WindowButton::Minimize),
            Some(WindowButton::Maximize),
            Some(WindowButton::Close),
        ];

        let all = WindowControls {
            minimize: true,
            maximize: true,
            fullscreen: true,
            window_menu: true,
        };
        assert_eq!(
            filter_supported_buttons(&slots, all),
            vec![
                WindowButton::Minimize,
                WindowButton::Maximize,
                WindowButton::Close,
            ]
        );

        let close_only = WindowControls {
            minimize: false,
            maximize: false,
            fullscreen: false,
            window_menu: false,
        };
        assert_eq!(
            filter_supported_buttons(&slots, close_only),
            vec![WindowButton::Close]
        );

        let gnome_style = [Some(WindowButton::Close), None, None];
        assert_eq!(
            filter_supported_buttons(&gnome_style, all),
            vec![WindowButton::Close]
        );
    }

    #[test]
    fn reserve_width_matches_button_count() {
        assert_eq!(controls_reserve_width(0), 0.0);
        assert_eq!(controls_reserve_width(1), CONTROL_BUTTON_WIDTH);
        assert_eq!(controls_reserve_width(3), CONTROL_BUTTON_WIDTH * 3.0);
    }
}
