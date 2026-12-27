use std::collections::HashMap;
use std::io::Cursor;

use crate::error::Result;
use crate::import::{
    ImportError, ImportSource, ParsedEntry, ParsedImport, push_folder_tags, push_unique_tag,
    title_from_url,
};
use crate::template::EntryTemplate;
use crate::vault::{CustomField, EntryDraft, normalize_totp_uri};

fn header_index(headers: &csv::StringRecord) -> HashMap<String, usize> {
    let mut map = HashMap::new();
    for (i, h) in headers.iter().enumerate() {
        let key = h.trim().to_string();
        if !key.is_empty() {
            map.entry(key).or_insert(i);
        }
    }
    map
}

fn col<'a>(record: &'a csv::StringRecord, idx: &HashMap<String, usize>, name: &str) -> &'a str {
    idx.get(name)
        .and_then(|&i| record.get(i))
        .unwrap_or_default()
}

fn col_opt<'a>(record: &'a csv::StringRecord, col_idx: Option<usize>) -> &'a str {
    col_idx.and_then(|i| record.get(i)).unwrap_or_default()
}

fn normalize_header(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '_' | '-' | '.' | '/'))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn normalize_totp(raw: &str, title: &str, username: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() >= 10 && trimmed[..10].eq_ignore_ascii_case("otpauth://") {
        format!("otpauth://{}", &trimmed[10..])
    } else {
        normalize_totp_uri(trimmed, title, username)
    }
}

pub(crate) fn parse_csv(bytes: &[u8]) -> Result<ParsedImport> {
    let mut rdr = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(Cursor::new(bytes));

    let headers = rdr
        .headers()
        .map_err(|_| ImportError::UnsupportedFormat)?
        .clone();
    let idx = header_index(&headers);

    if idx.contains_key("login_uri")
        && idx.contains_key("login_username")
        && idx.contains_key("login_password")
    {
        return Err(ImportError::BitwardenCsv.into());
    }

    if idx.contains_key("Title")
        && idx.contains_key("Website")
        && idx.contains_key("Username")
        && idx.contains_key("Password")
    {
        return Err(ImportError::OnePasswordCsv.into());
    }

    if idx.contains_key("Title")
        && idx.contains_key("URL")
        && idx.contains_key("Username")
        && idx.contains_key("Password")
        && idx.contains_key("OTPAuth")
    {
        return parse_apple_csv(&mut rdr, &idx);
    }

    if idx.contains_key("url")
        && idx.contains_key("username")
        && idx.contains_key("password")
        && (idx.contains_key("httpRealm") || idx.contains_key("formActionOrigin"))
    {
        return parse_firefox_csv(&mut rdr, &idx);
    }

    // Chromium browsers (Chrome, Edge, Brave, Vivaldi, Opera, Arc) export only
    // `name,url,username,password[,note]`. Requiring all non-empty headers to be
    // within that set prevents misclassifying richer CSVs (LastPass, NordPass,
    // Proton Pass, etc.) that also contain those four columns.
    let is_chromium_csv = idx.contains_key("name")
        && idx.contains_key("url")
        && idx.contains_key("username")
        && idx.contains_key("password")
        && headers
            .iter()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .all(|h| matches!(h, "name" | "url" | "username" | "password" | "note"));

    if is_chromium_csv {
        return parse_chrome_csv(&mut rdr, &idx);
    }

    parse_generic_csv(&mut rdr, &headers)
}

fn parse_chrome_csv(
    rdr: &mut csv::Reader<Cursor<&[u8]>>,
    idx: &HashMap<String, usize>,
) -> Result<ParsedImport> {
    let mut entries = Vec::new();

    for row in rdr.records() {
        let record = row.map_err(|_| ImportError::CorruptedFile)?;
        let name = col(&record, idx, "name").trim();
        let url = col(&record, idx, "url").trim();
        let username = col(&record, idx, "username").trim();
        let password = col(&record, idx, "password");
        let notes = col(&record, idx, "note");

        if name.is_empty() && url.is_empty() && username.is_empty() && password.is_empty() {
            continue;
        }

        let title = if !name.is_empty() {
            name.to_string()
        } else {
            let derived = title_from_url(url);
            if derived.is_empty() {
                "Untitled".into()
            } else {
                derived
            }
        };

        entries.push(ParsedEntry {
            draft: EntryDraft {
                title,
                username: username.to_string(),
                password: password.to_string(),
                url: url.to_string(),
                notes: notes.to_string(),
                template: Some(EntryTemplate::Login),
                ..Default::default()
            },
            passkey: None,
            archived: false,
        });
    }

    Ok(ParsedImport {
        source: ImportSource::Chrome,
        entries,
    })
}

fn parse_apple_csv(
    rdr: &mut csv::Reader<Cursor<&[u8]>>,
    idx: &HashMap<String, usize>,
) -> Result<ParsedImport> {
    let mut entries = Vec::new();

    for row in rdr.records() {
        let record = row.map_err(|_| ImportError::CorruptedFile)?;
        let raw_title = col(&record, idx, "Title").trim();
        let url = col(&record, idx, "URL").trim();
        let username = col(&record, idx, "Username").trim();
        let password = col(&record, idx, "Password");
        let notes = col(&record, idx, "Notes");
        let otp_raw = col(&record, idx, "OTPAuth").trim();

        if raw_title.is_empty()
            && url.is_empty()
            && username.is_empty()
            && password.is_empty()
            && otp_raw.is_empty()
        {
            continue;
        }

        let title = if !raw_title.is_empty() {
            raw_title.to_string()
        } else {
            let derived = title_from_url(url);
            if derived.is_empty() {
                "Untitled".into()
            } else {
                derived
            }
        };

        let totp_uri = normalize_totp(otp_raw, &title, username);

        entries.push(ParsedEntry {
            draft: EntryDraft {
                title,
                username: username.to_string(),
                password: password.to_string(),
                url: url.to_string(),
                totp_uri,
                notes: notes.to_string(),
                template: Some(EntryTemplate::Login),
                ..Default::default()
            },
            passkey: None,
            archived: false,
        });
    }

    Ok(ParsedImport {
        source: ImportSource::ApplePasswords,
        entries,
    })
}

fn parse_firefox_csv(
    rdr: &mut csv::Reader<Cursor<&[u8]>>,
    idx: &HashMap<String, usize>,
) -> Result<ParsedImport> {
    let mut entries = Vec::new();

    for row in rdr.records() {
        let record = row.map_err(|_| ImportError::CorruptedFile)?;
        let url = col(&record, idx, "url").trim();
        let username = col(&record, idx, "username").trim();
        let password = col(&record, idx, "password");
        let http_realm = col(&record, idx, "httpRealm").trim();

        if url.starts_with("chrome://") {
            continue;
        }
        if url.is_empty() && username.is_empty() && password.is_empty() {
            continue;
        }

        let derived = title_from_url(url);
        let title = if !derived.is_empty() {
            derived
        } else if !http_realm.is_empty() {
            http_realm.to_string()
        } else {
            "Untitled".into()
        };

        let notes = if !http_realm.is_empty() {
            format!("HTTP Realm: {http_realm}")
        } else {
            String::new()
        };

        entries.push(ParsedEntry {
            draft: EntryDraft {
                title,
                username: username.to_string(),
                password: password.to_string(),
                url: url.to_string(),
                notes,
                template: Some(EntryTemplate::Login),
                ..Default::default()
            },
            passkey: None,
            archived: false,
        });
    }

    Ok(ParsedImport {
        source: ImportSource::Firefox,
        entries,
    })
}

struct GenericCsvColumns {
    password: usize,
    title: Option<usize>,
    url: Option<usize>,
    username: Option<usize>,
    email: Option<usize>,
    extra_usernames: Vec<usize>,
    totp: Option<usize>,
    notes: Option<usize>,
    folders: Vec<usize>,
    tags: Vec<usize>,
    favorite: Option<usize>,
    item_type: Option<usize>,
}

fn find_first(norm_headers: &[(String, usize)], aliases: &[&str]) -> Option<usize> {
    for alias in aliases {
        if let Some((_, i)) = norm_headers.iter().find(|(h, _)| h == alias) {
            return Some(*i);
        }
    }
    None
}

fn find_all(norm_headers: &[(String, usize)], aliases: &[&str]) -> Vec<usize> {
    norm_headers
        .iter()
        .filter(|(h, _)| aliases.contains(&h.as_str()))
        .map(|(_, i)| *i)
        .collect()
}

fn map_generic_columns(headers: &csv::StringRecord) -> Option<GenericCsvColumns> {
    let norm_headers: Vec<(String, usize)> = headers
        .iter()
        .enumerate()
        .map(|(i, h)| (normalize_header(h), i))
        .filter(|(h, _)| !h.is_empty())
        .collect();

    let password = find_first(
        &norm_headers,
        &["password", "pwd", "pass", "passcode", "loginpassword"],
    )?;

    let mut username = find_first(
        &norm_headers,
        &[
            "username",
            "login",
            "loginname",
            "loginusername",
            "user",
            "userid",
            "username1",
            "usernameemail",
            "emailorusername",
            "member",
        ],
    );
    let email = find_first(&norm_headers, &["email", "emailaddress", "mail"]);
    let mut title = find_first(
        &norm_headers,
        &[
            "title",
            "name",
            "sitename",
            "service",
            "itemname",
            "entryname",
            "accountname",
        ],
    );

    // KeePass 2.x CSV uses `Account` for the title alongside `Login Name`;
    // standalone `Account` without a username column is treated as username.
    if let Some(account_col) = find_first(&norm_headers, &["account"]) {
        if username.is_some() || email.is_some() {
            title.get_or_insert(account_col);
        } else {
            username = Some(account_col);
        }
    }

    let url = find_first(
        &norm_headers,
        &[
            "url",
            "urls",
            "uri",
            "website",
            "websiteaddress",
            "websites",
            "webaddress",
            "site",
            "siteurl",
            "domain",
            "link",
            "loginurl",
            "loginuri",
            "origin",
            "host",
            "hostname",
            "matchurl",
        ],
    );

    if title.is_none() && url.is_none() && username.is_none() && email.is_none() {
        return None;
    }

    let extra_usernames = find_all(
        &norm_headers,
        &["username2", "username3", "secondaryusername", "altusername"],
    );
    let totp = find_first(
        &norm_headers,
        &[
            "totp",
            "otp",
            "otpauth",
            "otpsecret",
            "otpurl",
            "otpuri",
            "totpsecret",
            "totpuri",
            "totpurl",
            "2fa",
            "2fasecret",
            "twofactor",
            "twofactorsecret",
            "twofactorcode",
            "mfa",
            "mfasecret",
            "authenticator",
        ],
    );
    let notes = find_first(
        &norm_headers,
        &[
            "notes",
            "note",
            "extra",
            "comments",
            "comment",
            "memo",
            "description",
            "additionalinfo",
        ],
    );
    let folders = find_all(
        &norm_headers,
        &[
            "folder",
            "grouping",
            "group",
            "category",
            "vault",
            "sharedfolder",
            "collection",
            "path",
        ],
    );
    let tags = find_all(&norm_headers, &["tags", "tag", "labels", "label"]);
    let favorite = find_first(
        &norm_headers,
        &["fav", "favorite", "favourite", "isfavorite", "starred"],
    );
    let item_type = find_first(&norm_headers, &["type", "itemtype", "entrytype"]);

    Some(GenericCsvColumns {
        password,
        title,
        url,
        username,
        email,
        extra_usernames,
        totp,
        notes,
        folders,
        tags,
        favorite,
        item_type,
    })
}

fn looks_like_uri(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("android://")
}

fn split_urls(raw: &str) -> (String, Vec<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("http://sn") {
        return (String::new(), Vec::new());
    }

    let mut urls: Vec<String> = Vec::new();
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() || line.eq_ignore_ascii_case("http://sn") {
            continue;
        }
        // Proton Pass and similar exports join multiple URLs with ", ".
        if line.contains(", ") {
            let parts: Vec<&str> = line
                .split(", ")
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .collect();
            if parts.len() > 1 && parts.iter().all(|p| looks_like_uri(p)) {
                for part in parts {
                    if !urls.iter().any(|u| u == part) {
                        urls.push(part.to_string());
                    }
                }
                continue;
            }
        }
        if !urls.iter().any(|u| u == line) {
            urls.push(line.to_string());
        }
    }

    if urls.is_empty() {
        (String::new(), Vec::new())
    } else {
        let primary = urls.remove(0);
        (primary, urls)
    }
}

fn is_truthy_favorite(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "y" | "★"
    )
}

fn push_generic_folder_tags(tags: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("root") {
        return;
    }
    // KeePassXC CSV prefixes groups with "Root/" (e.g. "Root/Work/Email").
    let without_root = trimmed
        .strip_prefix("Root/")
        .or_else(|| trimmed.strip_prefix("Root\\"))
        .or_else(|| trimmed.strip_prefix("root/"))
        .or_else(|| trimmed.strip_prefix("root\\"))
        .unwrap_or(trimmed);
    push_folder_tags(tags, without_root);
}

fn parse_generic_csv(
    rdr: &mut csv::Reader<Cursor<&[u8]>>,
    headers: &csv::StringRecord,
) -> Result<ParsedImport> {
    let cols = map_generic_columns(headers).ok_or(ImportError::UnsupportedFormat)?;
    let email_is_only_user_col = cols.username.is_none() && cols.email.is_some();
    let mut entries = Vec::new();

    for row in rdr.records() {
        let record = row.map_err(|_| ImportError::CorruptedFile)?;
        let raw_title = col_opt(&record, cols.title).trim();
        let raw_url = col_opt(&record, cols.url);
        let raw_username = col_opt(&record, cols.username).trim();
        let raw_email = col_opt(&record, cols.email).trim();
        let password = col_opt(&record, Some(cols.password));
        let otp_raw = col_opt(&record, cols.totp).trim();
        let notes = col_opt(&record, cols.notes);
        let raw_type = col_opt(&record, cols.item_type).trim();

        let (url, additional_urls) = split_urls(raw_url);
        let has_cred_or_url = !url.is_empty() || !password.is_empty() || !otp_raw.is_empty();

        let mut custom_fields: Vec<CustomField> = Vec::new();
        let mut username = raw_username.to_string();

        if !raw_email.is_empty() {
            if username.is_empty() {
                // Only promote `email` into login username when `email` is the sole
                // user column or the row carries login data (avoids turning NordPass
                // personal-info rows with only an email into empty logins).
                if email_is_only_user_col || has_cred_or_url {
                    username = raw_email.to_string();
                }
            } else if !username.eq_ignore_ascii_case(raw_email) {
                custom_fields.push(CustomField {
                    name: "Email".into(),
                    value: raw_email.to_string(),
                    protected: false,
                });
            }
        }

        for (extra_idx, &col_i) in cols.extra_usernames.iter().enumerate() {
            let val = col_opt(&record, Some(col_i)).trim();
            if val.is_empty() {
                continue;
            }
            if username.is_empty() {
                username = val.to_string();
            } else if !username.eq_ignore_ascii_case(val)
                && !custom_fields
                    .iter()
                    .any(|f| f.value.eq_ignore_ascii_case(val))
            {
                custom_fields.push(CustomField {
                    name: format!("Username {}", extra_idx + 2),
                    value: val.to_string(),
                    protected: false,
                });
            }
        }

        let has_login_data = has_cred_or_url || !username.is_empty();
        let has_notes = !notes.trim().is_empty();
        if !has_login_data && !has_notes {
            continue;
        }

        let title = if !raw_title.is_empty() {
            raw_title.to_string()
        } else {
            let derived = title_from_url(&url);
            if !derived.is_empty() {
                derived
            } else if !username.is_empty() {
                username.clone()
            } else {
                "Untitled".into()
            }
        };

        let totp_uri = normalize_totp(otp_raw, &title, &username);

        let mut tags = Vec::new();
        for &folder_col in &cols.folders {
            push_generic_folder_tags(&mut tags, col_opt(&record, Some(folder_col)));
        }
        for &tag_col in &cols.tags {
            for part in col_opt(&record, Some(tag_col)).split([',', ';']) {
                push_unique_tag(&mut tags, part);
            }
        }

        let favorite = is_truthy_favorite(col_opt(&record, cols.favorite));
        let template = if raw_type.eq_ignore_ascii_case("note") || (!has_login_data && has_notes) {
            EntryTemplate::Note
        } else {
            EntryTemplate::Login
        };

        entries.push(ParsedEntry {
            draft: EntryDraft {
                title,
                username,
                password: password.to_string(),
                url,
                additional_urls,
                totp_uri,
                notes: notes.to_string(),
                tags,
                favorite,
                custom_fields,
                template: Some(template),
                ..Default::default()
            },
            passkey: None,
            archived: false,
        });
    }

    Ok(ParsedImport {
        source: ImportSource::Csv,
        entries,
    })
}
