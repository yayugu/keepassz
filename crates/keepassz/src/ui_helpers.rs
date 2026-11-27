use gpui_kit::base::StyledExt as _;
use gpui_kit::component::button::Button;
use gpui_kit::{
    Hsla, IntoElement, ParentElement as _, SharedString, Styled as _, div, hsla,
    prelude::FluentBuilder as _, px,
};
use keepassz_core::PasswordStrength;

/// Optical vertical alignment compensation for Windows system UI fonts (`Yu Gothic UI` / `Segoe UI`).
///
/// Both fonts have asymmetric line metrics (`ascent = 1.079em`, `descent = 0.251em`, Latin cap
/// height `≈ 0.70em`), so GPUI's `paint_line` places glyph visual centers ~1–1.5px below the
/// geometric vertical center of their line box. On Linux/macOS this offset is `0.0`.
pub const WIN_TEXT_OPTICAL_OFFSET_PX: f32 = if cfg!(target_os = "windows") {
    1.25
} else {
    0.0
};

/// Extension on `gpui_kit::component::button::Button` that applies Windows optical vertical
/// centering to the text label while leaving icons untouched and staying a zero-cost passthrough
/// on non-Windows platforms.
pub trait ButtonLabelExt {
    fn ui_label(self, label: impl Into<SharedString>) -> Self;
}

impl ButtonLabelExt for Button {
    fn ui_label(self, label: impl Into<SharedString>) -> Self {
        #[cfg(target_os = "windows")]
        {
            let label: SharedString = label.into();
            self.accessibility_label(label.clone()).child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .relative()
                    .top(px(-WIN_TEXT_OPTICAL_OFFSET_PX))
                    .child(label),
            )
        }
        #[cfg(not(target_os = "windows"))]
        {
            self.label(label)
        }
    }
}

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
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .rounded_full()
                .bg(dot)
                .when(WIN_TEXT_OPTICAL_OFFSET_PX > 0.0, |el| {
                    el.relative().top(px(WIN_TEXT_OPTICAL_OFFSET_PX))
                }),
        )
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
        .child(
            div()
                .when(WIN_TEXT_OPTICAL_OFFSET_PX > 0.0, |el| {
                    el.relative().top(px(-WIN_TEXT_OPTICAL_OFFSET_PX))
                })
                .child(SharedString::from(strength.label())),
        )
}

/// Deterministic monogram avatar badge (similar to 1Password's clean entry icons).
pub fn avatar_badge(title: &str, size_px: f32) -> impl IntoElement {
    avatar_badge_styled(title, size_px, false)
}

/// High-contrast avatar badge variant for active/selected blue list rows.
pub fn avatar_badge_selected(title: &str, size_px: f32) -> impl IntoElement {
    avatar_badge_styled(title, size_px, true)
}

fn avatar_badge_styled(title: &str, size_px: f32, selected: bool) -> impl IntoElement {
    let initials = extract_initials(title);
    let (bg, fg) = if selected {
        (hsla(0.0, 0.0, 1.0, 0.22), hsla(0.0, 0.0, 1.0, 1.0))
    } else {
        palette_for_title(title)
    };
    let radius = (size_px * 0.24).clamp(6.0, 12.0);
    let font_px = (size_px * 0.40).clamp(11.0, 20.0);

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
        .child(
            div()
                .when(WIN_TEXT_OPTICAL_OFFSET_PX > 0.0, |el| {
                    el.relative().top(px(-WIN_TEXT_OPTICAL_OFFSET_PX))
                })
                .child(SharedString::from(initials)),
        )
}

fn extract_initials(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return "?".to_string();
    }
    let mut chars = trimmed.chars();
    let first = chars.next().unwrap();
    let second = trimmed
        .split_whitespace()
        .nth(1)
        .and_then(|w| w.chars().next())
        .or_else(|| chars.next());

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

fn palette_for_title(title: &str) -> (Hsla, Hsla) {
    let hash: usize = title
        .bytes()
        .fold(5381usize, |acc, b| acc.wrapping_mul(33).wrapping_add(b as usize));
    let palettes: [(Hsla, Hsla); 7] = [
        (hsla(0.58, 0.70, 0.52, 0.18), hsla(0.58, 0.72, 0.42, 1.0)), // Blue
        (hsla(0.41, 0.62, 0.45, 0.18), hsla(0.41, 0.66, 0.34, 1.0)), // Emerald
        (hsla(0.76, 0.58, 0.56, 0.18), hsla(0.76, 0.58, 0.44, 1.0)), // Violet
        (hsla(0.07, 0.78, 0.52, 0.18), hsla(0.07, 0.76, 0.42, 1.0)), // Amber
        (hsla(0.95, 0.68, 0.54, 0.18), hsla(0.95, 0.68, 0.44, 1.0)), // Rose
        (hsla(0.51, 0.68, 0.46, 0.18), hsla(0.51, 0.70, 0.36, 1.0)), // Cyan
        (hsla(0.65, 0.62, 0.56, 0.18), hsla(0.65, 0.62, 0.44, 1.0)), // Indigo
    ];
    palettes[hash % palettes.len()]
}
