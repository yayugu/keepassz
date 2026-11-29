//! Integrated window chrome (inline titlebar drag regions & native-feel caption controls).
//!
//! - **Windows**: Sets `TitlebarOptions { appears_transparent: true, .. }` so GPUI hides the OS
//!   titlebar while keeping native Windows 11 DWM rounded corners, shadow, resize borders,
//!   Aero Snap, Snap Layouts (`HTMAXBUTTON`), double-click maximize (`HTCAPTION`), and system menu.
//!   Windows 11 Fluent caption buttons sit flush at the top-right inside the 52px header band.
//! - **Linux**: Requests `WindowDecorations::Client` so GNOME (Mutter), KDE (KWin), Hyprland,
//!   and XWayland all render a clean inline header without a redundant system titlebar.
//!   Outer shadow, 1px frame border, rounded corners, 8-way resize borders, and tiled/maximized
//!   flattening are handled by `gpui-kit`'s `WindowBorder` root wrapper. Caption buttons follow
//!   the OS `button-layout` (`cx.button_layout()`) filtered by compositor `wm_capabilities`
//!   (`window.window_controls()`), supporting right-aligned (`:minimize,maximize,close`),
//!   GNOME close-only (`appmenu:close`), and left-aligned (`close,minimize,maximize:`) layouts.
//!   Drag regions also support left-drag move, double-click maximize/restore, and right-click
//!   native window menu (`window.show_window_menu`).
//! - **macOS**: All helpers remain no-ops so macOS keeps its native chrome untouched.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{
    AnyElement, App, Decorations, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, ParentElement as _, StatefulInteractiveElement as _, Styled as _,
    TitlebarOptions, Window, WindowButton, WindowButtonLayout, WindowControlArea, WindowControls,
    WindowDecorations, div, hsla, prelude::FluentBuilder as _, px, rgb,
};

/// Shared height of the top header bar across Workspace, Unlock/Setup, and Settings screens.
pub const TOP_BAR_HEIGHT: f32 = 52.0;

/// Standard Windows 11 Fluent caption button width (`46px` × 3 = `138px`).
#[cfg(target_os = "windows")]
const WIN_CONTROL_BUTTON_WIDTH: f32 = 46.0;

/// Linux circular inline caption button metrics (harmonizes with Libadwaita / KDE Breeze).
#[cfg(target_os = "linux")]
const LINUX_BTN_SIZE: f32 = 28.0;
#[cfg(target_os = "linux")]
const LINUX_BTN_GAP: f32 = 6.0;
#[cfg(target_os = "linux")]
const LINUX_EDGE_PAD: f32 = 12.0;
#[cfg(target_os = "linux")]
const LINUX_INNER_GAP: f32 = 8.0;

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
    #[cfg(target_os = "windows")]
    {
        WIN_CONTROL_BUTTON_WIDTH * count as f32
    }
    #[cfg(target_os = "linux")]
    {
        LINUX_EDGE_PAD
            + (LINUX_BTN_SIZE * count as f32)
            + (LINUX_BTN_GAP * count.saturating_sub(1) as f32)
            + LINUX_INNER_GAP
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = count;
        0.0
    }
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
/// left-aligned Linux window controls (e.g. `close,minimize,maximize:` or `close:maximize`).
///
/// Renders zero-width when no buttons are placed on the left side.
pub fn leading_controls_reserve(window: &Window, cx: &App) -> impl IntoElement {
    let (left, _) = resolved_buttons(window, cx);
    let width = controls_reserve_width(left.len());
    div().when(width > 0.0, |el| el.w(px(width)).h_full().flex_shrink_0())
}

/// Right-side reserve inside a 52px top bar so header actions never collide with right-aligned
/// caption controls.
///
/// Renders zero-width when no buttons are placed on the right side (e.g. left-aligned Linux
/// layouts, macOS, or server-side decorated fallback).
pub fn trailing_controls_reserve(window: &Window, cx: &App) -> impl IntoElement {
    let (_, right) = resolved_buttons(window, cx);
    let width = controls_reserve_width(right.len());
    div().when(width > 0.0, |el| {
        el.when(cfg!(target_os = "windows"), |el| el.ml_3())
            .w(px(width))
            .h_full()
            .flex_shrink_0()
    })
}

/// Floating top caption controls (`Minimize`, `Maximize/Restore`, `Close`).
///
/// Rendered at the root (`KeePassZRoot`) above screens, modals, and reveal animations so window
/// controls stay accessible and optically aligned with every screen's 52px header bar.
/// Returns left and/or right control strips according to platform and OS `button-layout`.
pub fn render_window_controls(window: &Window, cx: &App) -> Vec<AnyElement> {
    let (left_buttons, right_buttons) = resolved_buttons(window, cx);
    if left_buttons.is_empty() && right_buttons.is_empty() {
        return Vec::new();
    }

    let theme = cx.theme();
    let is_dark = theme.is_dark();
    let is_active = window.is_window_active();
    let is_maximized = window.is_maximized();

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

    let mut strips = Vec::with_capacity(2);

    #[cfg(target_os = "windows")]
    {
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
        let close_hover_bg: Hsla = rgb(0xc42b1c).into();
        let close_active_bg: Hsla = rgb(0xb2271a).into();
        let close_hover_fg: Hsla = rgb(0xffffff).into();

        let make_button = |id: &'static str,
                           icon: IconName,
                           area: WindowControlArea,
                           hover_bg: Hsla,
                           active_bg: Hsla,
                           hover_fg: Hsla| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(WIN_CONTROL_BUTTON_WIDTH))
                .h_full()
                .flex_shrink_0()
                .text_color(fg)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .active(move |s| s.bg(active_bg).text_color(hover_fg))
                .window_control_area(area)
                .child(Icon::new(icon).size(px(15.0)))
        };

        // 51px height stops 1px above the 52px header's bottom hairline border so button hover fills
        // never overwrite the separator line.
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
            .children(right_buttons.into_iter().map(|btn| match btn {
                WindowButton::Minimize => make_button(
                    "win-ctrl-min",
                    IconName::WindowMinimize,
                    WindowControlArea::Min,
                    neutral_hover_bg,
                    neutral_active_bg,
                    fg_hover,
                ),
                WindowButton::Maximize => make_button(
                    "win-ctrl-max",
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
                WindowButton::Close => make_button(
                    "win-ctrl-close",
                    IconName::WindowClose,
                    WindowControlArea::Close,
                    close_hover_bg,
                    close_active_bg,
                    close_hover_fg,
                ),
            }));

        strips.push(strip.into_any_element());
    }

    #[cfg(target_os = "linux")]
    {
        // Subtle Adwaita/Breeze-inspired circular caption buttons.
        let idle_bg = if is_dark {
            hsla(0.0, 0.0, 1.0, 0.06)
        } else {
            hsla(0.0, 0.0, 0.0, 0.045)
        };
        let neutral_hover_bg = if is_dark {
            hsla(0.0, 0.0, 1.0, 0.14)
        } else {
            hsla(0.0, 0.0, 0.0, 0.10)
        };
        let neutral_active_bg = if is_dark {
            hsla(0.0, 0.0, 1.0, 0.09)
        } else {
            hsla(0.0, 0.0, 0.0, 0.15)
        };
        let close_hover_bg: Hsla = if is_dark {
            rgb(0xd93831).into()
        } else {
            rgb(0xc82b24).into()
        };
        let close_active_bg: Hsla = rgb(0xa8221c).into();
        let close_hover_fg: Hsla = rgb(0xffffff).into();

        let make_linux_button = move |side: &'static str, btn: WindowButton| {
            let (id, icon, hover_bg, active_bg, hover_fg) = match btn {
                WindowButton::Minimize => (
                    if side == "left" {
                        "linux-ctrl-left-min"
                    } else {
                        "linux-ctrl-right-min"
                    },
                    IconName::WindowMinimize,
                    neutral_hover_bg,
                    neutral_active_bg,
                    fg_hover,
                ),
                WindowButton::Maximize => (
                    if side == "left" {
                        "linux-ctrl-left-max"
                    } else {
                        "linux-ctrl-right-max"
                    },
                    if is_maximized {
                        IconName::WindowRestore
                    } else {
                        IconName::WindowMaximize
                    },
                    neutral_hover_bg,
                    neutral_active_bg,
                    fg_hover,
                ),
                WindowButton::Close => (
                    if side == "left" {
                        "linux-ctrl-left-close"
                    } else {
                        "linux-ctrl-right-close"
                    },
                    IconName::WindowClose,
                    close_hover_bg,
                    close_active_bg,
                    close_hover_fg,
                ),
            };

            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(LINUX_BTN_SIZE))
                .h(px(LINUX_BTN_SIZE))
                .rounded_full()
                .flex_shrink_0()
                .bg(idle_bg)
                .text_color(fg)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .active(move |s| s.bg(active_bg).text_color(hover_fg))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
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
                .child(Icon::new(icon).size(px(13.0)))
        };

        if !left_buttons.is_empty() {
            let strip = div()
                .id("linux-caption-controls-left")
                .absolute()
                .top_0()
                .left_0()
                .h(px(TOP_BAR_HEIGHT - 1.0))
                .pl(px(LINUX_EDGE_PAD))
                .flex()
                .items_center()
                .gap(px(LINUX_BTN_GAP))
                .flex_shrink_0()
                .occlude()
                .children(
                    left_buttons
                        .into_iter()
                        .map(|btn| make_linux_button("left", btn)),
                );
            strips.push(strip.into_any_element());
        }

        if !right_buttons.is_empty() {
            let strip = div()
                .id("linux-caption-controls-right")
                .absolute()
                .top_0()
                .right_0()
                .h(px(TOP_BAR_HEIGHT - 1.0))
                .pr(px(LINUX_EDGE_PAD))
                .flex()
                .items_center()
                .gap(px(LINUX_BTN_GAP))
                .flex_shrink_0()
                .occlude()
                .children(
                    right_buttons
                        .into_iter()
                        .map(|btn| make_linux_button("right", btn)),
                );
            strips.push(strip.into_any_element());
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    let _ = (left_buttons, right_buttons, is_dark, is_maximized, fg, fg_hover);
    #[cfg(target_os = "windows")]
    let _ = left_buttons;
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
    fn reserve_width_is_zero_when_empty() {
        assert_eq!(controls_reserve_width(0), 0.0);
        #[cfg(target_os = "linux")]
        {
            assert_eq!(controls_reserve_width(1), 48.0);
            assert_eq!(controls_reserve_width(3), 116.0);
        }
    }
}
