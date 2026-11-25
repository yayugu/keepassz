use gpui_kit::component::theme::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::{App, Hsla, Window, hsla, rgb};

/// Apply KeePassZ's refined Light or Dark palette (inspired by 1Password & Enpass:
/// warm charcoal surfaces + crisp blue accent in Dark mode, clean crisp canvas in Light mode).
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

        // Calm modern blue accent
        let primary: Hsla = rgb(0x2563eb).into();
        let primary_hover: Hsla = rgb(0x3b82f6).into();
        let primary_active: Hsla = rgb(0x1d4ed8).into();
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
        colors.list_active = hsla(0.60, 0.84, 0.56, 0.18);
        colors.list_active_border = primary_hover;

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

        colors.ring = primary_hover;
        colors.caret = primary_hover;
        colors.selection = hsla(0.60, 0.84, 0.56, 0.28);
        colors.link = rgb(0x60a5fa).into();
        colors.link_hover = rgb(0x93c5fd).into();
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

        let primary: Hsla = rgb(0x2563eb).into();
        let primary_hover: Hsla = rgb(0x1d4ed8).into();
        let primary_active: Hsla = rgb(0x1e40af).into();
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
        colors.list_active = hsla(0.61, 0.83, 0.53, 0.11);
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

    // Re-derive ThemeTokens from updated ThemeColor so gpui-component widgets
    // (especially Button::primary / Button::outline / surface tokens) use our exact palette.
    let theme = Theme::global_mut(cx);
    theme.tokens = ThemeTokens::from(&theme.colors);
}
