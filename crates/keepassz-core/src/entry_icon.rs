//! Password entry icon (`EntryIcon`) resolution, conservative domain matching,
//! and automatic non-login category detection.
//!
//! `EntryIcon` is strictly scoped to password vault entries (Service Icons,
//! Category Icons, KDBX4 Custom Icons, and Placeholder monograms) — distinct
//! from KeePassZ's desktop `AppIcon`, padlock `BrandIcon`, and Lucide UI chrome
//! icons. See `docs/entry-icon-design.md`.

use std::net::IpAddr;

use psl::Psl as _;
use url::Url;
use uuid::Uuid;

use crate::template::EntryTemplate;
use crate::vault::{CustomField, normalize_field_name};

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
    // Batch 5-9: Expanded Services & JP Ecosystem (117)
    "airtable",
    "asana",
    "clickup",
    "trello",
    "miro",
    "todoist",
    "obsidian",
    "postman",
    "grafana",
    "sentry",
    "supabase",
    "neon",
    "railway",
    "render",
    "flyio",
    "digitalocean",
    "hetzner",
    "linode",
    "fastly",
    "pypi",
    "huggingface",
    "mistral",
    "namecheap",
    "mega",
    "fastmail",
    "nordvpn",
    "mullvad",
    "signal",
    "whatsapp",
    "pinterest",
    "tiktok",
    "bandcamp",
    "dazn",
    "etsy",
    "temu",
    "costco",
    "starbucks",
    "expedia",
    "agoda",
    "coinbase",
    "kraken",
    "ibkr",
    "battlenet",
    "riot",
    "roblox",
    "ubisoft",
    "gog",
    "itchio",
    "nexusmods",
    "hoyoverse",
    "square-enix",
    "capcom",
    "bandai-namco",
    "sakura",
    "conoha",
    "xserver",
    "onamae",
    "muumuu",
    "chatwork",
    "cybozu",
    "sansan",
    "kingoftime",
    "wantedly",
    "nuro",
    "biglobe",
    "mineo",
    "ymobile",
    "resona",
    "paypay-bank",
    "seven-bank",
    "jibun-bank",
    "sbi-shinsei",
    "nomura",
    "daiwa",
    "matsui",
    "monex",
    "myjcb",
    "epos",
    "orico",
    "viewcard",
    "seven-id",
    "lawson",
    "gu",
    "workman",
    "yamada",
    "ksdenki",
    "joshin",
    "dospara",
    "soundhouse",
    "monotaro",
    "qoo10",
    "animate",
    "surugaya",
    "cmoa",
    "tabelog",
    "demaecan",
    "jr-west",
    "jr-kyushu",
    "peach",
    "apa",
    "toyoko-inn",
    "go-taxi",
    "times",
    "luup",
    "etc",
    "sagawa",
    "mynaportal",
    "etax",
    "osaka-gas",
    "hepco",
    "tohoku-epco",
    "chuden",
    "rikuden",
    "kepco",
    "yonden",
    "kyuden",
    "okiden",
    // Batch 10: Globally Popular Services (31)
    "yahoo",
    "walmart",
    "target",
    "snapchat",
    "stackoverflow",
    "tumblr",
    "medium",
    "substack",
    "patreon",
    "duolingo",
    "shopify",
    "salesforce",
    "hubspot",
    "crunchyroll",
    "hbomax",
    "lyft",
    "doordash",
    "strava",
    "tripadvisor",
    "udemy",
    "coursera",
    "wix",
    "godaddy",
    "zapier",
    "upwork",
    "quora",
    "vimeo",
    "nike",
    "lastpass",
    "venmo",
    "cashapp",
    // Batch 11: Globally Popular Services, expanded (230)
    "23andme",
    "500px",
    "academia",
    "adidas",
    "adp",
    "afterpay",
    "alibaba",
    "allegro",
    "americanairlines",
    "ancestry",
    "anydesk",
    "aol",
    "archive",
    "artstation",
    "asos",
    "att",
    "auth0",
    "baidu",
    "bankofamerica",
    "barclays",
    "bbc",
    "bestbuy",
    "bilibili",
    "bloomberg",
    "bluehost",
    "bolt",
    "brilliant",
    "buffer",
    "buymeacoffee",
    "bybit",
    "calendly",
    "calm",
    "capitalone",
    "character",
    "chase",
    "chegg",
    "chesscom",
    "chewy",
    "chime",
    "circleci",
    "citi",
    "coda",
    "codecademy",
    "codepen",
    "coupang",
    "craigslist",
    "curseforge",
    "cvs",
    "dashlane",
    "databricks",
    "deezer",
    "deliveroo",
    "delta",
    "deviantart",
    "dhl",
    "dribbble",
    "duo",
    "easyjet",
    "economist",
    "edx",
    "elastic",
    "elevenlabs",
    "emirates",
    "espn",
    "eventbrite",
    "expressvpn",
    "faceit",
    "fedex",
    "fidelity",
    "fiverr",
    "flickr",
    "flipkart",
    "framer",
    "freelancer",
    "ft",
    "gandi",
    "garmin",
    "gemini",
    "giphy",
    "glassdoor",
    "gmx",
    "gofundme",
    "gojek",
    "goodreads",
    "grab",
    "grok",
    "groupon",
    "grubhub",
    "gumroad",
    "gusto",
    "hackerone",
    "headspace",
    "hey",
    "hilton",
    "hm",
    "homedepot",
    "hootsuite",
    "hostinger",
    "hsbc",
    "humblebundle",
    "ihg",
    "imdb",
    "imgur",
    "instacart",
    "intercom",
    "intuit",
    "ionos",
    "justeat",
    "kaggle",
    "kakao",
    "kayak",
    "keeper",
    "khanacademy",
    "kickstarter",
    "klarna",
    "kofi",
    "kucoin",
    "lastfm",
    "lazada",
    "leetcode",
    "lego",
    "lichess",
    "lowes",
    "lufthansa",
    "macys",
    "mailchimp",
    "mailru",
    "marriott",
    "meetup",
    "mercadolibre",
    "metamask",
    "midjourney",
    "monday",
    "mongodb",
    "monzo",
    "myfitnesspal",
    "n26",
    "naver",
    "newrelic",
    "nextdoor",
    "nubank",
    "nytimes",
    "okx",
    "opentable",
    "orcid",
    "ovh",
    "paramountplus",
    "peacock",
    "peloton",
    "plex",
    "poe",
    "porkbun",
    "qnap",
    "quizlet",
    "rakutenviki",
    "replit",
    "researchgate",
    "ring",
    "rippling",
    "robinhood",
    "rockstar",
    "roku",
    "runway",
    "ryanair",
    "samsung",
    "sap",
    "schwab",
    "scribd",
    "servicenow",
    "shopee",
    "shutterstock",
    "skillshare",
    "skyscanner",
    "sling",
    "smartsheet",
    "snowflake",
    "sofi",
    "sony",
    "southwest",
    "splunk",
    "square",
    "starling",
    "suno",
    "surfshark",
    "surveymonkey",
    "synology",
    "taobao",
    "teamviewer",
    "tesla",
    "theguardian",
    "ticketmaster",
    "tidal",
    "tmobile",
    "tplink",
    "trivago",
    "tuta",
    "typeform",
    "ubiquiti",
    "united",
    "unity",
    "unsplash",
    "ups",
    "usps",
    "vanguard",
    "verizon",
    "viber",
    "vk",
    "vodafone",
    "walgreens",
    "wargaming",
    "washingtonpost",
    "wattpad",
    "wayfair",
    "webflow",
    "webtoon",
    "wechat",
    "weibo",
    "wellsfargo",
    "westernunion",
    "wikipedia",
    "workday",
    "wsj",
    "wyze",
    "xfinity",
    "xiaomi",
    "yandex",
    "yelp",
    "zalando",
    "zara",
    "zillow",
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
    "bank",
    "license",
    "id-card",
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

/// Resolve an entry's icon following the strict priority order in `docs/entry-icon-design.md`:
/// 1. Explicit `keepassz.icon` built-in override
/// 2. KDBX4 `CustomIcon` UUID
/// 3. Conservative URL → Service Icon match
/// 4. Auto-detected Category Icon (non-standard-login items only)
/// 5. Pastel Monogram Placeholder
pub fn resolve_entry_icon(
    explicit_builtin: Option<&str>,
    custom_icon_id: Option<Uuid>,
    title: &str,
    url: &str,
    username: &str,
    has_password: bool,
    custom_fields: &[CustomField],
) -> EntryIcon {
    resolve_entry_icon_with_template(
        explicit_builtin,
        custom_icon_id,
        None,
        title,
        url,
        username,
        has_password,
        custom_fields,
    )
}

/// Like [`resolve_entry_icon`], additionally honoring an explicit `keepassz.template` hint.
pub fn resolve_entry_icon_with_template(
    explicit_builtin: Option<&str>,
    custom_icon_id: Option<Uuid>,
    explicit_template: Option<EntryTemplate>,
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
    if let Some(category_id) = detect_category_icon_id_with_template(
        explicit_template,
        title,
        url,
        username,
        has_password,
        custom_fields,
    ) {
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

    // National Tax Agency e-Tax portal (distinct from general nta.go.jp info)
    if host_matches_suffix(&host, "e-tax.nta.go.jp") {
        return Some("etax");
    }
    // GO Taxi app portal (subdomain on mo-t.com / goinc.jp)
    if host_matches_suffix(&host, "go.mo-t.com") || host_matches_suffix(&host, "go.goinc.jp") {
        return Some("go-taxi");
    }

    // WeChat web portal (distinct from QQ accounts on qq.com)
    if host_matches_suffix(&host, "weixin.qq.com") {
        return Some("wechat");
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

        // --- Batch 5-9: Expanded Services & JP Ecosystem ---
        "airtable.com" => Some("airtable"),
        "asana.com" => Some("asana"),
        "clickup.com" => Some("clickup"),
        "trello.com" => Some("trello"),
        "miro.com" => Some("miro"),
        "todoist.com" => Some("todoist"),
        "obsidian.md" => Some("obsidian"),
        "postman.com" => Some("postman"),
        "grafana.com" => Some("grafana"),
        "sentry.io" => Some("sentry"),
        "supabase.com" | "supabase.io" => Some("supabase"),
        "neon.tech" | "neon.com" => Some("neon"),
        "railway.app" | "railway.com" => Some("railway"),
        "render.com" => Some("render"),
        "fly.io" => Some("flyio"),
        "digitalocean.com" => Some("digitalocean"),
        "hetzner.com" | "hetzner.de" => Some("hetzner"),
        "linode.com" => Some("linode"),
        "fastly.com" => Some("fastly"),
        "pypi.org" => Some("pypi"),
        "huggingface.co" => Some("huggingface"),
        "mistral.ai" => Some("mistral"),
        "namecheap.com" => Some("namecheap"),
        "mega.nz" | "mega.io" => Some("mega"),
        "fastmail.com" => Some("fastmail"),
        "nordvpn.com" | "nordaccount.com" => Some("nordvpn"),
        "mullvad.net" => Some("mullvad"),
        "signal.org" => Some("signal"),
        "whatsapp.com" => Some("whatsapp"),
        "pinterest.com" | "pinterest.jp" => Some("pinterest"),
        "tiktok.com" => Some("tiktok"),
        "bandcamp.com" => Some("bandcamp"),
        "dazn.com" => Some("dazn"),
        "etsy.com" => Some("etsy"),
        "temu.com" => Some("temu"),
        "costco.co.jp" | "costco.com" => Some("costco"),
        "starbucks.co.jp" | "starbucks.com" => Some("starbucks"),
        "expedia.co.jp" | "expedia.com" => Some("expedia"),
        "agoda.com" => Some("agoda"),
        "coinbase.com" => Some("coinbase"),
        "kraken.com" => Some("kraken"),
        "interactivebrokers.com" | "interactivebrokers.co.jp" | "ibkr.com" => Some("ibkr"),
        "battle.net" | "blizzard.com" => Some("battlenet"),
        "riotgames.com" => Some("riot"),
        "roblox.com" => Some("roblox"),
        "ubisoft.com" => Some("ubisoft"),
        "gog.com" => Some("gog"),
        "itch.io" => Some("itchio"),
        "nexusmods.com" => Some("nexusmods"),
        "hoyoverse.com" | "hoyolab.com" => Some("hoyoverse"),
        "square-enix.com" | "sqex.to" => Some("square-enix"),
        "capcom.com" | "capcom.co.jp" => Some("capcom"),
        "bandainamcoid.com" | "bandainamcoent.co.jp" => Some("bandai-namco"),
        "sakura.ad.jp" | "sakura.ne.jp" => Some("sakura"),
        "conoha.jp" => Some("conoha"),
        "xserver.ne.jp" | "xserver.jp" => Some("xserver"),
        "onamae.com" => Some("onamae"),
        "muumuu-domain.com" => Some("muumuu"),
        "chatwork.com" => Some("chatwork"),
        "cybozu.com" | "cybozu.co.jp" => Some("cybozu"),
        "sansan.com" | "8card.net" => Some("sansan"),
        "kingoftime.jp" | "kingtime.jp" => Some("kingoftime"),
        "wantedly.com" => Some("wantedly"),
        "nuro.jp" => Some("nuro"),
        "biglobe.ne.jp" | "biglobe.co.jp" => Some("biglobe"),
        "mineo.jp" => Some("mineo"),
        "ymobile.jp" => Some("ymobile"),
        "resonabank.co.jp" | "resona-gr.co.jp" => Some("resona"),
        "paypay-bank.co.jp" => Some("paypay-bank"),
        "sevenbank.co.jp" => Some("seven-bank"),
        "jibunbank.co.jp" => Some("jibun-bank"),
        "sbishinseibank.co.jp" | "shinseibank.com" => Some("sbi-shinsei"),
        "nomura.co.jp" => Some("nomura"),
        "daiwa.jp" | "daiwa.co.jp" => Some("daiwa"),
        "matsui.co.jp" => Some("matsui"),
        "monex.co.jp" => Some("monex"),
        "jcb.co.jp" => Some("myjcb"),
        "eposcard.co.jp" => Some("epos"),
        "orico.co.jp" => Some("orico"),
        "viewsnet.jp" => Some("viewcard"),
        "omni7.jp" | "7id.jp" | "sej.co.jp" => Some("seven-id"),
        "lawson.jp" | "lawson.co.jp" => Some("lawson"),
        "gu-global.com" => Some("gu"),
        "workman.jp" => Some("workman"),
        "yamada-denkiweb.com" | "yamada-denki.jp" => Some("yamada"),
        "ksdenki.com" => Some("ksdenki"),
        "joshinweb.jp" | "joshin.co.jp" => Some("joshin"),
        "dospara.co.jp" => Some("dospara"),
        "soundhouse.co.jp" => Some("soundhouse"),
        "monotaro.com" => Some("monotaro"),
        "qoo10.jp" => Some("qoo10"),
        "animate-onlineshop.jp" | "animate.co.jp" => Some("animate"),
        "suruga-ya.jp" => Some("surugaya"),
        "cmoa.jp" => Some("cmoa"),
        "tabelog.com" => Some("tabelog"),
        "demae-can.com" => Some("demaecan"),
        "jr-odekake.net" | "westjr.co.jp" => Some("jr-west"),
        "jrkyushu.co.jp" => Some("jr-kyushu"),
        "flypeach.com" => Some("peach"),
        "apahotel.com" => Some("apa"),
        "toyoko-inn.com" => Some("toyoko-inn"),
        "mobilitytechnologies.co.jp" => Some("go-taxi"),
        "timescar.jp" | "timesclub.jp" => Some("times"),
        "luup.sc" => Some("luup"),
        "smile-etc.jp" | "etc-meisai.jp" => Some("etc"),
        "sagawa-exp.co.jp" => Some("sagawa"),
        "myna.go.jp" => Some("mynaportal"),
        "osakagas.co.jp" => Some("osaka-gas"),
        "hepco.co.jp" => Some("hepco"),
        "tohoku-epco.co.jp" => Some("tohoku-epco"),
        "chuden.co.jp" | "katene.jp" => Some("chuden"),
        "rikuden.co.jp" => Some("rikuden"),
        "kepco.co.jp" => Some("kepco"),
        "yonden.co.jp" => Some("yonden"),
        "kyuden.co.jp" => Some("kyuden"),
        "okiden.co.jp" => Some("okiden"),

        // --- Batch 10: Globally Popular Services ---
        "yahoo.com" | "yahoo.co.uk" | "ymail.com" => Some("yahoo"),
        "walmart.com" => Some("walmart"),
        "target.com" => Some("target"),
        "snapchat.com" => Some("snapchat"),
        // Unified Stack Exchange network account
        "stackoverflow.com" | "stackexchange.com" | "superuser.com" | "serverfault.com"
        | "askubuntu.com" => Some("stackoverflow"),
        "tumblr.com" => Some("tumblr"),
        "medium.com" => Some("medium"),
        "substack.com" => Some("substack"),
        "patreon.com" => Some("patreon"),
        "duolingo.com" => Some("duolingo"),
        "shopify.com" => Some("shopify"),
        "salesforce.com" => Some("salesforce"),
        "hubspot.com" => Some("hubspot"),
        "crunchyroll.com" => Some("crunchyroll"),
        "hbomax.com" | "max.com" => Some("hbomax"),
        "lyft.com" => Some("lyft"),
        "doordash.com" => Some("doordash"),
        "strava.com" => Some("strava"),
        "tripadvisor.com" | "tripadvisor.co.uk" | "tripadvisor.jp" => Some("tripadvisor"),
        "udemy.com" => Some("udemy"),
        "coursera.org" => Some("coursera"),
        "wix.com" => Some("wix"),
        "godaddy.com" => Some("godaddy"),
        "zapier.com" => Some("zapier"),
        "upwork.com" => Some("upwork"),
        "quora.com" => Some("quora"),
        "vimeo.com" => Some("vimeo"),
        "nike.com" => Some("nike"),
        "lastpass.com" => Some("lastpass"),
        "venmo.com" => Some("venmo"),
        "cash.app" => Some("cashapp"),
        // Same brand tile as the auto-detected Amex card category
        "americanexpress.com" => Some("card-amex"),

        // --- Batch 11: Globally Popular Services (Expanded) ---
        "23andme.com" | "23andme.org" => Some("23andme"),
        "500px.com" => Some("500px"),
        "academia.edu" => Some("academia"),
        "adidas.com" | "adidas.jp" => Some("adidas"),
        "adp.com" => Some("adp"),
        "afterpay.com" | "clearpay.co.uk" => Some("afterpay"),
        "alibaba.com" => Some("alibaba"),
        "allegro.pl" => Some("allegro"),
        "aa.com" => Some("americanairlines"),
        "ancestry.com" | "ancestry.co.uk" => Some("ancestry"),
        "anydesk.com" => Some("anydesk"),
        "aol.com" => Some("aol"),
        "archive.org" => Some("archive"),
        "artstation.com" => Some("artstation"),
        "asos.com" => Some("asos"),
        "att.com" => Some("att"),
        "auth0.com" => Some("auth0"),
        "baidu.com" => Some("baidu"),
        "bankofamerica.com" => Some("bankofamerica"),
        "barclays.co.uk" | "barclays.com" => Some("barclays"),
        "bbc.co.uk" | "bbc.com" => Some("bbc"),
        "bestbuy.com" => Some("bestbuy"),
        "bilibili.com" | "bilibili.tv" => Some("bilibili"),
        "bloomberg.com" => Some("bloomberg"),
        "bluehost.com" => Some("bluehost"),
        "bolt.eu" => Some("bolt"),
        "brilliant.org" => Some("brilliant"),
        "buffer.com" => Some("buffer"),
        "buymeacoffee.com" => Some("buymeacoffee"),
        "bybit.com" => Some("bybit"),
        "calendly.com" => Some("calendly"),
        "calm.com" => Some("calm"),
        "capitalone.com" => Some("capitalone"),
        "character.ai" => Some("character"),
        "chase.com" => Some("chase"),
        "chegg.com" => Some("chegg"),
        "chess.com" => Some("chesscom"),
        "chewy.com" => Some("chewy"),
        "chime.com" => Some("chime"),
        "circleci.com" => Some("circleci"),
        "citi.com" | "citibank.com" => Some("citi"),
        "coda.io" => Some("coda"),
        "codecademy.com" => Some("codecademy"),
        "codepen.io" => Some("codepen"),
        "coupang.com" => Some("coupang"),
        "craigslist.org" => Some("craigslist"),
        "curseforge.com" => Some("curseforge"),
        "cvs.com" => Some("cvs"),
        "dashlane.com" => Some("dashlane"),
        "databricks.com" => Some("databricks"),
        "deezer.com" => Some("deezer"),
        "deliveroo.co.uk" | "deliveroo.com" => Some("deliveroo"),
        "delta.com" => Some("delta"),
        "deviantart.com" => Some("deviantart"),
        "dhl.com" | "dhl.de" => Some("dhl"),
        "dribbble.com" => Some("dribbble"),
        "duo.com" | "duosecurity.com" => Some("duo"),
        "easyjet.com" => Some("easyjet"),
        "economist.com" => Some("economist"),
        "edx.org" => Some("edx"),
        "elastic.co" => Some("elastic"),
        "elevenlabs.io" => Some("elevenlabs"),
        "emirates.com" => Some("emirates"),
        "espn.com" => Some("espn"),
        "eventbrite.com" => Some("eventbrite"),
        "expressvpn.com" => Some("expressvpn"),
        "faceit.com" => Some("faceit"),
        "fedex.com" => Some("fedex"),
        "fidelity.com" => Some("fidelity"),
        "fiverr.com" => Some("fiverr"),
        "flickr.com" => Some("flickr"),
        "flipkart.com" => Some("flipkart"),
        "framer.com" => Some("framer"),
        "freelancer.com" => Some("freelancer"),
        "ft.com" => Some("ft"),
        "gandi.net" => Some("gandi"),
        "garmin.com" => Some("garmin"),
        "gemini.com" => Some("gemini"),
        "giphy.com" => Some("giphy"),
        "glassdoor.com" => Some("glassdoor"),
        "gmx.com" | "gmx.net" | "gmx.de" => Some("gmx"),
        "gofundme.com" => Some("gofundme"),
        "gojek.com" => Some("gojek"),
        "goodreads.com" => Some("goodreads"),
        "grab.com" => Some("grab"),
        // Cursor was renamed to Grok Build (2026-11); its accounts link to Grok accounts
        "grok.com" | "x.ai" | "spacexsi.com" | "cursor.com" | "cursor.sh" => Some("grok"),
        "groupon.com" => Some("groupon"),
        "grubhub.com" => Some("grubhub"),
        "gumroad.com" => Some("gumroad"),
        "gusto.com" => Some("gusto"),
        "hackerone.com" => Some("hackerone"),
        "headspace.com" => Some("headspace"),
        "hey.com" => Some("hey"),
        "hilton.com" => Some("hilton"),
        "hm.com" => Some("hm"),
        "homedepot.com" => Some("homedepot"),
        "hootsuite.com" => Some("hootsuite"),
        "hostinger.com" => Some("hostinger"),
        "hsbc.com" | "hsbc.co.uk" | "hsbc.com.hk" => Some("hsbc"),
        "humblebundle.com" => Some("humblebundle"),
        "ihg.com" => Some("ihg"),
        "imdb.com" => Some("imdb"),
        "imgur.com" => Some("imgur"),
        "instacart.com" => Some("instacart"),
        "intercom.com" => Some("intercom"),
        "intuit.com" => Some("intuit"),
        "ionos.com" | "ionos.de" | "ionos.co.uk" => Some("ionos"),
        "just-eat.co.uk" | "just-eat.com" => Some("justeat"),
        "kaggle.com" => Some("kaggle"),
        "kakao.com" => Some("kakao"),
        "kayak.com" | "kayak.co.jp" | "kayak.co.uk" => Some("kayak"),
        "keepersecurity.com" => Some("keeper"),
        "khanacademy.org" => Some("khanacademy"),
        "kickstarter.com" => Some("kickstarter"),
        "klarna.com" => Some("klarna"),
        "ko-fi.com" => Some("kofi"),
        "kucoin.com" => Some("kucoin"),
        "last.fm" => Some("lastfm"),
        "lazada.com" | "lazada.sg" | "lazada.co.th" | "lazada.co.id" | "lazada.vn"
        | "lazada.com.my" | "lazada.com.ph" => Some("lazada"),
        "leetcode.com" => Some("leetcode"),
        "lego.com" => Some("lego"),
        "lichess.org" => Some("lichess"),
        "lowes.com" => Some("lowes"),
        "lufthansa.com" => Some("lufthansa"),
        "macys.com" => Some("macys"),
        "mailchimp.com" => Some("mailchimp"),
        "mail.ru" => Some("mailru"),
        "marriott.com" => Some("marriott"),
        "meetup.com" => Some("meetup"),
        "mercadolibre.com"
        | "mercadolivre.com.br"
        | "mercadolibre.com.ar"
        | "mercadolibre.com.mx" => Some("mercadolibre"),
        "metamask.io" | "metamask.com" => Some("metamask"),
        "midjourney.com" => Some("midjourney"),
        "monday.com" => Some("monday"),
        "mongodb.com" => Some("mongodb"),
        "monzo.com" => Some("monzo"),
        "myfitnesspal.com" => Some("myfitnesspal"),
        "n26.com" => Some("n26"),
        "naver.com" => Some("naver"),
        "newrelic.com" => Some("newrelic"),
        "nextdoor.com" => Some("nextdoor"),
        "nubank.com.br" => Some("nubank"),
        "nytimes.com" => Some("nytimes"),
        "okx.com" => Some("okx"),
        "opentable.com" => Some("opentable"),
        "orcid.org" => Some("orcid"),
        "ovhcloud.com" | "ovh.com" => Some("ovh"),
        "paramountplus.com" => Some("paramountplus"),
        "peacocktv.com" => Some("peacock"),
        "onepeloton.com" => Some("peloton"),
        "plex.tv" => Some("plex"),
        "poe.com" => Some("poe"),
        "porkbun.com" => Some("porkbun"),
        "qnap.com" => Some("qnap"),
        "quizlet.com" => Some("quizlet"),
        "viki.com" => Some("rakutenviki"),
        "replit.com" => Some("replit"),
        "researchgate.net" => Some("researchgate"),
        "ring.com" => Some("ring"),
        "rippling.com" => Some("rippling"),
        "robinhood.com" => Some("robinhood"),
        "rockstargames.com" => Some("rockstar"),
        "roku.com" => Some("roku"),
        "runwayml.com" | "runway.com" => Some("runway"),
        "ryanair.com" => Some("ryanair"),
        "samsung.com" => Some("samsung"),
        "sap.com" => Some("sap"),
        "schwab.com" => Some("schwab"),
        "scribd.com" => Some("scribd"),
        "servicenow.com" | "service-now.com" => Some("servicenow"),
        "shopee.com" | "shopee.sg" | "shopee.co.id" | "shopee.co.th" | "shopee.ph"
        | "shopee.vn" | "shopee.tw" | "shopee.com.my" | "shopee.com.br" => Some("shopee"),
        "shutterstock.com" => Some("shutterstock"),
        "skillshare.com" => Some("skillshare"),
        "skyscanner.com" | "skyscanner.net" | "skyscanner.jp" => Some("skyscanner"),
        "sling.com" => Some("sling"),
        "smartsheet.com" => Some("smartsheet"),
        "snowflake.com" | "snowflakecomputing.com" => Some("snowflake"),
        "sofi.com" => Some("sofi"),
        "sony.com" | "sony.jp" => Some("sony"),
        "southwest.com" => Some("southwest"),
        "splunk.com" => Some("splunk"),
        "squareup.com" => Some("square"),
        "starlingbank.com" => Some("starling"),
        "suno.com" => Some("suno"),
        "surfshark.com" => Some("surfshark"),
        "surveymonkey.com" => Some("surveymonkey"),
        "synology.com" => Some("synology"),
        "taobao.com" => Some("taobao"),
        "teamviewer.com" => Some("teamviewer"),
        "tesla.com" => Some("tesla"),
        "theguardian.com" => Some("theguardian"),
        "ticketmaster.com" | "ticketmaster.co.uk" => Some("ticketmaster"),
        "tidal.com" => Some("tidal"),
        "t-mobile.com" => Some("tmobile"),
        "tplinkcloud.com" | "tp-link.com" => Some("tplink"),
        "trivago.com" | "trivago.jp" => Some("trivago"),
        "tuta.com" | "tutanota.com" => Some("tuta"),
        "typeform.com" => Some("typeform"),
        "ui.com" => Some("ubiquiti"),
        "united.com" => Some("united"),
        "unity.com" | "unity3d.com" => Some("unity"),
        "unsplash.com" => Some("unsplash"),
        "ups.com" => Some("ups"),
        "usps.com" => Some("usps"),
        "vanguard.com" => Some("vanguard"),
        "verizon.com" => Some("verizon"),
        "viber.com" => Some("viber"),
        "vk.com" | "vk.ru" => Some("vk"),
        "vodafone.com" | "vodafone.co.uk" | "vodafone.de" => Some("vodafone"),
        "walgreens.com" => Some("walgreens"),
        "wargaming.net" => Some("wargaming"),
        "washingtonpost.com" => Some("washingtonpost"),
        "wattpad.com" => Some("wattpad"),
        "wayfair.com" => Some("wayfair"),
        "webflow.com" => Some("webflow"),
        "webtoons.com" => Some("webtoon"),
        "wechat.com" => Some("wechat"),
        "weibo.com" => Some("weibo"),
        "wellsfargo.com" => Some("wellsfargo"),
        "westernunion.com" => Some("westernunion"),
        "wikipedia.org" | "wikimedia.org" => Some("wikipedia"),
        "workday.com" | "myworkday.com" => Some("workday"),
        "wsj.com" => Some("wsj"),
        "wyze.com" => Some("wyze"),
        "xfinity.com" | "comcast.net" => Some("xfinity"),
        "mi.com" | "xiaomi.com" => Some("xiaomi"),
        "yandex.com" | "yandex.ru" => Some("yandex"),
        "yelp.com" => Some("yelp"),
        "zalando.com" | "zalando.de" | "zalando.co.uk" | "zalando.fr" => Some("zalando"),
        "zara.com" => Some("zara"),
        "zillow.com" => Some("zillow"),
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

fn is_bank_account_hint(name: &str) -> bool {
    let norm = normalize_field_name(name);
    matches!(
        norm.as_str(),
        "bank name"
            | "bank"
            | "financial institution"
            | "branch name"
            | "branch code"
            | "branch number"
            | "account number"
            | "account type"
            | "account holder"
            | "name on account"
            | "routing number"
            | "bank code"
            | "sort code"
            | "bsb"
            | "transit number"
            | "swift"
            | "bic"
            | "swift/bic"
            | "swift code"
            | "bic code"
            | "iban"
            | "銀行名"
            | "金融機関"
            | "金融機関名"
            | "支店名"
            | "支店番号"
            | "支店コード"
            | "店番"
            | "口座種別"
            | "預金種別"
            | "口座番号"
            | "口座名義"
            | "口座名義人"
            | "金融機関コード"
            | "銀行コード"
    ) || norm.contains("account number")
        || norm.contains("口座番号")
}

fn is_license_hint(name: &str) -> bool {
    let norm = normalize_field_name(name);
    matches!(
        norm.as_str(),
        "license key"
            | "product key"
            | "serial number"
            | "serial"
            | "activation key"
            | "registration code"
            | "license"
            | "licensed to"
            | "ライセンスキー"
            | "シリアル番号"
            | "プロダクトキー"
            | "プロダクトコード"
            | "アクティベーションキー"
            | "登録コード"
    ) || norm.contains("license key")
        || norm.contains("product key")
        || norm.contains("serial number")
        || norm.contains("ライセンスキー")
        || norm.contains("シリアル番号")
        || norm.contains("プロダクトキー")
}

fn is_identity_hint(name: &str) -> bool {
    let norm = normalize_field_name(name);
    matches!(
        norm.as_str(),
        "id number"
            | "passport number"
            | "driver license"
            | "drivers license"
            | "license number"
            | "my number"
            | "ssn"
            | "social security number"
            | "マイナンバー"
            | "パスポート番号"
            | "免許証番号"
            | "身分証番号"
            | "個人番号"
    ) || norm.contains("passport number")
        || norm.contains("マイナンバー")
        || norm.contains("パスポート番号")
        || norm.contains("免許証番号")
}

fn is_server_url(raw_url: &str, title: &str) -> bool {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Some((scheme, host)) = parse_url_parts(trimmed) else {
        return false;
    };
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
        return true;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return !(is_private_or_loopback_ip(ip) && mentions_wifi(title));
    }
    false
}

/// Deterministic entry category (explicit `keepassz.template` when present, otherwise derived
/// purely from populated fields).
///
/// Every entry belongs to exactly one category, staying aligned with automatic category icon
/// detection ([`detect_category_icon_id_with_template`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntryCategory {
    Login,
    CreditCard,
    Note,
    Password,
    Wifi,
    BankAccount,
    License,
    Identity,
    Server,
}

impl EntryCategory {
    /// Display order for sidebar category navigation.
    pub const ALL: [EntryCategory; 9] = [
        EntryCategory::Login,
        EntryCategory::CreditCard,
        EntryCategory::Note,
        EntryCategory::Password,
        EntryCategory::Wifi,
        EntryCategory::BankAccount,
        EntryCategory::License,
        EntryCategory::Identity,
        EntryCategory::Server,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EntryCategory::Login => "Login",
            EntryCategory::CreditCard => "Credit Card",
            EntryCategory::Note => "Secure Note",
            EntryCategory::Password => "Password",
            EntryCategory::Wifi => "Wi-Fi",
            EntryCategory::BankAccount => "Bank Account",
            EntryCategory::License => "Software License",
            EntryCategory::Identity => "Identity",
            EntryCategory::Server => "Server",
        }
    }

    /// Map a category to its corresponding [`EntryTemplate`] (used for fallback on imported entries).
    pub fn to_template(self) -> EntryTemplate {
        match self {
            EntryCategory::Login | EntryCategory::Server => EntryTemplate::Login,
            EntryCategory::CreditCard => EntryTemplate::CreditCard,
            EntryCategory::Note => EntryTemplate::Note,
            EntryCategory::Password => EntryTemplate::Password,
            EntryCategory::Wifi => EntryTemplate::Wifi,
            EntryCategory::BankAccount => EntryTemplate::BankAccount,
            EntryCategory::License => EntryTemplate::License,
            EntryCategory::Identity => EntryTemplate::Identity,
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
    classify_entry_category_with_template(
        None,
        title,
        raw_url,
        username,
        has_password,
        has_totp,
        has_passkey,
        custom_fields,
    )
}

/// Classify an entry honoring an explicit `keepassz.template` hint when present, and falling back
/// to deterministic field-based heuristics for external/imported entries.
pub fn classify_entry_category_with_template(
    explicit_template: Option<EntryTemplate>,
    title: &str,
    raw_url: &str,
    username: &str,
    has_password: bool,
    has_totp: bool,
    has_passkey: bool,
    custom_fields: &[CustomField],
) -> EntryCategory {
    if let Some(tpl) = explicit_template {
        return match tpl {
            EntryTemplate::Login => {
                if is_server_url(raw_url, title) {
                    EntryCategory::Server
                } else {
                    EntryCategory::Login
                }
            }
            EntryTemplate::CreditCard => EntryCategory::CreditCard,
            EntryTemplate::Note => EntryCategory::Note,
            EntryTemplate::Password => EntryCategory::Password,
            EntryTemplate::Wifi => EntryCategory::Wifi,
            EntryTemplate::BankAccount => EntryCategory::BankAccount,
            EntryTemplate::License => EntryCategory::License,
            EntryTemplate::Identity => EntryCategory::Identity,
        };
    }

    // 1. Payment card (detected from a card-number custom field)
    if custom_fields
        .iter()
        .any(|cf| is_card_number_field(&cf.name, &cf.value))
    {
        return EntryCategory::CreditCard;
    }

    let trimmed_url = raw_url.trim();
    let has_username = !username.trim().is_empty();
    let has_login_creds = has_username || has_password || has_totp || has_passkey;

    // 2. Non-login structured custom-field items (conservative: never hijack entries with login creds)
    if !has_login_creds {
        if custom_fields.iter().any(|cf| is_license_hint(&cf.name)) {
            return EntryCategory::License;
        }
        if custom_fields
            .iter()
            .any(|cf| is_bank_account_hint(&cf.name))
        {
            return EntryCategory::BankAccount;
        }
        if custom_fields.iter().any(|cf| is_identity_hint(&cf.name)) {
            return EntryCategory::Identity;
        }
    }

    if !trimmed_url.is_empty() {
        if let Some((scheme, host)) = parse_url_parts(trimmed_url) {
            // 3. Non-HTTP remote server / database protocols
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

            // 4. Local router web panels
            if is_local_router_host(&host) {
                return EntryCategory::Wifi;
            }

            // 5. Bare IP hosts (LAN router vs server)
            if let Ok(ip) = host.parse::<IpAddr>() {
                if is_private_or_loopback_ip(ip) && mentions_wifi(title) {
                    return EntryCategory::Wifi;
                }
                return EntryCategory::Server;
            }
        }
        return EntryCategory::Login;
    }

    // 6. No URL: Wi-Fi credentials (e.g. SSID + Password)
    if mentions_wifi(title) || custom_fields.iter().any(|cf| mentions_wifi(&cf.name)) {
        return EntryCategory::Wifi;
    }

    // 7. Credentials with username, TOTP, or passkey -> Login
    if has_username || has_totp || has_passkey {
        return EntryCategory::Login;
    }

    // 8. Password-only item (PIN, disk encryption key, recovery password)
    if has_password {
        return EntryCategory::Password;
    }

    // 9. Secure Note (no URL, no username, no password, no TOTP/passkey)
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
    detect_category_icon_id_with_template(
        None,
        title,
        raw_url,
        username,
        has_password,
        custom_fields,
    )
}

/// Like [`detect_category_icon_id`], additionally honoring an explicit `keepassz.template` hint.
pub fn detect_category_icon_id_with_template(
    explicit_template: Option<EntryTemplate>,
    title: &str,
    raw_url: &str,
    username: &str,
    has_password: bool,
    custom_fields: &[CustomField],
) -> Option<&'static str> {
    match classify_entry_category_with_template(
        explicit_template,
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
        EntryCategory::BankAccount => Some("bank"),
        EntryCategory::License => Some("license"),
        EntryCategory::Identity => Some("id-card"),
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
        // Batch 5-9: subdomain overrides & regional utilities / JP finance
        assert_eq!(
            resolve_service_icon_id("https://uketsuke.e-tax.nta.go.jp/"),
            Some("etax")
        );
        assert_eq!(resolve_service_icon_id("https://www.nta.go.jp/"), None);
        assert_eq!(
            resolve_service_icon_id("https://go.mo-t.com/"),
            Some("go-taxi")
        );
        assert_eq!(
            resolve_service_icon_id("https://go.goinc.jp/"),
            Some("go-taxi")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.sbishinseibank.co.jp/"),
            Some("sbi-shinsei")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.jibunbank.co.jp/"),
            Some("jibun-bank")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.apahotel.com/"),
            Some("apa")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.kepco.co.jp/"),
            Some("kepco")
        );
        assert_eq!(
            resolve_service_icon_id("https://www.chuden.co.jp/"),
            Some("chuden")
        );
    }

    #[test]
    fn global_services_resolve_to_builtin_icons() {
        for (url, id) in [
            ("https://login.yahoo.com/", "yahoo"),
            ("https://login.yahoo.co.jp/", "yahoo-jp"),
            (
                "https://math.stackexchange.com/users/login",
                "stackoverflow",
            ),
            ("https://example.substack.com/", "substack"),
            ("https://acme.my.salesforce.com/", "salesforce"),
            ("https://accounts.shopify.com/", "shopify"),
            ("https://play.hbomax.com/", "hbomax"),
            ("https://cash.app/login", "cashapp"),
            ("https://www.americanexpress.com/", "card-amex"),
            ("https://authenticator.cursor.sh/", "grok"),
            ("https://accounts.x.ai/", "grok"),
            ("https://weixin.qq.com/", "wechat"),
            ("https://secure.chase.com/", "chase"),
            ("https://www.bbc.co.uk/", "bbc"),
            ("https://acme.service-now.com/", "servicenow"),
            ("https://en.wikipedia.org/", "wikipedia"),
            ("https://www.mercadolivre.com.br/", "mercadolibre"),
            ("https://www.tripadvisor.jp/", "tripadvisor"),
        ] {
            assert_eq!(resolve_service_icon_id(url), Some(id), "{url}");
        }
        // Customer storefronts are separate accounts from the Shopify admin.
        assert_eq!(resolve_service_icon_id("https://shop.myshopify.com/"), None);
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
