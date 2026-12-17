//! Centralized UI color palette defined in OKLCH.
//!
//! All application UI colors live here in one place so Light and Dark tokens can be read and
//! compared side-by-side. External service/brand icon hexes stay in `entry_icon.rs` /
//! `brand_icon.rs`.

use std::sync::OnceLock;

use gpui_kit::{Hsla, Rgba};

/// Convert an opaque OKLCH color (`l` in `0..=1`, `c >= 0`, `h` in degrees) to GPUI [`Hsla`].
pub fn oklch(l: f32, c: f32, h: f32) -> Hsla {
    oklcha(l, c, h, 1.0)
}

/// Convert an OKLCH color with alpha (`a` in `0..=1`) to GPUI [`Hsla`].
pub fn oklcha(l: f32, c: f32, h: f32, a: f32) -> Hsla {
    let h_rad = h.to_radians();
    let lab_a = c * h_rad.cos();
    let lab_b = c * h_rad.sin();

    // Oklab -> LMS' -> LMS -> linear sRGB (Björn Ottosson).
    let l_ = l + 0.39633778 * lab_a + 0.21580376 * lab_b;
    let m_ = l - 0.10556135 * lab_a - 0.06385417 * lab_b;
    let s_ = l - 0.08948418 * lab_a - 1.2914855 * lab_b;

    let lms_l = l_ * l_ * l_;
    let lms_m = m_ * m_ * m_;
    let lms_s = s_ * s_ * s_;

    let r_lin = 4.0767417 * lms_l - 3.3077116 * lms_m + 0.23096994 * lms_s;
    let g_lin = -1.268438 * lms_l + 2.6097574 * lms_m - 0.34131938 * lms_s;
    let b_lin = -0.0041960863 * lms_l - 0.7034186 * lms_m + 1.7076147 * lms_s;

    Rgba {
        r: linear_to_srgb(r_lin),
        g: linear_to_srgb(g_lin),
        b: linear_to_srgb(b_lin),
        a: a.clamp(0.0, 1.0),
    }
    .into()
}

fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Complete UI color palette for a theme mode (Light or Dark).
pub struct Palette {
    // ── Primitives ───────────────────────────────────────────────────────────
    pub transparent: Hsla,
    pub white: Hsla,
    pub on_primary_muted: Hsla,
    pub window_border: Hsla,

    // ── Surfaces & Borders ───────────────────────────────────────────────────
    pub bg: Hsla,
    pub sidebar: Hsla,
    pub card: Hsla,
    pub card_hover: Hsla,
    pub popover: Hsla,
    pub input_bg: Hsla,
    pub list_hover: Hsla,
    pub sidebar_accent: Hsla,
    pub secondary_active: Hsla,
    pub button_active: Hsla,
    pub border: Hsla,
    pub sidebar_border: Hsla,
    pub input_border: Hsla,
    pub seg_track: Hsla,
    pub seg_active: Hsla,
    pub seg_hover: Hsla,
    pub tag_chip: Hsla,
    pub tag_chip_hover: Hsla,
    pub tag_chip_active: Hsla,
    pub editor_tag_chip: Hsla,
    pub editor_tag_chip_hover: Hsla,

    // ── Text & Scrollbar ─────────────────────────────────────────────────────
    pub fg: Hsla,
    pub muted_fg: Hsla,
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,

    // ── Brand Teal ───────────────────────────────────────────────────────────
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub primary_active: Hsla,
    pub ring: Hsla,
    pub link: Hsla,
    pub link_hover: Hsla,
    pub detail_label: Hsla,
    pub favorite_star: Hsla,
    /// Shared teal base for translucent tints (apply `.opacity(...)` at call sites).
    pub teal_tint: Hsla,
    pub list_active: Hsla,
    pub selection: Hsla,
    pub detail_divider: Hsla,
    pub teal_fg_bright: Hsla,
    pub teal_fg_check: Hsla,
    pub search_banner_fg: Hsla,

    // ── Controls, Overlays & Window Chrome ───────────────────────────────────
    pub strength_track: Hsla,
    pub slider_track: Hsla,
    pub slider_thumb_border: Hsla,
    pub slider_halo: Hsla,
    pub chrome_hover: Hsla,
    pub chrome_active: Hsla,
    pub chrome_close_hover: Hsla,
    pub chrome_close_active: Hsla,
    pub scrim: Hsla,
    pub scrim_strong: Hsla,
    pub settings_scrim: Hsla,

    // ── Semantic / Status ────────────────────────────────────────────────────
    pub danger: Hsla,
    pub danger_bright: Hsla,
    pub danger_tint: Hsla,
    pub totp_urgent: Hsla,
    pub warning: Hsla,
    pub success: Hsla,
    pub success_tint: Hsla,
    pub success_emerald: Hsla,
    pub success_mint: Hsla,
    pub success_bright: Hsla,
    pub info: Hsla,
    pub sync_muted_pill: Hsla,
    pub status_neutral_bg: Hsla,
    pub keyfile_badge_bg: Hsla,
    pub keyfile_badge_fg: Hsla,

    // ── Password Syntax & Strength ───────────────────────────────────────────
    pub ch_digit: Hsla,
    pub ch_symbol: Hsla,

    pub strength_bar_empty: Hsla,
    pub strength_bar_weak: Hsla,
    pub strength_bar_fair: Hsla,
    pub strength_bar_good: Hsla,
    pub strength_bar_strong: Hsla,

    pub strength_badge_empty: (Hsla, Hsla),
    pub strength_badge_weak: (Hsla, Hsla),
    pub strength_badge_fair: (Hsla, Hsla),
    pub strength_badge_good: (Hsla, Hsla),
    pub strength_badge_strong: (Hsla, Hsla),
    pub strength_badge_fantastic: (Hsla, Hsla),

    pub create_strength_good: Hsla,
    pub create_strength_strong: Hsla,
    pub create_strength_fantastic: Hsla,

    // ── Browser Prompt Header Accents (bg, fg) ───────────────────────────────
    pub browser_associate: (Hsla, Hsla),
    pub browser_access: (Hsla, Hsla),
    pub browser_delete: (Hsla, Hsla),

    // ── Settings Navigation Icon Badges (bg, fg) ─────────────────────────────
    pub settings_nav_general: (Hsla, Hsla),
    pub settings_nav_vault: (Hsla, Hsla),
    pub settings_nav_sync: (Hsla, Hsla),
    pub settings_nav_browser: (Hsla, Hsla),
    pub settings_nav_security: (Hsla, Hsla),
    pub settings_nav_about: (Hsla, Hsla),

    // ── Monogram Avatar Palettes (bg, fg) ────────────────────────────────────
    pub avatar_selected: (Hsla, Hsla),
    pub avatars: [(Hsla, Hsla); 7],
}

/// Cached Light / Dark UI palette.
pub fn palette(dark: bool) -> &'static Palette {
    static LIGHT: OnceLock<Palette> = OnceLock::new();
    static DARK: OnceLock<Palette> = OnceLock::new();
    if dark {
        DARK.get_or_init(|| Palette::build(true))
    } else {
        LIGHT.get_or_init(|| Palette::build(false))
    }
}

impl Palette {
    #[rustfmt::skip]
    fn build(dark: bool) -> Self {
        let pick = |light: Hsla, dark_c: Hsla| if dark { dark_c } else { light };

        // Shared colors used in both modes.
        let white = oklch(1.000, 0.000, 0.0);
        let teal_tint = oklch(0.708, 0.121, 179.7);
        let fg = pick(oklch(0.210, 0.032, 264.7), oklch(0.961, 0.005, 258.3));
        let danger = oklch(0.610, 0.215, 26.4);
        let danger_bright = oklch(0.622, 0.208, 25.7);
        let danger_tint = oklch(0.584, 0.227, 28.1);
        let warning = oklch(0.720, 0.163, 60.9);
        let success = oklch(0.688, 0.152, 156.7);
        let info = oklch(0.665, 0.135, 239.1);
        let strength_fair = oklch(0.708, 0.166, 55.7);

        Self {
            // ── Primitives ───────────────────────────────────────────────────
            transparent:      oklcha(0.000, 0.000,   0.0, 0.00),
            white,
            on_primary_muted: oklcha(1.000, 0.000,   0.0, 0.80),
            window_border:    pick(oklcha(0.000, 0.000,   0.0, 0.14), oklcha(1.000, 0.000,   0.0, 0.14)),

            // ── Surfaces & Borders                  Light                          Dark
            bg:                    pick(oklch(1.000, 0.000,   0.0), oklch(0.240, 0.006, 271.2)),
            sidebar:               pick(oklch(0.970, 0.003, 264.5), oklch(0.209, 0.006, 271.1)),
            card:                  pick(oklch(0.982, 0.003, 264.5), oklch(0.277, 0.011, 271.0)),
            card_hover:            pick(oklch(0.954, 0.007, 260.7), oklch(0.314, 0.015, 274.4)),
            popover:               pick(oklch(1.000, 0.000,   0.0), oklch(0.273, 0.012, 271.0)),
            input_bg:              pick(oklch(1.000, 0.000,   0.0), oklch(0.294, 0.013, 272.9)),
            list_hover:            pick(oklch(0.970, 0.006, 264.5), oklch(0.282, 0.013, 272.9)),
            sidebar_accent:        pick(oklch(0.930, 0.012, 264.5), oklch(0.302, 0.017, 270.8)),
            secondary_active:      pick(oklch(0.930, 0.012, 264.5), oklch(0.342, 0.018, 272.2)),
            button_active:         pick(oklch(0.930, 0.012, 264.5), oklch(0.353, 0.018, 272.3)),
            border:                pick(oklch(0.918, 0.009, 264.5), oklch(0.338, 0.016, 270.9)),
            sidebar_border:        pick(oklch(0.918, 0.009, 264.5), oklch(0.294, 0.013, 272.9)),
            input_border:          pick(oklch(0.887, 0.012, 259.8), oklch(0.338, 0.016, 270.9)),
            seg_track:             pick(oklch(0.952, 0.006, 264.5), oklch(0.227, 0.008, 274.6)),
            seg_active:            pick(oklch(1.000, 0.000,   0.0), oklch(0.330, 0.018, 272.2)),
            seg_hover:             pick(oklcha(0.000, 0.000,  0.0, 0.03), oklcha(1.000, 0.000,  0.0, 0.04)),
            tag_chip:              pick(oklch(0.964, 0.005, 258.3), oklch(0.298, 0.015, 269.2)),
            tag_chip_hover:        pick(oklch(0.933, 0.010, 261.8), oklch(0.341, 0.020, 269.5)),
            tag_chip_active:       pick(oklch(0.901, 0.016, 257.2), oklch(0.384, 0.025, 269.7)),
            editor_tag_chip:       pick(oklcha(0.000, 0.000,  0.0, 0.06), oklcha(1.000, 0.000,  0.0, 0.08)),
            editor_tag_chip_hover: pick(oklcha(0.000, 0.000,  0.0, 0.11), oklcha(1.000, 0.000,  0.0, 0.14)),

            // ── Text & Scrollbar                    Light                          Dark
            fg,
            muted_fg:              pick(oklch(0.554, 0.041, 257.4), oklch(0.683, 0.020, 269.0)),
            scrollbar_thumb:       pick(oklcha(0.465, 0.000,  0.0, 0.28), oklcha(0.724, 0.000,  0.0, 0.25)),
            scrollbar_thumb_hover: pick(oklcha(0.371, 0.000,  0.0, 0.48), oklcha(0.805, 0.000,  0.0, 0.42)),

            // ── Brand Teal                          Light                          Dark
            primary:          pick(oklch(0.585, 0.101, 180.0), oklch(0.631, 0.106, 181.0)),
            primary_hover:    pick(oklch(0.522, 0.089, 180.7), oklch(0.692, 0.116, 181.0)),
            primary_active:   pick(oklch(0.460, 0.078, 180.5), oklch(0.554, 0.092, 181.4)),
            ring:             pick(oklch(0.585, 0.101, 180.0), oklch(0.700, 0.113, 180.8)),
            link:             pick(oklch(0.585, 0.101, 180.0), oklch(0.784, 0.117, 181.8)),
            link_hover:       pick(oklch(0.522, 0.089, 180.7), oklch(0.846, 0.099, 183.4)),
            detail_label:     pick(oklch(0.525, 0.085, 182.1), oklch(0.750, 0.097, 182.5)),
            favorite_star:    pick(oklch(0.585, 0.101, 180.0), oklch(0.750, 0.097, 182.5)),
            teal_tint,
            list_active:      pick(oklcha(0.603, 0.105, 179.2, 0.11), oklcha(0.708, 0.121, 179.7, 0.20)),
            selection:        oklcha(0.708, 0.121, 179.7, 0.28),
            detail_divider:   pick(oklcha(0.686, 0.088, 182.6, 0.18), oklcha(0.686, 0.088, 182.6, 0.22)),
            teal_fg_bright:   oklch(0.866, 0.105, 182.9),
            teal_fg_check:    oklch(0.851, 0.115, 182.3),
            search_banner_fg: pick(fg, oklch(0.951, 0.018, 186.1)),

            // ── Controls, Overlays & Window Chrome  Light                          Dark
            strength_track:      pick(oklcha(0.000, 0.000, 0.0, 0.07),  oklcha(1.000, 0.000, 0.0, 0.08)),
            slider_track:        pick(oklcha(0.000, 0.000, 0.0, 0.12),  oklcha(1.000, 0.000, 0.0, 0.14)),
            slider_thumb_border: pick(oklcha(0.000, 0.000, 0.0, 0.18),  oklcha(0.000, 0.000, 0.0, 0.35)),
            slider_halo:         pick(oklcha(0.000, 0.000, 0.0, 0.12),  oklcha(1.000, 0.000, 0.0, 0.12)),
            chrome_hover:        pick(oklcha(0.000, 0.000, 0.0, 0.055), oklcha(1.000, 0.000, 0.0, 0.08)),
            chrome_active:       pick(oklcha(0.000, 0.000, 0.0, 0.03),  oklcha(1.000, 0.000, 0.0, 0.045)),
            chrome_close_hover:  oklch(0.536, 0.191, 30.1),
            chrome_close_active: oklch(0.500, 0.177, 29.9),
            scrim:               oklcha(0.000, 0.000, 0.0, 0.48),
            scrim_strong:        oklcha(0.000, 0.000, 0.0, 0.52),
            settings_scrim:      pick(oklcha(0.000, 0.000, 0.0, 0.36),  oklcha(0.000, 0.000, 0.0, 0.56)),

            // ── Semantic / Status ────────────────────────────────────────────
            danger,
            danger_bright,
            danger_tint,
            totp_urgent:       oklch(0.661, 0.189,  37.4),
            warning,
            success,
            success_tint:      oklch(0.706, 0.168, 153.6),
            success_emerald:   oklch(0.738, 0.184, 152.7),
            success_mint:      oklch(0.745, 0.170, 156.1),
            success_bright:    oklch(0.762, 0.190, 152.7),
            info,
            sync_muted_pill:   oklcha(0.591, 0.044, 246.5, 0.12),
            status_neutral_bg: oklcha(0.599, 0.000,   0.0, 0.06),
            keyfile_badge_bg:  oklcha(0.684, 0.123, 225.5, 0.14),
            keyfile_badge_fg:  pick(oklch(0.541, 0.099, 225.9), oklch(0.828, 0.090, 220.3)),

            // ── Password Syntax & Strength ───────────────────────────────────
            ch_digit:  pick(oklch(0.516, 0.164, 255.0), oklch(0.760, 0.131, 246.7)),
            ch_symbol: pick(oklch(0.578, 0.160,  42.2), oklch(0.767, 0.124,  50.4)),

            strength_bar_empty:  oklcha(0.641, 0.000,   0.0, 0.70),
            strength_bar_weak:   danger,
            strength_bar_fair:   strength_fair,
            strength_bar_good:   oklch(0.732, 0.182, 131.0),
            strength_bar_strong: oklch(0.689, 0.184, 149.0),

            strength_badge_empty:     (oklcha(0.599, 0.000,   0.0, 0.16), oklch(0.641, 0.000,   0.0)),
            strength_badge_weak:      (danger.opacity(0.18),              danger),
            strength_badge_fair:      (strength_fair.opacity(0.18),       strength_fair),
            strength_badge_good:      (oklcha(0.802, 0.161,  96.6, 0.18), oklch(0.783, 0.156,  90.2)),
            strength_badge_strong:    (oklcha(0.713, 0.195, 147.6, 0.18), oklch(0.729, 0.197, 148.8)),
            strength_badge_fantastic: (oklcha(0.740, 0.175, 155.3, 0.20), oklch(0.748, 0.179, 154.9)),

            create_strength_good:      oklch(0.802, 0.161,  96.6),
            create_strength_strong:    oklch(0.722, 0.141, 166.7),
            create_strength_fantastic: oklch(0.729, 0.128, 179.0),

            // ── Browser Prompt Header Accents (bg, fg) ───────────────────────
            browser_associate: (oklcha(0.618, 0.159, 250.9, 0.16), oklch(0.648, 0.155, 250.2)),
            browser_access:    (oklcha(0.802, 0.187, 155.6, 0.16), oklch(0.826, 0.186, 156.4)),
            browser_delete:    (oklcha(0.587, 0.217,  27.2, 0.16), danger),

            // ── Settings Navigation Icon Badges (bg, fg) ─────────────────────
            settings_nav_general:  (oklcha(0.623, 0.208, 355.7, 0.16), oklch(0.664, 0.198, 354.2)),
            settings_nav_vault:    (oklcha(0.721, 0.121, 182.5, 0.16), oklch(0.779, 0.135, 181.9)),
            settings_nav_sync:     (oklcha(0.633, 0.158, 250.6, 0.16), oklch(0.678, 0.145, 249.3)),
            settings_nav_browser:  (oklcha(0.579, 0.192, 304.0, 0.16), oklch(0.650, 0.172, 305.2)),
            settings_nav_security: (oklcha(0.745, 0.153,  70.1, 0.16), oklch(0.769, 0.150,  71.8)),
            settings_nav_about:    (oklcha(0.719, 0.163, 156.3, 0.16), oklch(0.781, 0.183, 155.5)),

            // ── Monogram Avatar Palettes (bg, fg) ────────────────────────────
            avatar_selected: (oklcha(1.000, 0.000, 0.0, 0.22), white),
            avatars: [
                // Blue
                (
                    pick(oklcha(0.615, 0.150, 250.3, 0.16), oklcha(0.643, 0.130, 248.9, 0.22)),
                    pick(oklch(0.513, 0.133, 251.0),        oklch(0.801, 0.091, 247.0)),
                ),
                // Emerald
                (
                    pick(oklcha(0.698, 0.162, 154.0, 0.16), oklcha(0.720, 0.163, 154.5, 0.22)),
                    pick(oklch(0.552, 0.130, 153.8),        oklch(0.854, 0.133, 158.2)),
                ),
                // Violet
                (
                    pick(oklcha(0.572, 0.197, 307.0, 0.16), oklcha(0.608, 0.181, 307.8, 0.22)),
                    pick(oklch(0.461, 0.189, 305.7),        oklch(0.766, 0.135, 309.2)),
                ),
                // Amber
                (
                    pick(oklcha(0.680, 0.162,  51.0, 0.16), oklcha(0.706, 0.148,  58.6, 0.22)),
                    pick(oklch(0.566, 0.137,  50.7),        oklch(0.834, 0.103,  63.4)),
                ),
                // Rose
                (
                    pick(oklcha(0.599, 0.197,   7.8, 0.16), oklcha(0.625, 0.184,   5.9, 0.22)),
                    pick(oklch(0.508, 0.181,   9.8),        oklch(0.765, 0.129,   1.3)),
                ),
                // Cyan
                (
                    pick(oklcha(0.725, 0.117, 201.7, 0.16), oklcha(0.737, 0.117, 201.6, 0.22)),
                    pick(oklch(0.585, 0.094, 201.7),        oklch(0.872, 0.098, 200.9)),
                ),
                // Indigo
                (
                    pick(oklcha(0.521, 0.191, 273.0, 0.16), oklcha(0.565, 0.167, 274.9, 0.22)),
                    pick(oklch(0.410, 0.188, 270.3),        oklch(0.738, 0.120, 278.2)),
                ),
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::rgb;

    fn assert_close_hex(actual: Hsla, expected_hex: u32) {
        let a: Rgba = actual.into();
        let e: Rgba = rgb(expected_hex);
        let max_diff = (a.r - e.r)
            .abs()
            .max((a.g - e.g).abs())
            .max((a.b - e.b).abs());
        assert!(
            max_diff <= 2.0 / 255.0,
            "mismatch for #{expected_hex:06x}: got ({:.4}, {:.4}, {:.4}), expected ({:.4}, {:.4}, {:.4})",
            a.r,
            a.g,
            a.b,
            e.r,
            e.g,
            e.b
        );
    }

    #[test]
    fn oklch_matches_core_hex_values() {
        let dark = palette(true);
        assert_close_hex(dark.bg, 0x1e1f22);
        assert_close_hex(dark.sidebar, 0x17181b);
        assert_close_hex(dark.card, 0x26282e);
        assert_close_hex(dark.border, 0x343740);
        assert_close_hex(dark.fg, 0xf0f2f5);
        assert_close_hex(dark.muted_fg, 0x9499a6);
        assert_close_hex(dark.primary, 0x229e8d);
        assert_close_hex(dark.ring, 0x34b5a2);
        assert_close_hex(dark.detail_label, 0x5ec2b3);
        assert_close_hex(dark.link, 0x4fd1be);

        let light = palette(false);
        assert_close_hex(light.bg, 0xffffff);
        assert_close_hex(light.sidebar, 0xf4f5f7);
        assert_close_hex(light.card, 0xf8f9fb);
        assert_close_hex(light.border, 0xe1e4ea);
        assert_close_hex(light.fg, 0x111827);
        assert_close_hex(light.muted_fg, 0x64748b);
        assert_close_hex(light.primary, 0x188f7e);
        assert_close_hex(light.detail_label, 0x1f7a6e);
    }
}
