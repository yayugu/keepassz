//! Integrated window chrome (custom Windows titlebar drag regions & native-feel caption controls).
//!
//! On Windows, KeePassZ sets `TitlebarOptions { appears_transparent: true, .. }` so GPUI hides
//! the OS titlebar while keeping native Windows 11 DWM rounded corners, shadow, resize borders,
//! Aero Snap, Snap Layouts (`HTMAXBUTTON`), double-click maximize (`HTCAPTION`), and system menu.
//!
//! Rather than stacking a separate titlebar strip above KeePassZ's existing 52px top bars, the
//! window controls sit cleanly flush at the top-right inside that 52px header band, and empty
//! regions of each screen's top bar act as native `WindowControlArea::Drag` handles.
//!
//! On non-Windows platforms all helpers compile down to zero-cost no-ops so Linux and macOS keep
//! their existing native window chrome untouched.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window, WindowControlArea, div,
    hsla, prelude::FluentBuilder as _, px, rgb,
};

/// Shared height of the top header bar across Workspace, Unlock/Setup, and Settings screens.
pub const TOP_BAR_HEIGHT: f32 = 52.0;

/// Standard Windows 11 Fluent caption button width (`46px` × 3 = `138px`).
pub const CONTROL_BUTTON_WIDTH: f32 = 46.0;

/// Total width reserved on the top-right for Minimize / Maximize / Close on Windows.
pub const CONTROLS_TOTAL_WIDTH: f32 = CONTROL_BUTTON_WIDTH * 3.0;

/// Whether KeePassZ renders an integrated frameless titlebar on the current target OS.
pub const INTEGRATED_CHROME: bool = cfg!(target_os = "windows");

/// `TitlebarOptions` passed to `gpui_kit::open_window`.
///
/// Always keeps `"KeePassZ"` as the OS window title (for taskbar / Alt-Tab / Task Manager)
/// while hiding the native top chrome on Windows.
pub fn titlebar_options() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("KeePassZ".into()),
        appears_transparent: INTEGRATED_CHROME,
        ..Default::default()
    }
}

/// Mark a non-interactive header element as a native window drag region on Windows.
///
/// IMPORTANT: Do NOT wrap interactive controls (`Button`, `Input`) inside a `Drag` region —
/// `gpui-component` buttons do not call `cx.stop_propagation()` on mouse-down, so Windows
/// `WM_NCLBUTTONDOWN(HTCAPTION)` would hijack clicks into a window drag. Apply this only to
/// spacers or non-interactive title containers.
pub fn with_window_drag<E: InteractiveElement>(el: E) -> E {
    if INTEGRATED_CHROME {
        el.window_control_area(WindowControlArea::Drag)
    } else {
        el
    }
}

/// Right-side reserve inside a 52px top bar so header actions never collide with the floating
/// Windows caption controls.
pub fn trailing_controls_reserve() -> impl IntoElement {
    div().when(INTEGRATED_CHROME, |el| {
        el.ml_3()
            .w(px(CONTROLS_TOTAL_WIDTH))
            .h_full()
            .flex_shrink_0()
    })
}

/// Floating top-right Windows caption controls (`Minimize`, `Maximize/Restore`, `Close`).
///
/// Rendered at the root (`KeePassZRoot`) above screens, modals, and reveal animations so window
/// controls stay accessible and optically aligned with every screen's 52px header bar.
pub fn render_window_controls(window: &Window, cx: &App) -> Option<AnyElement> {
    if !INTEGRATED_CHROME {
        return None;
    }

    let theme = cx.theme();
    let is_dark = theme.is_dark();
    let is_active = window.is_window_active();
    let is_maximized = window.is_maximized();
    let supported = window.window_controls();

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
            .w(px(CONTROL_BUTTON_WIDTH))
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
        .when(supported.minimize, |row| {
            row.child(make_button(
                "win-ctrl-min",
                IconName::WindowMinimize,
                WindowControlArea::Min,
                neutral_hover_bg,
                neutral_active_bg,
                fg_hover,
            ))
        })
        .when(supported.maximize, |row| {
            row.child(make_button(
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
            ))
        })
        .child(make_button(
            "win-ctrl-close",
            IconName::WindowClose,
            WindowControlArea::Close,
            close_hover_bg,
            close_active_bg,
            close_hover_fg,
        ));

    Some(strip.into_any_element())
}
