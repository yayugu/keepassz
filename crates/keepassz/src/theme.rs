use std::borrow::Cow;

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::{App, Hsla, Window, hsla, rgb};

/// Bundled cross-platform UI font family (`Inter`, static Regular 400 / Medium 500 / SemiBold 600).
pub const UI_FONT_FAMILY: &str = "Inter";

/// Bundled cross-platform monospace font family (`Cascadia Mono`, static Regular 400).
pub const MONO_FONT_FAMILY: &str = "Cascadia Mono";

/// Register bundled static UI and monospace fonts into GPUI's text system so rendering,
/// weights, and vertical alignment are consistent across Linux, Windows, and macOS.
pub fn register_bundled_fonts(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/CascadiaMono-Regular.ttf")),
        ])
        .expect("failed to load bundled fonts");
}

/// Apply KeePassZ's refined Light or Dark palette:
/// warm charcoal surfaces in Dark mode, crisp light canvas in Light mode, paired with a
/// restrained teal accent harmonized with the KeePassZ app icon (`#34B5A2`).
pub fn apply_keepassz_theme(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, window, cx);

    let colors = &mut Theme::global_mut(cx).colors;

    if dark {
        // Warm neutral charcoal hierarchy (avoids harsh pure black / glaring white buttons)
        let bg: Hsla = rgb(0x1e1f22).into();
        let sidebar: Hsla = rgb(0x17181b).into();
        let card: Hsla = rgb(0x26282e).into();
        let card_hover: Hsla = rgb(0x2f3139).into();
        let input_bg: Hsla = rgb(0x2a2c33).into();
        let border: Hsla = rgb(0x343740).into();
        let sidebar_border: Hsla = rgb(0x2a2c34).into();
        let fg: Hsla = rgb(0xf0f2f5).into();
        let muted_fg: Hsla = rgb(0x9499a6).into();

        // Calm teal accent harmonized with the padlock icon (#34B5A2) with strong white contrast
        let primary: Hsla = rgb(0x229e8d).into();
        let primary_hover: Hsla = rgb(0x2ab3a0).into();
        let primary_active: Hsla = rgb(0x1c8476).into();
        let ring_teal: Hsla = rgb(0x34b5a2).into();
        let white: Hsla = rgb(0xffffff).into();

        colors.background = bg;
        colors.foreground = fg;
        colors.muted = card;
        colors.muted_foreground = muted_fg;

        colors.sidebar = sidebar;
        colors.sidebar_foreground = fg;
        colors.sidebar_border = sidebar_border;
        colors.sidebar_accent = rgb(0x2b2e37).into();
        colors.sidebar_accent_foreground = fg;
        colors.sidebar_primary = primary;
        colors.sidebar_primary_foreground = white;

        colors.secondary = card;
        colors.secondary_hover = card_hover;
        colors.secondary_active = rgb(0x353842).into();
        colors.secondary_foreground = fg;

        colors.accent = rgb(0x2e313b).into();
        colors.accent_foreground = fg;

        colors.border = border;
        colors.input = border;
        colors.popover = rgb(0x25272d).into();
        colors.popover_foreground = fg;
        colors.group_box = card;
        colors.group_box_foreground = fg;

        colors.list = bg;
        colors.list_even = bg;
        colors.list_hover = rgb(0x272930).into();
        colors.list_active = hsla(0.475, 0.65, 0.44, 0.20);
        colors.list_active_border = ring_teal;

        colors.primary = primary;
        colors.primary_hover = primary_hover;
        colors.primary_active = primary_active;
        colors.primary_foreground = white;

        colors.button_primary = primary;
        colors.button_primary_hover = primary_hover;
        colors.button_primary_active = primary_active;
        colors.button_primary_foreground = white;

        colors.button = input_bg;
        colors.button_hover = card_hover;
        colors.button_active = rgb(0x383b45).into();
        colors.button_foreground = fg;

        colors.button_secondary = card;
        colors.button_secondary_hover = card_hover;
        colors.button_secondary_active = rgb(0x353842).into();
        colors.button_secondary_foreground = fg;

        colors.ring = ring_teal;
        colors.caret = ring_teal;
        colors.selection = hsla(0.475, 0.65, 0.44, 0.28);
        colors.link = rgb(0x4fd1be).into();
        colors.link_hover = rgb(0x7be2d3).into();
        colors.scrollbar_thumb = hsla(0.0, 0.0, 0.65, 0.25);
        colors.scrollbar_thumb_hover = hsla(0.0, 0.0, 0.75, 0.42);
    } else {
        let bg: Hsla = rgb(0xffffff).into();
        let sidebar: Hsla = rgb(0xf4f5f7).into();
        let card: Hsla = rgb(0xf8f9fb).into();
        let card_hover: Hsla = rgb(0xedf0f5).into();
        let border: Hsla = rgb(0xe1e4ea).into();
        let fg: Hsla = rgb(0x111827).into();
        let muted_fg: Hsla = rgb(0x64748b).into();

        // Crisp deep teal for legible white button text on Light surfaces
        let primary: Hsla = rgb(0x188f7e).into();
        let primary_hover: Hsla = rgb(0x147a6c).into();
        let primary_active: Hsla = rgb(0x10665a).into();
        let white: Hsla = rgb(0xffffff).into();

        colors.background = bg;
        colors.foreground = fg;
        colors.muted = card;
        colors.muted_foreground = muted_fg;

        colors.sidebar = sidebar;
        colors.sidebar_foreground = fg;
        colors.sidebar_border = border;
        colors.sidebar_accent = rgb(0xe4e8f0).into();
        colors.sidebar_accent_foreground = fg;

        colors.secondary = card;
        colors.secondary_hover = card_hover;
        colors.secondary_foreground = fg;

        colors.border = border;
        colors.input = rgb(0xd5dae2).into();

        colors.list = bg;
        colors.list_hover = rgb(0xf3f5f9).into();
        colors.list_active = hsla(0.475, 0.72, 0.34, 0.11);
        colors.list_active_border = primary;

        colors.primary = primary;
        colors.primary_hover = primary_hover;
        colors.primary_active = primary_active;
        colors.primary_foreground = white;

        colors.button_primary = primary;
        colors.button_primary_hover = primary_hover;
        colors.button_primary_active = primary_active;
        colors.button_primary_foreground = white;

        colors.ring = primary;
        colors.caret = primary;
        colors.link = primary;
        colors.link_hover = primary_hover;
        colors.scrollbar_thumb = hsla(0.0, 0.0, 0.35, 0.28);
        colors.scrollbar_thumb_hover = hsla(0.0, 0.0, 0.25, 0.48);
    }

    // Apply bundled cross-platform fonts and re-derive ThemeTokens + gpui-base defaults
    // so every widget (buttons, inputs, tooltips, overlays) uses our exact palette & typography.
    let theme = Theme::global_mut(cx);
    theme.font_family = UI_FONT_FAMILY.into();
    theme.mono_font_family = MONO_FONT_FAMILY.into();
    theme.tokens = ThemeTokens::from(&theme.colors);
    Theme::sync_base(cx);
}
