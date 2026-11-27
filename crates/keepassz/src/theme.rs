use std::borrow::Cow;
use std::sync::OnceLock;

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::{App, Font, FontFallbacks, Hsla, Window, hsla, rgb};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocaleRegion {
    Japanese,
    SimplifiedChinese,
    TraditionalChineseTw,
    TraditionalChineseHk,
    Korean,
    Other,
}

fn parse_locale_region(raw: &str) -> LocaleRegion {
    // Strip encoding/modifier suffixes such as `.UTF-8` or `@euro` and normalize `-` / `_`.
    let base = raw
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    if base.starts_with("ja") {
        LocaleRegion::Japanese
    } else if base.starts_with("ko") {
        LocaleRegion::Korean
    } else if base.starts_with("zh") {
        if base.contains("-hk") || base.contains("-mo") {
            LocaleRegion::TraditionalChineseHk
        } else if base.contains("-tw") || base.contains("-hant") {
            LocaleRegion::TraditionalChineseTw
        } else if base.contains("-cn") || base.contains("-sg") || base.contains("-hans") {
            LocaleRegion::SimplifiedChinese
        } else {
            LocaleRegion::SimplifiedChinese
        }
    } else {
        LocaleRegion::Other
    }
}

fn detect_locale_region() -> LocaleRegion {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;
        use windows::Win32::System::SystemServices::LOCALE_NAME_MAX_LENGTH;

        let mut buf = [0u16; LOCALE_NAME_MAX_LENGTH as usize];
        let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
        if len > 1 {
            let tag = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
            return parse_locale_region(&tag);
        }
        LocaleRegion::Other
    }
    #[cfg(not(target_os = "windows"))]
    {
        for key in ["LC_ALL", "LC_CTYPE", "LANG"] {
            if let Ok(val) = std::env::var(key)
                && !val.trim().is_empty()
                && !matches!(val.as_str(), "C" | "POSIX")
            {
                return parse_locale_region(&val);
            }
        }
        LocaleRegion::Other
    }
}

/// Ordered sans-serif fallback list for glyphs not covered by bundled `Inter` (chiefly CJK).
///
/// Explicit fallbacks serve two critical purposes:
/// - **Linux (`cosmic-text`)**: When a named embedded font (`Inter`) has no `font_fallbacks`,
///   `cosmic-text` falls back by scanning the raw `fontdb` in database order, mixing arbitrary
///   Serif/Mincho and Sans fonts across kana and kanji. Naming an explicit sans-serif cascade
///   guarantees a single cohesive sans-serif CJK face (missing names are silently skipped).
/// - **Windows (`DirectWrite`)**: Prefers `Noto Sans JP` / locale-appropriate Noto CJK when
///   installed, then cleanly falls back to native UI fonts (`Yu Gothic UI`, `Microsoft YaHei UI`,
///   `Malgun Gothic`, etc.) and DirectWrite's system fallback for all other scripts.
/// - **Multi-locale (Han Unification)**: Orders JP / SC / TC / HK / KR CJK fonts according to the
///   user's OS locale so unified Han ideographs use the expected regional glyph forms.
fn build_ui_font_fallbacks(region: LocaleRegion) -> Vec<String> {
    #[cfg(target_os = "macos")]
    let (jp, sc, tw, hk, kr, generic): (&[&str], &[&str], &[&str], &[&str], &[&str], &[&str]) = (
        &["Hiragino Sans", "Noto Sans JP", "Noto Sans CJK JP"],
        &["PingFang SC", "Noto Sans SC", "Noto Sans CJK SC"],
        &["PingFang TC", "Noto Sans TC", "Noto Sans CJK TC"],
        &["PingFang HK", "PingFang TC", "Noto Sans HK", "Noto Sans CJK HK"],
        &["Apple SD Gothic Neo", "Noto Sans KR", "Noto Sans CJK KR"],
        &[".AppleSystemUIFont"],
    );

    #[cfg(target_os = "windows")]
    let (jp, sc, tw, hk, kr, generic): (&[&str], &[&str], &[&str], &[&str], &[&str], &[&str]) = (
        &["Noto Sans JP", "Noto Sans CJK JP", "Yu Gothic UI", "Meiryo UI", "BIZ UDPGothic"],
        &["Noto Sans SC", "Noto Sans CJK SC", "Microsoft YaHei UI", "Microsoft YaHei"],
        &["Noto Sans TC", "Noto Sans CJK TC", "Microsoft JhengHei UI", "Microsoft JhengHei"],
        &["Noto Sans HK", "Noto Sans CJK HK", "Noto Sans TC", "Microsoft JhengHei UI"],
        &["Noto Sans KR", "Noto Sans CJK KR", "Malgun Gothic"],
        &["Segoe UI"],
    );

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let (jp, sc, tw, hk, kr, generic): (&[&str], &[&str], &[&str], &[&str], &[&str], &[&str]) = (
        &[
            "Noto Sans CJK JP",
            "Noto Sans JP",
            "Source Han Sans JP",
            "IBM Plex Sans JP",
            "BIZ UDPGothic",
            "IPAexGothic",
            "IPAPGothic",
            "IPAGothic",
            "VL PGothic",
            "VL Gothic",
            "TakaoPGothic",
            "TakaoGothic",
        ],
        &[
            "Noto Sans CJK SC",
            "Noto Sans SC",
            "Source Han Sans CN",
            "WenQuanYi Micro Hei",
        ],
        &["Noto Sans CJK TC", "Noto Sans TC", "Source Han Sans TW"],
        &[
            "Noto Sans CJK HK",
            "Noto Sans HK",
            "Noto Sans CJK TC",
            "Noto Sans TC",
        ],
        &[
            "Noto Sans CJK KR",
            "Noto Sans KR",
            "Source Han Sans K",
            "NanumGothic",
        ],
        &["Noto Sans", "DejaVu Sans", ".SystemUIFont"],
    );

    let ordered_groups: [&[&str]; 6] = match region {
        LocaleRegion::Japanese => [jp, sc, tw, kr, hk, generic],
        LocaleRegion::SimplifiedChinese => [sc, tw, jp, kr, hk, generic],
        LocaleRegion::TraditionalChineseTw => [tw, hk, sc, jp, kr, generic],
        LocaleRegion::TraditionalChineseHk => [hk, tw, sc, jp, kr, generic],
        LocaleRegion::Korean => [kr, jp, sc, tw, hk, generic],
        LocaleRegion::Other => [jp, sc, tw, kr, hk, generic],
    };

    let mut out = Vec::new();
    for group in ordered_groups {
        for &name in group {
            if !out.iter().any(|existing: &String| existing == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// Global UI font (`Inter`) paired with locale-aware cross-platform sans-serif fallbacks.
pub fn ui_font() -> Font {
    static FALLBACKS: OnceLock<FontFallbacks> = OnceLock::new();
    let fallbacks = FALLBACKS
        .get_or_init(|| FontFallbacks::from_fonts(build_ui_font_fallbacks(detect_locale_region())))
        .clone();
    Font {
        family: UI_FONT_FAMILY.into(),
        fallbacks: Some(fallbacks),
        ..Default::default()
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_locale_regions() {
        assert_eq!(parse_locale_region("ja_JP.UTF-8"), LocaleRegion::Japanese);
        assert_eq!(parse_locale_region("ja-JP"), LocaleRegion::Japanese);
        assert_eq!(parse_locale_region("zh_CN.UTF-8"), LocaleRegion::SimplifiedChinese);
        assert_eq!(parse_locale_region("zh-Hans-CN"), LocaleRegion::SimplifiedChinese);
        assert_eq!(parse_locale_region("zh_TW.UTF-8"), LocaleRegion::TraditionalChineseTw);
        assert_eq!(parse_locale_region("zh-Hant"), LocaleRegion::TraditionalChineseTw);
        assert_eq!(parse_locale_region("zh_HK.UTF-8"), LocaleRegion::TraditionalChineseHk);
        assert_eq!(parse_locale_region("ko_KR.UTF-8"), LocaleRegion::Korean);
        assert_eq!(parse_locale_region("en_US.UTF-8"), LocaleRegion::Other);
    }

    #[test]
    fn fallback_list_prioritizes_locale_and_deduplicates() {
        let ja = build_ui_font_fallbacks(LocaleRegion::Japanese);
        let sc = build_ui_font_fallbacks(LocaleRegion::SimplifiedChinese);
        let kr = build_ui_font_fallbacks(LocaleRegion::Korean);

        assert!(ja[0].contains("JP") || ja[0].contains("Hiragino"));
        assert!(sc[0].contains("SC") || sc[0].contains("PingFang"));
        assert!(kr[0].contains("KR") || kr[0].contains("Gothic"));

        let mut deduped = ja.clone();
        deduped.sort();
        deduped.dedup();
        assert_eq!(ja.len(), deduped.len());
    }
}
