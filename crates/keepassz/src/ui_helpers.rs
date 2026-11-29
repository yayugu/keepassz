use gpui_kit::base::StyledExt as _;
use gpui_kit::{Hsla, IntoElement, ParentElement as _, SharedString, Styled as _, div, hsla, px};
use keepassz_core::PasswordStrength;

/// Subtle, low-noise password strength indicator for detail views (tiny colored dot + muted label).
/// Keeps primary values prominent and avoids loud badges overlapping row controls.
pub fn strength_indicator(strength: PasswordStrength, muted_fg: Hsla) -> impl IntoElement {
    let dot = match strength {
        PasswordStrength::Empty => hsla(0.0, 0.0, 0.55, 0.7),
        PasswordStrength::Weak => hsla(0.0, 0.78, 0.55, 1.0),
        PasswordStrength::Fair => hsla(0.08, 0.85, 0.52, 1.0),
        PasswordStrength::Good => hsla(0.14, 0.80, 0.48, 1.0),
        PasswordStrength::Strong => hsla(0.39, 0.65, 0.46, 1.0),
        PasswordStrength::Fantastic => hsla(0.42, 0.72, 0.46, 1.0),
    };

    div()
        .flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(dot))
        .child(
            div()
                .text_xs()
                .text_color(muted_fg)
                .child(SharedString::from(strength.label())),
        )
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
        .child(SharedString::from(strength.label()))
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
    let radius = (size_px * 0.24).clamp(6.0, 12.0);
    let single_wide = initials.chars().count() == 1
        && initials.chars().next().is_some_and(is_wide_script);
    let font_px = if single_wide {
        (size_px * 0.44).clamp(12.0, 22.0)
    } else {
        (size_px * 0.40).clamp(11.0, 20.0)
    };

    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(radius))
        .bg(bg)
        .text_color(fg)
        .text_size(px(font_px))
        .font_semibold()
        .child(SharedString::from(initials))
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
        .map(|w| w.chars().filter(|c| c.is_alphanumeric()).collect::<String>())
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
    let hash: usize = title
        .bytes()
        .fold(5381usize, |acc, b| acc.wrapping_mul(33).wrapping_add(b as usize));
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
    use super::extract_initials;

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
}
