//! Shared vector rasterization for system tray icons (Color & Monochrome, Light & Dark).
//!
//! Keeps Linux SNI pixmaps and Windows dynamic monochrome `HICON`s visually identical across
//! every `(TrayIconStyle, TrayIconTheme)` combination.

use keepassz_core::{TrayIconStyle, TrayIconTheme};

// Tray slots are 16–24 logical pixels. Both SNI densities and the 36px Retina menu-bar
// raster must use the same flat mark; raster dimensions are not a design breakpoint.
const COLOR_LIGHT_SVG: &[u8] =
    include_bytes!("../../../../data/icons/src/keepassz-small-light.svg");
const COLOR_DARK_SVG: &[u8] = include_bytes!("../../../../data/icons/src/keepassz-small-dark.svg");

// Template icons need a transparent keyhole. Keep the stem two pixels wide even at 16px.
macro_rules! mono_padlock {
    ($color:literal) => {
        concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" fill=""#, $color, r#"">
  <path d="M24.5 60V39C24.5 16 42 2.5 64 2.5S103.5 16 103.5 39V60H86.5V39C86.5 27 76 19.5 64 19.5S41.5 27 41.5 39V60Z"/>
  <path fill-rule="evenodd" d="M27 52H101A22 22 0 0 1 123 74V104A22 22 0 0 1 101 126H27A22 22 0 0 1 5 104V74A22 22 0 0 1 27 52Z
    M72 92V102A8 8 0 0 1 56 102V92A13 13 0 1 1 72 92Z"/>
</svg>"#).as_bytes()
    };
}

const MONO_LIGHT_SVG: &[u8] = mono_padlock!("#1F242B");
const MONO_DARK_SVG: &[u8] = mono_padlock!("#F2F5F8");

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
    fn tray_artwork_stays_flat_at_all_backing_scales() {
        for dark in [false, true] {
            for side in [16, 24, 32, 36, 48, 64] {
                let svg = select_svg(TrayIconStyle::Color, dark);
                let mark = rasterize_pixmap(svg, side).unwrap();
                for y in [side / 2, side * 3 / 4] {
                    let body = mark.pixel(side / 4, y).unwrap();
                    assert_eq!(
                        [body.red(), body.green(), body.blue(), body.alpha()],
                        [0x34, 0xb5, 0xa2, 255]
                    );
                }
                let hole = mark.pixel(side / 2, side * 5 / 8).unwrap();
                assert_eq!(hole.alpha(), if dark { 0 } else { 255 });
            }
        }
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
