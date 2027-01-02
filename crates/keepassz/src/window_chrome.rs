#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::cell::Cell;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::rc::Rc;

#[cfg(any(target_os = "linux", test))]
use gpui_kit::WindowControls;
use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, window_corner_radii};
use gpui_kit::{
    AnyElement, App, Div, InteractiveElement, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, WindowButton,
    WindowControlArea, WindowDecorations, div, px,
};
#[cfg(target_os = "linux")]
use gpui_kit::{Decorations, WindowButtonLayout};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use gpui_kit::{MouseButton, MouseMoveEvent};

pub const TOP_BAR_HEIGHT: f32 = 52.0;
const HEADER_BORDER_PX: f32 = 1.0;
const TRAILING_STRIP_HEIGHT: f32 = TOP_BAR_HEIGHT - HEADER_BORDER_PX;

pub const CONTROL_BUTTON_WIDTH: f32 = 46.0;

pub const LINUX_LEADING_BAR_HEIGHT: f32 = 36.0;

// Native macOS traffic-light strip height in OS points (9pt + 14pt + 9pt on macOS 27 Tahoe).
#[cfg(any(target_os = "macos", test))]
const MACOS_TRAFFIC_LIGHT_BAR_OS_PX: f32 = 32.0;

pub const INTEGRATED_CHROME: bool = cfg!(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos"
));

#[cfg(any(target_os = "macos", test))]
fn macos_bar_height_for_zoom(zoom: f32) -> f32 {
    MACOS_TRAFFIC_LIGHT_BAR_OS_PX / zoom.max(0.25)
}

pub fn leading_controls_bar_height(window: &Window, cx: &App) -> Option<f32> {
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        (!window.is_fullscreen()).then(|| macos_bar_height_for_zoom(window.zoom()))
    }
    #[cfg(target_os = "linux")]
    {
        (!resolved_buttons(window, cx).0.is_empty()).then_some(LINUX_LEADING_BAR_HEIGHT)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = (window, cx);
        None
    }
}

pub fn leading_controls_top_strip(window: &Window, cx: &App) -> Option<AnyElement> {
    leading_controls_bar_height(window, cx)
        .map(|h| with_window_drag(div().w_full().h(px(h)).flex_shrink_0()).into_any_element())
}

pub fn leading_close_buttons(cx: &App) -> bool {
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        true
    }
    #[cfg(target_os = "linux")]
    {
        cx.button_layout()
            .unwrap_or_else(WindowButtonLayout::linux_default)
            .left
            .iter()
            .flatten()
            .any(|b| matches!(b, WindowButton::Close))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = cx;
        false
    }
}

pub fn closable_header(cx: &App, title: impl IntoElement, close_btn: impl IntoElement) -> Div {
    if leading_close_buttons(cx) {
        div()
            .flex()
            .items_center()
            .gap_2p5()
            .child(div().flex_shrink_0().child(close_btn))
            .child(div().flex_1().min_w_0().child(title))
    } else {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(div().flex_1().min_w_0().child(title))
            .child(div().flex_shrink_0().child(close_btn))
    }
}

pub fn titlebar_options() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("KeePassZ".into()),
        appears_transparent: INTEGRATED_CHROME,
        // None keeps AppKit's native corner-concentric traffic lights on macOS.
        traffic_light_position: None,
    }
}

// Prevents AppKit from intercepting/delaying clicks on macOS header controls.
pub fn app_owns_titlebar_drag() -> bool {
    cfg!(target_os = "macos")
}

pub fn window_decorations() -> Option<WindowDecorations> {
    #[cfg(target_os = "linux")]
    {
        // Request CSD so KDE/XWayland match GNOME instead of stacking a system titlebar.
        Some(WindowDecorations::Client)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn uses_inline_controls(window: &Window) -> bool {
    #[cfg(target_os = "windows")]
    {
        let _ = window;
        true
    }
    #[cfg(target_os = "linux")]
    {
        matches!(window.window_decorations(), Decorations::Client { .. })
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        let _ = window;
        false
    }
}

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

fn controls_reserve_width(count: usize) -> f32 {
    if count == 0 {
        return 0.0;
    }
    CONTROL_BUTTON_WIDTH * count as f32
}

// Apply only to non-interactive spacers/titles: gpui-kit buttons do not stop mouse-down propagation.
pub fn with_window_drag<E: InteractiveElement>(el: E) -> E {
    #[cfg(target_os = "windows")]
    {
        el.window_control_area(WindowControlArea::Drag)
    }
    #[cfg(target_os = "linux")]
    {
        // Defer start_window_move until pointer movement so compositor grabs don't swallow double-clicks.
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
    #[cfg(target_os = "macos")]
    {
        let should_move = Rc::new(Cell::new(false));
        let should_move_down = should_move.clone();
        let should_move_up = should_move.clone();
        let should_move_move = should_move;

        el.on_mouse_down(MouseButton::Left, move |ev, window, cx| {
            if window.default_prevented() {
                should_move_down.set(false);
                return;
            }
            if ev.click_count >= 2 {
                should_move_down.set(false);
                window.titlebar_double_click();
                cx.stop_propagation();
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
            if should_move_move.replace(false) {
                cx.stop_active_drag(window);
                window.start_window_move();
            }
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    {
        el
    }
}

pub fn has_trailing_controls(window: &Window, cx: &App) -> bool {
    !resolved_buttons(window, cx).1.is_empty()
}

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

    let p = crate::palette::palette(is_dark);
    let neutral_hover_bg = p.chrome_hover;
    let neutral_active_bg = p.chrome_active;
    let close_hover_bg = p.chrome_close_hover;
    let close_active_bg = p.chrome_close_active;
    let close_hover_fg = p.white;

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

    if !left_buttons.is_empty() {
        let strip = div()
            .id("win-caption-controls-left")
            .absolute()
            .top_0()
            .left_0()
            .h(px(LINUX_LEADING_BAR_HEIGHT))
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
            .h(px(TRAILING_STRIP_HEIGHT))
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

    #[test]
    fn macos_traffic_light_bar_height_stays_constant_in_os_points() {
        assert!((macos_bar_height_for_zoom(1.0) - MACOS_TRAFFIC_LIGHT_BAR_OS_PX).abs() < 0.01);
        for zoom in [0.75_f32, 1.0, 1.25, 1.5, 2.0] {
            let h = macos_bar_height_for_zoom(zoom);
            assert!((h * zoom - MACOS_TRAFFIC_LIGHT_BAR_OS_PX).abs() < 0.01);
        }
        assert!(titlebar_options().traffic_light_position.is_none());
    }
}
