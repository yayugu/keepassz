mod bitwarden;
mod browser_csv;
mod onepassword;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::io::Cursor;
use std::path::Path;

use secrecy::ExposeSecret;
use thiserror::Error;
use url::Url;

use crate::error::Result;
use crate::passkey::{PasskeyTarget, StoredPasskey};
use crate::vault::{EntryDraft, SidebarFilter, SortField, Vault};

pub const IMPORT_GUIDE_URL: &str = "https://keepassz.yayugu.net/docs/import";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ImportError {
    #[error("The selected file is empty.")]
    EmptyFile,

    #[error("This is already a KeePass vault (.kdbx). Open it directly instead of importing.")]
    KeePassDatabase,

    #[error(
        "Encrypted Bitwarden exports cannot be imported. Export as an unencrypted .json or .zip file instead."
    )]
    EncryptedBitwarden,

    #[error(
        "Bitwarden CSV exports leave out cards, identities, and passkeys. Export as .zip or unencrypted .json instead."
    )]
    BitwardenCsv,

    #[error("1Password CSV exports leave out many item details. Export in .1pux format instead.")]
    OnePasswordCsv,

    #[error(
        "Unsupported file format. Supported formats: 1Password (.1pux), Bitwarden (.zip or .json), browsers, or any password CSV (.csv)."
    )]
    UnsupportedFormat,

    #[error(
        "This export file couldn't be read. Try exporting it again from your password manager."
    )]
    CorruptedFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportSource {
    OnePassword,
    Bitwarden,
    Chrome,
    Firefox,
    ApplePasswords,
    Csv,
}

impl ImportSource {
    pub fn label(self) -> &'static str {
        match self {
            ImportSource::OnePassword => "1Password",
            ImportSource::Bitwarden => "Bitwarden",
            ImportSource::Chrome => "Chrome, Edge & Chromium Browsers",
            ImportSource::Firefox => "Firefox",
            ImportSource::ApplePasswords => "Apple Passwords",
            ImportSource::Csv => "CSV",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub source: ImportSource,
    pub imported: usize,
    pub duplicates: usize,
}

pub(crate) struct ParsedEntry {
    pub draft: EntryDraft,
    pub passkey: Option<StoredPasskey>,
    pub archived: bool,
}

pub(crate) struct ParsedImport {
    pub source: ImportSource,
    pub entries: Vec<ParsedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct DedupKey {
    title: String,
    username: String,
    password: String,
    url: String,
    notes: String,
    primary_secret: String,
}

impl DedupKey {
    fn from_draft(d: &EntryDraft) -> Self {
        let primary_secret = d
            .custom_fields
            .iter()
            .find(|f| f.protected && !f.value.trim().is_empty())
            .map(|f| f.value.trim().to_string())
            .unwrap_or_default();
        Self {
            title: d.title.trim().to_ascii_lowercase(),
            username: d.username.trim().to_string(),
            password: d.password.clone(),
            url: normalize_url_for_dedup(&d.url),
            notes: d.notes.trim().to_string(),
            primary_secret,
        }
    }

    fn from_existing(vault: &Vault, id: uuid::Uuid) -> Option<Self> {
        let d = vault.get_entry(id).ok()?;
        let primary_secret = d
            .custom_fields
            .iter()
            .find(|f| f.protected && !f.value.trim().is_empty())
            .map(|f| f.value.trim().to_string())
            .unwrap_or_default();
        Some(Self {
            title: d.title.trim().to_ascii_lowercase(),
            username: d.username.trim().to_string(),
            password: d.password.expose_secret().to_string(),
            url: normalize_url_for_dedup(&d.url),
            notes: d.notes.trim().to_string(),
            primary_secret,
        })
    }
}

fn normalize_url_for_dedup(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_ascii_lowercase()
}

pub(crate) fn title_from_url(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(parsed) = Url::parse(trimmed) {
        if let Some(host) = parsed.host_str() {
            return host.strip_prefix("www.").unwrap_or(host).to_string();
        }
    }
    if let Some(rest) = trimmed.strip_prefix("android://") {
        if let Some((_, pkg)) = rest.split_once('@') {
            return pkg.trim_end_matches('/').to_string();
        }
    }
    trimmed.to_string()
}

pub(crate) fn push_unique_tag(tags: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    if !tags.iter().any(|t| t.eq_ignore_ascii_case(trimmed)) {
        tags.push(trimmed.to_string());
    }
}

pub(crate) fn push_folder_tags(tags: &mut Vec<String>, folder: &str) {
    for part in folder.split(['/', '\\']) {
        push_unique_tag(tags, part);
    }
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

const KDBX_MAGIC: &[u8] = &[0x03, 0xD9, 0xA2, 0x9A];

fn detect_and_parse(bytes: &[u8]) -> Result<ParsedImport> {
    if bytes.is_empty() {
        return Err(ImportError::EmptyFile.into());
    }

    if bytes.starts_with(KDBX_MAGIC) {
        return Err(ImportError::KeePassDatabase.into());
    }

    if bytes.starts_with(b"PK\x03\x04") {
        let mut archive =
            zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| ImportError::CorruptedFile)?;
        let has_1pux = archive.by_name("export.data").is_ok();
        if has_1pux {
            drop(archive);
            return onepassword::parse_1pux(bytes);
        }
        let has_bw = archive.by_name("data.json").is_ok();
        if has_bw {
            drop(archive);
            return bitwarden::parse_bitwarden_zip(bytes);
        }
        return Err(ImportError::UnsupportedFormat.into());
    }

    let clean = strip_utf8_bom(bytes);
    if std::str::from_utf8(clean).is_err() || clean.contains(&0) {
        return Err(ImportError::UnsupportedFormat.into());
    }

    let trimmed_start = clean
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .map(|i| &clean[i..])
        .unwrap_or(&[]);

    if trimmed_start.is_empty() {
        return Err(ImportError::EmptyFile.into());
    }

    if trimmed_start.starts_with(b"{") {
        return bitwarden::parse_bitwarden_json(trimmed_start, None);
    }

    browser_csv::parse_csv(clean)
}

impl Vault {
    pub fn import_file(&mut self, path: impl AsRef<Path>) -> Result<ImportReport> {
        let bytes = std::fs::read(path.as_ref())?;
        self.import_bytes(&bytes)
    }

    pub fn import_bytes(&mut self, bytes: &[u8]) -> Result<ImportReport> {
        let parsed = detect_and_parse(bytes)?;

        let mut existing: HashSet<DedupKey> = HashSet::new();
        for filter in [SidebarFilter::All, SidebarFilter::Archive] {
            for summary in self.list_entries(&filter, "", SortField::Title) {
                if let Some(key) = DedupKey::from_existing(self, summary.id) {
                    existing.insert(key);
                }
            }
        }

        let mut imported = 0usize;
        let mut duplicates = 0usize;

        for item in parsed.entries {
            let key = DedupKey::from_draft(&item.draft);
            if existing.contains(&key) {
                duplicates += 1;
                continue;
            }
            existing.insert(key);

            let title = item.draft.title.clone();
            let url = item.draft.url.clone();
            let id = self.add_entry(item.draft)?;
            if let Some(pk) = item.passkey {
                let _ = self.store_passkey(&PasskeyTarget::Existing(id), &pk, &title, &url, None);
            }
            if item.archived {
                self.archive_entry(id)?;
            }
            imported += 1;
        }

        Ok(ImportReport {
            source: parsed.source,
            imported,
            duplicates,
        })
    }
}
