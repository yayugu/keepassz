use std::borrow::Cow;
use std::sync::{Arc, OnceLock, RwLock};

use gpui_kit::component::theme::{Theme, ThemeMode, ThemeTokens};
use gpui_kit::{
    App, Font, FontFallbacks, FontFeatures, FontWeight, Hsla, Window, WindowAppearance, hsla, rgb,
};
use keepassz_core::ThemePreference;

/// Bundled cross-platform UI font family (`Inter`, static Regular 400 / Medium 500 / SemiBold 600).
pub const UI_FONT_FAMILY: &str = "Inter";

/// Bundled cross-platform monospace font family (`Cascadia Mono`, static SemiLight 350).
/// SemiLight (350) sits cleanly between Light (300, too thin) and Regular (400, too heavy)
/// so protected/monospace values feel visually matched next to `Inter` Regular (400).
pub const MONO_FONT_FAMILY: &str = "Cascadia Mono";

/// Explicit font weight matching the bundled `CascadiaMono-SemiLight.ttf` (`usWeightClass = 350`).
pub const MONO_FONT_WEIGHT: FontWeight = FontWeight(350.0);

/// Register bundled static UI and monospace fonts into GPUI's text system so rendering,
/// weights, and vertical alignment are consistent across Linux, Windows, and macOS.
pub fn register_bundled_fonts(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
            Cow::Borrowed(include_bytes!("../assets/fonts/CascadiaMono-SemiLight.ttf")),
        ])
        .expect("failed to load bundled fonts");
}

/// Inter OpenType disambiguation features (`ss02`: tailed `l`, serifed `I`, slashed `0`, open digits)
/// for values where visually similar characters must stay distinct without switching to monospace.
pub fn disambiguated_font_features() -> FontFeatures {
    static FEATURES: OnceLock<FontFeatures> = OnceLock::new();
    FEATURES
        .get_or_init(|| FontFeatures(Arc::new(vec![("ss02".into(), 1)])))
        .clone()
}

/// Inter OpenType tabular numerals + disambiguation (`tnum`, `zero`, `ss02`) for numeric codes
/// such as TOTP codes, card numbers, and timestamps so digits align steadily without jitter.
pub fn tabular_font_features() -> FontFeatures {
    static FEATURES: OnceLock<FontFeatures> = OnceLock::new();
    FEATURES
        .get_or_init(|| {
            FontFeatures(Arc::new(vec![
                ("tnum".into(), 1),
                ("zero".into(), 1),
                ("ss02".into(), 1),
            ]))
        })
        .clone()
}

/// Calm teal-tinted label color for right-pane field headings, echoing 1Password's subtle
/// accent-colored labels while staying harmonized with KeePassZ's `#34B5A2` brand palette.
pub fn detail_label_color(dark: bool) -> Hsla {
    if dark {
        rgb(0x5ec2b3).into()
    } else {
        rgb(0x1f7a6e).into()
    }
}

/// Brand-harmonized filled-star color for Favorite icons across item list rows and the detail
/// header: calm teal on standard surfaces and translucent white on the teal selection pill.
pub fn favorite_star_color(dark: bool, on_primary: bool) -> Hsla {
    if on_primary {
        hsla(0.0, 0.0, 1.0, 0.80)
    } else if dark {
        rgb(0x5ec2b3).into()
    } else {
        rgb(0x188f7e).into()
    }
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

/// Minimal locale-aware sans-serif fallbacks for glyphs not covered by bundled `Inter`.
///
/// Each platform delegates native UI fonts and all non-CJK scripts to its OS text engine:
/// - **Windows (`DirectWrite`)**: `gpui-pre-windows` always appends `GetSystemFontFallback()`,
///   which already handles `Yu Gothic UI`, `Microsoft YaHei UI`, `Malgun Gothic`, and all other
///   scripts. We only prepend the single locale-matched Google Fonts Noto family so `Noto Sans JP`
///   (etc.) is preferred when installed.
/// - **Linux (`cosmic-text`)**: `cosmic-text` (patched via `[patch.crates-io]`) already handles
///   subtag-aware Han unification (`Noto Sans CJK *`), non-CJK scripts, and weight-tolerant
///   fallback matching. We still include the locale-matched `Noto Sans CJK *` / `Noto Sans *`
///   pair so setups that install Google Fonts' `"Noto Sans JP"` (e.g. Arch `ttf-noto-sans-jp`)
///   instead of `"Noto Sans CJK JP"` are also matched cleanly.
/// - **macOS (`CoreText`)**: CoreText's native locale-aware cascade (`Hiragino Sans`, `PingFang`,
///   `Apple SD Gothic Neo`, etc.) already runs automatically, so no overrides are needed.
fn build_ui_font_fallbacks(region: LocaleRegion) -> Vec<String> {
    #[cfg(target_os = "macos")]
    {
        let _ = region;
        Vec::new()
    }

    #[cfg(target_os = "windows")]
    {
        let names: &[&str] = match region {
            LocaleRegion::Japanese => &["Noto Sans JP"],
            LocaleRegion::SimplifiedChinese => &["Noto Sans SC"],
            LocaleRegion::TraditionalChineseTw => &["Noto Sans TC"],
            LocaleRegion::TraditionalChineseHk => &["Noto Sans HK"],
            LocaleRegion::Korean => &["Noto Sans KR"],
            LocaleRegion::Other => &[],
        };
        names.iter().map(|s| (*s).to_string()).collect()
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let names: &[&str] = match region {
            LocaleRegion::Japanese => &["Noto Sans CJK JP", "Noto Sans JP"],
            LocaleRegion::SimplifiedChinese => &["Noto Sans CJK SC", "Noto Sans SC"],
            LocaleRegion::TraditionalChineseTw => &["Noto Sans CJK TC", "Noto Sans TC"],
            LocaleRegion::TraditionalChineseHk => &["Noto Sans CJK HK", "Noto Sans HK"],
            LocaleRegion::Korean => &["Noto Sans CJK KR", "Noto Sans KR"],
            LocaleRegion::Other => &[],
        };
        names.iter().map(|s| (*s).to_string()).collect()
    }
}

static UI_LOCALE_OVERRIDE: RwLock<Option<LocaleRegion>> = RwLock::new(None);

/// Sync CJK font fallback preference with the app's active UI language.
///
/// When the user explicitly selects a CJK UI language (e.g. Japanese on an English OS), prefer
/// that language's glyph variant. When set to `None` (System Default) or a non-CJK language
/// (e.g. English on a Japanese OS), keep the OS locale so CJK vault content retains native glyphs.
pub fn set_ui_locale_override(language: Option<&str>) {
    let region = language
        .map(parse_locale_region)
        .filter(|r| *r != LocaleRegion::Other);
    if let Ok(mut guard) = UI_LOCALE_OVERRIDE.write() {
        *guard = region;
    }
}

fn effective_locale_region() -> LocaleRegion {
    if let Ok(guard) = UI_LOCALE_OVERRIDE.read()
        && let Some(region) = *guard
    {
        return region;
    }
    static OS_REGION: OnceLock<LocaleRegion> = OnceLock::new();
    *OS_REGION.get_or_init(detect_locale_region)
}

fn fallbacks_for_region(region: LocaleRegion) -> Option<FontFallbacks> {
    static CACHE: OnceLock<[Option<FontFallbacks>; 6]> = OnceLock::new();
    let table = CACHE.get_or_init(|| {
        [
            LocaleRegion::Japanese,
            LocaleRegion::SimplifiedChinese,
            LocaleRegion::TraditionalChineseTw,
            LocaleRegion::TraditionalChineseHk,
            LocaleRegion::Korean,
            LocaleRegion::Other,
        ]
        .map(|r| {
            let names = build_ui_font_fallbacks(r);
            (!names.is_empty()).then(|| FontFallbacks::from_fonts(names))
        })
    });
    let idx = match region {
        LocaleRegion::Japanese => 0,
        LocaleRegion::SimplifiedChinese => 1,
        LocaleRegion::TraditionalChineseTw => 2,
        LocaleRegion::TraditionalChineseHk => 3,
        LocaleRegion::Korean => 4,
        LocaleRegion::Other => 5,
    };
    table[idx].clone()
}

/// Global UI font (`Inter`) paired with minimal locale-aware fallbacks.
pub fn ui_font() -> Font {
    Font {
        family: UI_FONT_FAMILY.into(),
        fallbacks: fallbacks_for_region(effective_locale_region()),
        ..Default::default()
    }
}

/// Whether a GPUI [`WindowAppearance`] represents a dark OS appearance.
pub fn appearance_is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Resolve whether the active UI palette should be dark for `pref` given the OS `appearance`.
pub fn resolve_theme_dark(pref: ThemePreference, appearance: WindowAppearance) -> bool {
    match pref {
        ThemePreference::System => appearance_is_dark(appearance),
        ThemePreference::Light => false,
        ThemePreference::Dark => true,
    }
}

/// Apply KeePassZ's refined Light or Dark palette for `pref`, syncing native OS window appearance
/// (e.g. macOS `NSApplication.appearance` so traffic lights, window borders, and native dialogs
/// match the active theme—or follow the OS automatically when `pref == ThemePreference::System`).
pub fn apply_keepassz_theme(pref: ThemePreference, window: Option<&mut Window>, cx: &mut App) {
    // Sync native window appearance first so `cx.window_appearance()` immediately reflects the
    // OS setting when `pref == ThemePreference::System` clears a prior Light/Dark override.
    let appearance_override = match pref {
        ThemePreference::System => None,
        ThemePreference::Light => Some(WindowAppearance::Light),
        ThemePreference::Dark => Some(WindowAppearance::Dark),
    };
    cx.set_window_appearance(appearance_override);

    let os_appearance = if cfg!(target_os = "macos") {
        // On macOS `cx.window_appearance()` reads `NSApp.effectiveAppearance`, which reflects
        // `set_window_appearance(None)` synchronously before the window finishes its next pass.
        cx.window_appearance()
    } else {
        // On Linux/Windows prefer `window.appearance()` when a window exists (more reliable under
        // XDG desktop portals than the pre-window fallback).
        window
            .as_ref()
            .map(|w| w.appearance())
            .unwrap_or_else(|| cx.window_appearance())
    };
    let dark = resolve_theme_dark(pref, os_appearance);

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
    #[cfg(target_os = "linux")]
    {
        // Native-feeling rounded window corners for Linux client-side decorations;
        // `gpui-kit`'s `WindowBorder` automatically flattens tiled/maximized edges to 0px.
        theme.window_radius = gpui_kit::px(10.0);
        theme.colors.window_border = if theme.is_dark() {
            hsla(0.0, 0.0, 1.0, 0.14)
        } else {
            hsla(0.0, 0.0, 0.0, 0.14)
        };
    }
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
        assert_eq!(
            parse_locale_region("zh_CN.UTF-8"),
            LocaleRegion::SimplifiedChinese
        );
        assert_eq!(
            parse_locale_region("zh-Hans-CN"),
            LocaleRegion::SimplifiedChinese
        );
        assert_eq!(
            parse_locale_region("zh_TW.UTF-8"),
            LocaleRegion::TraditionalChineseTw
        );
        assert_eq!(
            parse_locale_region("zh-Hant"),
            LocaleRegion::TraditionalChineseTw
        );
        assert_eq!(
            parse_locale_region("zh_HK.UTF-8"),
            LocaleRegion::TraditionalChineseHk
        );
        assert_eq!(parse_locale_region("ko_KR.UTF-8"), LocaleRegion::Korean);
        assert_eq!(parse_locale_region("en_US.UTF-8"), LocaleRegion::Other);
    }

    #[test]
    fn fallback_list_is_minimal_and_locale_scoped() {
        let ja = build_ui_font_fallbacks(LocaleRegion::Japanese);
        let sc = build_ui_font_fallbacks(LocaleRegion::SimplifiedChinese);
        let kr = build_ui_font_fallbacks(LocaleRegion::Korean);
        let other = build_ui_font_fallbacks(LocaleRegion::Other);

        assert!(other.is_empty());

        #[cfg(target_os = "macos")]
        {
            assert!(ja.is_empty());
            assert!(sc.is_empty());
            assert!(kr.is_empty());
        }
        #[cfg(target_os = "windows")]
        {
            assert_eq!(ja, ["Noto Sans JP"]);
            assert_eq!(sc, ["Noto Sans SC"]);
            assert_eq!(kr, ["Noto Sans KR"]);
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            assert_eq!(ja, ["Noto Sans CJK JP", "Noto Sans JP"]);
            assert_eq!(sc, ["Noto Sans CJK SC", "Noto Sans SC"]);
            assert_eq!(kr, ["Noto Sans CJK KR", "Noto Sans KR"]);
        }
    }
}
