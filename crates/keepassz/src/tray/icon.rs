//! Shared vector rasterization for system tray icons (Color & Monochrome, Light & Dark).
//!
//! Keeps Linux SNI pixmaps and Windows dynamic monochrome `HICON`s visually identical across
//! every `(TrayIconStyle, TrayIconTheme)` combination.

use keepassz_core::{TrayIconStyle, TrayIconTheme};

/// Color padlock tuned for a light panel/taskbar (darker shackle, solid dark keyhole).
const COLOR_LIGHT_SVG: &[u8] = include_bytes!("../../../../data/icons/src/keepassz-light.svg");

/// Color padlock tuned for a dark panel/taskbar (bright shackle, transparent cutout keyhole).
const COLOR_DARK_SVG: &[u8] = include_bytes!("../../../../data/icons/src/keepassz-dark.svg");

/// Single-tone charcoal padlock tuned for a light panel/taskbar (transparent cutout keyhole).
const MONO_LIGHT_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" width="128" height="128">
  <path d="M37 60 V39 C37 21 49 11 64 11 C79 11 91 21 91 39 V60"
        fill="none" stroke="#1F242B" stroke-width="17" stroke-linecap="round"/>
  <path fill="#1F242B" fill-rule="evenodd"
        d="M34 52 H94 A22 22 0 0 1 116 74 V104 A22 22 0 0 1 94 126 H34 A22 22 0 0 1 12 104 V74 A22 22 0 0 1 34 52 Z
           M70.8 91.887 V102.7 A6.8 6.8 0 0 1 57.2 102.7 V91.887 A12 12 0 1 1 70.8 91.887 Z"/>
</svg>"##;

/// Single-tone off-white padlock tuned for a dark panel/taskbar (transparent cutout keyhole).
const MONO_DARK_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" width="128" height="128">
  <path d="M37 60 V39 C37 21 49 11 64 11 C79 11 91 21 91 39 V60"
        fill="none" stroke="#F2F5F8" stroke-width="17" stroke-linecap="round"/>
  <path fill="#F2F5F8" fill-rule="evenodd"
        d="M34 52 H94 A22 22 0 0 1 116 74 V104 A22 22 0 0 1 94 126 H34 A22 22 0 0 1 12 104 V74 A22 22 0 0 1 34 52 Z
           M70.8 91.887 V102.7 A6.8 6.8 0 0 1 57.2 102.7 V91.887 A12 12 0 1 1 70.8 91.887 Z"/>
</svg>"##;

/// Resolve whether the tray icon should render its dark-panel variant.
pub fn resolve_for_dark_panel(theme: TrayIconTheme, os_dark: bool) -> bool {
    match theme {
        TrayIconTheme::System => os_dark,
        TrayIconTheme::Light => false,
        TrayIconTheme::Dark => true,
    }
}

fn select_svg(style: TrayIconStyle, for_dark_panel: bool) -> &'static [u8] {
    match (style, for_dark_panel) {
        (TrayIconStyle::Color, false) => COLOR_LIGHT_SVG,
        (TrayIconStyle::Color, true) => COLOR_DARK_SVG,
        (TrayIconStyle::Monochrome, false) => MONO_LIGHT_SVG,
        (TrayIconStyle::Monochrome, true) => MONO_DARK_SVG,
    }
}

fn rasterize_pixmap(svg: &[u8], side: u32) -> Option<tiny_skia::Pixmap> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let src_size = tree.size();
    let mut pixmap = tiny_skia::Pixmap::new(side, side)?;
    let scale = (side as f32 / src_size.width()).min(side as f32 / src_size.height());
    let tx = (side as f32 - src_size.width() * scale) * 0.5;
    let ty = (side as f32 - src_size.height() * scale) * 0.5;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(pixmap)
}

/// Rasterize big-endian non-premultiplied ARGB32 buffers (`[A, R, G, B]`) at `(24, 48)` for SNI.
#[cfg(any(target_os = "linux", test))]
pub fn render_argb32_variants(
    style: TrayIconStyle,
    theme: TrayIconTheme,
    os_dark: bool,
) -> Vec<(i32, i32, Vec<u8>)> {
    let for_dark_panel = resolve_for_dark_panel(theme, os_dark);
    let svg = select_svg(style, for_dark_panel);
    let mut out = Vec::with_capacity(2);
    for side in [24u32, 48u32] {
        let Some(pixmap) = rasterize_pixmap(svg, side) else {
            continue;
        };
        let mut argb = Vec::with_capacity((side * side * 4) as usize);
        for px in pixmap.pixels() {
            let c = px.demultiply();
            argb.push(c.alpha());
            argb.push(c.red());
            argb.push(c.green());
            argb.push(c.blue());
        }
        out.push((side as i32, side as i32, argb));
    }
    out
}

/// Rasterize a PNG buffer at `side × side` (used on Windows via `CreateIconFromResourceEx`
/// and on macOS via `NSImage::initWithData`).
#[cfg(any(windows, target_os = "macos", test))]
pub fn render_png(
    style: TrayIconStyle,
    theme: TrayIconTheme,
    os_dark: bool,
    side: u32,
) -> Option<Vec<u8>> {
    let for_dark_panel = resolve_for_dark_panel(theme, os_dark);
    let svg = select_svg(style, for_dark_panel);
    let pixmap = rasterize_pixmap(svg, side)?;
    pixmap.encode_png().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_dark_panel_variant_for_every_theme_mode() {
        assert!(!resolve_for_dark_panel(TrayIconTheme::System, false));
        assert!(resolve_for_dark_panel(TrayIconTheme::System, true));
        assert!(!resolve_for_dark_panel(TrayIconTheme::Light, true));
        assert!(resolve_for_dark_panel(TrayIconTheme::Dark, false));
    }

    #[test]
    fn rasterizes_all_tray_icon_variants_to_argb32_and_png() {
        for style in [TrayIconStyle::Color, TrayIconStyle::Monochrome] {
            for theme in [
                TrayIconTheme::System,
                TrayIconTheme::Light,
                TrayIconTheme::Dark,
            ] {
                for os_dark in [false, true] {
                    let argb = render_argb32_variants(style, theme, os_dark);
                    assert_eq!(argb.len(), 2);
                    assert_eq!(argb[0].0, 24);
                    assert_eq!(argb[0].2.len(), 24 * 24 * 4);
                    assert_eq!(argb[1].0, 48);
                    assert_eq!(argb[1].2.len(), 48 * 48 * 4);
                    // Must contain non-transparent pixels.
                    assert!(argb[0].2.chunks_exact(4).any(|p| p[0] > 0));

                    let png = render_png(style, theme, os_dark, 32).expect("png");
                    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
                }
            }
        }
    }
}
