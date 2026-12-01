//! URL matching and result ordering for the KeePassXC-Browser protocol.
//!
//! Uses Public Suffix List registrable ("base") domain matching (`eTLD+1`, like 1Password /
//! Bitwarden) so logins saved on `www.`, `login.`, or regional subdomains match sibling
//! subdomains of the same site while keeping multi-tenant suffixes (e.g. `github.io`) isolated.
//! `sort_priority` still ranks exact URL, exact host, and parent-domain entries first, and
//! `KP2A_URL*` wildcards / quoted exact URLs work the same as in KeePassXC.

use std::net::IpAddr;

use url::Url;

/// Placeholder KeePassXC substitutes for `*` so wildcard URLs still parse as URLs.
const URL_WILDCARD: &str = "1kpxcwc1";

/// Lowercased host of `url`, or an empty string when it does not parse.
pub fn url_host(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

/// Host plus explicit non-default port, used for titles of newly saved logins.
pub fn url_host_with_port(url: &str) -> String {
    match Url::parse(url) {
        Ok(u) => {
            let host = u.host_str().unwrap_or_default().to_string();
            match u.port() {
                Some(p) => format!("{host}:{p}"),
                None => host,
            }
        }
        Err(_) => String::new(),
    }
}

/// Registrable ("base") domain via the Public Suffix List; IPs and single-label hosts are
/// returned unchanged.
pub fn base_domain(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<IpAddr>().is_ok() || !host.contains('.') {
        return host;
    }
    psl::domain_str(&host).unwrap_or(&host).to_string()
}

fn has_scheme(s: &str) -> bool {
    // ^[a-zA-Z][\w+.-]*://
    let Some(idx) = s.find("://") else {
        return false;
    };
    let scheme = &s[..idx];
    let mut chars = scheme.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '.' | '-'))
}

/// `QUrl::fromUserInput` equivalent: URLs without a scheme are treated as `http://`.
fn parse_user_input(s: &str) -> Option<Url> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if has_scheme(s) {
        Url::parse(s).ok()
    } else {
        Url::parse(&format!("http://{s}")).ok()
    }
}

fn strip_url(mut u: Url) -> Url {
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u
}

/// Does `entry_url` (an entry's URL or additional `KP2A_URL*`) match the page?
pub fn handle_url(
    entry_url: &str,
    site_url: &str,
    form_url: &str,
    omit_www: bool,
    allow_wildcards: bool,
) -> bool {
    let entry_url = entry_url.trim();
    if entry_url.is_empty() {
        return false;
    }
    if entry_url
        .chars()
        .any(|c| matches!(c, '<' | '>' | '^' | '`' | '{' | '|' | '}'))
    {
        return false;
    }
    if site_url.starts_with("file://") {
        return entry_url == form_url;
    }

    let mut temp = entry_url.to_string();
    let mut is_wildcard = false;
    if allow_wildcards {
        // Exact match where the URL is wrapped in double quotes
        if entry_url.len() >= 2 && entry_url.starts_with('"') && entry_url.ends_with('"') {
            return &entry_url[1..entry_url.len() - 1] == site_url;
        }
        is_wildcard = entry_url.contains('*');
        if is_wildcard {
            temp = temp.replace('*', URL_WILDCARD);
        }
    }

    let entry = if has_scheme(entry_url) {
        Url::parse(&temp).ok()
    } else {
        // Scheme-less entry URLs default to https (KeePassXC "match URL scheme" default)
        Url::parse(&format!("http://{temp}")).ok().map(|mut u| {
            let _ = u.set_scheme("https");
            u
        })
    };
    let Some(mut entry) = entry else {
        return false;
    };

    if omit_www
        && let Some(h) = entry.host_str().map(str::to_string)
        && h.starts_with("www.")
    {
        let _ = entry.set_host(Some(&h[4..]));
    }

    let entry_host = entry
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if entry_host.is_empty() {
        return false;
    }

    let Ok(site) = Url::parse(site_url) else {
        return false;
    };
    if let Some(port) = entry.port()
        && Some(port) != site.port()
    {
        return false;
    }
    let scheme_matches =
        entry.scheme() == site.scheme() || (entry.scheme() == "http" && site.scheme() == "https");
    if !scheme_matches {
        return false;
    }

    if is_wildcard {
        return handle_url_with_wildcards(&entry, &site);
    }

    let site_host = site
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if site_host.is_empty() {
        return false;
    }
    base_domain(&site_host) == base_domain(&entry_host)
}

fn handle_url_with_wildcards(entry: &Url, site: &Url) -> bool {
    fn match_part(entry_part: &str, site_part: &str, hostname: bool) -> bool {
        if entry_part == site_part {
            return true;
        }
        let mut e = entry_part;
        let mut s = site_part;
        if !hostname {
            if e == "/" {
                e = "";
            }
            if s == "/" {
                s = "";
            }
        }
        // KeePassXC documents "allow any path if the entry URL has none", but checks the
        // literal comparison first which makes that rule unreachable; we honor the intent.
        if !hostname && (e.is_empty() || (e == format!("/{URL_WILDCARD}") && s.is_empty())) {
            return true;
        }
        if !e.contains(URL_WILDCARD) && e != s {
            return false;
        }
        glob_match(&e.replace(URL_WILDCARD, "*"), s)
    }

    let entry_host = entry.host_str().unwrap_or_default().to_ascii_lowercase();
    let site_host = site.host_str().unwrap_or_default().to_ascii_lowercase();
    match_part(&entry_host, &site_host, true) && match_part(entry.path(), site.path(), false)
}

/// Anchored glob match where `*` matches any (possibly empty) sequence.
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while ti < t.len() {
        if pi < p.len() && p[pi] != '*' && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// `QUrl::isParentOf` semantics.
fn is_parent_of(parent: &Url, child: &Url) -> bool {
    if parent.scheme() != child.scheme()
        || parent.host_str() != child.host_str()
        || parent.port() != child.port()
    {
        return false;
    }
    let ours = parent.path();
    let theirs = child.path();
    if !theirs.starts_with(ours) || theirs.len() <= ours.len() {
        return false;
    }
    ours.ends_with('/') || theirs.as_bytes()[ours.len()] == b'/'
}

/// Highest sort priority among `urls` for the page (`100` exact … `30` same base domain as form host).
pub fn sort_priority(urls: &[String], site_url: &str, form_url: &str) -> i32 {
    let site = Url::parse(site_url).ok().map(strip_url);
    let form = Url::parse(form_url).ok().map(strip_url);
    let Some(site) = site else {
        return 0;
    };

    let site_host = site.host_str().unwrap_or_default().to_ascii_lowercase();
    let site_base = base_domain(&site_host);
    let form_host = form
        .as_ref()
        .and_then(|f| f.host_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let form_base = if form_host.is_empty() {
        String::new()
    } else {
        base_domain(&form_host)
    };

    let priority = |given: &str| -> i32 {
        let Some(mut url) = parse_user_input(given).map(strip_url) else {
            return 0;
        };
        if !given.contains("://") {
            let _ = url.set_scheme("https");
        }
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        if !host.contains('.') && host != "localhost" {
            return 0;
        }
        let scheme_penalty = if url.scheme() == site.scheme() {
            0
        } else if url.scheme() == "http" && site.scheme() == "https" {
            let _ = url.set_scheme("https");
            1
        } else {
            return 0;
        };
        let same = |a: &Url, b: &Url| a.as_str() == b.as_str();
        let same_no_query = |a: &Url, b: &Url| {
            let mut a = a.clone();
            let mut b = b.clone();
            a.set_query(None);
            b.set_query(None);
            a.as_str() == b.as_str()
        };
        let entry_base = base_domain(&host);
        let score = if same(&url, &site) || form.as_ref().is_some_and(|f| same(&url, f)) {
            100
        } else if same_no_query(&url, &site)
            || form.as_ref().is_some_and(|f| same_no_query(&url, f))
        {
            90
        } else if is_parent_of(&url, &site) || form.as_ref().is_some_and(|f| is_parent_of(&url, f))
        {
            85
        } else if host == site_host {
            80
        } else if !form_host.is_empty() && host == form_host {
            70
        } else if !site_base.is_empty()
            && entry_base == site_base
            && site_host.ends_with(&format!(".{host}"))
        {
            60
        } else if !form_base.is_empty()
            && entry_base == form_base
            && form_host.ends_with(&format!(".{host}"))
        {
            50
        } else if !site_base.is_empty() && entry_base == site_base {
            40
        } else if !form_base.is_empty() && entry_base == form_base {
            30
        } else {
            return 0;
        };
        score - scheme_penalty
    };

    urls.iter().map(|u| priority(u)).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(entry: &str, site: &str) -> bool {
        handle_url(entry, site, site, false, false)
    }

    #[test]
    fn host_and_subdomain_matching() {
        assert!(m(
            "http://github.kpz.test",
            "http://github.kpz.test/login.html"
        ));
        assert!(m(
            "http://github.kpz.test/login.html",
            "http://github.kpz.test/"
        ));
        // Sibling subdomains within the same registrable domain match (e.g. www / login / ja)
        assert!(m(
            "https://www.aliexpress.com/item/123.html",
            "https://ja.aliexpress.com/item/456.html"
        ));
        assert!(m(
            "https://login.aliexpress.com/",
            "https://ja.aliexpress.com/item/456.html"
        ));
        assert!(m(
            "https://example.com",
            "https://accounts.example.com/signin"
        ));
        assert!(m("https://accounts.example.com", "https://example.com/"));
        assert!(m("https://www.example.com", "https://example.com/"));
        assert!(!m("https://example.com", "https://notexample.com/"));
        assert!(!m("https://example.com", "https://example.com.evil.net/"));
        assert!(m("http://localhost:8765", "http://localhost:8765/basic/"));
        assert!(!m("http://localhost:8765", "http://localhost:9999/"));
        assert!(m("http://127.0.0.1:8765", "http://127.0.0.1:8765/x"));
        assert!(!m("http://127.0.0.1", "http://127.0.0.2/"));
    }

    #[test]
    fn scheme_rules() {
        // Scheme-less entry URLs are treated as https
        assert!(m("example.com", "https://example.com/"));
        assert!(!m("example.com", "http://example.com/"));
        // Never downgrade https entry to plaintext http
        assert!(!m("https://example.com", "http://example.com/"));
        // Upgrading an older http entry to https is allowed
        assert!(m("http://example.com", "https://example.com/"));
        assert!(m(
            "http://s.aliexpress.com/x",
            "https://ja.aliexpress.com/item/1"
        ));
    }

    #[test]
    fn public_suffix_and_private_hosting_isolation() {
        assert!(!m("https://co.uk", "https://bank.co.uk/"));
        assert!(m("https://bank.co.uk", "https://www.bank.co.uk/"));
        assert!(m("https://www.bank.co.uk", "https://online.bank.co.uk/"));
        assert!(!m("https://bank.co.uk", "https://other.co.uk/"));
        // Multi-tenant hosting suffixes in the PSL private list stay isolated
        assert!(!m("https://alice.github.io", "https://bob.github.io/"));
        assert!(!m("https://github.io", "https://alice.github.io/"));
        assert!(m("https://alice.github.io", "https://app.alice.github.io/"));
    }

    #[test]
    fn rejects_illegal_and_empty() {
        assert!(!m("", "https://example.com/"));
        assert!(!m("https://exa{mple.com", "https://example.com/"));
    }

    #[test]
    fn wildcards_and_quoted_urls_for_additional_urls() {
        let w = |e: &str, s: &str| handle_url(e, s, s, false, true);
        assert!(w("https://*.example.com", "https://a.b.example.com/login"));
        assert!(!w("https://*.example.com", "https://example.org/"));
        assert!(w("https://example.com/*", "https://example.com/"));
        assert!(w(
            "https://example.com/app/*",
            "https://example.com/app/login"
        ));
        assert!(!w("https://example.com/app/*", "https://example.com/other"));
        assert!(w(
            "\"https://exact.example.com/x\"",
            "https://exact.example.com/x"
        ));
        assert!(!w(
            "\"https://exact.example.com/x\"",
            "https://exact.example.com/y"
        ));
    }

    #[test]
    fn omit_www_for_wildcards() {
        assert!(!handle_url(
            "https://www.example.com/app/*",
            "https://example.com/app/login",
            "",
            false,
            true
        ));
        assert!(handle_url(
            "https://www.example.com/app/*",
            "https://example.com/app/login",
            "",
            true,
            true
        ));
    }

    #[test]
    fn priorities_rank_exact_above_parent_and_sibling() {
        let site = "http://github.kpz.test/login.html";
        let p = |u: &str| sort_priority(&[u.to_string()], site, site);
        assert_eq!(p("http://github.kpz.test/login.html"), 100);
        assert_eq!(
            sort_priority(
                &["http://github.kpz.test/login.html".into()],
                "http://github.kpz.test/login.html?next=1",
                ""
            ),
            90
        );
        assert_eq!(p("http://github.kpz.test"), 85);
        assert_eq!(p("http://github.kpz.test/other.html"), 80);
        assert_eq!(p("http://kpz.test"), 60); // site host is subdomain of entry host
        assert_eq!(p("http://mail.kpz.test"), 40); // sibling subdomain (same base domain)
        assert_eq!(p("https://github.kpz.test"), 0);
        assert_eq!(p("github.kpz.test"), 0); // scheme-less → https ≠ http
        // HTTPS site: exact scheme beats upgraded http entry at same specificity
        let https_site = "https://ja.aliexpress.com/item/1";
        assert_eq!(
            sort_priority(&["https://www.aliexpress.com/".into()], https_site, ""),
            40
        );
        assert_eq!(
            sort_priority(&["http://s.aliexpress.com/x".into()], https_site, ""),
            39
        );
        assert_eq!(
            sort_priority(&["https://ja.aliexpress.com/".into()], https_site, ""),
            85
        );
        assert_eq!(
            sort_priority(&["http://ja.aliexpress.com/".into()], https_site, ""),
            84
        );
    }

    #[test]
    fn helpers() {
        assert_eq!(url_host("http://GitHub.kpz.test/login"), "github.kpz.test");
        assert_eq!(
            url_host_with_port("http://localhost:8765/x"),
            "localhost:8765"
        );
        assert_eq!(url_host_with_port("https://example.com/"), "example.com");
        assert_eq!(base_domain("a.b.example.co.uk"), "example.co.uk");
        assert_eq!(base_domain("mail.kpz.test"), "kpz.test");
        assert_eq!(base_domain("localhost"), "localhost");
        assert_eq!(base_domain("10.0.0.1"), "10.0.0.1");
        assert!(glob_match("a*c", "abbbc"));
        assert!(!glob_match("a*c", "abbbd"));
    }
}
