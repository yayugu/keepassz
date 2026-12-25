use std::collections::HashMap;
use std::io::Cursor;

use crate::error::Result;
use crate::import::{ImportError, ImportSource, ParsedEntry, ParsedImport, title_from_url};
use crate::template::EntryTemplate;
use crate::vault::{EntryDraft, normalize_totp_uri};

fn header_index(headers: &csv::StringRecord) -> HashMap<String, usize> {
    headers
        .iter()
        .enumerate()
        .map(|(i, h)| (h.trim().to_string(), i))
        .collect()
}

fn col<'a>(record: &'a csv::StringRecord, idx: &HashMap<String, usize>, name: &str) -> &'a str {
    idx.get(name)
        .and_then(|&i| record.get(i))
        .unwrap_or_default()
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

    if idx.contains_key("name")
        && idx.contains_key("url")
        && idx.contains_key("username")
        && idx.contains_key("password")
    {
        return parse_chrome_csv(&mut rdr, &idx);
    }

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

    Err(ImportError::UnsupportedFormat.into())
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

        let totp_uri = if !otp_raw.is_empty() {
            normalize_totp_uri(otp_raw, &title, username)
        } else {
            String::new()
        };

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
