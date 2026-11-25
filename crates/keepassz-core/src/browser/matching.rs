//! URL matching and result ordering compatible with KeePassXC's `BrowserService`
//! (`handleURL`, `handleURLWithWildcards`, `sortPriority`), so the same vault fills the same
//! logins whether KeePassXC or KeePassZ answers the browser extension.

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
    if entry.scheme() != site.scheme() {
        return false;
    }

    if is_wildcard {
        return handle_url_with_wildcards(&entry, &site);
    }

    let site_host = site
        .host_str()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if base_domain(&site_host) != base_domain(&entry_host) {
        return false;
    }
    site_host == entry_host || site_host.ends_with(&format!(".{entry_host}"))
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

/// Highest sort priority among `urls` for the page (`100` exact … `50` subdomain of form host).
pub fn sort_priority(urls: &[String], site_url: &str, form_url: &str) -> i32 {
    let site = Url::parse(site_url).ok().map(strip_url);
    let form = Url::parse(form_url).ok().map(strip_url);
    let Some(site) = site else {
        return 0;
    };

    let priority = |given: &str| -> i32 {
        let Some(mut url) = parse_user_input(given).map(strip_url) else {
            return 0;
        };
        if !given.contains("://") {
            let _ = url.set_scheme("https");
        }
        let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
        if (!host.contains('.') && host != "localhost") || url.scheme() != site.scheme() {
            return 0;
        }
        let same = |a: &Url, b: &Url| a.as_str() == b.as_str();
        let same_no_query = |a: &Url, b: &Url| {
            let mut a = a.clone();
            let mut b = b.clone();
            a.set_query(None);
            b.set_query(None);
            a.as_str() == b.as_str()
        };
        if same(&url, &site) || form.as_ref().is_some_and(|f| same(&url, f)) {
            return 100;
        }
        if same_no_query(&url, &site) || form.as_ref().is_some_and(|f| same_no_query(&url, f)) {
            return 90;
        }
        if is_parent_of(&url, &site) || form.as_ref().is_some_and(|f| is_parent_of(&url, f)) {
            return 85;
        }
        let site_host = site.host_str().unwrap_or_default().to_ascii_lowercase();
        let form_host = form
            .as_ref()
            .and_then(|f| f.host_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if host == site_host {
            return 80;
        }
        if !form_host.is_empty() && host == form_host {
            return 70;
        }
        if site_host.ends_with(&host) {
            return 60;
        }
        if !form_host.is_empty() && form_host.ends_with(&host) {
            return 50;
        }
        0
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
        assert!(!m("http://github.kpz.test", "http://mail.kpz.test/"));
        assert!(m(
            "https://example.com",
            "https://accounts.example.com/signin"
        ));
        assert!(!m("https://accounts.example.com", "https://example.com/"));
        assert!(!m("https://example.com", "https://notexample.com/"));
        assert!(!m("https://example.com", "https://example.com.evil.net/"));
        assert!(m("http://localhost:8765", "http://localhost:8765/basic/"));
        assert!(!m("http://localhost:8765", "http://localhost:9999/"));
        assert!(m("http://127.0.0.1:8765", "http://127.0.0.1:8765/x"));
    }

    #[test]
    fn scheme_rules() {
        // Scheme-less entry URLs are treated as https
        assert!(m("example.com", "https://example.com/"));
        assert!(!m("example.com", "http://example.com/"));
        assert!(!m("https://example.com", "http://example.com/"));
    }

    #[test]
    fn public_suffix_is_never_a_match_root() {
        assert!(!m("https://co.uk", "https://bank.co.uk/"));
        assert!(m("https://bank.co.uk", "https://www.bank.co.uk/"));
        assert!(!m("https://bank.co.uk", "https://other.co.uk/"));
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
    fn omit_www() {
        assert!(!handle_url(
            "https://www.example.com",
            "https://example.com/",
            "",
            false,
            false
        ));
        assert!(handle_url(
            "https://www.example.com",
            "https://example.com/",
            "",
            true,
            false
        ));
    }

    #[test]
    fn priorities_follow_keepassxc() {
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
        assert_eq!(p("http://kpz.test"), 60); // site host ends with entry host
        assert_eq!(p("https://github.kpz.test"), 0);
        assert_eq!(p("github.kpz.test"), 0); // scheme-less → https ≠ http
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
