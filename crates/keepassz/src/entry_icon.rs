//! Password entry visual badges (`EntryIcon`):
//! - Curated flat Service Icons & Category Icons (see `docs/entry-icon-design.md`)
//! - Exact 1:1 device-pixel rasterization (`RenderImage`) to avoid no-mipmap GPU downscaling aliasing,
//!   done in the background (`IconCache`)
//! - KDBX4 `CustomIcon` PNG rendering & normalization (128x128 PNG)
//! - Fallback to KeePassZ's pastel monogram placeholder (`ui_helpers::avatar_badge`)
//!
//! Strictly distinct from `app_icon` (OS desktop icon), `brand_icon` (KeePassZ's padlock mark),
//! and `ExtraIcons` (Lucide UI chrome controls).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon};
use gpui_kit::{
    AnyElement, App, IntoElement, ParentElement as _, PathBuilder, RenderImage, RenderOnce,
    SharedString, Styled as _, Task, Window, canvas, div, img, point, px, rgb,
};
use image::imageops::FilterType;
use image::{DynamicImage, Frame, GenericImageView as _, ImageBuffer, Rgba, RgbaImage};
use keepassz_core::{EntryIcon, Vault};
use uuid::Uuid;

use crate::ui_helpers::{avatar_badge, avatar_badge_selected};

const MAX_UPLOAD_BYTES: usize = 10 * 1024 * 1024;
const MAX_SOURCE_DIM: u32 = 8192;
const KDBX_ICON_SIZE: u32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryIconKind {
    Service,
    Category,
}

/// Tile color grammar from `docs/entry-icon-design.md`.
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

    pub fn tile_hex_and_border_rgba(&self, dark: bool, selected: bool) -> (u32, Option<[u8; 4]>) {
        let (bg_hex, base_border) = match self.tone {
            TileTone::Vivid { light, dark: d } => {
                if dark {
                    (d, Some([255, 255, 255, 31]))
                } else {
                    (light, None)
                }
            }
            TileTone::DarkBrand { light, dark: d } => {
                if dark {
                    (d, Some([255, 255, 255, 41]))
                } else {
                    (light, None)
                }
            }
            TileTone::WhiteBase => {
                if dark {
                    (0x2C2F38, Some([255, 255, 255, 36]))
                } else {
                    (0xFFFFFF, Some([17, 24, 44, 26]))
                }
            }
            TileTone::NeutralMonotone => {
                if dark {
                    (0x2B2E36, Some([255, 255, 255, 36]))
                } else {
                    (0xEEF1F5, Some([17, 24, 44, 23]))
                }
            }
        };
        let border = if selected {
            Some([255, 255, 255, 71])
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

    fn light_bg_hex(&self) -> u32 {
        match self.tone {
            TileTone::Vivid { light, .. } | TileTone::DarkBrand { light, .. } => light,
            TileTone::WhiteBase => 0xFFFFFF,
            TileTone::NeutralMonotone => 0xEEF1F5,
        }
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
            dark_svg_bytes: Some(include_bytes!(concat!(
                "../assets/entry-icons/",
                $dark_file
            ))),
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
        TileTone::WhiteBase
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
            light: 0x03080A,
            dark: 0x1F2328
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
        TileTone::WhiteBase,
        dark_svg: "grammarly-dark.svg"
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
        TileTone::WhiteBase,
        dark_svg: "kakaku-dark.svg"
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
        TileTone::WhiteBase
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
            light: 0x2142FF,
            dark: 0x2142FF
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
    // --- Batch 5-9: Expanded Services & JP Ecosystem (117) ---
    entry_icon!(
        "airtable",
        "Airtable",
        "database spreadsheet nocode エアテーブル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x18BFFF,
            dark: 0x14A8E0,
        }
    ),
    entry_icon!(
        "asana",
        "Asana",
        "project task management アサナ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF06A6A,
            dark: 0xDF5E5E,
        }
    ),
    entry_icon!(
        "clickup",
        "ClickUp",
        "project task management クリックアップ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7B68EE,
            dark: 0x6D5AD9,
        }
    ),
    entry_icon!(
        "trello",
        "Trello",
        "kanban board task トレロ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0052CC,
            dark: 0x0047B3,
        }
    ),
    entry_icon!(
        "miro",
        "Miro",
        "whiteboard diagram collaboration ミロ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFD02F,
            dark: 0xE6BA27,
        }
    ),
    entry_icon!(
        "todoist",
        "Todoist",
        "todo task list トゥドゥイスト",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE44332,
            dark: 0xCC3B2B,
        }
    ),
    entry_icon!(
        "obsidian",
        "Obsidian",
        "markdown notes knowledge オブシディアン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7C3AED,
            dark: 0x6D31D4,
        }
    ),
    entry_icon!(
        "postman",
        "Postman",
        "api client dev ポストマン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6C37,
            dark: 0xE65F2E,
        }
    ),
    entry_icon!(
        "grafana",
        "Grafana",
        "monitoring dashboard metrics グラファナ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF46800,
            dark: 0xDB5D00,
        }
    ),
    entry_icon!(
        "sentry",
        "Sentry",
        "error monitoring crash 開発 セントリー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x362D59,
            dark: 0x42376B,
        }
    ),
    entry_icon!(
        "supabase",
        "Supabase",
        "postgres backend baas データベース",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1C1C1C,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "neon",
        "Neon",
        "serverless postgres database ネオン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "railway",
        "Railway",
        "cloud deploy hosting paas レイルウェイ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "render",
        "Render",
        "cloud deploy hosting paas レンダー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "flyio",
        "Fly.io",
        "cloud hosting edge container フライ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7B3FE4,
            dark: 0x6D36CC,
        }
    ),
    entry_icon!(
        "digitalocean",
        "DigitalOcean",
        "vps cloud droplet デジタルオーシャン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0080FF,
            dark: 0x0071E0,
        }
    ),
    entry_icon!(
        "hetzner",
        "Hetzner",
        "vps cloud server hosting ヘッツナー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD50C2D,
            dark: 0xBD0A27,
        }
    ),
    entry_icon!(
        "linode",
        "Linode",
        "akamai cloud vps server リノード",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00A95C,
            dark: 0x009450,
        }
    ),
    entry_icon!(
        "fastly",
        "Fastly",
        "cdn edge cloud ファストリー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF282D,
            dark: 0xE32227,
        }
    ),
    entry_icon!(
        "pypi",
        "PyPI",
        "python package index pip パイパイ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x006DAD,
            dark: 0x005F96,
        }
    ),
    entry_icon!(
        "huggingface",
        "Hugging Face",
        "ai ml models hub ハギングフェイス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFD21E,
            dark: 0xE6BC19,
        }
    ),
    entry_icon!(
        "mistral",
        "Mistral AI",
        "ai llm le chat ミストラル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF54E00,
            dark: 0xDB4500,
        }
    ),
    entry_icon!(
        "namecheap",
        "Namecheap",
        "domain registrar dns ネームチープ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xDE3723,
            dark: 0xC7301E,
        }
    ),
    entry_icon!(
        "mega",
        "MEGA",
        "cloud storage encrypted メガ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD9272E,
            dark: 0xC22128,
        }
    ),
    entry_icon!(
        "fastmail",
        "Fastmail",
        "email webmail calendar ファストメール",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x234077,
            dark: 0x1F396B,
        }
    ),
    entry_icon!(
        "nordvpn",
        "NordVPN",
        "vpn privacy security ノードVPN",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x4687FF,
            dark: 0x3B77E6,
        }
    ),
    entry_icon!(
        "mullvad",
        "Mullvad VPN",
        "vpn privacy security マルバド",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1B2E43,
            dark: 0x253D58,
        }
    ),
    entry_icon!(
        "signal",
        "Signal",
        "messenger chat pin シグナル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x3A76F0,
            dark: 0x3267D4,
        }
    ),
    entry_icon!(
        "whatsapp",
        "WhatsApp",
        "messenger chat pin ワッツアップ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x25D366,
            dark: 0x20BA59,
        }
    ),
    entry_icon!(
        "pinterest",
        "Pinterest",
        "image board design ピンタレスト",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60023,
            dark: 0xCC001F,
        }
    ),
    entry_icon!(
        "tiktok",
        "TikTok",
        "video short sns ティックトック",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "bandcamp",
        "Bandcamp",
        "music indie audio バンドキャンプ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1DA0C3,
            dark: 0x1A90B0,
        }
    ),
    entry_icon!(
        "dazn",
        "DAZN",
        "sports streaming video ダゾーン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x0C161C,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "etsy",
        "Etsy",
        "handmade marketplace shopping エッツィー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF16521,
            dark: 0xD9591C,
        }
    ),
    entry_icon!(
        "temu",
        "Temu",
        "shopping ec marketplace テム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFB7701,
            dark: 0xE06A00,
        }
    ),
    entry_icon!(
        "costco",
        "Costco",
        "warehouse wholesale shopping コストコ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "starbucks",
        "Starbucks",
        "coffee cafe card スターバックス スタバ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00704A,
            dark: 0x006140,
        }
    ),
    entry_icon!(
        "expedia",
        "Expedia",
        "travel hotel flight エクスペディア",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFCD000,
            dark: 0xE3BA00,
        }
    ),
    entry_icon!(
        "agoda",
        "Agoda",
        "travel hotel booking アゴダ",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "agoda-dark.svg"
    ),
    entry_icon!(
        "coinbase",
        "Coinbase",
        "crypto exchange bitcoin コインベース",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0052FF,
            dark: 0x0049E5,
        }
    ),
    entry_icon!(
        "kraken",
        "Kraken",
        "crypto exchange bitcoin クラーケン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x5741D9,
            dark: 0x4D39C2,
        }
    ),
    entry_icon!(
        "ibkr",
        "Interactive Brokers",
        "brokerage stocks trading インタラクティブブローカーズ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "battlenet",
        "Battle.net",
        "blizzard game バトルネット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x009AE4,
            dark: 0x0089CC,
        }
    ),
    entry_icon!(
        "riot",
        "Riot Games",
        "valorant lol game ライアット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD32936,
            dark: 0xBC232F,
        }
    ),
    entry_icon!(
        "roblox",
        "Roblox",
        "game platform ロブロックス",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "ubisoft",
        "Ubisoft",
        "uplay connect game ユービーアイソフト",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "gog",
        "GOG.com",
        "drm-free pc game ジーオージー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7B2CBF,
            dark: 0x6C26A8,
        }
    ),
    entry_icon!(
        "itchio",
        "itch.io",
        "indie pc game イッチ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFA5C5C,
            dark: 0xE05151,
        }
    ),
    entry_icon!(
        "nexusmods",
        "Nexus Mods",
        "pc game mods ネクサスモッズ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xDA8E35,
            dark: 0xC47E2E,
        }
    ),
    entry_icon!(
        "hoyoverse",
        "HoYoverse",
        "genshin star rail game ホヨバース 原神",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x141926,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "square-enix",
        "SQUARE ENIX",
        "ff14 dqx game スクウェア・エニックス スクエニ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "capcom",
        "CAPCOM",
        "capcom id game カプコン",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "capcom-dark.svg"
    ),
    entry_icon!(
        "bandai-namco",
        "Bandai Namco",
        "bandai namco id game バンダイナムコ バンナム",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "sakura",
        "さくらインターネット",
        "sakura internet vps server hosting レンタルサーバー",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "conoha",
        "ConoHa",
        "gmo vps wing server コノハ レンタルサーバー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1BB3E5,
            dark: 0x179FCC,
        }
    ),
    entry_icon!(
        "xserver",
        "Xserver",
        "rental server domain エックスサーバー",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "xserver-dark.svg"
    ),
    entry_icon!(
        "onamae",
        "お名前.com",
        "onamae gmo domain registrar ドメイン",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "onamae-dark.svg"
    ),
    entry_icon!(
        "muumuu",
        "ムームードメイン",
        "muumuu domain registrar ドメイン",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "muumuu-dark.svg"
    ),
    entry_icon!(
        "chatwork",
        "Chatwork",
        "business chat kubell チャットワーク",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "chatwork-dark.svg"
    ),
    entry_icon!(
        "cybozu",
        "サイボウズ",
        "cybozu kintone garoon キントーン",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "sansan",
        "Sansan",
        "eight business card 名刺 サンサン",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "sansan-dark.svg"
    ),
    entry_icon!(
        "kingoftime",
        "KING OF TIME",
        "attendance kintai 勤怠 キングオブタイム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x008840,
            dark: 0x007537,
        }
    ),
    entry_icon!(
        "wantedly",
        "Wantedly",
        "recruit career job ウォンテッドリー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x21BDDB,
            dark: 0x1CA8C4,
        }
    ),
    entry_icon!(
        "nuro",
        "NURO 光",
        "nuro hikari sony fiber internet ニューロ光",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "nuro-dark.svg"
    ),
    entry_icon!(
        "biglobe",
        "BIGLOBE",
        "isp fiber mobile ビッグローブ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0075C2,
            dark: 0x0067AB,
        }
    ),
    entry_icon!(
        "mineo",
        "mineo",
        "mvno mobile sim マイネオ",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "mineo-dark.svg"
    ),
    entry_icon!(
        "ymobile",
        "Y!mobile",
        "ymobile mobile carrier ワイモバイル",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "ymobile-dark.svg"
    ),
    entry_icon!(
        "resona",
        "りそな銀行",
        "resona bank finance 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x009944,
            dark: 0x00853B,
        }
    ),
    entry_icon!(
        "paypay-bank",
        "PayPay銀行",
        "paypay bank japan net bank 銀行",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "seven-bank",
        "セブン銀行",
        "seven bank direct 銀行",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "seven-bank-dark.svg"
    ),
    entry_icon!(
        "jibun-bank",
        "auじぶん銀行",
        "jibun bank au finance 銀行",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "jibun-bank-dark.svg"
    ),
    entry_icon!(
        "sbi-shinsei",
        "SBI新生銀行",
        "sbi shinsei bank finance 銀行",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "sbi-shinsei-dark.svg"
    ),
    entry_icon!(
        "nomura",
        "野村證券",
        "nomura securities stock 証券",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xC8102E,
            dark: 0xB30E29,
        }
    ),
    entry_icon!(
        "daiwa",
        "大和証券",
        "daiwa securities stock 証券",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "daiwa-dark.svg"
    ),
    entry_icon!(
        "matsui",
        "松井証券",
        "matsui securities stock 証券",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00866B,
            dark: 0x00755D,
        }
    ),
    entry_icon!(
        "monex",
        "マネックス証券",
        "monex securities stock 証券",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0B2C5F,
            dark: 0x153A75,
        }
    ),
    entry_icon!(
        "myjcb",
        "MyJCB",
        "jcb credit card portal マイジェーシービー",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "myjcb-dark.svg"
    ),
    entry_icon!(
        "epos",
        "エポスカード",
        "epos net credit card marui エポスネット",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "epos-dark.svg"
    ),
    entry_icon!(
        "orico",
        "オリコ",
        "orico e-orico credit card オリコカード",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "orico-dark.svg"
    ),
    entry_icon!(
        "viewcard",
        "ビューカード",
        "viewcard views net jr credit card",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x008C45,
            dark: 0x007A3C,
        }
    ),
    entry_icon!(
        "seven-id",
        "7iD",
        "seven eleven omni7 セブンイレブン セブンID",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "seven-id-dark.svg"
    ),
    entry_icon!(
        "lawson",
        "ローソン",
        "lawson id convenience store コンビニ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x006CB8,
            dark: 0x005EA0,
        }
    ),
    entry_icon!(
        "gu",
        "GU",
        "gu fashion apparel ジーユー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x004098,
            dark: 0x003782,
        }
    ),
    entry_icon!(
        "workman",
        "ワークマン",
        "workman outdoor apparel shopping",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFACC15,
            dark: 0xDFB510,
        }
    ),
    entry_icon!(
        "yamada",
        "ヤマダデンキ",
        "yamada denki webcom electronics 家電",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "yamada-dark.svg"
    ),
    entry_icon!(
        "ksdenki",
        "ケーズデンキ",
        "ksdenki electronics 家電",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "joshin",
        "Joshin",
        "joshin web electronics 上新電機 ジョーシン 家電",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xCC0010,
        }
    ),
    entry_icon!(
        "dospara",
        "ドスパラ",
        "dospara pc hardware thirdwave パソコン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x005BAC,
            dark: 0x004F96,
        }
    ),
    entry_icon!(
        "soundhouse",
        "サウンドハウス",
        "soundhouse audio music gear 楽器",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x005BAC,
            dark: 0x004F96,
        }
    ),
    entry_icon!(
        "monotaro",
        "モノタロウ",
        "monotaro tools industrial b2b",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xCC0010,
        }
    ),
    entry_icon!(
        "qoo10",
        "Qoo10",
        "qoo10 shopping ec キューテン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF2244C,
            dark: 0xD91E43,
        }
    ),
    entry_icon!(
        "animate",
        "アニメイト",
        "animate club anime manga goods",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "animate-dark.svg"
    ),
    entry_icon!(
        "surugaya",
        "駿河屋",
        "surugaya secondhand anime games books",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "surugaya-dark.svg"
    ),
    entry_icon!(
        "cmoa",
        "コミックシーモア",
        "cmoa comic ebook manga マンガ",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "cmoa-dark.svg"
    ),
    entry_icon!(
        "tabelog",
        "食べログ",
        "tabelog restaurant gourmet reservation グルメ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "demaecan",
        "出前館",
        "demaecan food delivery デリバリー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEC3513,
            dark: 0xD42F11,
        }
    ),
    entry_icon!(
        "jr-west",
        "JR西日本",
        "wester jr west train e5489 新幹線",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0072BC,
            dark: 0x0063A3,
        }
    ),
    entry_icon!(
        "jr-kyushu",
        "JR九州",
        "jr kyushu train rail 電車",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xCC0010,
        }
    ),
    entry_icon!(
        "peach",
        "Peach",
        "peach aviation lcc airline ピーチ 航空",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xB32B78,
            dark: 0x9E2569,
        }
    ),
    entry_icon!(
        "apa",
        "アパホテル",
        "apa hotel travel booking ホテル",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111317,
            dark: 0x2A2E37,
        }
    ),
    entry_icon!(
        "toyoko-inn",
        "東横INN",
        "toyoko inn hotel travel ホテル",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "toyoko-inn-dark.svg"
    ),
    entry_icon!(
        "go-taxi",
        "GO タクシー",
        "go taxi ride mobility アプリ",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "go-taxi-dark.svg"
    ),
    entry_icon!(
        "times",
        "タイムズ",
        "times car share parking タイムズカー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFD000,
            dark: 0xE6BB00,
        }
    ),
    entry_icon!(
        "luup",
        "LUUP",
        "luup scooter bike share ループ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "etc",
        "ETCマイレージ",
        "etc mileage highway expressway 高速道路",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x6A65A3,
            dark: 0x7772B5,
        }
    ),
    entry_icon!(
        "sagawa",
        "佐川急便",
        "sagawa express delivery courier 配送",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x39489D,
            dark: 0x4253B3,
        }
    ),
    entry_icon!(
        "mynaportal",
        "マイナポータル",
        "myna portal mynumber gov 政府 行政",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD2E7F1,
            dark: 0xB2D2E3,
        }
    ),
    entry_icon!(
        "etax",
        "e-Tax",
        "etax nta tax filing 確定申告 国税庁",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "osaka-gas",
        "大阪ガス",
        "osaka gas utility myosakagas ガス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x006EBC,
            dark: 0x0060A3,
        }
    ),
    entry_icon!(
        "hepco",
        "北海道電力",
        "hepco hokuden electric power ほくでん 電気",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "hepco-dark.svg"
    ),
    entry_icon!(
        "tohoku-epco",
        "東北電力",
        "tohoku epco electric power 電気",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xCC0010,
        }
    ),
    entry_icon!(
        "chuden",
        "中部電力",
        "chuden miraiz katene electric power 電気",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "chuden-dark.svg"
    ),
    entry_icon!(
        "rikuden",
        "北陸電力",
        "rikuden hokuriku electric power 電気",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x343D92,
            dark: 0x3E48A8,
        }
    ),
    entry_icon!(
        "kepco",
        "関西電力",
        "kepco hapi e miruden electric power 電気",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE60012,
            dark: 0xCC0010,
        }
    ),
    entry_icon!(
        "yonden",
        "四国電力",
        "yonden shikoku electric power 電気",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE50012,
            dark: 0xCC0010,
        }
    ),
    entry_icon!(
        "kyuden",
        "九州電力",
        "kyuden kyushu electric power 電気",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x005BAB,
            dark: 0x004F94,
        }
    ),
    entry_icon!(
        "okiden",
        "沖縄電力",
        "okiden okinawa electric power 電気",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0073BC,
            dark: 0x0064A3,
        }
    ),
    // --- Batch 10: Globally Popular Services ---
    entry_icon!(
        "yahoo",
        "Yahoo",
        "mail news us ヤフー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7D2EFF,
            dark: 0x7D33FA
        }
    ),
    entry_icon!(
        "walmart",
        "Walmart",
        "shopping grocery ウォルマート",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0053E2,
            dark: 0x0F5CE0
        }
    ),
    entry_icon!(
        "target",
        "Target",
        "shopping retail ターゲット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCC0000,
            dark: 0xC71414
        }
    ),
    entry_icon!(
        "snapchat",
        "Snapchat",
        "snap sns chat photo スナップチャット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFFC00,
            dark: 0xF5F200
        }
    ),
    entry_icon!(
        "stackoverflow",
        "Stack Overflow",
        "stack exchange qa dev code スタックオーバーフロー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF5E00,
            dark: 0xF05A05
        }
    ),
    entry_icon!(
        "tumblr",
        "Tumblr",
        "blog sns タンブラー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x001935,
            dark: 0x14304F
        }
    ),
    entry_icon!(
        "medium",
        "Medium",
        "blog article writing ミディアム",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "substack",
        "Substack",
        "newsletter blog サブスタック",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6719,
            dark: 0xF0641C
        }
    ),
    entry_icon!(
        "patreon",
        "Patreon",
        "creator membership support パトレオン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "duolingo",
        "Duolingo",
        "language learning english デュオリンゴ 語学",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x78C800,
            dark: 0x72BD03
        }
    ),
    entry_icon!(
        "shopify",
        "Shopify",
        "ecommerce store shop ショッピファイ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "salesforce",
        "Salesforce",
        "crm sales cloud セールスフォース",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "hubspot",
        "HubSpot",
        "crm marketing sales ハブスポット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF4800,
            dark: 0xF04A08
        }
    ),
    entry_icon!(
        "crunchyroll",
        "Crunchyroll",
        "anime video streaming クランチロール アニメ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF5E00,
            dark: 0xF05A05
        }
    ),
    entry_icon!(
        "hbomax",
        "HBO Max",
        "max video streaming movie",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "lyft",
        "Lyft",
        "ride taxi リフト",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF00BF,
            dark: 0xE80DB0
        }
    ),
    entry_icon!(
        "doordash",
        "DoorDash",
        "food delivery ドアダッシュ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF3008,
            dark: 0xEB3412
        }
    ),
    entry_icon!(
        "strava",
        "Strava",
        "running cycling fitness ストラバ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFC4C02,
            dark: 0xEE4B08
        }
    ),
    entry_icon!(
        "tripadvisor",
        "Tripadvisor",
        "travel hotel review トリップアドバイザー 旅行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x34E0A1,
            dark: 0x32D398
        }
    ),
    entry_icon!(
        "udemy",
        "Udemy",
        "course learning education ユーデミー 学習",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xA435F0,
            dark: 0x9E38E6
        }
    ),
    entry_icon!(
        "coursera",
        "Coursera",
        "course learning university コーセラ 学習",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0056D2,
            dark: 0x0F61D9
        }
    ),
    entry_icon!(
        "wix",
        "Wix",
        "website builder ウィックス",
        EntryIconKind::Service,
        TileTone::WhiteBase,
        dark_svg: "wix-dark.svg"
    ),
    entry_icon!(
        "godaddy",
        "GoDaddy",
        "domain hosting dns ゴーダディ ドメイン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111111,
            dark: 0x2A2D35
        }
    ),
    entry_icon!(
        "zapier",
        "Zapier",
        "automation workflow ザピアー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF4F00,
            dark: 0xF04E08
        }
    ),
    entry_icon!(
        "upwork",
        "Upwork",
        "freelance job work アップワーク",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "quora",
        "Quora",
        "qa question クオーラ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xB92B27,
            dark: 0xB92F2B
        }
    ),
    entry_icon!(
        "vimeo",
        "Vimeo",
        "video ヴィメオ 動画",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x141A20,
            dark: 0x262E38
        }
    ),
    entry_icon!(
        "nike",
        "Nike",
        "shoes sports snkrs ナイキ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111111,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "lastpass",
        "LastPass",
        "password vault manager ラストパス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD32D27,
            dark: 0xCC322D
        }
    ),
    entry_icon!(
        "venmo",
        "Venmo",
        "payment money p2p ベンモ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x008CFF,
            dark: 0x0D8BF2
        }
    ),
    entry_icon!(
        "cashapp",
        "Cash App",
        "payment money p2p block キャッシュアップ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00D64F,
            dark: 0x08C74D
        }
    ),
    // --- Batch 11: Globally Popular Services (Expanded) ---
    entry_icon!(
        "23andme",
        "23andMe",
        "dna genetic 遺伝子",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "500px",
        "500px",
        "photo 写真",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "academia",
        "Academia.edu",
        "paper research 論文",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111111,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "adidas",
        "adidas",
        "shoes sports アディダス",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "adp",
        "ADP",
        "payroll hr 給与",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD0271D,
            dark: 0xCD3229
        }
    ),
    entry_icon!(
        "afterpay",
        "Afterpay",
        "bnpl payment clearpay",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xB2FCE4,
            dark: 0xABF1DA
        }
    ),
    entry_icon!(
        "alibaba",
        "Alibaba.com",
        "b2b wholesale アリババ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6600,
            dark: 0xF46404
        }
    ),
    entry_icon!(
        "allegro",
        "Allegro",
        "shopping poland アレグロ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF5A00,
            dark: 0xF45904
        }
    ),
    entry_icon!("americanairlines", "American Airlines", "airline flight aadvantage アメリカン航空", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "americanairlines-dark.svg"),
    entry_icon!(
        "ancestry",
        "Ancestry",
        "genealogy dna family 家系図",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x2B2624,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "anydesk",
        "AnyDesk",
        "remote desktop リモート エニーデスク",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEF443B,
            dark: 0xE5443B
        }
    ),
    entry_icon!(
        "aol",
        "AOL",
        "email news メール",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFD42C,
            dark: 0xF4CB2D
        }
    ),
    entry_icon!(
        "archive",
        "Internet Archive",
        "wayback machine library アーカイブ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1A1A1A,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "artstation",
        "ArtStation",
        "art cg portfolio アートステーション",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1B2328,
            dark: 0x2D3438
        }
    ),
    entry_icon!(
        "asos",
        "ASOS",
        "fashion clothes エイソス 服",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "att",
        "AT&T",
        "mobile carrier internet 携帯",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "auth0",
        "Auth0",
        "identity login sso dev 認証",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x191919,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "baidu",
        "Baidu",
        "search china 百度 バイドゥ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x2932E1,
            dark: 0x343CDD
        }
    ),
    entry_icon!("bankofamerica", "Bank of America", "bank bofa バンクオブアメリカ 銀行", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "bankofamerica-dark.svg"),
    entry_icon!(
        "barclays",
        "Barclays",
        "bank uk バークレイズ 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00AEEF,
            dark: 0x04A8E5
        }
    ),
    entry_icon!(
        "bbc",
        "BBC",
        "news iplayer tv ニュース",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "bestbuy",
        "Best Buy",
        "electronics shopping ベストバイ 家電",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0F4AA6,
            dark: 0x1C52A7
        }
    ),
    entry_icon!(
        "bilibili",
        "bilibili",
        "video anime china ビリビリ 動画",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFB7299,
            dark: 0xF06F94
        }
    ),
    entry_icon!("bloomberg", "Bloomberg", "news finance ブルームバーグ 経済", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "bloomberg-dark.svg"),
    entry_icon!(
        "bluehost",
        "Bluehost",
        "hosting wordpress ブルーホスト",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "bolt",
        "Bolt",
        "ride taxi scooter ボルト",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x2B9C64,
            dark: 0x2C9762
        }
    ),
    entry_icon!(
        "brilliant",
        "Brilliant",
        "math science learning ブリリアント 学習",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "buffer",
        "Buffer",
        "social media scheduling バッファー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111111,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "buymeacoffee",
        "Buy Me a Coffee",
        "creator donation support コーヒー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFDD00,
            dark: 0xF4D404
        }
    ),
    entry_icon!(
        "bybit",
        "Bybit",
        "crypto exchange バイビット 暗号資産",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "calendly",
        "Calendly",
        "calendar scheduling カレンドリー 予定",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x006BFF,
            dark: 0x0469F4
        }
    ),
    entry_icon!(
        "calm",
        "Calm",
        "meditation sleep カーム 瞑想",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x3F8EE8,
            dark: 0x3F89DE
        }
    ),
    entry_icon!(
        "capitalone",
        "Capital One",
        "bank credit card キャピタルワン 銀行",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "character",
        "Character.AI",
        "ai chat キャラクターAI",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "chase",
        "Chase",
        "bank credit card jpmorgan チェース 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x117ACA,
            dark: 0x1477C2
        }
    ),
    entry_icon!(
        "chegg",
        "Chegg",
        "textbook study 学習",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEB7100,
            dark: 0xE16E04
        }
    ),
    entry_icon!(
        "chesscom",
        "Chess.com",
        "chess game チェス",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x312E2B,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "chewy",
        "Chewy",
        "pet food ペット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1C49C2,
            dark: 0x2851C0
        }
    ),
    entry_icon!(
        "chime",
        "Chime",
        "bank チャイム 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x10904F,
            dark: 0x138B4E
        }
    ),
    entry_icon!(
        "circleci",
        "CircleCI",
        "ci cd build dev",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x161616,
            dark: 0x2E323B
        }
    ),
    entry_icon!("citi", "Citi", "citibank bank シティバンク 銀行", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "citi-dark.svg"),
    entry_icon!(
        "coda",
        "Coda",
        "docs wiki コーダ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "codecademy",
        "Codecademy",
        "programming learning コードアカデミー 学習",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x10162F,
            dark: 0x24293E
        }
    ),
    entry_icon!(
        "codepen",
        "CodePen",
        "frontend css dev コードペン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1E1F26,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "coupang",
        "Coupang",
        "shopping korea クーパン",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "craigslist",
        "craigslist",
        "classifieds クレイグズリスト",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x8B2FD0,
            dark: 0x8730C8
        }
    ),
    entry_icon!(
        "curseforge",
        "CurseForge",
        "mod minecraft wow game ゲーム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF16436,
            dark: 0xE76237
        }
    ),
    entry_icon!(
        "cvs",
        "CVS",
        "pharmacy drugstore 薬局",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "dashlane",
        "Dashlane",
        "password vault manager ダッシュレーン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x0E353D,
            dark: 0x22434A
        }
    ),
    entry_icon!(
        "databricks",
        "Databricks",
        "data ai lakehouse データブリックス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF3621,
            dark: 0xF43723
        }
    ),
    entry_icon!(
        "deezer",
        "Deezer",
        "music streaming ディーザー 音楽",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xA238FF,
            dark: 0x9C39F4
        }
    ),
    entry_icon!(
        "deliveroo",
        "Deliveroo",
        "food delivery デリバルー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00CCBC,
            dark: 0x04C4B5
        }
    ),
    entry_icon!(
        "delta",
        "Delta Air Lines",
        "airline flight skymiles デルタ 航空",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x0B1F4D,
            dark: 0x1F3057
        }
    ),
    entry_icon!(
        "deviantart",
        "DeviantArt",
        "art illustration デヴィアントアート イラスト",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x06070D,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "dhl",
        "DHL",
        "shipping delivery express 配送",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFCC00,
            dark: 0xF4C404
        }
    ),
    entry_icon!(
        "dribbble",
        "Dribbble",
        "design portfolio ドリブル デザイン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEA4C89,
            dark: 0xE04B85
        }
    ),
    entry_icon!(
        "duo",
        "Duo Security",
        "mfa 2fa cisco 認証",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x6CC04A,
            dark: 0x6AB84A
        }
    ),
    entry_icon!(
        "easyjet",
        "easyJet",
        "airline flight イージージェット 航空",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6600,
            dark: 0xF46404
        }
    ),
    entry_icon!(
        "economist",
        "The Economist",
        "news magazine エコノミスト 雑誌",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE3120B,
            dark: 0xDF1F18
        }
    ),
    entry_icon!(
        "edx",
        "edX",
        "course learning education 学習",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x02262B,
            dark: 0x18363B
        }
    ),
    entry_icon!(
        "elastic",
        "Elastic",
        "elasticsearch kibana search エラスティック",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "elevenlabs",
        "ElevenLabs",
        "ai voice audio 音声 イレブンラボ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "emirates",
        "Emirates",
        "airline flight エミレーツ 航空",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD71921,
            dark: 0xD4252C
        }
    ),
    entry_icon!(
        "espn",
        "ESPN",
        "sports スポーツ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "eventbrite",
        "Eventbrite",
        "event ticket イベントブライト イベント",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEBF5B9,
            dark: 0xE1EAB2
        }
    ),
    entry_icon!(
        "expressvpn",
        "ExpressVPN",
        "vpn privacy",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xDA3940,
            dark: 0xD13A40
        }
    ),
    entry_icon!(
        "faceit",
        "FACEIT",
        "esports cs2 game ゲーム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF5500,
            dark: 0xF45404
        }
    ),
    entry_icon!(
        "fedex",
        "FedEx",
        "shipping delivery express フェデックス 配送",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x4D148C,
            dark: 0x55208F
        }
    ),
    entry_icon!(
        "fidelity",
        "Fidelity",
        "invest brokerage フィデリティ 証券",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x368727,
            dark: 0x378329
        }
    ),
    entry_icon!(
        "fiverr",
        "Fiverr",
        "freelance gig ファイバー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1DBF73,
            dark: 0x1FB870
        }
    ),
    entry_icon!(
        "flickr",
        "Flickr",
        "photo フリッカー 写真",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "flipkart",
        "Flipkart",
        "shopping india フリップカート",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFE500,
            dark: 0xF4DB04
        }
    ),
    entry_icon!(
        "framer",
        "Framer",
        "website builder design フレーマー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "freelancer",
        "Freelancer",
        "job work gig フリーランサー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0087E0,
            dark: 0x0483D7
        }
    ),
    entry_icon!(
        "ft",
        "Financial Times",
        "news newspaper フィナンシャルタイムズ 新聞",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFCD0B1,
            dark: 0xF1C8AA
        }
    ),
    entry_icon!(
        "gandi",
        "Gandi",
        "domain dns ドメイン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1D1D1D,
            dark: 0x2E323B
        }
    ),
    entry_icon!("garmin", "Garmin", "gps watch fitness ガーミン", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "garmin-dark.svg"),
    entry_icon!(
        "gemini",
        "Gemini (Crypto)",
        "crypto exchange ジェミニ 暗号資産",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6200,
            dark: 0xF46004
        }
    ),
    entry_icon!(
        "giphy",
        "GIPHY",
        "gif animation ジフィー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "glassdoor",
        "Glassdoor",
        "job career review グラスドア 転職",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00A162,
            dark: 0x049B60
        }
    ),
    entry_icon!(
        "gmx",
        "GMX",
        "email メール",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1C449B,
            dark: 0x284D9D
        }
    ),
    entry_icon!(
        "gofundme",
        "GoFundMe",
        "crowdfunding donation 寄付",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCCF88E,
            dark: 0xC4ED89
        }
    ),
    entry_icon!(
        "gojek",
        "Gojek",
        "ride taxi indonesia ゴジェック",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00AA13,
            dark: 0x04A416
        }
    ),
    entry_icon!(
        "goodreads",
        "Goodreads",
        "books reading 読書",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEBE2D6,
            dark: 0xE1D8CD
        }
    ),
    entry_icon!(
        "grab",
        "Grab",
        "ride taxi food グラブ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00B14F,
            dark: 0x04AA4E
        }
    ),
    entry_icon!(
        "grok",
        "Grok",
        "xai grok build cursor ai editor spacex グロック カーソル",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "groupon",
        "Groupon",
        "coupon deals グルーポン クーポン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x53A318,
            dark: 0x529D1B
        }
    ),
    entry_icon!(
        "grubhub",
        "Grubhub",
        "food delivery グラブハブ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF4A00,
            dark: 0xF44A04
        }
    ),
    entry_icon!(
        "gumroad",
        "Gumroad",
        "creator shop ガムロード",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "gusto",
        "Gusto",
        "payroll hr ガスト 給与",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF45D48,
            dark: 0xE95B48
        }
    ),
    entry_icon!(
        "hackerone",
        "HackerOne",
        "bug bounty security",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "headspace",
        "Headspace",
        "meditation sleep ヘッドスペース 瞑想",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "hey",
        "HEY",
        "email 37signals メール",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x5522FA,
            dark: 0x5C2DF4
        }
    ),
    entry_icon!(
        "hilton",
        "Hilton",
        "hotel honors ヒルトン ホテル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x104C97,
            dark: 0x1D5499
        }
    ),
    entry_icon!(
        "hm",
        "H&M",
        "fashion clothes エイチアンドエム 服",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "homedepot",
        "The Home Depot",
        "diy tools ホームデポ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF96302,
            dark: 0xEE6106
        }
    ),
    entry_icon!(
        "hootsuite",
        "Hootsuite",
        "social media marketing フートスイート",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF4C46,
            dark: 0xF44B46
        }
    ),
    entry_icon!(
        "hostinger",
        "Hostinger",
        "hosting domain ホスティンガー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x673DE6,
            dark: 0x653DDC
        }
    ),
    entry_icon!(
        "hsbc",
        "HSBC",
        "bank 銀行",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "humblebundle",
        "Humble Bundle",
        "game bundle ハンブル ゲーム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCB2729,
            dark: 0xC93234
        }
    ),
    entry_icon!(
        "ihg",
        "IHG Hotels",
        "hotel intercontinental holiday inn ホテル",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x253746,
            dark: 0x354552
        }
    ),
    entry_icon!(
        "imdb",
        "IMDb",
        "movie film database 映画",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF5C518,
            dark: 0xEABD1B
        }
    ),
    entry_icon!(
        "imgur",
        "Imgur",
        "image gif meme イマージャー 画像",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1BB76E,
            dark: 0x1DB06B
        }
    ),
    entry_icon!(
        "instacart",
        "Instacart",
        "grocery delivery インスタカート",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "intercom",
        "Intercom",
        "support chat customer インターコム",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "intuit",
        "Intuit",
        "quickbooks turbotax accounting tax 会計 クイックブックス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x236CFF,
            dark: 0x256AF4
        }
    ),
    entry_icon!(
        "ionos",
        "IONOS",
        "hosting domain 1and1",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x003D8F,
            dark: 0x0E4692
        }
    ),
    entry_icon!(
        "justeat",
        "Just Eat",
        "food delivery takeaway lieferando ジャストイート",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF8000,
            dark: 0xF47C04
        }
    ),
    entry_icon!(
        "kaggle",
        "Kaggle",
        "data science ml カグル",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x20BEFF,
            dark: 0x22B7F4
        }
    ),
    entry_icon!(
        "kakao",
        "Kakao",
        "kakaotalk talk chat korea カカオトーク",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFE100,
            dark: 0xF4D804
        }
    ),
    entry_icon!(
        "kayak",
        "KAYAK",
        "travel flight カヤック 旅行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF690F,
            dark: 0xF46712
        }
    ),
    entry_icon!(
        "keeper",
        "Keeper",
        "password vault manager キーパー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "khanacademy",
        "Khan Academy",
        "learning education カーンアカデミー 学習",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "kickstarter",
        "Kickstarter",
        "crowdfunding キックスターター",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x05464F,
            dark: 0x1A5259
        }
    ),
    entry_icon!(
        "klarna",
        "Klarna",
        "bnpl payment クラーナ 決済",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFA8CD,
            dark: 0xF4A2C5
        }
    ),
    entry_icon!(
        "kofi",
        "Ko-fi",
        "creator donation support コーヒー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x72A4F2,
            dark: 0x6F9EE7
        }
    ),
    entry_icon!(
        "kucoin",
        "KuCoin",
        "crypto exchange 暗号資産",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x01BC8D,
            dark: 0x05B589
        }
    ),
    entry_icon!(
        "lastfm",
        "Last.fm",
        "music scrobble ラストエフエム 音楽",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD51007,
            dark: 0xD21D14
        }
    ),
    entry_icon!(
        "lazada",
        "Lazada",
        "shopping ラザダ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF0148C,
            dark: 0xE61788
        }
    ),
    entry_icon!(
        "leetcode",
        "LeetCode",
        "coding interview programming",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1A1A1A,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "lego",
        "LEGO",
        "toy bricks レゴ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE3000B,
            dark: 0xDF0E18
        }
    ),
    entry_icon!("lichess", "Lichess", "chess game チェス", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "lichess-dark.svg"),
    entry_icon!("lowes", "Lowe's", "diy tools home ロウズ", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "lowes-dark.svg"),
    entry_icon!(
        "lufthansa",
        "Lufthansa",
        "airline flight miles ルフトハンザ 航空",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x05164D,
            dark: 0x1A2957
        }
    ),
    entry_icon!(
        "macys",
        "Macy's",
        "department store shopping メイシーズ",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "mailchimp",
        "Mailchimp",
        "email marketing newsletter メールチンプ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFE01B,
            dark: 0xF4D71D
        }
    ),
    entry_icon!(
        "mailru",
        "Mail.ru",
        "email russia メール",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x005FF9,
            dark: 0x0E65F3
        }
    ),
    entry_icon!("marriott", "Marriott Bonvoy", "hotel マリオット ホテル", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "marriott-dark.svg"),
    entry_icon!(
        "meetup",
        "Meetup",
        "event community ミートアップ イベント",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "mercadolibre",
        "Mercado Libre",
        "shopping mercado livre メルカドリブレ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFE600,
            dark: 0xF4DC04
        }
    ),
    entry_icon!(
        "metamask",
        "MetaMask",
        "crypto wallet メタマスク ウォレット",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!("midjourney", "Midjourney", "ai image art ミッドジャーニー 画像生成", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "midjourney-dark.svg"),
    entry_icon!(
        "monday",
        "monday.com",
        "project task work マンデー タスク",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "mongodb",
        "MongoDB",
        "database atlas データベース",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x001E2B,
            dark: 0x16303B
        }
    ),
    entry_icon!(
        "monzo",
        "Monzo",
        "bank uk モンゾ 銀行",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x091723,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "myfitnesspal",
        "MyFitnessPal",
        "calorie diet fitness カロリー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0066EE,
            dark: 0x0E6CE9
        }
    ),
    entry_icon!(
        "n26",
        "N26",
        "bank germany 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x36A18B,
            dark: 0x379B87
        }
    ),
    entry_icon!(
        "naver",
        "NAVER",
        "korea search mail ネイバー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x03C75A,
            dark: 0x07BF59
        }
    ),
    entry_icon!(
        "newrelic",
        "New Relic",
        "monitoring observability 監視",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1D252C,
            dark: 0x2F353B
        }
    ),
    entry_icon!(
        "nextdoor",
        "Nextdoor",
        "neighborhood community ご近所",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1B8751,
            dark: 0x1D8350
        }
    ),
    entry_icon!(
        "nubank",
        "Nubank",
        "bank brazil nu ヌーバンク",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x820AD1,
            dark: 0x8617CE
        }
    ),
    entry_icon!(
        "nytimes",
        "The New York Times",
        "news nyt newspaper ニューヨークタイムズ 新聞",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x121212,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "okx",
        "OKX",
        "crypto exchange 暗号資産",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "opentable",
        "OpenTable",
        "restaurant reservation オープンテーブル レストラン 予約",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xDA3743,
            dark: 0xD13843
        }
    ),
    entry_icon!(
        "orcid",
        "ORCID",
        "research id 研究者",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "ovh",
        "OVHcloud",
        "hosting server cloud vps",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x000E9C,
            dark: 0x0E1B9E
        }
    ),
    entry_icon!(
        "paramountplus",
        "Paramount+",
        "video streaming movie パラマウント",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0064FF,
            dark: 0x0E6AF9
        }
    ),
    entry_icon!(
        "peacock",
        "Peacock",
        "video streaming nbc ピーコック",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x0A0A0A,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "peloton",
        "Peloton",
        "fitness bike ペロトン",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "plex",
        "Plex",
        "media server video プレックス",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1F1F1F,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "poe",
        "Poe",
        "ai chat quora ポー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "porkbun",
        "Porkbun",
        "domain dns ドメイン",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!("qnap", "QNAP", "nas storage キューナップ", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "qnap-dark.svg"),
    entry_icon!(
        "quizlet",
        "Quizlet",
        "flashcard study クイズレット 学習",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x4255FF,
            dark: 0x4254F4
        }
    ),
    entry_icon!(
        "rakutenviki",
        "Viki",
        "drama video korean ドラマ 動画",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1296F8,
            dark: 0x1591ED
        }
    ),
    entry_icon!(
        "replit",
        "Replit",
        "ide code ai dev リプリット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF3C00,
            dark: 0xF43C04
        }
    ),
    entry_icon!(
        "researchgate",
        "ResearchGate",
        "paper research 論文",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00CCBB,
            dark: 0x04C4B4
        }
    ),
    entry_icon!(
        "ring",
        "Ring",
        "doorbell camera smart home リング カメラ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1C8FD6,
            dark: 0x1E8ACD
        }
    ),
    entry_icon!(
        "rippling",
        "Rippling",
        "hr payroll it リップリング 人事",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7A005D,
            dark: 0x7E0E64
        }
    ),
    entry_icon!(
        "robinhood",
        "Robinhood",
        "stock trading invest ロビンフッド 株",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xCCFF00,
            dark: 0xC4F404
        }
    ),
    entry_icon!(
        "rockstar",
        "Rockstar Games",
        "gta game social club ロックスター ゲーム",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFCAF17,
            dark: 0xF1A81A
        }
    ),
    entry_icon!(
        "roku",
        "Roku",
        "tv streaming ロク",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x662D91,
            dark: 0x6C3793
        }
    ),
    entry_icon!(
        "runway",
        "Runway",
        "ai video ランウェイ 動画生成",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "ryanair",
        "Ryanair",
        "airline flight ライアンエアー 航空",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF1C933,
            dark: 0xE7C134
        }
    ),
    entry_icon!(
        "samsung",
        "Samsung",
        "galaxy phone サムスン",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x1428A0,
            dark: 0x2033A1
        }
    ),
    entry_icon!(
        "sap",
        "SAP",
        "erp business",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0070F2,
            dark: 0x046DE7
        }
    ),
    entry_icon!(
        "schwab",
        "Charles Schwab",
        "invest brokerage シュワブ 証券",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00A0DF,
            dark: 0x049AD6
        }
    ),
    entry_icon!(
        "scribd",
        "Scribd",
        "document books スクリブド 書籍",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0F8650,
            dark: 0x12824F
        }
    ),
    entry_icon!(
        "servicenow",
        "ServiceNow",
        "itsm workflow サービスナウ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x032D42,
            dark: 0x193C4E
        }
    ),
    entry_icon!(
        "shopee",
        "Shopee",
        "shopping ショッピー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xEE4D2D,
            dark: 0xE44C2E
        }
    ),
    entry_icon!(
        "shutterstock",
        "Shutterstock",
        "photo stock シャッターストック 写真",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "skillshare",
        "Skillshare",
        "course learning スキルシェア 学習",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x002333,
            dark: 0x163441
        }
    ),
    entry_icon!(
        "skyscanner",
        "Skyscanner",
        "travel flight スカイスキャナー 旅行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0062E3,
            dark: 0x0E68DF
        }
    ),
    entry_icon!(
        "sling",
        "Sling TV",
        "tv streaming",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x111111,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "smartsheet",
        "Smartsheet",
        "project spreadsheet スマートシート",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0B3A85,
            dark: 0x184388
        }
    ),
    entry_icon!(
        "snowflake",
        "Snowflake",
        "data warehouse cloud スノーフレーク",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x29B5E8,
            dark: 0x2BAEDE
        }
    ),
    entry_icon!(
        "sofi",
        "SoFi",
        "bank loan invest 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x00A9CE,
            dark: 0x04A3C6
        }
    ),
    entry_icon!(
        "sony",
        "Sony",
        "electronics ソニー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "southwest",
        "Southwest Airlines",
        "airline flight サウスウエスト 航空",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x304CB2,
            dark: 0x3A54B2
        }
    ),
    entry_icon!(
        "splunk",
        "Splunk",
        "log observability スプランク",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE8318A,
            dark: 0xDE3286
        }
    ),
    entry_icon!(
        "square",
        "Square",
        "payment pos スクエア 決済",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "starling",
        "Starling Bank",
        "bank uk 銀行",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x2C2233,
            dark: 0x3B3341
        }
    ),
    entry_icon!(
        "suno",
        "Suno",
        "ai music スノ 音楽生成",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF9531E,
            dark: 0xEE5220
        }
    ),
    entry_icon!(
        "surfshark",
        "Surfshark",
        "vpn privacy サーフシャーク",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "surveymonkey",
        "SurveyMonkey",
        "survey form アンケート サーベイモンキー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0A9A5C,
            dark: 0x0D955A
        }
    ),
    entry_icon!(
        "synology",
        "Synology",
        "nas storage シノロジー",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "taobao",
        "Taobao",
        "shopping china 淘宝 タオバオ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF5000,
            dark: 0xF44F04
        }
    ),
    entry_icon!(
        "teamviewer",
        "TeamViewer",
        "remote desktop リモート チームビューワー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0B1E5B,
            dark: 0x182A62
        }
    ),
    entry_icon!(
        "tesla",
        "Tesla",
        "car ev テスラ 車",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE31937,
            dark: 0xDF2541
        }
    ),
    entry_icon!(
        "theguardian",
        "The Guardian",
        "news newspaper ガーディアン 新聞",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x052962,
            dark: 0x133468
        }
    ),
    entry_icon!(
        "ticketmaster",
        "Ticketmaster",
        "concert ticket チケットマスター チケット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x026CDF,
            dark: 0x1071DB
        }
    ),
    entry_icon!(
        "tidal",
        "TIDAL",
        "music streaming タイダル 音楽",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "tmobile",
        "T-Mobile",
        "mobile carrier telekom ティーモバイル 携帯",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE20074,
            dark: 0xDE0E79
        }
    ),
    entry_icon!(
        "tplink",
        "TP-Link",
        "router tapo kasa network ルーター",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x2FB9C8,
            dark: 0x30B2C0
        }
    ),
    entry_icon!(
        "trivago",
        "trivago",
        "hotel travel トリバゴ 旅行",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "tuta",
        "Tuta",
        "email tutanota privacy メール",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x850122,
            dark: 0x880F2D
        }
    ),
    entry_icon!("typeform", "Typeform", "form survey タイプフォーム アンケート", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "typeform-dark.svg"),
    entry_icon!(
        "ubiquiti",
        "Ubiquiti",
        "unifi network router ユビキティ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x006FFF,
            dark: 0x046CF4
        }
    ),
    entry_icon!(
        "united",
        "United Airlines",
        "airline flight mileageplus ユナイテッド 航空",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0A1FCC,
            dark: 0x172BCA
        }
    ),
    entry_icon!(
        "unity",
        "Unity",
        "game engine dev ユニティ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "unsplash",
        "Unsplash",
        "photo stock 写真",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "ups",
        "UPS",
        "shipping delivery parcel 配送",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x351C15,
            dark: 0x432E28
        }
    ),
    entry_icon!(
        "usps",
        "USPS",
        "post mail shipping 郵便 配送",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x004B87,
            dark: 0x0E538A
        }
    ),
    entry_icon!(
        "vanguard",
        "Vanguard",
        "invest etf バンガード 証券",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xC20029,
            dark: 0xC00E34
        }
    ),
    entry_icon!(
        "verizon",
        "Verizon",
        "mobile carrier ベライゾン 携帯",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "viber",
        "Viber",
        "chat message rakuten バイバー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7360F2,
            dark: 0x705EE7
        }
    ),
    entry_icon!(
        "vk",
        "VK",
        "vkontakte sns russia",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x0077FF,
            dark: 0x0474F4
        }
    ),
    entry_icon!(
        "vodafone",
        "Vodafone",
        "mobile carrier ボーダフォン 携帯",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "walgreens",
        "Walgreens",
        "pharmacy drugstore ウォルグリーン 薬局",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xE31837,
            dark: 0xDF2441
        }
    ),
    entry_icon!(
        "wargaming",
        "Wargaming.net",
        "world of tanks warships game ゲーム",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "washingtonpost",
        "The Washington Post",
        "news newspaper ワシントンポスト 新聞",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x000000,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "wattpad",
        "Wattpad",
        "novel story ワットパッド 小説",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF500A,
            dark: 0xF44F0D
        }
    ),
    entry_icon!(
        "wayfair",
        "Wayfair",
        "furniture home 家具",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x7B189F,
            dark: 0x7F24A0
        }
    ),
    entry_icon!(
        "webflow",
        "Webflow",
        "website builder ウェブフロー",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x146EF5,
            dark: 0x176BEA
        }
    ),
    entry_icon!(
        "webtoon",
        "WEBTOON",
        "comic manga ウェブトゥーン 漫画",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "wechat",
        "WeChat",
        "weixin chat 微信 ウィーチャット",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x07C160,
            dark: 0x0BB95E
        }
    ),
    entry_icon!(
        "weibo",
        "Weibo",
        "sina sns 微博 ウェイボー",
        EntryIconKind::Service,
        TileTone::WhiteBase
    ),
    entry_icon!(
        "wellsfargo",
        "Wells Fargo",
        "bank ウェルズファーゴ 銀行",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xD71E28,
            dark: 0xD42A33
        }
    ),
    entry_icon!(
        "westernunion",
        "Western Union",
        "money transfer remittance 送金",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFFDD00,
            dark: 0xF4D404
        }
    ),
    entry_icon!("wikipedia", "Wikipedia", "encyclopedia wiki wikimedia ウィキペディア 百科事典", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "wikipedia-dark.svg"),
    entry_icon!(
        "workday",
        "Workday",
        "hr payroll ワークデイ 人事",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x0D3352,
            dark: 0x21415C
        }
    ),
    entry_icon!("wsj", "The Wall Street Journal", "news newspaper dow jones ウォールストリートジャーナル 新聞", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "wsj-dark.svg"),
    entry_icon!(
        "wyze",
        "Wyze",
        "camera smart home カメラ",
        EntryIconKind::Service,
        TileTone::DarkBrand {
            light: 0x1C2024,
            dark: 0x2E323B
        }
    ),
    entry_icon!(
        "xfinity",
        "Xfinity",
        "comcast internet tv",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x6138BE,
            dark: 0x6742BD
        }
    ),
    entry_icon!(
        "xiaomi",
        "Xiaomi",
        "mi phone シャオミ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6900,
            dark: 0xF46704
        }
    ),
    entry_icon!(
        "yandex",
        "Yandex",
        "search mail russia ヤンデックス",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFC3F1D,
            dark: 0xF13F1F
        }
    ),
    entry_icon!(
        "yelp",
        "Yelp",
        "restaurant review イェルプ 口コミ",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xF50F0F,
            dark: 0xEF1C1C
        }
    ),
    entry_icon!(
        "zalando",
        "Zalando",
        "fashion shopping ザランド",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0xFF6900,
            dark: 0xF46704
        }
    ),
    entry_icon!("zara", "ZARA", "fashion clothes ザラ 服", EntryIconKind::Service, TileTone::WhiteBase, dark_svg: "zara-dark.svg"),
    entry_icon!(
        "zillow",
        "Zillow",
        "real estate home 不動産",
        EntryIconKind::Service,
        TileTone::Vivid {
            light: 0x006AFF,
            dark: 0x0468F4
        }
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

/// Apple `UIBezierPath` / `CALayerCornerCurve.continuous` normalized corner constants.
/// Produces a G2-continuous squircle whose curvature ramps monotonically from 0 along each
/// straight edge to ~1.053/r across the corner arc with zero curvature discontinuity.
const APPLE_CORNER_RADIUS_RATIO: f32 = 0.235;
const APPLE_CORNER_EXTENT: f32 = 1.528_664_83;
const APPLE_C1_U: f32 = 1.088_493_23;
const APPLE_C2_U: f32 = 0.868_406_89;
const APPLE_P1_U: f32 = 0.669_934_27;
const APPLE_P1_V: f32 = 0.065_496_00;
const APPLE_C3_U: f32 = 0.384_096_06;
const APPLE_C3_V: f32 = 0.159_822_66;

pub fn entry_icon_radius(size_px: f32) -> f32 {
    let max_r = size_px / (2.0 * APPLE_CORNER_EXTENT);
    (size_px * APPLE_CORNER_RADIUS_RATIO).min(max_r)
}

fn icon_device_px(size_px: f32, scale_factor: f32) -> u32 {
    (size_px * scale_factor).round().clamp(16.0, 256.0) as u32
}

trait SquircleSink {
    fn move_to(&mut self, x: f32, y: f32);
    fn line_to(&mut self, x: f32, y: f32);
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, tx: f32, ty: f32);
}

impl SquircleSink for tiny_skia::PathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        tiny_skia::PathBuilder::move_to(self, x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        tiny_skia::PathBuilder::line_to(self, x, y);
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, tx: f32, ty: f32) {
        tiny_skia::PathBuilder::cubic_to(self, c1x, c1y, c2x, c2y, tx, ty);
    }
}

impl SquircleSink for PathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        PathBuilder::move_to(self, point(px(x), px(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        PathBuilder::line_to(self, point(px(x), px(y)));
    }
    fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, tx: f32, ty: f32) {
        // Note: GPUI's `cubic_bezier_to` takes `(to, ctrl1, ctrl2)`.
        PathBuilder::cubic_bezier_to(
            self,
            point(px(tx), px(ty)),
            point(px(c1x), px(c1y)),
            point(px(c2x), px(c2y)),
        );
    }
}

/// Emit the 4 clockwise Apple continuous corners (12 cubic Bézier segments) for `[x0, x0+w] x [y0, y0+h]`.
fn emit_apple_squircle<S: SquircleSink>(x0: f32, y0: f32, w: f32, h: f32, sink: &mut S) {
    let x1 = x0 + w;
    let y1 = y0 + h;
    let r = entry_icon_radius(w.min(h));

    let emit_corner = |first: bool, map: &dyn Fn(f32, f32) -> (f32, f32), sink: &mut S| {
        let p = |u: f32, v: f32| map(u * r, v * r);
        let (p0x, p0y) = p(APPLE_CORNER_EXTENT, 0.0);
        if first {
            sink.move_to(p0x, p0y);
        } else {
            sink.line_to(p0x, p0y);
        }

        // Segment 1: straight edge -> easing curve into corner arc (kappa 0 -> 1.053/r)
        let (c1x, c1y) = p(APPLE_C1_U, 0.0);
        let (c2x, c2y) = p(APPLE_C2_U, 0.0);
        let (p1x, p1y) = p(APPLE_P1_U, APPLE_P1_V);
        sink.cubic_to(c1x, c1y, c2x, c2y, p1x, p1y);

        // Segment 2: constant-curvature corner arc (kappa ~ 1.053/r)
        let (c3x, c3y) = p(APPLE_C3_U, APPLE_C3_V);
        let (c4x, c4y) = p(APPLE_C3_V, APPLE_C3_U);
        let (p2x, p2y) = p(APPLE_P1_V, APPLE_P1_U);
        sink.cubic_to(c3x, c3y, c4x, c4y, p2x, p2y);

        // Segment 3: corner arc -> easing curve back onto perpendicular edge (kappa 1.053/r -> 0)
        let (c5x, c5y) = p(0.0, APPLE_C2_U);
        let (c6x, c6y) = p(0.0, APPLE_C1_U);
        let (p3x, p3y) = p(0.0, APPLE_CORNER_EXTENT);
        sink.cubic_to(c5x, c5y, c6x, c6y, p3x, p3y);
    };

    // Top-right -> bottom-right -> bottom-left -> top-left (clockwise)
    emit_corner(true, &|u, v| (x1 - u, y0 + v), sink);
    emit_corner(false, &|u, v| (x1 - v, y1 - u), sink);
    emit_corner(false, &|u, v| (x0 + u, y1 - v), sink);
    emit_corner(false, &|u, v| (x0 + v, y0 + u), sink);
}

/// Build an Apple continuous-corner squircle `tiny_skia::Path` for a `size x size` canvas.
fn build_apple_squircle_skia_path(size: f32) -> Option<tiny_skia::Path> {
    let mut pb = tiny_skia::PathBuilder::new();
    emit_apple_squircle(0.0, 0.0, size, size, &mut pb);
    pb.close();
    pb.finish()
}

/// Build an Apple continuous-corner squircle GPUI fill `Path` for placeholder avatars.
pub fn build_apple_squircle_gpui_path(x0: f32, y0: f32, w: f32, h: f32) -> Option<gpui_kit::Path> {
    let mut pb = PathBuilder::fill();
    emit_apple_squircle(x0, y0, w, h, &mut pb);
    pb.close();
    pb.build().ok()
}

/// Cached 4x4-supersampled Apple squircle alpha coverage mask (`device_px * device_px`).
/// Rasterized once per unique `device_px` (typically 4 sizes per app session) for silky-smooth
/// edges with zero aliasing or double-edge hardening.
fn squircle_alpha_mask(device_px: u32) -> Option<Arc<Vec<u8>>> {
    static MASK_CACHE: OnceLock<Mutex<HashMap<u32, Arc<Vec<u8>>>>> = OnceLock::new();
    let cache = MASK_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&device_px)
    {
        return Some(hit.clone());
    }

    const SS: u32 = 4;
    let hi = device_px.checked_mul(SS)?;
    let path = build_apple_squircle_skia_path(hi as f32)?;
    let mut hi_pixmap = tiny_skia::Pixmap::new(hi, hi)?;
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    hi_pixmap.fill_path(
        &path,
        &paint,
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );

    let src = hi_pixmap.data();
    let hi_stride = (hi * 4) as usize;
    let mut mask = vec![0u8; (device_px * device_px) as usize];
    for y in 0..device_px {
        let sy_base = (y * SS) as usize;
        for x in 0..device_px {
            let sx_base = (x * SS) as usize;
            let mut sum = 0u32;
            for dy in 0..SS as usize {
                let row = (sy_base + dy) * hi_stride;
                for dx in 0..SS as usize {
                    sum += src[row + (sx_base + dx) * 4 + 3] as u32;
                }
            }
            mask[(y * device_px + x) as usize] = ((sum + 8) / 16) as u8;
        }
    }

    let arc = Arc::new(mask);
    if let Ok(mut guard) = cache.lock() {
        guard.insert(device_px, arc.clone());
    }
    Some(arc)
}

/// Paint an inset hairline border seamlessly along the Apple squircle boundary onto an opaque
/// canvas. Because the stroke is centered on the outer squircle path at `2 * border_device_px`,
/// the inner half forms an exact inset hairline while the outer half bleeds the exact border-tinted
/// color past the mask edge — preventing any dark halo even under subpixel bilinear sampling.
fn stroke_squircle_inner_border(
    pixmap: &mut tiny_skia::Pixmap,
    border_rgba: [u8; 4],
    border_device_px: f32,
) {
    let Some(path) = build_apple_squircle_skia_path(pixmap.width() as f32) else {
        return;
    };
    let mut paint = tiny_skia::Paint::default();
    paint.set_color_rgba8(
        border_rgba[0],
        border_rgba[1],
        border_rgba[2],
        border_rgba[3],
    );
    paint.anti_alias = true;
    let stroke = tiny_skia::Stroke {
        width: (border_device_px * 2.0).max(1.0),
        ..Default::default()
    };
    pixmap.stroke_path(
        &path,
        &paint,
        &stroke,
        tiny_skia::Transform::identity(),
        None,
    );
}

fn hex_to_rgb8(hex: u32) -> (u8, u8, u8) {
    (
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

/// Convert a solid-background opaque RGBA pixmap into a straight BGRA GPUI `RenderImage`
/// masked by the 4x4-supersampled Apple squircle coverage mask.
///
/// RGB channels stay filled with the opaque tile/border color even in the transparent corners,
/// so GPUI's `blend_color` produces a single crisp, halo-free antialiased edge without needing
/// GPU corner-radius clipping or stacked border divs.
fn squircle_pixmap_to_render_image(pixmap: tiny_skia::Pixmap) -> Option<Arc<RenderImage>> {
    let w = pixmap.width();
    let h = pixmap.height();
    if w != h {
        return None;
    }
    let mask = squircle_alpha_mask(w)?;
    let mut data = pixmap.take();
    for (px, &alpha) in data.chunks_exact_mut(4).zip(mask.iter()) {
        // Source pixmap is opaque (A=255), so RGB is already unpremultiplied;
        // swap R<->B for GPUI BGRA and write the supersampled squircle coverage to A.
        px.swap(0, 2);
        px[3] = alpha;
    }
    let buf = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(w, h, data)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(buf)])))
}

/// Draw an SVG or bitmap onto an opaque tile with an optional inset border and the Apple squircle
/// mask, at exact 1:1 device pixels. Takes milliseconds, so [`IconCache`] runs it in the background.
fn rasterize_tile(
    file: &[u8],
    (tile_hex, border): (u32, Option<[u8; 4]>),
    device_px: u32,
    scale_factor: f32,
) -> Option<Arc<RenderImage>> {
    let (br, bg, bb) = hex_to_rgb8(tile_hex);
    let mut pixmap = tiny_skia::Pixmap::new(device_px, device_px)?;
    pixmap.fill(tiny_skia::Color::from_rgba8(br, bg, bb, 255));

    if is_svg_bytes(file) {
        let opts = resvg::usvg::Options::default();
        let tree = resvg::usvg::Tree::from_data(file, &opts).ok()?;
        let w = tree.size().width().max(1.0);
        let h = tree.size().height().max(1.0);
        let scale = device_px as f32 / w.max(h);
        let dx = (device_px as f32 - w * scale) * 0.5;
        let dy = (device_px as f32 - h * scale) * 0.5;
        let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
    } else {
        let decoded = image::load_from_memory(file).ok()?;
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

        let dst = pixmap.data_mut();
        for (dst_px, src_px) in dst.chunks_exact_mut(4).zip(resized.pixels()) {
            let a = src_px[3] as u32;
            let inv = 255 - a;
            dst_px[0] = ((src_px[0] as u32 * a + br as u32 * inv + 127) / 255) as u8;
            dst_px[1] = ((src_px[1] as u32 * a + bg as u32 * inv + 127) / 255) as u8;
            dst_px[2] = ((src_px[2] as u32 * a + bb as u32 * inv + 127) / 255) as u8;
            dst_px[3] = 255;
        }
    }

    if let Some(border) = border {
        stroke_squircle_inner_border(&mut pixmap, border, scale_factor.max(1.0));
    }
    squircle_pixmap_to_render_image(pixmap)
}

pub(crate) fn custom_border_rgba(dark: bool, selected: bool) -> [u8; 4] {
    if selected {
        [255, 255, 255, 71]
    } else if dark {
        [255, 255, 255, 36]
    } else {
        [17, 24, 44, 26]
    }
}

pub fn custom_tile_bg_hex(dark: bool) -> u32 {
    if dark { 0x2C2F38 } else { 0xFFFFFF }
}

/// Where the picture of an entry icon comes from.
#[derive(Clone, Copy)]
pub enum IconArt<'a> {
    BuiltIn(&'static EntryIconSpec),
    /// KDBX4 `CustomIcon` stored in the vault.
    Custom(&'a Vault, Uuid),
    /// Image file picked in the editor but not saved yet.
    Unsaved(&'a [u8]),
}

impl<'a> IconArt<'a> {
    /// `None` means the monogram. `custom_icon_id` stands in for a built-in icon that this version
    /// does not know.
    pub fn for_entry(
        icon: &EntryIcon,
        custom_icon_id: Option<Uuid>,
        vault: &'a Vault,
    ) -> Option<Self> {
        match icon {
            EntryIcon::BuiltIn(id) => find_entry_icon(id)
                .map(Self::BuiltIn)
                .or(custom_icon_id.map(|id| Self::Custom(vault, id))),
            EntryIcon::Custom(id) => Some(Self::Custom(vault, *id)),
            EntryIcon::Placeholder => None,
        }
    }

    fn id(self) -> ArtId {
        match self {
            Self::BuiltIn(spec) => ArtId::BuiltIn(spec.id),
            Self::Custom(_, id) => ArtId::Custom(id),
            Self::Unsaved(file) => {
                let mut hasher = DefaultHasher::new();
                file.hash(&mut hasher);
                ArtId::Unsaved(hasher.finish())
            }
        }
    }

    fn file(self, dark: bool) -> Option<Cow<'static, [u8]>> {
        match self {
            Self::BuiltIn(spec) => Some(spec.glyph_bytes_for_theme(dark).into()),
            Self::Custom(vault, id) => vault.custom_icon_bytes(id).map(Cow::Owned),
            Self::Unsaved(file) => Some(file.to_vec().into()),
        }
    }

    fn tile_hex_and_border_rgba(self, dark: bool, selected: bool) -> (u32, Option<[u8; 4]>) {
        match self {
            Self::BuiltIn(spec) => spec.tile_hex_and_border_rgba(dark, selected),
            Self::Custom(..) | Self::Unsaved(_) => (
                custom_tile_bg_hex(dark),
                Some(custom_border_rgba(dark, selected)),
            ),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ArtId {
    BuiltIn(&'static str),
    Custom(Uuid),
    Unsaved(u64),
}

/// Everything that changes the pixels of an icon.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct IconKey {
    art: ArtId,
    dark: bool,
    selected: bool,
    device_px: u32,
    scale_tenths: u32,
}

struct IconLoad {
    /// Empty while loading. `None` if the file is not a valid image.
    image: Arc<OnceLock<Option<Arc<RenderImage>>>>,
    /// Dropping it cancels the work.
    _task: Task<()>,
}

/// Images of the entry icons of one unlocked vault. They are rasterized in the background, so
/// drawing never waits for them.
#[derive(Default)]
pub struct IconCache(RefCell<HashMap<IconKey, IconLoad>>);

impl IconCache {
    /// The icon as it can be drawn now. While its image is loading, this is a blank tile, and the
    /// current view is drawn again on the next frame.
    pub fn tile(
        &self,
        art: Option<IconArt>,
        title: &str,
        size_px: f32,
        selected: bool,
        window: &Window,
        cx: &App,
    ) -> IconTile {
        let content = art
            .and_then(|art| self.load(art, size_px, selected, window, cx))
            .unwrap_or_else(|| IconContent::Monogram {
                title: title.to_string().into(),
                selected,
            });
        IconTile { size_px, content }
    }

    /// `None` if there is no valid image.
    fn load(
        &self,
        art: IconArt,
        size_px: f32,
        selected: bool,
        window: &Window,
        cx: &App,
    ) -> Option<IconContent> {
        let dark = cx.theme().is_dark();
        let scale_factor = window.scale_factor();
        let key = IconKey {
            art: art.id(),
            dark,
            selected,
            device_px: icon_device_px(size_px, scale_factor),
            scale_tenths: (scale_factor.max(1.0) * 10.0).round() as u32,
        };
        let style = art.tile_hex_and_border_rgba(dark, selected);

        let mut loads = self.0.borrow_mut();
        if let Some(load) = loads.get(&key) {
            if let Some(image) = load.image.get() {
                return image.clone().map(IconContent::Image);
            }
        } else {
            let file = art.file(dark)?;
            let image = Arc::new(OnceLock::new());
            let task = cx.background_executor().spawn({
                let image = image.clone();
                async move {
                    let _ = image.set(rasterize_tile(&file, style, key.device_px, scale_factor));
                }
            });
            loads.insert(key, IconLoad { image, _task: task });
        }

        window.request_animation_frame();
        // Selecting only changes the border, so keep the normal icon instead of blinking.
        let normal = loads.get(&IconKey {
            selected: false,
            ..key
        });
        Some(match normal.and_then(|load| load.image.get()) {
            Some(Some(image)) => IconContent::Image(image.clone()),
            _ => IconContent::Blank { tile_hex: style.0 },
        })
    }

    /// Free all images, including their GPU copies.
    pub fn clear(&self, cx: &mut App) {
        for load in self.0.take().into_values() {
            if let Some(Some(image)) = load.image.get() {
                cx.drop_image(image.clone(), None);
            }
        }
    }
}

/// An entry icon ready to draw, made by [`IconCache::tile`].
#[derive(Clone, IntoElement)]
pub struct IconTile {
    size_px: f32,
    content: IconContent,
}

#[derive(Clone)]
enum IconContent {
    Image(Arc<RenderImage>),
    Blank { tile_hex: u32 },
    Monogram { title: SharedString, selected: bool },
}

impl RenderOnce for IconTile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = px(self.size_px);
        match self.content {
            IconContent::Image(image) => img(image).size(size).flex_shrink_0().into_any_element(),
            IconContent::Blank { tile_hex } => div()
                .size(size)
                .flex_shrink_0()
                .rounded(px(entry_icon_radius(self.size_px)))
                .bg(rgb(tile_hex))
                .into_any_element(),
            IconContent::Monogram {
                title,
                selected: true,
            } => avatar_badge_selected(&title, self.size_px).into_any_element(),
            IconContent::Monogram { title, .. } => {
                avatar_badge(&title, self.size_px, cx.theme().is_dark()).into_any_element()
            }
        }
    }
}

/// Squircle badge of the Login template, which has no built-in icon: vivid indigo with a crisp
/// white Globe glyph (matches `TileTone::Vivid`).
pub fn render_login_template_tile(size_px: f32, dark: bool) -> AnyElement {
    let fill = if dark { rgb(0x554CE8) } else { rgb(0x4F46E5) };
    div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(size_px))
        .h(px(size_px))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    if let Some(path) = build_apple_squircle_gpui_path(
                        f32::from(bounds.origin.x),
                        f32::from(bounds.origin.y),
                        f32::from(bounds.size.width),
                        f32::from(bounds.size.height),
                    ) {
                        window.paint_path(path, fill);
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(
            Icon::new(IconName::Globe)
                .size(px(size_px * 0.54))
                .text_color(rgb(0xFFFFFF)),
        )
        .into_any_element()
}

pub(crate) fn is_svg_bytes(bytes: &[u8]) -> bool {
    let Ok(head) = std::str::from_utf8(&bytes[..bytes.len().min(256)]) else {
        return false;
    };
    head.contains("<svg")
}

/// Rasterize a curated built-in `EntryIcon` (Light-mode Apple squircle tile + glyph) to a 128x128
/// PNG suitable for embedding in KDBX4 `Meta/CustomIcons` (cross-client parity with KeePassium,
/// KeePassDX, and KeePassXC).
pub fn rasterize_builtin_to_png(id: &str) -> Option<Vec<u8>> {
    let spec = find_entry_icon(id)?;
    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(spec.svg_bytes, &opts).ok()?;

    let mut pixmap = tiny_skia::Pixmap::new(KDBX_ICON_SIZE, KDBX_ICON_SIZE)?;
    let (r, g, b) = hex_to_rgb8(spec.light_bg_hex());
    pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));

    let sx = KDBX_ICON_SIZE as f32 / tree.size().width().max(1.0);
    let sy = KDBX_ICON_SIZE as f32 / tree.size().height().max(1.0);
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );

    if matches!(spec.tone, TileTone::WhiteBase | TileTone::NeutralMonotone) {
        stroke_squircle_inner_border(&mut pixmap, [15, 23, 42, 31], 3.0);
    }

    // Apply the Apple squircle alpha mask as premultiplied RGBA for `tiny_skia::Pixmap::encode_png`.
    let mask = squircle_alpha_mask(KDBX_ICON_SIZE)?;
    for (px, &alpha) in pixmap.data_mut().chunks_exact_mut(4).zip(mask.iter()) {
        let a = alpha as u32;
        px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
        px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
        px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
        px[3] = alpha;
    }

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
        let svg_text = std::str::from_utf8(raw_bytes)
            .map_err(|_| "SVG file is not valid UTF-8.".to_string())?;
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
    use gpui_kit::{Context, Render, TestAppContext, VisualTestContext};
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
            let decoded_rgba = decoded.to_rgba8();
            assert_eq!(
                decoded_rgba.get_pixel(0, 0)[3],
                0,
                "`{}` PNG corner should be transparent outside squircle",
                spec.id
            );
            assert_eq!(
                decoded_rgba.get_pixel(KDBX_ICON_SIZE / 2, KDBX_ICON_SIZE / 2)[3],
                255,
                "`{}` PNG center should be opaque",
                spec.id
            );

            // Also verify exact 1:1 device-pixel RenderImage for 36px@2x (72px) in both Light & Dark
            for dark in [false, true] {
                let style = spec.tile_hex_and_border_rgba(dark, false);
                let ri = rasterize_tile(spec.glyph_bytes_for_theme(dark), style, 72, 2.0)
                    .unwrap_or_else(|| panic!("failed to build RenderImage for `{}`", spec.id));
                assert_eq!(ri.size(0).width.0, 72);
                assert_eq!(ri.size(0).height.0, 72);
                let bytes = ri.as_bytes(0).unwrap();
                // Corner pixel is transparent (A=0) outside the Apple squircle, center is opaque (A=255)
                assert_eq!(bytes[3], 0);
                let center_idx = ((36 * 72 + 36) * 4) as usize;
                assert_eq!(bytes[center_idx + 3], 255);
            }
        }
    }

    struct IconView {
        icons: IconCache,
        /// `None` shows a built-in icon.
        file: Option<Vec<u8>>,
        selected: bool,
        shown: Option<IconContent>,
    }

    impl Render for IconView {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let art = match &self.file {
                Some(file) => IconArt::Unsaved(file),
                None => IconArt::BuiltIn(find_entry_icon("github").unwrap()),
            };
            let icons = &self.icons;
            let tile = icons.tile(Some(art), "Title", 36.0, self.selected, window, cx);
            self.shown = Some(tile.content.clone());
            tile
        }
    }

    #[gpui_kit::test]
    fn icons_load_in_the_background(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|_, _| IconView {
            icons: IconCache::default(),
            file: None,
            selected: false,
            shown: None,
        });
        // What the view shows right after a change, and what it shows once loading is done.
        let mut show = |file: Option<&[u8]>, selected| {
            let draw = |cx: &mut VisualTestContext| {
                cx.update(|window, cx| {
                    view.update(cx, |view, cx| {
                        view.file = file.map(<[u8]>::to_vec);
                        view.selected = selected;
                        cx.notify();
                    });
                    window.draw(cx).clear(cx);
                });
                view.read_with(cx, |view, _| view.shown.clone().unwrap())
            };
            let first = draw(cx);
            cx.run_until_parked();
            (first, draw(cx))
        };

        let png = rasterize_builtin_to_png("github").unwrap();
        for file in [None, Some(&png[..])] {
            let (first, IconContent::Image(normal)) = show(file, false) else {
                panic!("the icon did not load");
            };
            assert!(file.is_none() || matches!(first, IconContent::Blank { .. }));
            // Selecting keeps the normal icon until the selected one is ready.
            let (first, second) = show(file, true);
            assert!(matches!(first, IconContent::Image(image) if image.id == normal.id));
            assert!(matches!(second, IconContent::Image(image) if image.id != normal.id));
        }
        let (_, broken) = show(Some(b"not an image"), false);
        assert!(matches!(broken, IconContent::Monogram { .. }));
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
