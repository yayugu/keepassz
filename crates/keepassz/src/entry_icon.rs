//! Password entry visual badges (`EntryIcon`):
//! - Curated flat Service Icons & Category Icons (see `docs/ENTRY_ICON_DESIGN.md`)
//! - Exact 1:1 device-pixel rasterization (`RenderImage`) to avoid no-mipmap GPU downscaling aliasing
//! - KDBX4 `CustomIcon` PNG rendering & normalization (128x128 PNG)
//! - Fallback to KeePassZ's pastel monogram placeholder (`ui_helpers::avatar_badge`)
//!
//! Strictly distinct from `app_icon` (OS desktop icon), `brand_icon` (KeePassZ's padlock mark),
//! and `ExtraIcons` (Lucide UI chrome controls).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::{
    AnyElement, Hsla, IntoElement as _, ParentElement as _, RenderImage, Styled as _, div, hsla,
    img, px, rgb,
};
use image::imageops::FilterType;
use image::{DynamicImage, Frame, GenericImageView as _, ImageBuffer, Rgba, RgbaImage};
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

/// Tile color grammar from `docs/ENTRY_ICON_DESIGN.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileTone {
    /// Vivid brand/category color fill (subtle inner ring in Dark Mode).
    Vivid { light: u32, dark: u32 },
    /// Black / ultra-dark brand tile (lifted to charcoal `#2E323B` + hairline in Dark Mode).
    DarkBrand { light: u32, dark: u32 },
    /// White tile in Light Mode (`#FFFFFF` + subtle dark hairline) -> elevated charcoal `#2C2F38` in Dark Mode.
    WhiteBase,
    /// Calm neutral monotone tile (`#EEF1F5` in Light, `#2B2E36` in Dark) for repeated icons without highlight noise.
    NeutralMonotone,
}

pub struct EntryIconSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub keywords: &'static str,
    pub kind: EntryIconKind,
    pub tone: TileTone,
    pub svg_bytes: &'static [u8],
    pub dark_svg_bytes: Option<&'static [u8]>,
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

    pub fn tile_hex_and_border(&self, dark: bool, selected: bool) -> (u32, Option<Hsla>) {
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
            TileTone::NeutralMonotone => {
                if dark {
                    (0x2B2E36, Some(hsla(0.0, 0.0, 1.0, 0.14)))
                } else {
                    (0xEEF1F5, Some(hsla(0.60, 0.45, 0.12, 0.09)))
                }
            }
        };
        let border = if selected {
            Some(hsla(0.0, 0.0, 1.0, 0.28))
        } else {
            base_border
        };
        (bg_hex, border)
    }

    pub fn glyph_bytes_for_theme(&self, dark: bool) -> &'static [u8] {
        if dark {
            self.dark_svg_bytes.unwrap_or(self.svg_bytes)
        } else {
            self.svg_bytes
        }
    }

    fn light_bg_hex_string(&self) -> String {
        let hex = match self.tone {
            TileTone::Vivid { light, .. } | TileTone::DarkBrand { light, .. } => light,
            TileTone::WhiteBase => 0xFFFFFF,
            TileTone::NeutralMonotone => 0xEEF1F5,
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
            dark_svg_bytes: None,
        }
    };
    ($id:literal, $label:literal, $kw:literal, $kind:expr, $tone:expr, dark_svg: $dark_file:literal) => {
        EntryIconSpec {
            id: $id,
            label: $label,
            keywords: $kw,
            kind: $kind,
            tone: $tone,
            svg_bytes: include_bytes!(concat!("../assets/entry-icons/", $id, ".svg")),
            dark_svg_bytes: Some(include_bytes!(concat!("../assets/entry-icons/", $dark_file))),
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
    // --- Batch 1: Tech, Dev, Cloud & SaaS ---
    entry_icon!(
        "box",
        "Box",
        "cloud storage file sync ボックス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0061D5,
            dark: 0x0E6CE0
        }
    ),
    entry_icon!(
        "proton",
        "Proton",
        "protonmail vpn pass drive mail privacy",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x6D4AFF,
            dark: 0x7554FF
        }
    ),
    entry_icon!(
        "nextcloud",
        "Nextcloud",
        "cloud storage selfhost sync",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0082C9,
            dark: 0x0D89CF
        }
    ),
    entry_icon!(
        "firefox",
        "Firefox",
        "mozilla browser sync ファイアフォックス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF7139,
            dark: 0xF06B35
        }
    ),
    entry_icon!(
        "bitwarden",
        "Bitwarden",
        "password manager vault",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x175DDC,
            dark: 0x2167E6
        }
    ),
    entry_icon!(
        "gitlab",
        "GitLab",
        "git code dev repo ci",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFC6D26,
            dark: 0xED6824
        }
    ),
    entry_icon!(
        "bitbucket",
        "Bitbucket",
        "git code dev repo atlassian",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0052CC,
            dark: 0x1360D6
        }
    ),
    entry_icon!(
        "perplexity",
        "Perplexity",
        "ai search llm",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x20808D,
            dark: 0x238C99
        }
    ),
    entry_icon!(
        "openrouter",
        "OpenRouter",
        "ai llm api router",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1F2328,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "deepseek",
        "DeepSeek",
        "ai llm chat",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x4D6BFE,
            dark: 0x5270FF
        }
    ),
    entry_icon!(
        "vercel",
        "Vercel",
        "cloud hosting nextjs deploy",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x14171A,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "netlify",
        "Netlify",
        "cloud hosting deploy web",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00AD9F,
            dark: 0x0CA699
        }
    ),
    entry_icon!(
        "heroku",
        "Heroku",
        "cloud paas hosting dev",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x430098,
            dark: 0x581BB0
        }
    ),
    entry_icon!(
        "oracle-cloud",
        "Oracle Cloud",
        "oci cloud server vps オラクル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xC74634,
            dark: 0xCF4E3C
        }
    ),
    entry_icon!(
        "vultr",
        "Vultr",
        "cloud vps server hosting",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x007BFC,
            dark: 0x1483FA
        }
    ),
    entry_icon!(
        "docker",
        "Docker",
        "docker hub container devops",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1D63ED,
            dark: 0x246BF2
        }
    ),
    entry_icon!(
        "npm",
        "npm",
        "node javascript package registry",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCB3837,
            dark: 0xD14140
        }
    ),
    entry_icon!(
        "jetbrains",
        "JetBrains",
        "ide intellij rustrover pycharm",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1F2328,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "atlassian",
        "Atlassian",
        "jira confluence trello dev",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0052CC,
            dark: 0x1360D6
        }
    ),
    entry_icon!(
        "datadog",
        "Datadog",
        "monitoring observability logs metrics",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x632CA6,
            dark: 0x7038B5
        }
    ),
    entry_icon!(
        "pagerduty",
        "PagerDuty",
        "oncall alert incident ops",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x06AC38,
            dark: 0x0FA83D
        }
    ),
    entry_icon!(
        "tailscale",
        "Tailscale",
        "vpn mesh wireguard network",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1D1E22,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "figma",
        "Figma",
        "design ui prototype フィグマ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1E1E1E,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "linear",
        "Linear",
        "issue tracker project dev",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x5E6AD2,
            dark: 0x6370DB
        }
    ),
    entry_icon!(
        "zoom",
        "Zoom",
        "video meeting conference ズーム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0B5CFF,
            dark: 0x1C66FA
        }
    ),
    entry_icon!(
        "adobe",
        "Adobe",
        "creative cloud photoshop acrobat アドビ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEB1000,
            dark: 0xE32012
        }
    ),
    entry_icon!(
        "canva",
        "Canva",
        "design graphics キャンバ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00C4CC,
            dark: 0x07B8BF
        }
    ),
    entry_icon!(
        "evernote",
        "Evernote",
        "notes memo エバーノート",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00A82D,
            dark: 0x08A332
        }
    ),
    entry_icon!(
        "deepl",
        "DeepL",
        "translate translation 翻訳",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0F2B46,
            dark: 0x1A3D5E
        }
    ),
    entry_icon!(
        "grammarly",
        "Grammarly",
        "writing english grammar",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x15C39A,
            dark: 0x15B891
        }
    ),
    entry_icon!(
        "docusign",
        "DocuSign",
        "signature contract pdf 電子署名",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x4C00FF,
            dark: 0x5C1AFF
        }
    ),
    entry_icon!(
        "zendesk",
        "Zendesk",
        "support helpdesk ticket",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x03363D,
            dark: 0x124A52
        }
    ),
    entry_icon!(
        "wordpress",
        "WordPress",
        "blog cms website ワードプレス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x21759B,
            dark: 0x267FA8
        }
    ),
    entry_icon!(
        "indeed",
        "Indeed",
        "jobs career recruitment インディード 求人",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x2164F3,
            dark: 0x2A6CF5
        }
    ),
    // --- Batch 2: JP Dev/Work, Social/Media & Entertainment ---
    entry_icon!(
        "qiita",
        "Qiita",
        "tech blog dev japan キータ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x55C500,
            dark: 0x4FB500
        }
    ),
    entry_icon!(
        "zenn",
        "Zenn",
        "tech blog dev book ゼン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x3EA8FF,
            dark: 0x2B94EB
        }
    ),
    entry_icon!(
        "connpass",
        "connpass",
        "tech event meetup コンパス 勉強会",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xC82900,
            dark: 0xC82900
        }
    ),
    entry_icon!(
        "atcoder",
        "AtCoder",
        "competitive programming contest アットコーダー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1C1E24,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "nulab",
        "Nulab",
        "backlog cacoo project ヌーラボ バックログ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x59607A,
            dark: 0x5E6682
        }
    ),
    entry_icon!(
        "smarthr",
        "SmartHR",
        "hr payroll work スマートHR 労務",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00C4CC,
            dark: 0x00B2BA
        }
    ),
    entry_icon!(
        "jobcan",
        "ジョブカン",
        "jobcan attendance work 勤怠 経費",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0078E8,
            dark: 0x0A7FE8
        }
    ),
    entry_icon!(
        "freee",
        "freee",
        "accounting tax finance 会計 確定申告 フリー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x2864F0,
            dark: 0x2E6AF2
        }
    ),
    entry_icon!(
        "instagram",
        "Instagram",
        "photo sns meta インスタ インスタグラム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE4405F,
            dark: 0xDE3D5B
        }
    ),
    entry_icon!(
        "facebook",
        "Facebook",
        "meta sns フェイスブック",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1877F2,
            dark: 0x1E7AF0
        }
    ),
    entry_icon!(
        "threads",
        "Threads",
        "meta sns スレッズ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "linkedin",
        "LinkedIn",
        "career business sns リンクトイン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0A66C2,
            dark: 0x146EC7
        }
    ),
    entry_icon!(
        "reddit",
        "Reddit",
        "forum community sns レディット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF4500,
            dark: 0xF04405
        }
    ),
    entry_icon!(
        "bluesky",
        "Bluesky",
        "bsky sns ブルースカイ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0085FF,
            dark: 0x0F8AFF
        }
    ),
    entry_icon!(
        "telegram",
        "Telegram",
        "chat messenger テレグラム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x26A5E4,
            dark: 0x26A5E4
        }
    ),
    entry_icon!(
        "note-jp",
        "note",
        "blog article media ノート",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x181A1F,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "hatena",
        "はてな",
        "hatena bookmark blog はてブ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00A4DE,
            dark: 0x0098CE
        }
    ),
    entry_icon!(
        "pixiv",
        "pixiv",
        "illustration art booth fanbox ピクシブ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0096FA,
            dark: 0x008CEB
        }
    ),
    entry_icon!(
        "ameba",
        "Ameba",
        "ameblo blog アメーバ アメブロ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x2D8C3C,
            dark: 0x2E913E
        }
    ),
    entry_icon!(
        "skeb",
        "Skeb",
        "commission art illustration スケブ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x28837F,
            dark: 0x2B8C88
        }
    ),
    entry_icon!(
        "nikkei",
        "日本経済新聞",
        "nikkei news paper 日経",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x003E7E,
            dark: 0x0A4C8F
        }
    ),
    entry_icon!(
        "nhk",
        "NHK",
        "nhk plus tv news エヌエイチケイ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x005BAC,
            dark: 0x0A64B5
        }
    ),
    entry_icon!(
        "disney-plus",
        "Disney+",
        "disneyplus video streaming movie ディズニープラス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0E3B8A,
            dark: 0x1447A0
        }
    ),
    entry_icon!(
        "hulu",
        "Hulu",
        "happyon video streaming フールー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111417,
            dark: 0x2A2F38
        }
    ),
    entry_icon!(
        "unext",
        "U-NEXT",
        "video movie anime streaming ユーネクスト",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "abema",
        "ABEMA",
        "abematv video tv anime アベマ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37
        }
    ),
    entry_icon!(
        "tver",
        "TVer",
        "tv video streaming ティーバー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0095EB,
            dark: 0x008CE0
        }
    ),
    entry_icon!(
        "radiko",
        "radiko",
        "radio audio ラジコ ラジオ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00A0E9,
            dark: 0x0095DB
        }
    ),
    entry_icon!(
        "niconico",
        "ニコニコ",
        "niconico nicovideo video live ニコ動",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x252525,
            dark: 0x32363F
        }
    ),
    entry_icon!(
        "twitch",
        "Twitch",
        "live stream gaming ツイッチ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x9146FF,
            dark: 0x9146FF
        }
    ),
    entry_icon!(
        "soundcloud",
        "SoundCloud",
        "music audio streaming サウンドクラウド",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF5500,
            dark: 0xF05305
        }
    ),
    entry_icon!(
        "dmm",
        "DMM",
        "dmm books games fanza",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x181A1F,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "steam",
        "Steam",
        "valve pc gaming store スチーム",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1B2838,
            dark: 0x273A50
        }
    ),
    entry_icon!(
        "nintendo",
        "Nintendo",
        "switch game account 任天堂 ニンテンドー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xE01424
        }
    ),
    // --- Batch 3: Gaming, Tickets, Books, EC & Delivery ---
    entry_icon!(
        "playstation",
        "PlayStation",
        "psn sony ps5 gaming プレイステーション",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x003791,
            dark: 0x0844A6
        }
    ),
    entry_icon!(
        "xbox",
        "Xbox",
        "game pass microsoft gaming エックスボックス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x107C10,
            dark: 0x138713
        }
    ),
    entry_icon!(
        "epicgames",
        "Epic Games",
        "fortnite unreal gaming store エピック",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1C1E24,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "ea",
        "EA",
        "electronic arts origin apex gaming",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x181A1F,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "vrchat",
        "VRChat",
        "vr metaverse social gaming",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1868DB,
            dark: 0x1F6FE0
        }
    ),
    entry_icon!(
        "pia",
        "チケットぴあ",
        "pia ticket live concert ぴあ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1D56B8,
            dark: 0x2260C8
        }
    ),
    entry_icon!(
        "eplus",
        "イープラス",
        "eplus e+ ticket live concert",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE44D93,
            dark: 0xDC468C
        }
    ),
    entry_icon!(
        "l-tike",
        "ローチケ",
        "ltike lawson ticket live concert ローソンチケット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0068B7,
            dark: 0x0A73C4
        }
    ),
    entry_icon!(
        "bookwalker",
        "BOOK☆WALKER",
        "bookwalker ebook manga novel 電子書籍 ブックウォーカー",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "bookwalker-dark.svg"
    ),
    entry_icon!(
        "zozotown",
        "ZOZOTOWN",
        "zozo fashion shopping ゾゾタウン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "yodobashi",
        "ヨドバシ",
        "yodobashi camera electronics shopping ヨドバシカメラ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD80011,
            dark: 0xD81423
        }
    ),
    entry_icon!(
        "biccamera",
        "ビックカメラ",
        "biccamera electronics shopping",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD90B17,
            dark: 0xD91A25
        }
    ),
    entry_icon!(
        "uniqlo",
        "UNIQLO",
        "fashion clothing shopping ユニクロ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xED1C24,
            dark: 0xE61E26
        }
    ),
    entry_icon!(
        "muji",
        "無印良品",
        "muji shopping lifestyle ムジ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7F0019,
            dark: 0x8E0D26
        }
    ),
    entry_icon!(
        "ikea",
        "IKEA",
        "furniture home shopping イケア",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0058A3,
            dark: 0x0A63B0
        }
    ),
    entry_icon!(
        "nitori",
        "ニトリ",
        "nitori furniture home shopping",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x009E96,
            dark: 0x00948C
        }
    ),
    entry_icon!(
        "aliexpress",
        "AliExpress",
        "shopping ec china アリエク アリエクスプレス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF3B4E,
            dark: 0xF03749
        }
    ),
    entry_icon!(
        "ebay",
        "eBay",
        "auction shopping ec イーベイ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "shein",
        "SHEIN",
        "fashion shopping ec シーイン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "yamato",
        "ヤマト運輸",
        "kuroneko yamato delivery parcel クロネコヤマト 宅急便",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF5C400,
            dark: 0xE8BA00
        }
    ),
    entry_icon!(
        "japanpost",
        "日本郵便",
        "japan post mail parcel 郵便局 ゆうパック",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCC0000,
            dark: 0xCC1414
        }
    ),
    entry_icon!(
        "kakaku",
        "価格.com",
        "kakaku price review shopping カカクコム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0B2485,
            dark: 0x1A379E
        }
    ),
    // --- Batch 4: Finance, JP Banks, Crypto, Travel, Telecom & Utilities ---
    entry_icon!(
        "wise",
        "Wise",
        "transferwise money currency bank ワイズ 送金",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x9FE870,
            dark: 0x95DE66
        }
    ),
    entry_icon!(
        "revolut",
        "Revolut",
        "money card bank finance レボリュート",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x191C1F,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "moneyforward",
        "マネーフォワード",
        "moneyforward budget finance accounting 家計簿",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF07800,
            dark: 0xE67200
        }
    ),
    entry_icon!(
        "sbi-netbank",
        "住信SBIネット銀行",
        "netbk neobank sbi bank 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0086D1,
            dark: 0x088DD6
        }
    ),
    entry_icon!(
        "sbi-sec",
        "SBI証券",
        "sbisec stock investment nisa 証券",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x003B8E,
            dark: 0x0E4CA3
        }
    ),
    entry_icon!(
        "mufg",
        "三菱UFJ銀行",
        "mufg bank finance 三菱 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xDF1626
        }
    ),
    entry_icon!(
        "mizuho",
        "みずほ銀行",
        "mizuho bank direct finance 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x001C71,
            dark: 0x123294
        }
    ),
    entry_icon!(
        "jp-bank",
        "ゆうちょ銀行",
        "jp-bank yucho bank japanpost 銀行 郵貯",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x009944,
            dark: 0x069E4A
        }
    ),
    entry_icon!(
        "saison",
        "セゾンカード",
        "saison netanswer credit card クレジットカード",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x003893,
            dark: 0x0A46A3
        }
    ),
    entry_icon!(
        "bitflyer",
        "bitFlyer",
        "crypto bitcoin exchange ビットフライヤー 暗号資産",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "coincheck",
        "Coincheck",
        "crypto bitcoin exchange コインチェック 暗号資産",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x16BFA8,
            dark: 0x15B59F
        }
    ),
    entry_icon!(
        "binance",
        "Binance",
        "crypto bitcoin exchange バイナンス 暗号資産",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x181A20,
            dark: 0x2C303A
        }
    ),
    entry_icon!(
        "bitbank",
        "bitbank",
        "crypto bitcoin exchange ビットバンク 暗号資産",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "bitbank-dark.svg"
    ),
    entry_icon!(
        "ana",
        "ANA",
        "airline flight travel mileage 全日空 飛行機",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x11227D,
            dark: 0x182E96
        }
    ),
    entry_icon!(
        "jal",
        "JAL",
        "japan airlines flight travel mileage 日本航空 飛行機",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCC0000,
            dark: 0xD11515
        }
    ),
    entry_icon!(
        "jr-east",
        "JR東日本",
        "ekinet jrepoint suica train えきねっと スイカ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x008D42,
            dark: 0x069449
        }
    ),
    entry_icon!(
        "smart-ex",
        "スマートEX",
        "jr central shinkansen train 新幹線 JR東海",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x004C97,
            dark: 0x0C5AA8
        }
    ),
    entry_icon!(
        "airbnb",
        "Airbnb",
        "travel hotel stay エアビー 民泊",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF5A5F,
            dark: 0xF25257
        }
    ),
    entry_icon!(
        "booking",
        "Booking.com",
        "travel hotel stay ブッキング ホテル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x003580,
            dark: 0x0C4596
        }
    ),
    entry_icon!(
        "trip",
        "Trip.com",
        "travel flight hotel トリップ 旅行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x287DFA,
            dark: 0x287DFA
        }
    ),
    entry_icon!(
        "jalan",
        "じゃらん",
        "jalan travel hotel recruit 旅行 ホテル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6B00,
            dark: 0xF06500
        }
    ),
    entry_icon!(
        "uber",
        "Uber",
        "ubereats taxi delivery ウーバー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "docomo",
        "docomo",
        "d-account ahamo mobile carrier ドコモ アハモ dアカウント",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCC0033,
            dark: 0xD41343
        }
    ),
    entry_icon!(
        "au",
        "au",
        "kddi auone mobile carrier エーユー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEB5505,
            dark: 0xE65407
        }
    ),
    entry_icon!(
        "povo",
        "povo",
        "kddi mobile sim ポヴォ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFE600,
            dark: 0xF2DA00
        }
    ),
    entry_icon!(
        "softbank",
        "SoftBank",
        "mobile carrier ソフトバンク",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x58606B,
            dark: 0x5E6673
        }
    ),
    entry_icon!(
        "linemo",
        "LINEMO",
        "mobile sim ラインモ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00C83C,
            dark: 0x05BF3D
        }
    ),
    entry_icon!(
        "iijmio",
        "IIJmio",
        "mvno mobile sim アイアイジェイミオ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xDF3482,
            dark: 0xD9327E
        }
    ),
    entry_icon!(
        "tepco",
        "東京電力",
        "tepco electric power utility 電気 テプコ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xDF1626
        }
    ),
    entry_icon!(
        "tokyo-gas",
        "東京ガス",
        "tokyo-gas gas utility ガス",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "tokyo-gas-dark.svg"
    ),
    // --- Categories ---
    entry_icon!(
        "card-visa",
        "Visa",
        "credit card payment ビザ クレジットカード",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x173B8C,
            dark: 0x1E46A0
        }
    ),
    entry_icon!(
        "card-mastercard",
        "Mastercard",
        "credit card payment マスターカード クレジットカード",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0xF08519,
            dark: 0xE07B16
        }
    ),
    entry_icon!(
        "card-jcb",
        "JCB",
        "credit card payment クレジットカード",
        EntryIconKind::Category,
        TileTone::NeutralMonotone,
        dark_svg: "card-jcb-dark.svg"
    ),
    entry_icon!(
        "card-amex",
        "Amex",
        "american express credit card アメックス クレジットカード",
        EntryIconKind::Category,
        TileTone::Vivid {
            light: 0x006FCF,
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

pub fn entry_icon_radius(size_px: f32) -> f32 {
    (size_px * 0.24).clamp(6.0, 12.0)
}

pub fn icon_device_px(size_px: f32, scale_factor: f32) -> u32 {
    (size_px * scale_factor).round().clamp(16.0, 256.0) as u32
}

fn hex_to_rgb8(hex: u32) -> (u8, u8, u8) {
    (
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

/// Convert a solid-background premultiplied RGBA pixmap into GPUI's BGRA `RenderImage`.
fn opaque_pixmap_to_render_image(pixmap: tiny_skia::Pixmap) -> Option<Arc<RenderImage>> {
    let w = pixmap.width();
    let h = pixmap.height();
    let mut data = pixmap.take();
    for px in data.chunks_exact_mut(4) {
        // Alpha is 255 everywhere because the pixmap is filled with an opaque tile color first,
        // so premultiplied RGBA -> straight BGRA is an exact R<->B channel swap with zero halo.
        px.swap(0, 2);
    }
    let buf = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(w, h, data)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buf)])))
}

/// Rasterize a built-in EntryIcon directly onto its tile background at exact 1:1 device pixels
/// (cached by `(id, bg_hex, device_px)`). Eliminates both GPUI no-mipmap downscaling aliasing
/// and transparent-edge dark halos.
fn builtin_render_image(
    spec: &'static EntryIconSpec,
    bg_hex: u32,
    dark: bool,
    device_px: u32,
) -> Option<Arc<RenderImage>> {
    static CACHE: OnceLock<Mutex<HashMap<(&'static str, u32, bool, u32), Arc<RenderImage>>>> =
        OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (spec.id, bg_hex, dark, device_px);
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&key)
    {
        return Some(hit.clone());
    }

    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(spec.glyph_bytes_for_theme(dark), &opts).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(device_px, device_px)?;
    let (r, g, b) = hex_to_rgb8(bg_hex);
    pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));

    let sx = device_px as f32 / tree.size().width().max(1.0);
    let sy = device_px as f32 / tree.size().height().max(1.0);
    resvg::render(&tree, tiny_skia::Transform::from_scale(sx, sy), &mut pixmap.as_mut());

    let rendered = opaque_pixmap_to_render_image(pixmap)?;
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, rendered.clone());
    }
    Some(rendered)
}

/// Decode and Lanczos3-scale raw KDBX4 custom icon bytes into an exact `device_px x device_px`
/// BGRA `RenderImage` composited cleanly onto `tile_bg_hex`.
pub fn custom_render_image_from_kdbx_bytes(
    bytes: &[u8],
    tile_bg_hex: u32,
    device_px: u32,
) -> Option<Arc<RenderImage>> {
    if bytes.is_empty() {
        return None;
    }

    // Handle SVG custom icons directly at exact device pixels.
    if is_svg_bytes(bytes) {
        let opts = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_data(bytes, &opts).ok()?;
        let mut pixmap = tiny_skia::Pixmap::new(device_px, device_px)?;
        let (r, g, b) = hex_to_rgb8(tile_bg_hex);
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
        let w = tree.size().width().max(1.0);
        let h = tree.size().height().max(1.0);
        let scale = device_px as f32 / w.max(h);
        let dx = (device_px as f32 - w * scale) * 0.5;
        let dy = (device_px as f32 - h * scale) * 0.5;
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        return opaque_pixmap_to_render_image(pixmap);
    }

    let decoded = image::load_from_memory(bytes).ok()?;
    let (w, h) = decoded.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let resized = if w == device_px && h == device_px {
        decoded.to_rgba8()
    } else {
        decoded
            .resize_exact(device_px, device_px, FilterType::Lanczos3)
            .to_rgba8()
    };

    let (br, bg, bb) = hex_to_rgb8(tile_bg_hex);
    let mut bgra = RgbaImage::new(device_px, device_px);
    for (x, y, px) in resized.enumerate_pixels() {
        let a = px[3] as u32;
        let inv = 255 - a;
        let r = ((px[0] as u32 * a + br as u32 * inv + 127) / 255) as u8;
        let g = ((px[1] as u32 * a + bg as u32 * inv + 127) / 255) as u8;
        let b = ((px[2] as u32 * a + bb as u32 * inv + 127) / 255) as u8;
        bgra.put_pixel(x, y, Rgba([b, g, r, 255]));
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(bgra)])))
}

pub fn custom_tile_bg_hex(dark: bool) -> u32 {
    if dark { 0x2C2F38 } else { 0xFFFFFF }
}

/// Render a curated built-in `EntryIconSpec` at exact 1:1 device pixels inside KeePassZ's rounded tile.
pub fn render_builtin_entry_icon(
    spec: &'static EntryIconSpec,
    size_px: f32,
    scale_factor: f32,
    dark: bool,
    selected: bool,
) -> AnyElement {
    let (bg_hex, border) = spec.tile_hex_and_border(dark, selected);
    let radius = entry_icon_radius(size_px);
    let device_px = icon_device_px(size_px, scale_factor);
    let rendered = builtin_render_image(spec, bg_hex, dark, device_px);

    let mut tile = div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(radius))
        .bg(rgb(bg_hex))
        .flex_shrink_0();

    if let Some(render_img) = rendered {
        tile = tile.child(
            img(render_img)
                .w(px(size_px))
                .h(px(size_px))
                .rounded(px(radius)),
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

/// Render a pre-scaled KDBX4 custom `RenderImage` inside KeePassZ's rounded badge frame.
pub fn render_custom_entry_icon(
    image: Arc<RenderImage>,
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
    let tile_bg = rgb(custom_tile_bg_hex(dark));

    div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(radius))
        .bg(tile_bg)
        .flex_shrink_0()
        .child(
            img(image)
                .w(px(size_px))
                .h(px(size_px))
                .rounded(px(radius)),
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
    scale_factor: f32,
    dark: bool,
    selected: bool,
    custom_image: Option<Arc<RenderImage>>,
) -> AnyElement {
    match icon {
        EntryIcon::BuiltIn(id) => {
            if let Some(spec) = find_entry_icon(id) {
                return render_builtin_entry_icon(spec, size_px, scale_factor, dark, selected);
            }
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

fn is_svg_bytes(bytes: &[u8]) -> bool {
    let Ok(head) = std::str::from_utf8(&bytes[..bytes.len().min(256)]) else {
        return false;
    };
    head.contains("<svg")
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
    let border = if matches!(spec.tone, TileTone::WhiteBase | TileTone::NeutralMonotone) {
        r#"<rect x="0.75" y="0.75" width="62.5" height="62.5" rx="14.86" fill="none" stroke="rgba(15,23,42,0.12)" stroke-width="1.5"/>"#
    } else {
        ""
    };
    let full_svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64" width="{s}" height="{s}"><defs><clipPath id="kpz-tile-clip"><rect x="0" y="0" width="64" height="64" rx="15.36"/></clipPath></defs><g clip-path="url(#kpz-tile-clip)"><rect x="0" y="0" width="64" height="64" fill="{bg}"/>{glyph_inner}</g>{border}</svg>"#,
        s = KDBX_ICON_SIZE
    );

    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(&full_svg, &opts).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(KDBX_ICON_SIZE, KDBX_ICON_SIZE)?;
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    pixmap.encode_png().ok()
}

/// Decode and normalize a user-selected local image file into a crisp 128x128 PNG for KDBX4 storage.
pub fn normalize_local_image_to_png(raw_bytes: &[u8]) -> Result<Vec<u8>, String> {
    if raw_bytes.is_empty() {
        return Err("Selected file is empty.".into());
    }
    if raw_bytes.len() > MAX_UPLOAD_BYTES {
        return Err("Image file is too large (max 10 MB).".into());
    }

    if is_svg_bytes(raw_bytes) {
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
    fn every_builtin_icon_rasterizes_to_valid_png_and_device_render_image() {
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

            // Also verify exact 1:1 device-pixel RenderImage for 36px@2x (72px) in both Light & Dark
            for dark in [false, true] {
                let (bg_hex, _) = spec.tile_hex_and_border(dark, false);
                let ri = builtin_render_image(spec, bg_hex, dark, 72)
                    .unwrap_or_else(|| panic!("failed to build RenderImage for `{}`", spec.id));
                assert_eq!(ri.size(0).width.0, 72);
                assert_eq!(ri.size(0).height.0, 72);
            }
        }
    }

    #[test]
    fn normalizes_opaque_and_transparent_images_to_128px_png() {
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
