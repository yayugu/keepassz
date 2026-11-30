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

    // 2. Exact registrable domain (eTLD+1) rules.
    let base = registrable_domain(&host);
    match base.as_str() {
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
    ROUTER_DOMAINS
        .iter()
        .any(|d| host_matches_suffix(host, d))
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

/// Automatically detect a Category Icon for non-standard-login items.
/// Normal unmatched website logins return `None` so they display the pastel placeholder.
pub fn detect_category_icon_id(
    title: &str,
    raw_url: &str,
    username: &str,
    has_password: bool,
    custom_fields: &[CustomField],
) -> Option<&'static str> {
    // 1. Payment card (auto-detect Visa / Mastercard / JCB / Amex by BIN, else generic card)
    for cf in custom_fields {
        if is_card_number_field(&cf.name, &cf.value) {
            return Some(detect_card_brand_icon(&cf.value));
        }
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
                return Some("server");
            }

            // 3. Local router web panels
            if is_local_router_host(&host) {
                return Some("wifi");
            }

            // 4. Bare IP hosts (LAN router vs server)
            if let Ok(ip) = host.parse::<IpAddr>() {
                if is_private_or_loopback_ip(ip) && mentions_wifi(title) {
                    return Some("wifi");
                }
                return Some("server");
            }
        }
        // Public website URL not in our curated catalog -> keep pastel placeholder.
        return None;
    }

    // 5. No URL: Wi-Fi credentials (e.g. SSID + Password)
    if mentions_wifi(title) || custom_fields.iter().any(|cf| mentions_wifi(&cf.name)) {
        return Some("wifi");
    }

    let has_username = !username.trim().is_empty();

    // 6. Secure Note (no URL, no username, no password)
    if !has_username && !has_password {
        return Some("note");
    }

    // 7. Password-only item (PIN, disk encryption key, recovery password)
    if !has_username && has_password {
        return Some("password");
    }

    None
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
