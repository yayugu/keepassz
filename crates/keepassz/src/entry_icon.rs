//! Password entry visual badges (`EntryIcon`):
//! - Curated flat Service Icons & Category Icons (see `docs/ENTRY_ICON_DESIGN.md`)
//! - KDBX4 `CustomIcon` PNG rendering & normalization (128x128 PNG)
//! - Fallback to KeePassZ's pastel monogram placeholder (`ui_helpers::avatar_badge`)
//!
//! Strictly distinct from `app_icon` (OS desktop icon), `brand_icon` (KeePassZ's padlock mark),
//! and `ExtraIcons` (Lucide UI chrome controls).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use gpui_kit::{
    AnyElement, Hsla, Image, ImageFormat, IntoElement as _, ObjectFit, ParentElement as _,
    Styled as _, StyledImage as _, div, hsla, img, px, rgb,
};
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView as _, RgbaImage};
use keepassz_core::EntryIcon;

use crate::ui_helpers::{avatar_badge, avatar_badge_selected};

const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024;
const MAX_SOURCE_DIM: u32 = 8192;
const KDBX_ICON_SIZE: u32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryIconKind {
    Service,
    Category,
}

/// Three-tier tile color grammar from `docs/ENTRY_ICON_DESIGN.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileTone {
    /// Vivid brand/category color fill (subtle inner ring in Dark Mode).
    Vivid { light: u32, dark: u32 },
    /// Black / ultra-dark brand tile (lifted to charcoal `#2E323B` + hairline in Dark Mode).
    DarkBrand { light: u32, dark: u32 },
    /// White tile in Light Mode (`#FFFFFF` + subtle dark hairline) -> elevated charcoal `#2C2F38` in Dark Mode.
    WhiteBase,
}

pub struct EntryIconSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub keywords: &'static str,
    pub kind: EntryIconKind,
    pub tone: TileTone,
    pub svg_bytes: &'static [u8],
}

impl EntryIconSpec {
    pub fn matches_query(&self, query_lower: &str) -> bool {
        if query_lower.is_empty() {
            return true;
        }
        self.id.to_ascii_lowercase().contains(query_lower)
            || self.label.to_lowercase().contains(query_lower)
            || self.keywords.to_lowercase().contains(query_lower)
    }

    pub fn tile_colors(&self, dark: bool, selected: bool) -> (Hsla, Option<Hsla>) {
        let (bg_hex, base_border) = match self.tone {
            TileTone::Vivid { light, dark: d } => {
                if dark {
                    (d, Some(hsla(0.0, 0.0, 1.0, 0.12)))
                } else {
                    (light, None)
                }
            }
            TileTone::DarkBrand { light, dark: d } => {
                if dark {
                    (d, Some(hsla(0.0, 0.0, 1.0, 0.16)))
                } else {
                    (light, None)
                }
            }
            TileTone::WhiteBase => {
                if dark {
                    (0x2C2F38, Some(hsla(0.0, 0.0, 1.0, 0.14)))
                } else {
                    (0xFFFFFF, Some(hsla(0.60, 0.45, 0.12, 0.10)))
                }
            }
        };
        let border = if selected {
            Some(hsla(0.0, 0.0, 1.0, 0.28))
        } else {
            base_border
        };
        (rgb(bg_hex).into(), border)
    }

    fn light_bg_hex_string(&self) -> String {
        let hex = match self.tone {
            TileTone::Vivid { light, .. } | TileTone::DarkBrand { light, .. } => light,
            TileTone::WhiteBase => 0xFFFFFF,
        };
        format!("#{hex:06X}")
    }
}

macro_rules! entry_icon {
    ($id:literal, $label:literal, $kw:literal, $kind:expr, $tone:expr) => {
        EntryIconSpec {
            id: $id,
            label: $label,
            keywords: $kw,
            kind: $kind,
            tone: $tone,
            svg_bytes: include_bytes!(concat!("../assets/entry-icons/", $id, ".svg")),
        }
    };
}

/// Authoritative catalog of curated built-in Entry Icons (Service Icons + Category Icons).
pub const ENTRY_ICON_CATALOG: &[EntryIconSpec] = &[
    // --- Services ---
    entry_icon!(
        "github",
        "GitHub",
        "git code dev repo",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1F2328,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "google",
        "Google",
        "gmail youtube drive workspace グーグル",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "apple",
        "Apple",
        "icloud mac iphone アップル",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1F2328,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "microsoft",
        "Microsoft",
        "outlook office windows live azure マイクロソフト",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "amazon",
        "Amazon",
        "shopping prime アマゾン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF5931E,
            dark: 0xE88918
        }
    ),
    entry_icon!(
        "aws",
        "AWS",
        "amazon web services cloud iam console",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x232F3E,
            dark: 0x2A384A
        }
    ),
    entry_icon!(
        "rakuten",
        "楽天",
        "rakuten ichiba shopping 楽天市場",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xBF0000,
            dark: 0xC21414
        }
    ),
    entry_icon!(
        "yahoo-jp",
        "Yahoo! JAPAN",
        "yahoo ヤフー japan",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF0033,
            dark: 0xE6173F
        }
    ),
    entry_icon!(
        "openai",
        "OpenAI",
        "chatgpt gpt ai",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x10A37F,
            dark: 0x129C79
        }
    ),
    entry_icon!(
        "anthropic",
        "Claude",
        "anthropic claude ai",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD97757,
            dark: 0xCF7050
        }
    ),
    entry_icon!(
        "cloudflare",
        "Cloudflare",
        "dns cdn waf cloud",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF38020,
            dark: 0xE87A1D
        }
    ),
    entry_icon!(
        "slack",
        "Slack",
        "chat team work スラック",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "discord",
        "Discord",
        "chat voice gaming ディスコード",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x5865F2,
            dark: 0x5865F2
        }
    ),
    entry_icon!(
        "notion",
        "Notion",
        "wiki notes docs ノーション",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1F2328,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "dropbox",
        "Dropbox",
        "cloud storage sync ドロップボックス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0061FF,
            dark: 0x0F6BFF
        }
    ),
    entry_icon!(
        "1password",
        "1Password",
        "password vault manager",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1A8CFF,
            dark: 0x1E88F5
        }
    ),
    entry_icon!(
        "x",
        "X",
        "twitter sns ツイッター",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x14171A,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "line",
        "LINE",
        "chat message ライン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x06C755,
            dark: 0x08BA50
        }
    ),
    entry_icon!(
        "netflix",
        "Netflix",
        "video streaming movie ネットフリックス",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x181818,
            dark: 0x282A30
        }
    ),
    entry_icon!(
        "spotify",
        "Spotify",
        "music audio streaming スポティファイ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1DB954,
            dark: 0x1DB050
        }
    ),
    entry_icon!(
        "paypal",
        "PayPal",
        "payment money ペイパル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x003087,
            dark: 0x0C3E99
        }
    ),
    entry_icon!(
        "stripe",
        "Stripe",
        "payment billing dev ストライプ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x635BFF,
            dark: 0x635BFF
        }
    ),
    entry_icon!(
        "mercari",
        "メルカリ",
        "mercari shopping flea market",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF0211,
            dark: 0xE61B27
        }
    ),
    entry_icon!(
        "paypay",
        "PayPay",
        "payment qr ペイペイ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF0033,
            dark: 0xE6173F
        }
    ),
    entry_icon!(
        "smbc-bank",
        "三井住友銀行",
        "smbc bank direct 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x004831,
            dark: 0x065C40
        }
    ),
    entry_icon!(
        "smbc-card",
        "三井住友カード",
        "smbc card vpass credit クレジットカード",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x009944,
            dark: 0x0A9648
        }
    ),
    // --- Categories ---
    entry_icon!(
        "card-visa",
        "Visa",
        "credit card payment ビザ クレジットカード",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x1A1F71,
            dark: 0x242D8C
        }
    ),
    entry_icon!(
        "card-mastercard",
        "Mastercard",
        "credit card payment マスターカード クレジットカード",
        EntryIconKind::Category,
        TileTone::DarkBrand {
            light: 0x1F2328,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "card-jcb",
        "JCB",
        "credit card payment クレジットカード",
        EntryIconKind::Category,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "card-amex",
        "Amex",
        "american express credit card アメックス クレジットカード",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x016FD0,
            dark: 0x0B74D4
        }
    ),
    entry_icon!(
        "card",
        "Credit Card",
        "payment debit クレジットカード クレカ",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x2563EB,
            dark: 0x2B6CE6
        }
    ),
    entry_icon!(
        "note",
        "Note",
        "memo secure note メモ",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0xE08E0B,
            dark: 0xD4860C
        }
    ),
    entry_icon!(
        "password",
        "Password",
        "key pin recovery パスワード 鍵",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x0D9488,
            dark: 0x11998D
        }
    ),
    entry_icon!(
        "wifi",
        "Wi-Fi",
        "router ssid network ルーター 無線",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x16A34A,
            dark: 0x189E4A
        }
    ),
    entry_icon!(
        "server",
        "Server",
        "ssh database host terminal サーバー",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x4F46E5,
            dark: 0x554CE8
        }
    ),
    entry_icon!(
        "bank",
        "Bank",
        "finance account 銀行 口座",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x059669,
            dark: 0x0B996D
        }
    ),
    entry_icon!(
        "id-card",
        "Identity",
        "passport license 身分証 パスポート マイナンバー",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x0284C7,
            dark: 0x0B87C7
        }
    ),
    entry_icon!(
        "license",
        "License",
        "serial key software ライセンス",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x7C3AED,
            dark: 0x7E42EB
        }
    ),
];

pub fn find_entry_icon(id: &str) -> Option<&'static EntryIconSpec> {
    ENTRY_ICON_CATALOG.iter().find(|s| s.id == id)
}

fn builtin_glyph_image(id: &'static str) -> Option<Arc<Image>> {
    static CACHE: OnceLock<HashMap<&'static str, Arc<Image>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| {
        let mut m = HashMap::with_capacity(ENTRY_ICON_CATALOG.len());
        for spec in ENTRY_ICON_CATALOG {
            m.insert(
                spec.id,
                Arc::new(Image::from_bytes(ImageFormat::Svg, spec.svg_bytes.to_vec())),
            );
        }
        m
    });
    map.get(id).cloned()
}

pub fn entry_icon_radius(size_px: f32) -> f32 {
    (size_px * 0.24).clamp(6.0, 12.0)
}

/// Render a curated built-in `EntryIconSpec` inside KeePassZ's dynamic rounded tile.
pub fn render_builtin_entry_icon(
    spec: &'static EntryIconSpec,
    size_px: f32,
    dark: bool,
    selected: bool,
) -> AnyElement {
    let (bg, border) = spec.tile_colors(dark, selected);
    let radius = entry_icon_radius(size_px);
    let glyph = builtin_glyph_image(spec.id);

    let mut tile = div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(radius))
        .bg(bg)
        .overflow_hidden()
        .flex_shrink_0();

    if let Some(img_arc) = glyph {
        tile = tile.child(
            img(img_arc)
                .w(px(size_px))
                .h(px(size_px))
                .object_fit(ObjectFit::Contain),
        );
    }

    if let Some(border_color) = border {
        tile = tile.child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .border_1()
                .border_color(border_color),
        );
    }

    tile.into_any_element()
}

/// Render a user-uploaded / KDBX4 custom PNG image inside KeePassZ's rounded badge frame.
pub fn render_custom_entry_icon(
    image: Arc<Image>,
    size_px: f32,
    dark: bool,
    selected: bool,
) -> AnyElement {
    let radius = entry_icon_radius(size_px);
    let border_color = if selected {
        hsla(0.0, 0.0, 1.0, 0.28)
    } else if dark {
        hsla(0.0, 0.0, 1.0, 0.14)
    } else {
        hsla(0.60, 0.45, 0.12, 0.10)
    };
    let tile_bg = if dark {
        rgb(0x2C2F38)
    } else {
        rgb(0xFFFFFF)
    };

    div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(radius))
        .bg(tile_bg)
        .overflow_hidden()
        .flex_shrink_0()
        .child(
            img(image)
                .w(px(size_px))
                .h(px(size_px))
                .object_fit(ObjectFit::Cover),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .border_1()
                .border_color(border_color),
        )
        .into_any_element()
}

/// Render any resolved `EntryIcon` (BuiltIn, KDBX4 Custom, or Pastel Placeholder).
pub fn render_entry_icon(
    icon: &EntryIcon,
    title: &str,
    size_px: f32,
    dark: bool,
    selected: bool,
    custom_image: Option<Arc<Image>>,
) -> AnyElement {
    match icon {
        EntryIcon::BuiltIn(id) => {
            if let Some(spec) = find_entry_icon(id) {
                return render_builtin_entry_icon(spec, size_px, dark, selected);
            }
            // Unknown built-in ID (e.g. saved by a newer version): fall back to KDBX4 custom PNG if present.
            if let Some(img_arc) = custom_image {
                return render_custom_entry_icon(img_arc, size_px, dark, selected);
            }
        }
        EntryIcon::Custom(_) => {
            if let Some(img_arc) = custom_image {
                return render_custom_entry_icon(img_arc, size_px, dark, selected);
            }
        }
        EntryIcon::Placeholder => {}
    }

    if selected {
        avatar_badge_selected(title, size_px).into_any_element()
    } else {
        avatar_badge(title, size_px, dark).into_any_element()
    }
}

/// Wrap raw KDBX4 custom icon bytes into a GPUI `Image` (PNG/JPEG/WebP/ICO/GIF/BMP/SVG).
pub fn gpui_image_from_kdbx_bytes(bytes: &[u8]) -> Option<Arc<Image>> {
    if bytes.is_empty() {
        return None;
    }
    let format = detect_image_format(bytes)?;
    Some(Arc::new(Image::from_bytes(format, bytes.to_vec())))
}

fn detect_image_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some(ImageFormat::Ico);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    let head = std::str::from_utf8(&bytes[..bytes.len().min(256)]).ok()?;
    if head.contains("<svg") {
        return Some(ImageFormat::Svg);
    }
    None
}

/// Rasterize a curated built-in `EntryIcon` (Light-mode rounded tile + glyph) to a 128x128 PNG
/// suitable for embedding in KDBX4 `Meta/CustomIcons` (cross-client parity with KeePassium,
/// KeePassDX, and KeePassXC).
pub fn rasterize_builtin_to_png(id: &str) -> Option<Vec<u8>> {
    let spec = find_entry_icon(id)?;
    let glyph_str = std::str::from_utf8(spec.svg_bytes).ok()?;
    let inner_start = glyph_str.find('>')? + 1;
    let inner_end = glyph_str.rfind("</svg>")?;
    let glyph_inner = &glyph_str[inner_start..inner_end];

    let bg = spec.light_bg_hex_string();
    let border = if matches!(spec.tone, TileTone::WhiteBase) {
        r#"<rect x="0.75" y="0.75" width="62.5" height="62.5" rx="14.86" fill="none" stroke="rgba(15,23,42,0.12)" stroke-width="1.5"/>"#
    } else {
        ""
    };
    let full_svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="{s}" height="{s}"><rect x="0" y="0" width="64" height="64" rx="15.36" fill="{bg}"/>{glyph_inner}{border}</svg>"#,
        s = KDBX_ICON_SIZE
    );

    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(&full_svg, &opts).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(KDBX_ICON_SIZE, KDBX_ICON_SIZE)?;
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    pixmap.encode_png().ok()
}

/// Decode and normalize a user-selected local image file into a crisp 128x128 PNG for KDBX4 storage.
///
/// - Transparent logos are fit-contained inside 128x128 with transparent padding so edges are not clipped.
/// - Opaque photos/icons are center-cropped to square and Lanczos3-resized to 128x128.
pub fn normalize_local_image_to_png(raw_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if raw_bytes.is_empty() {
        return Err("Selected file is empty.".into());
    }
    if raw_bytes.len() > MAX_UPLOAD_BYTES {
        return Err("Image file is too large (max 10 MB).".into());
    }

    // Handle SVG files cleanly via resvg (disallowing external resource fetches by default).
    if detect_image_format(raw_bytes) == Some(ImageFormat::Svg) {
        let svg_text =
            std::str::from_utf8(raw_bytes).map_err(|_| "SVG file is not valid UTF-8.".to_string())?;
        let opts = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_str(svg_text, &opts)
            .map_err(|e| format!("Could not parse SVG: {e}"))?;
        let size = tree.size();
        let w = size.width().max(1.0);
        let h = size.height().max(1.0);
        let scale = (KDBX_ICON_SIZE as f32 / w.max(h)).min(KDBX_ICON_SIZE as f32);
        let dx = (KDBX_ICON_SIZE as f32 - w * scale) * 0.5;
        let dy = (KDBX_ICON_SIZE as f32 - h * scale) * 0.5;
        let mut pixmap = tiny_skia::Pixmap::new(KDBX_ICON_SIZE, KDBX_ICON_SIZE)
            .ok_or_else(|| "Failed to allocate icon canvas.".to_string())?;
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        return pixmap
            .encode_png()
            .map_err(|e| format!("Failed to encode PNG: {e}"));
    }

    let reader = image::ImageReader::new(Cursor::new(raw_bytes))
        .with_guessed_format()
        .map_err(|e| format!("Could not read image: {e}"))?;
    if let Ok((w, h)) = reader.into_dimensions() {
        if w == 0 || h == 0 || w > MAX_SOURCE_DIM || h > MAX_SOURCE_DIM {
            return Err(format!(
                "Image dimensions ({w}x{h}) must be between 1 and {MAX_SOURCE_DIM}px."
            ));
        }
    }

    let img = image::load_from_memory(raw_bytes)
        .map_err(|e| format!("Unsupported or corrupted image: {e}"))?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > MAX_SOURCE_DIM || h > MAX_SOURCE_DIM {
        return Err(format!(
            "Image dimensions ({w}x{h}) must be between 1 and {MAX_SOURCE_DIM}px."
        ));
    }

    let rgba = img.to_rgba8();
    let has_transparent_edge = has_border_transparency(&rgba);

    let final_rgba: RgbaImage = if has_transparent_edge {
        // Fit-contain transparent logos with subtle padding so marks don't get sliced.
        let inner = (KDBX_ICON_SIZE as f32 * 0.88).round() as u32;
        let resized = DynamicImage::ImageRgba8(rgba)
            .resize(inner, inner, FilterType::Lanczos3)
            .to_rgba8();
        let mut canvas = RgbaImage::new(KDBX_ICON_SIZE, KDBX_ICON_SIZE);
        let ox = (KDBX_ICON_SIZE - resized.width()) / 2;
        let oy = (KDBX_ICON_SIZE - resized.height()) / 2;
        image::imageops::overlay(&mut canvas, &resized, ox as i64, oy as i64);
        canvas
    } else {
        // Center-crop opaque photos/tiles to square and downscale smoothly.
        let side = w.min(h);
        let cx = (w - side) / 2;
        let cy = (h - side) / 2;
        let cropped = image::imageops::crop_imm(&rgba, cx, cy, side, side).to_image();
        DynamicImage::ImageRgba8(cropped)
            .resize_exact(KDBX_ICON_SIZE, KDBX_ICON_SIZE, FilterType::Lanczos3)
            .to_rgba8()
    };

    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(final_rgba)
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("Failed to encode PNG: {e}"))?;
    Ok(out.into_inner())
}

fn has_border_transparency(img: &RgbaImage) -> bool {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return false;
    }
    let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)];
    corners.iter().any(|&(x, y)| img.get_pixel(x, y)[3] < 240)
}

#[cfg(test)]
mod tests {
    use super::*;
    use keepassz_core::{AUTO_CATEGORY_ICON_IDS, MAPPED_SERVICE_ICON_IDS};

    #[test]
    fn every_core_mapped_icon_exists_in_catalog() {
        for id in MAPPED_SERVICE_ICON_IDS {
            assert!(
                find_entry_icon(id).is_some(),
                "core mapped service icon `{id}` is missing from ENTRY_ICON_CATALOG"
            );
        }
        for id in AUTO_CATEGORY_ICON_IDS {
            assert!(
                find_entry_icon(id).is_some(),
                "core auto category icon `{id}` is missing from ENTRY_ICON_CATALOG"
            );
        }
    }

    #[test]
    fn every_builtin_icon_rasterizes_to_valid_png() {
        for spec in ENTRY_ICON_CATALOG {
            let png = rasterize_builtin_to_png(spec.id)
                .unwrap_or_else(|| panic!("failed to rasterize `{}`", spec.id));
            assert!(
                png.starts_with(b"\x89PNG\r\n\x1a\n"),
                "`{}` did not produce a valid PNG header",
                spec.id
            );
            let decoded = image::load_from_memory(&png).unwrap();
            assert_eq!(decoded.dimensions(), (KDBX_ICON_SIZE, KDBX_ICON_SIZE));
        }
    }

    #[test]
    fn normalizes_opaque_and_transparent_images_to_128px_png() {
        // Non-square opaque image -> center-cropped 128x128
        let mut opaque = RgbaImage::new(300, 150);
        for p in opaque.pixels_mut() {
            *p = image::Rgba([20, 120, 220, 255]);
        }
        let mut buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(opaque)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let norm = normalize_local_image_to_png(&buf.into_inner()).unwrap();
        let dec = image::load_from_memory(&norm).unwrap();
        assert_eq!(dec.dimensions(), (128, 128));
        assert_eq!(dec.to_rgba8().get_pixel(0, 0)[3], 255);

        // Transparent non-square logo -> contained inside 128x128 with transparent corners
        let mut trans = RgbaImage::new(200, 100);
        for y in 20..80 {
            for x in 20..180 {
                trans.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
            }
        }
        let mut buf2 = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(trans)
            .write_to(&mut buf2, image::ImageFormat::Png)
            .unwrap();
        let norm2 = normalize_local_image_to_png(&buf2.into_inner()).unwrap();
        let dec2 = image::load_from_memory(&norm2).unwrap();
        assert_eq!(dec2.dimensions(), (128, 128));
        assert_eq!(dec2.to_rgba8().get_pixel(0, 0)[3], 0);
    }
}
