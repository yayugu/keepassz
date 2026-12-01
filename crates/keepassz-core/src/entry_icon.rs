//! Password entry icon (`EntryIcon`) resolution, conservative domain matching,
//! and automatic non-login category detection.
//!
//! `EntryIcon` is strictly scoped to password vault entries (Service Icons,
//! Category Icons, KDBX4 Custom Icons, and Placeholder monograms) — distinct
//! from KeePassZ's desktop `AppIcon`, padlock `BrandIcon`, and Lucide UI chrome
//! icons. See `docs/ENTRY_ICON_DESIGN.md`.

use std::net::IpAddr;

use psl::Psl as _;
use url::Url;
use uuid::Uuid;

use crate::vault::CustomField;

/// KDBX4 `Entry/CustomData` key storing an explicit built-in `EntryIcon` ID.
pub const ENTRY_ICON_CUSTOM_DATA_KEY: &str = "keepassz.icon";

/// Resolved visual badge for a password entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryIcon {
    /// Curated built-in Service or Category icon by canonical slug (e.g. `"github"`, `"card-visa"`).
    BuiltIn(String),
    /// KDBX4 `CustomIcon` stored in `Meta/CustomIcons` (bytes via `Vault::custom_icon_bytes`).
    Custom(Uuid),
    /// Unmatched entry — renders KeePassZ's pastel monogram/initials placeholder.
    Placeholder,
}

/// Explicit icon selection submitted in `EntryDraft` when creating or editing an entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum EntryIconChoice {
    /// Preserve the entry's current icon untouched (default for edits that don't touch the icon).
    #[default]
    Unchanged,
    /// Clear manual overrides (`keepassz.icon` and KDBX4 `CustomIcon`) and use automatic resolution.
    Automatic,
    /// Explicitly choose a built-in Service or Category icon ID.
    /// When `kdbx_png` is supplied, also embeds a normalized PNG into KDBX4 `CustomIcons` so
    /// mobile/desktop KDBX clients (KeePassium, KeePassDX, KeePassXC) display the chosen icon.
    BuiltIn {
        id: String,
        kdbx_png: Option<Vec<u8>>,
    },
    /// Upload a normalized user PNG (128x128) into KDBX4 `CustomIcons` and clear `keepassz.icon`.
    CustomPng(Vec<u8>),
}

/// All built-in Service icon IDs currently mapped by `resolve_service_icon_id`.
/// Used by UI crate tests to guarantee every mapped ID has a rendered SVG asset.
pub const MAPPED_SERVICE_ICON_IDS: &[&str] = &[
    // Phase 1 Flagship (26)
    "github",
    "google",
    "apple",
    "microsoft",
    "amazon",
    "aws",
    "rakuten",
    "yahoo-jp",
    "openai",
    "anthropic",
    "cloudflare",
    "slack",
    "discord",
    "notion",
    "dropbox",
    "1password",
    "x",
    "line",
    "netflix",
    "spotify",
    "paypal",
    "stripe",
    "mercari",
    "paypay",
    "smbc-bank",
    "smbc-card",
    // Batch 1: Tech, Dev, Cloud & SaaS (34)
    "box",
    "proton",
    "nextcloud",
    "firefox",
    "bitwarden",
    "gitlab",
    "bitbucket",
    "perplexity",
    "openrouter",
    "deepseek",
    "vercel",
    "netlify",
    "heroku",
    "oracle-cloud",
    "vultr",
    "docker",
    "npm",
    "jetbrains",
    "atlassian",
    "datadog",
    "pagerduty",
    "tailscale",
    "figma",
    "linear",
    "zoom",
    "adobe",
    "canva",
    "evernote",
    "deepl",
    "grammarly",
    "docusign",
    "zendesk",
    "wordpress",
    "indeed",
    // Batch 2: JP Dev/Work, Social/Media, Entertainment (33)
    "qiita",
    "zenn",
    "connpass",
    "nulab",
    "smarthr",
    "jobcan",
    "freee",
    "instagram",
    "facebook",
    "threads",
    "linkedin",
    "reddit",
    "bluesky",
    "telegram",
    "note-jp",
    "hatena",
    "pixiv",
    "ameba",
    "skeb",
    "nikkei",
    "nhk",
    "disney-plus",
    "hulu",
    "unext",
    "abema",
    "tver",
    "radiko",
    "niconico",
    "twitch",
    "soundcloud",
    "dmm",
    "steam",
    "nintendo",
    // Batch 3: Gaming, Tickets, Books, EC & Delivery (22)
    "playstation",
    "xbox",
    "epicgames",
    "ea",
    "vrchat",
    "pia",
    "eplus",
    "l-tike",
    "bookwalker",
    "zozotown",
    "yodobashi",
    "biccamera",
    "uniqlo",
    "muji",
    "ikea",
    "nitori",
    "aliexpress",
    "ebay",
    "shein",
    "yamato",
    "japanpost",
    "kakaku",
    // Batch 4: Finance, JP Banks, Crypto, Travel, Telecom & Utilities (30)
    "wise",
    "revolut",
    "moneyforward",
    "sbi-netbank",
    "sbi-sec",
    "mufg",
    "mizuho",
    "jp-bank",
    "saison",
    "bitflyer",
    "coincheck",
    "binance",
    "bitbank",
    "ana",
    "jal",
    "jr-east",
    "smart-ex",
    "airbnb",
    "booking",
    "trip",
    "jalan",
    "uber",
    "docomo",
    "au",
    "povo",
    "softbank",
    "linemo",
    "iijmio",
    "tepco",
    "tokyo-gas",
];

/// All auto-detected Category icon IDs returned by `detect_category_icon_id`.
pub const AUTO_CATEGORY_ICON_IDS: &[&str] = &[
    "card-visa",
    "card-mastercard",
    "card-jcb",
    "card-amex",
    "card",
    "wifi",
    "server",
    "note",
    "password",
];

/// Determine whether a custom field represents a payment card number.
/// Shared between `EntryIcon` auto-detection and detail-pane card masking.
pub fn is_card_number_field(name: &str, value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || c == ' ' || c == '-')
    {
        return false;
    }
    let digit_count = trimmed.chars().filter(char::is_ascii_digit).count();
    if !(13..=19).contains(&digit_count) {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    lower.contains("card")
        || lower.contains("number")
        || lower == "cc"
        || lower.starts_with("cc ")
        || lower.ends_with(" cc")
        || name.contains("カード")
        || name.contains("番号")
}

/// Detect the credit card brand icon ID from a card number string using standard BIN/IIN prefixes.
pub fn detect_card_brand_icon(value: &str) -> &'static str {
    let digits: String = value.chars().filter(char::is_ascii_digit).collect();
    let len = digits.len();
    if digits.starts_with('4') && (13..=19).contains(&len) {
        return "card-visa";
    }
    if len == 15 && (digits.starts_with("34") || digits.starts_with("37")) {
        return "card-amex";
    }
    if len >= 4 {
        if let Ok(p4) = digits[..4].parse::<u32>() {
            if (3528..=3589).contains(&p4) && (16..=19).contains(&len) {
                return "card-jcb";
            }
            if (2221..=2720).contains(&p4) && len == 16 {
                return "card-mastercard";
            }
        }
    }
    if len == 16 {
        if let Ok(p2) = digits[..2].parse::<u32>() {
            if (51..=55).contains(&p2) {
                return "card-mastercard";
            }
        }
    }
    "card"
}

/// Resolve an entry's icon following the strict priority order in `docs/ENTRY_ICON_DESIGN.md`:
/// 1. Explicit `keepassz.icon` built-in override
/// 2. KDBX4 `CustomIcon` UUID
/// 3. Conservative URL → Service Icon match
/// 4. Auto-detected Category Icon (non-standard-login items only)
/// 5. Pastel Monogram Placeholder
#[allow(clippy::too_many_arguments)]
pub fn resolve_entry_icon(
    explicit_builtin: Option<&str>,
    custom_icon_id: Option<Uuid>,
    title: &str,
    url: &str,
    username: &str,
    has_password: bool,
    custom_fields: &[CustomField],
) -> EntryIcon {
    if let Some(id) = explicit_builtin.map(str::trim).filter(|s| !s.is_empty()) {
        return EntryIcon::BuiltIn(id.to_string());
    }
    if let Some(cid) = custom_icon_id {
        return EntryIcon::Custom(cid);
    }
    if let Some(service_id) = resolve_service_icon_id(url) {
        return EntryIcon::BuiltIn(service_id.to_string());
    }
    if let Some(category_id) =
        detect_category_icon_id(title, url, username, has_password, custom_fields)
    {
        return EntryIcon::BuiltIn(category_id.to_string());
    }
    EntryIcon::Placeholder
}

/// Extract normalized lowercase host (without trailing dot) and scheme from a raw URL field.
fn parse_url_parts(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = if trimmed.contains("://") {
        Url::parse(trimmed).ok()?
    } else {
        Url::parse(&format!("https://{trimmed}")).ok()?
    };
    let scheme = parsed.scheme().to_ascii_lowercase();
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    Some((scheme, host))
}

/// Extract the registrable domain (`eTLD+1`) via the Public Suffix List.
fn registrable_domain(host: &str) -> String {
    psl::List
        .domain(host.as_bytes())
        .and_then(|d| std::str::from_utf8(d.as_bytes()).ok())
        .map(str::to_string)
        .unwrap_or_else(|| host.to_string())
}

fn host_matches_suffix(host: &str, suffix: &str) -> bool {
    host == suffix || host.ends_with(&format!(".{suffix}"))
}

/// Conservatively map a URL to a curated built-in Service Icon ID.
///
/// Bundling is intentionally conservative: only domains sharing the same SSO/account
/// identity or regional storefronts of the exact same brand share an icon. Distinct
/// services (e.g. `amazon` vs `aws`, `smbc-bank` vs `smbc-card`) are never conflated.
pub fn resolve_service_icon_id(raw_url: &str) -> Option<&'static str> {
    let (scheme, host) = parse_url_parts(raw_url)?;
    if !matches!(scheme.as_str(), "http" | "https") {
        return None;
    }
    if host == "localhost" || host.parse::<IpAddr>().is_ok() {
        return None;
    }

    // 1. Explicit host / subdomain overrides (evaluated before eTLD+1).
    if host_matches_suffix(&host, "aws.amazon.com")
        || host_matches_suffix(&host, "amazonaws.com")
        || host_matches_suffix(&host, "awsapps.com")
    {
        return Some("aws");
    }
    // Conservative split: Japan Post Bank vs Japan Post postal service
    if host_matches_suffix(&host, "jp-bank.japanpost.jp") {
        return Some("jp-bank");
    }
    // Conservative split: povo order portal on au.com vs au account
    if host_matches_suffix(&host, "povo-order.au.com") {
        return Some("povo");
    }
    // Oracle Cloud (distinct from general oracle.com marketing)
    if host_matches_suffix(&host, "cloud.oracle.com")
        || host_matches_suffix(&host, "oraclecloud.com")
    {
        return Some("oracle-cloud");
    }

    // 2. Exact registrable domain (eTLD+1) rules.
    let base = registrable_domain(&host);
    match base.as_str() {
        // --- Phase 1 Flagship ---
        "github.com" => Some("github"),
        // Unified Google Account SSO
        "google.com" | "google.co.jp" | "youtube.com" | "gmail.com" => Some("google"),
        // Unified Apple Account SSO
        "apple.com" | "icloud.com" => Some("apple"),
        // Unified Microsoft Account SSO
        "microsoft.com" | "microsoftonline.com" | "live.com" | "outlook.com" | "office.com" => {
            Some("microsoft")
        }
        // Regional Amazon storefronts (AWS already matched above)
        "amazon.co.jp" | "amazon.com" | "amazon.co.uk" | "amazon.de" | "amazon.fr"
        | "amazon.ca" | "amazon.com.au" => Some("amazon"),
        // Conservative: only rakuten.co.jp (bank/sec have separate logins)
        "rakuten.co.jp" => Some("rakuten"),
        "yahoo.co.jp" => Some("yahoo-jp"),
        "openai.com" | "chatgpt.com" => Some("openai"),
        "anthropic.com" | "claude.ai" => Some("anthropic"),
        "cloudflare.com" => Some("cloudflare"),
        "slack.com" => Some("slack"),
        "discord.com" | "discordapp.com" => Some("discord"),
        "notion.so" | "notion.site" => Some("notion"),
        "dropbox.com" => Some("dropbox"),
        "1password.com" => Some("1password"),
        "x.com" | "twitter.com" => Some("x"),
        "line.me" | "line.biz" => Some("line"),
        "netflix.com" => Some("netflix"),
        "spotify.com" => Some("spotify"),
        "paypal.com" => Some("paypal"),
        "stripe.com" => Some("stripe"),
        "mercari.com" | "mercari.jp" => Some("mercari"),
        "paypay.ne.jp" => Some("paypay"),
        // Conservative split: SMBC Bank vs SMBC Card (Vpass)
        "smbc.co.jp" => Some("smbc-bank"),
        "smbc-card.com" => Some("smbc-card"),

        // --- Batch 1: Tech, Dev, Cloud & SaaS ---
        "box.com" => Some("box"),
        "proton.me" | "protonmail.com" => Some("proton"),
        "nextcloud.com" => Some("nextcloud"),
        "mozilla.org" | "firefox.com" => Some("firefox"),
        "bitwarden.com" => Some("bitwarden"),
        "gitlab.com" => Some("gitlab"),
        "bitbucket.org" => Some("bitbucket"),
        "perplexity.ai" => Some("perplexity"),
        "openrouter.ai" => Some("openrouter"),
        "deepseek.com" => Some("deepseek"),
        "vercel.com" => Some("vercel"),
        "netlify.com" => Some("netlify"),
        "heroku.com" => Some("heroku"),
        "vultr.com" => Some("vultr"),
        "docker.com" => Some("docker"),
        "npmjs.com" => Some("npm"),
        "jetbrains.com" => Some("jetbrains"),
        "atlassian.com" | "atlassian.net" => Some("atlassian"),
        "datadoghq.com" | "datadoghq.eu" => Some("datadog"),
        "pagerduty.com" => Some("pagerduty"),
        "tailscale.com" => Some("tailscale"),
        "figma.com" => Some("figma"),
        "linear.app" => Some("linear"),
        "zoom.us" | "zoom.com" => Some("zoom"),
        "adobe.com" => Some("adobe"),
        "canva.com" => Some("canva"),
        "evernote.com" => Some("evernote"),
        "deepl.com" => Some("deepl"),
        "grammarly.com" => Some("grammarly"),
        "docusign.com" | "docusign.net" => Some("docusign"),
        "zendesk.com" => Some("zendesk"),
        "wordpress.com" => Some("wordpress"),
        "indeed.com" => Some("indeed"),

        // --- Batch 2: JP Dev/Work, Social/Media & Entertainment ---
        "qiita.com" => Some("qiita"),
        "zenn.dev" => Some("zenn"),
        "connpass.com" => Some("connpass"),
        // Unified Nulab Account SSO (Backlog / Cacoo / Nulab)
        "nulab.com" | "backlog.com" | "backlog.jp" | "cacoo.com" => Some("nulab"),
        "smarthr.jp" => Some("smarthr"),
        "jobcan.jp" | "jobcan.ne.jp" => Some("jobcan"),
        "freee.co.jp" => Some("freee"),
        "instagram.com" => Some("instagram"),
        "facebook.com" | "meta.com" => Some("facebook"),
        "threads.net" | "threads.com" => Some("threads"),
        "linkedin.com" => Some("linkedin"),
        "reddit.com" => Some("reddit"),
        "bsky.app" => Some("bluesky"),
        "telegram.org" | "t.me" => Some("telegram"),
        "note.com" => Some("note-jp"),
        "hatena.ne.jp" | "hatena.jp" => Some("hatena"),
        "pixiv.net" => Some("pixiv"),
        "ameba.jp" | "ameblo.jp" => Some("ameba"),
        "skeb.jp" => Some("skeb"),
        "nikkei.com" => Some("nikkei"),
        "nhk.or.jp" => Some("nhk"),
        "disneyplus.com" | "disney.go.com" => Some("disney-plus"),
        "hulu.jp" | "hulu.com" | "happyon.jp" => Some("hulu"),
        "unext.jp" => Some("unext"),
        "abema.tv" => Some("abema"),
        "tver.jp" => Some("tver"),
        "radiko.jp" => Some("radiko"),
        "nicovideo.jp" => Some("niconico"),
        "twitch.tv" => Some("twitch"),
        "soundcloud.com" => Some("soundcloud"),
        "dmm.com" | "dmm.co.jp" => Some("dmm"),
        "steampowered.com" | "steamcommunity.com" => Some("steam"),
        "nintendo.com" | "nintendo.co.jp" => Some("nintendo"),

        // --- Batch 3: Gaming, Tickets, Books, EC & Delivery ---
        "playstation.com" | "sonyentertainmentnetwork.com" => Some("playstation"),
        "xbox.com" => Some("xbox"),
        "epicgames.com" => Some("epicgames"),
        "ea.com" => Some("ea"),
        "vrchat.com" => Some("vrchat"),
        "pia.jp" => Some("pia"),
        "eplus.jp" => Some("eplus"),
        "l-tike.com" => Some("l-tike"),
        "bookwalker.jp" => Some("bookwalker"),
        "zozo.jp" => Some("zozotown"),
        "yodobashi.com" => Some("yodobashi"),
        "biccamera.com" => Some("biccamera"),
        "uniqlo.com" => Some("uniqlo"),
        "muji.com" | "muji.net" => Some("muji"),
        "ikea.com" => Some("ikea"),
        "nitori-net.jp" => Some("nitori"),
        "aliexpress.com" => Some("aliexpress"),
        "ebay.com" => Some("ebay"),
        "shein.com" => Some("shein"),
        "kuronekoyamato.co.jp" => Some("yamato"),
        // Japan Post postal service (jp-bank.japanpost.jp matched above)
        "japanpost.jp" => Some("japanpost"),
        "kakaku.com" => Some("kakaku"),

        // --- Batch 4: Finance, JP Banks, Crypto, Travel, Telecom & Utilities ---
        "wise.com" => Some("wise"),
        "revolut.com" => Some("revolut"),
        "moneyforward.com" => Some("moneyforward"),
        // Conservative split: Sumishin SBI Net Bank vs SBI Securities
        "netbk.co.jp" => Some("sbi-netbank"),
        "sbisec.co.jp" => Some("sbi-sec"),
        "mufg.jp" => Some("mufg"),
        "mizuhobank.co.jp" | "mizuho-fg.co.jp" => Some("mizuho"),
        "saisoncard.co.jp" => Some("saison"),
        "bitflyer.jp" | "bitflyer.com" => Some("bitflyer"),
        "coincheck.com" => Some("coincheck"),
        "binance.com" => Some("binance"),
        "bitbank.cc" => Some("bitbank"),
        "ana.co.jp" => Some("ana"),
        "jal.co.jp" => Some("jal"),
        // Unified JR East online ecosystem (Ekinet / JRE POINT / Suica)
        "eki-net.com" | "jrepoint.jp" | "suicapoint.com" | "jreast.co.jp" => Some("jr-east"),
        "jr-central.co.jp" | "smart-ex.jp" => Some("smart-ex"),
        "airbnb.com" | "airbnb.jp" => Some("airbnb"),
        "booking.com" => Some("booking"),
        "trip.com" => Some("trip"),
        "jalan.net" => Some("jalan"),
        "uber.com" | "ubereats.com" => Some("uber"),
        // Unified d-account SSO (docomo + ahamo)
        "docomo.ne.jp" | "ahamo.com" => Some("docomo"),
        // Conservative split: au vs povo (povo-order.au.com matched above)
        "auone.jp" | "au.com" => Some("au"),
        "povo.jp" => Some("povo"),
        // Conservative split: SoftBank vs LINEMO
        "softbank.jp" => Some("softbank"),
        "linemo.jp" => Some("linemo"),
        "iijmio.jp" => Some("iijmio"),
        "tepco.co.jp" => Some("tepco"),
        "tokyo-gas.co.jp" => Some("tokyo-gas"),

        _ => None,
    }
}

fn is_local_router_host(host: &str) -> bool {
    const ROUTER_DOMAINS: &[&str] = &[
        "tplinkwifi.net",
        "speedwifi.home",
        "routerlogin.net",
        "routerlogin.com",
        "fritz.box",
        "orbilogin.com",
        "mywifiext.net",
        "asusrouter.com",
        "aterm.me",
    ];
    ROUTER_DOMAINS.iter().any(|d| host_matches_suffix(host, d))
}

fn is_private_or_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn mentions_wifi(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("wi-fi")
        || lower.contains("wifi")
        || lower.contains("ssid")
        || lower.contains("router")
        || text.contains("ルーター")
        || text.contains("無線")
}

/// 100% deterministic, field-derived entry category (zero extra KDBX metadata required).
///
/// Every entry belongs to exactly one category based solely on its populated fields,
/// staying aligned with automatic category icon detection ([`detect_category_icon_id`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntryCategory {
    Login,
    CreditCard,
    Note,
    Password,
    Wifi,
    Server,
}

impl EntryCategory {
    /// Display order for sidebar category navigation.
    pub const ALL: [EntryCategory; 6] = [
        EntryCategory::Login,
        EntryCategory::CreditCard,
        EntryCategory::Note,
        EntryCategory::Password,
        EntryCategory::Wifi,
        EntryCategory::Server,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EntryCategory::Login => "Login",
            EntryCategory::CreditCard => "Credit Card",
            EntryCategory::Note => "Note",
            EntryCategory::Password => "Password",
            EntryCategory::Wifi => "Wi-Fi",
            EntryCategory::Server => "Server",
        }
    }
}

/// Deterministically classify an entry purely from its populated fields.
pub fn classify_entry_category(
    title: &str,
    raw_url: &str,
    username: &str,
    has_password: bool,
    has_totp: bool,
    has_passkey: bool,
    custom_fields: &[CustomField],
) -> EntryCategory {
    // 1. Payment card (detected from a card-number custom field)
    if custom_fields
        .iter()
        .any(|cf| is_card_number_field(&cf.name, &cf.value))
    {
        return EntryCategory::CreditCard;
    }

    let trimmed_url = raw_url.trim();
    if !trimmed_url.is_empty() {
        if let Some((scheme, host)) = parse_url_parts(trimmed_url) {
            // 2. Non-HTTP remote server / database protocols
            if matches!(
                scheme.as_str(),
                "ssh"
                    | "sftp"
                    | "rdp"
                    | "vnc"
                    | "ftp"
                    | "ftps"
                    | "postgres"
                    | "postgresql"
                    | "mysql"
                    | "mongodb"
                    | "redis"
            ) {
                return EntryCategory::Server;
            }

            // 3. Local router web panels
            if is_local_router_host(&host) {
                return EntryCategory::Wifi;
            }

            // 4. Bare IP hosts (LAN router vs server)
            if let Ok(ip) = host.parse::<IpAddr>() {
                if is_private_or_loopback_ip(ip) && mentions_wifi(title) {
                    return EntryCategory::Wifi;
                }
                return EntryCategory::Server;
            }
        }
        return EntryCategory::Login;
    }

    // 5. No URL: Wi-Fi credentials (e.g. SSID + Password)
    if mentions_wifi(title) || custom_fields.iter().any(|cf| mentions_wifi(&cf.name)) {
        return EntryCategory::Wifi;
    }

    let has_username = !username.trim().is_empty();

    // 6. Credentials with username, TOTP, or passkey -> Login
    if has_username || has_totp || has_passkey {
        return EntryCategory::Login;
    }

    // 7. Password-only item (PIN, disk encryption key, recovery password)
    if has_password {
        return EntryCategory::Password;
    }

    // 8. Secure Note (no URL, no username, no password, no TOTP/passkey)
    EntryCategory::Note
}

/// Automatically detect a Category Icon for non-standard-login items.
/// Normal unmatched website logins return `None` so they display the pastel placeholder.
pub fn detect_category_icon_id(
    title: &str,
    raw_url: &str,
    username: &str,
    has_password: bool,
    custom_fields: &[CustomField],
) -> Option<&'static str> {
    match classify_entry_category(
        title,
        raw_url,
        username,
        has_password,
        false,
        false,
        custom_fields,
    ) {
        EntryCategory::CreditCard => {
            for cf in custom_fields {
                if is_card_number_field(&cf.name, &cf.value) {
                    return Some(detect_card_brand_icon(&cf.value));
                }
            }
            Some("card")
        }
        EntryCategory::Server => Some("server"),
        EntryCategory::Wifi => Some("wifi"),
        EntryCategory::Note => Some("note"),
        EntryCategory::Password => Some("password"),
        EntryCategory::Login => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conservative_service_matching_splits_distinct_accounts() {
        assert_eq!(
            resolve_service_icon_id("https://amazon.co.jp/dp/B000"),
            Some("amazon")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.amazon.com/"),
            Some("amazon")
        );
        assert_eq!(
            resolve_service_icon_id("https://gendaibusiness.signin.aws.amazon.com/console"),
            Some("aws")
        );
        assert_eq!(
            resolve_service_icon_id("https://gendaibusiness.awsapps.com/start"),
            Some("aws")
        );
        assert_eq!(
            resolve_service_icon_id("https://direct3.smbc.co.jp/"),
            Some("smbc-bank")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.smbc-card.com/mem/index.jsp"),
            Some("smbc-card")
        );
        assert_eq!(
            resolve_service_icon_id("https://grp01.id.rakuten.co.jp/"),
            Some("rakuten")
        );
        // Conservative: Rakuten Bank must NOT silently map to Rakuten Ichiba
        assert_eq!(
            resolve_service_icon_id("https://fes.rakuten-bank.co.jp/"),
            None
        );
        // Unified SSOs
        assert_eq!(
            resolve_service_icon_id("https://accounts.google.com/signin"),
            Some("google")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.youtube.com/"),
            Some("google")
        );
        assert_eq!(
            resolve_service_icon_id("https://login.microsoftonline.com/"),
            Some("microsoft")
        );
        assert_eq!(
            resolve_service_icon_id("https://appleid.apple.com/"),
            Some("apple")
        );
        // Federated instances stay unmatched (placeholder)
        assert_eq!(resolve_service_icon_id("https://mstdn.jp/"), None);
        assert_eq!(resolve_service_icon_id("https://pawoo.net/"), None);
        // Subdomain & conservative splits from Phase 2
        assert_eq!(
            resolve_service_icon_id("https://direct.jp-bank.japanpost.jp/"),
            Some("jp-bank")
        );
        assert_eq!(
            resolve_service_icon_id("https://login.post.japanpost.jp/"),
            Some("japanpost")
        );
        assert_eq!(
            resolve_service_icon_id("https://povo-order.au.com/"),
            Some("povo")
        );
        assert_eq!(resolve_service_icon_id("https://povo.jp/"), Some("povo"));
        assert_eq!(
            resolve_service_icon_id("https://connect.auone.jp/"),
            Some("au")
        );
        assert_eq!(
            resolve_service_icon_id("https://id.my.softbank.jp/"),
            Some("softbank")
        );
        assert_eq!(
            resolve_service_icon_id("https://care.linemo.jp/"),
            Some("linemo")
        );
        assert_eq!(
            resolve_service_icon_id("https://cfg.smt.docomo.ne.jp/"),
            Some("docomo")
        );
        assert_eq!(
            resolve_service_icon_id("https://ahamo.com/"),
            Some("docomo")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.netbk.co.jp/"),
            Some("sbi-netbank")
        );
        assert_eq!(
            resolve_service_icon_id("https://site1.sbisec.co.jp/"),
            Some("sbi-sec")
        );
        assert_eq!(resolve_service_icon_id("https://cacoo.com/"), Some("nulab"));
        assert_eq!(
            resolve_service_icon_id("https://cloud.oracle.com/"),
            Some("oracle-cloud")
        );
        assert_eq!(
            resolve_service_icon_id("https://shinkansen2.jr-central.co.jp/"),
            Some("smart-ex")
        );
    }

    #[test]
    fn detects_card_brands_from_bin_prefix() {
        let visa = vec![CustomField {
            name: "Card Number".into(),
            value: "4532-1111-2222-3333".into(),
            protected: true,
        }];
        let mc = vec![CustomField {
            name: "Card Number".into(),
            value: "5425 2334 3010 9903".into(),
            protected: true,
        }];
        let jcb = vec![CustomField {
            name: "カード番号".into(),
            value: "3528000012345678".into(),
            protected: true,
        }];
        let amex = vec![CustomField {
            name: "Card Number".into(),
            value: "3782 822463 10005".into(),
            protected: true,
        }];
        let other = vec![CustomField {
            name: "Card Number".into(),
            value: "6011-0000-0000-0000".into(),
            protected: true,
        }];

        assert_eq!(
            detect_category_icon_id("Visa", "", "", false, &visa),
            Some("card-visa")
        );
        assert_eq!(
            detect_category_icon_id("MC", "", "", false, &mc),
            Some("card-mastercard")
        );
        assert_eq!(
            detect_category_icon_id("JCB", "", "", false, &jcb),
            Some("card-jcb")
        );
        assert_eq!(
            detect_category_icon_id("Amex", "", "", false, &amex),
            Some("card-amex")
        );
        assert_eq!(
            detect_category_icon_id("Discover", "", "", false, &other),
            Some("card")
        );
    }

    #[test]
    fn auto_category_leaves_normal_unmatched_websites_as_placeholder() {
        assert_eq!(
            detect_category_icon_id("Example", "https://example.org", "alice", true, &[]),
            None
        );
        assert_eq!(
            detect_category_icon_id("Passport Memo", "", "", false, &[]),
            Some("note")
        );
        assert_eq!(
            detect_category_icon_id("FileVault Recovery", "", "", true, &[]),
            Some("password")
        );
        assert_eq!(
            detect_category_icon_id("Home Wi-Fi", "", "", true, &[]),
            Some("wifi")
        );
        assert_eq!(
            detect_category_icon_id("Router", "http://tplinkwifi.net", "admin", true, &[]),
            Some("wifi")
        );
        assert_eq!(
            detect_category_icon_id("Prod DB", "postgres://10.0.0.5:5432", "pg", true, &[]),
            Some("server")
        );
        assert_eq!(
            detect_category_icon_id("NAS", "https://192.168.1.50", "admin", true, &[]),
            Some("server")
        );
    }
}
