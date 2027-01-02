use std::net::IpAddr;

use url::Url;

// KeePassXC's placeholder for `*` so wildcard URLs still parse with `url::Url`.
const URL_WILDCARD: &str = "1kpxcwc1";

const SCORE_EXACT_URL: i32 = 100;
const SCORE_EXACT_PATH: i32 = 90;
const SCORE_PARENT_PATH: i32 = 85;
const SCORE_SITE_HOST: i32 = 80;
const SCORE_FORM_HOST: i32 = 70;
const SCORE_SITE_SUPERDOMAIN: i32 = 60;
const SCORE_FORM_SUPERDOMAIN: i32 = 50;
const SCORE_SITE_BASE_DOMAIN: i32 = 40;
const SCORE_FORM_BASE_DOMAIN: i32 = 30;
const HTTP_UPGRADE_PENALTY: i32 = 1;

pub fn url_host(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default()
}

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

pub fn base_domain(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.parse::<IpAddr>().is_ok() || !host.contains('.') {
        return host;
    }
    psl::domain_str(&host).unwrap_or(&host).to_string()
}

fn has_scheme(s: &str) -> bool {
    let Some(idx) = s.find("://") else {
        return false;
    };
    let scheme = &s[..idx];
    let mut chars = scheme.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '.' | '-'))
}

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

fn has_illegal_url_chars(s: &str) -> bool {
    s.chars()
        .any(|c| matches!(c, '<' | '>' | '^' | '`' | '{' | '|' | '}'))
}

fn strip_surrounding_quotes(s: &str) -> Option<&str> {
    s.strip_prefix('"').and_then(|rest| rest.strip_suffix('"'))
}

pub fn matches_entry_url(
    entry_url: &str,
    site_url: &str,
    form_url: &str,
    omit_www: bool,
    allow_wildcards: bool,
) -> bool {
    let entry_url = entry_url.trim();
    if entry_url.is_empty() || has_illegal_url_chars(entry_url) {
        return false;
    }
    if site_url.starts_with("file://") {
        return entry_url == form_url;
    }

    let mut temp = entry_url.to_string();
    let mut is_wildcard = false;
    if allow_wildcards {
        if let Some(exact) = strip_surrounding_quotes(entry_url) {
            return exact == site_url;
        }
        is_wildcard = entry_url.contains('*');
        if is_wildcard {
            temp = temp.replace('*', URL_WILDCARD);
        }
    }

    let entry = if has_scheme(entry_url) {
        Url::parse(&temp).ok()
    } else {
        // Scheme-less entry URLs default to https (KeePassXC compatibility).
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
        return matches_entry_url_with_wildcards(&entry, &site);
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

fn matches_entry_url_with_wildcards(entry: &Url, site: &Url) -> bool {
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
        // Allow any path when the entry URL specifies no path.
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

fn same_without_query(a: &Url, b: &Url) -> bool {
    let mut a = a.clone();
    let mut b = b.clone();
    a.set_query(None);
    b.set_query(None);
    a.as_str() == b.as_str()
}

struct PageContext {
    site: Url,
    site_host: String,
    site_base: String,
    form: Option<Url>,
    form_host: String,
    form_base: String,
}

impl PageContext {
    fn score(&self, given: &str) -> i32 {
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
        let scheme_penalty = if url.scheme() == self.site.scheme() {
            0
        } else if url.scheme() == "http" && self.site.scheme() == "https" {
            let _ = url.set_scheme("https");
            HTTP_UPGRADE_PENALTY
        } else {
            return 0;
        };
        let entry_base = base_domain(&host);
        let score = if url.as_str() == self.site.as_str()
            || self
                .form
                .as_ref()
                .is_some_and(|f| url.as_str() == f.as_str())
        {
            SCORE_EXACT_URL
        } else if same_without_query(&url, &self.site)
            || self
                .form
                .as_ref()
                .is_some_and(|f| same_without_query(&url, f))
        {
            SCORE_EXACT_PATH
        } else if is_parent_of(&url, &self.site)
            || self.form.as_ref().is_some_and(|f| is_parent_of(&url, f))
        {
            SCORE_PARENT_PATH
        } else if host == self.site_host {
            SCORE_SITE_HOST
        } else if !self.form_host.is_empty() && host == self.form_host {
            SCORE_FORM_HOST
        } else if !self.site_base.is_empty()
            && entry_base == self.site_base
            && self.site_host.ends_with(&format!(".{host}"))
        {
            SCORE_SITE_SUPERDOMAIN
        } else if !self.form_base.is_empty()
            && entry_base == self.form_base
            && self.form_host.ends_with(&format!(".{host}"))
        {
            SCORE_FORM_SUPERDOMAIN
        } else if !self.site_base.is_empty() && entry_base == self.site_base {
            SCORE_SITE_BASE_DOMAIN
        } else if !self.form_base.is_empty() && entry_base == self.form_base {
            SCORE_FORM_BASE_DOMAIN
        } else {
            return 0;
        };
        score - scheme_penalty
    }
}

pub fn sort_priority(urls: &[String], site_url: &str, form_url: &str) -> i32 {
    let Some(site) = Url::parse(site_url).ok().map(strip_url) else {
        return 0;
    };
    let form = Url::parse(form_url).ok().map(strip_url);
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
    let ctx = PageContext {
        site,
        site_host,
        site_base,
        form,
        form_host,
        form_base,
    };
    urls.iter().map(|u| ctx.score(u)).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(entry: &str, site: &str) -> bool {
        matches_entry_url(entry, site, site, false, false)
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
        assert!(m("example.com", "https://example.com/"));
        assert!(!m("example.com", "http://example.com/"));
        assert!(!m("https://example.com", "http://example.com/"));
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
        let w = |e: &str, s: &str| matches_entry_url(e, s, s, false, true);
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
        assert!(!matches_entry_url(
            "https://www.example.com/app/*",
            "https://example.com/app/login",
            "",
            false,
            true
        ));
        assert!(matches_entry_url(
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
        assert_eq!(p("http://kpz.test"), 60);
        assert_eq!(p("http://mail.kpz.test"), 40);
        assert_eq!(p("https://github.kpz.test"), 0);
        assert_eq!(p("github.kpz.test"), 0);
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
