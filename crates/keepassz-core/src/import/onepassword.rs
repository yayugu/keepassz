use std::collections::HashMap;
use std::io::{Cursor, Read};

use serde::Deserialize;
use serde_json::Value;

use crate::error::Result;
use crate::import::{
    ImportError, ImportSource, ParsedEntry, ParsedImport, push_unique_tag, title_from_url,
};
use crate::template::EntryTemplate;
use crate::vault::{CustomField, DraftAttachment, EntryDraft, normalize_totp_uri};

#[derive(Deserialize)]
struct ExportData {
    #[serde(default)]
    accounts: Vec<Account>,
}

#[derive(Deserialize)]
struct Account {
    #[serde(default)]
    vaults: Vec<OnePasswordVault>,
}

#[derive(Deserialize)]
struct OnePasswordVault {
    #[serde(default)]
    attrs: VaultAttrs,
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Default, Deserialize)]
struct VaultAttrs {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    #[serde(default)]
    fav_index: u64,
    #[serde(default)]
    state: String,
    #[serde(default)]
    category_uuid: String,
    #[serde(default)]
    details: ItemDetails,
    #[serde(default)]
    overview: ItemOverview,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemOverview {
    #[serde(default)]
    title: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    urls: Vec<OverviewUrl>,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct OverviewUrl {
    #[serde(default)]
    url: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ItemDetails {
    #[serde(default)]
    login_fields: Vec<LoginField>,
    #[serde(default)]
    notes_plain: String,
    #[serde(default)]
    sections: Vec<Section>,
    #[serde(default)]
    password: String,
    #[serde(default)]
    document_attributes: Option<DocumentAttributes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DocumentAttributes {
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    document_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginField {
    #[serde(default)]
    value: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    field_type: String,
    #[serde(default)]
    designation: String,
}

#[derive(Deserialize)]
struct Section {
    #[serde(default)]
    fields: Vec<SectionField>,
}

#[derive(Deserialize)]
struct SectionField {
    #[serde(default)]
    title: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    value: Value,
}

fn map_category(category_uuid: &str) -> Option<EntryTemplate> {
    match category_uuid {
        "001" => Some(EntryTemplate::Login),
        "002" => Some(EntryTemplate::CreditCard),
        "003" => Some(EntryTemplate::Note),
        "004" | "103" | "106" | "108" => Some(EntryTemplate::Identity),
        "005" => Some(EntryTemplate::Password),
        "100" => Some(EntryTemplate::License),
        "101" => Some(EntryTemplate::BankAccount),
        "109" => Some(EntryTemplate::Wifi),
        _ => None,
    }
}

fn format_month_year(raw: i64) -> Option<String> {
    if raw <= 0 {
        return None;
    }
    let year = raw / 100;
    let month = raw % 100;
    if !(1..=12).contains(&month) {
        return None;
    }
    Some(format!("{month:02}/{:02}", year % 100))
}

fn format_unix_date(ts: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(ts, 0).map(|dt| dt.format("%Y-%m-%d").to_string())
}

fn format_address(obj: &serde_json::Map<String, Value>) -> String {
    let mut parts = Vec::new();
    for key in ["street", "city", "state", "zip", "country"] {
        if let Some(s) = obj.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed);
            }
        }
    }
    parts.join(", ")
}

fn canonical_field_name<'a>(
    template: Option<EntryTemplate>,
    id: &str,
    title: &'a str,
    kind: &str,
) -> Option<&'a str> {
    let norm_id = id.trim().to_ascii_lowercase();
    let mapped = match (template, norm_id.as_str()) {
        (Some(EntryTemplate::CreditCard), "cardholder") => Some("Cardholder Name"),
        (Some(EntryTemplate::CreditCard), "ccnum") => Some("Card Number"),
        (Some(EntryTemplate::CreditCard), "cvv") => Some("CVV"),
        (Some(EntryTemplate::CreditCard), "expiry") => Some("Expiration"),
        (Some(EntryTemplate::CreditCard), "pin") => Some("PIN"),
        (Some(EntryTemplate::Wifi), "network_name") => Some("Network Name"),
        (Some(EntryTemplate::Wifi), "wireless_security") => Some("Security Type"),
        (Some(EntryTemplate::BankAccount), "bankname") => Some("Bank Name"),
        (Some(EntryTemplate::BankAccount), "branchinfo") => Some("Branch Name"),
        (Some(EntryTemplate::BankAccount), "accounttype") => Some("Account Type"),
        (Some(EntryTemplate::BankAccount), "accountno") => Some("Account Number"),
        (Some(EntryTemplate::BankAccount), "owner") => Some("Account Holder"),
        (Some(EntryTemplate::BankAccount), "telephonepin") => Some("PIN"),
        (Some(EntryTemplate::License), "reg_code") => Some("License Key"),
        (Some(EntryTemplate::License), "reg_name") => Some("Licensed To"),
        (Some(EntryTemplate::License), "reg_email") => Some("Registered Email"),
        (Some(EntryTemplate::License), "app_version") => Some("Version"),
        (Some(EntryTemplate::Identity), "number") => Some("ID Number"),
        (Some(EntryTemplate::Identity), "issue_date") => Some("Issued Date"),
        (Some(EntryTemplate::Identity), "expiry_date") => Some("Expiry Date"),
        _ => None,
    };
    if mapped.is_some() {
        return mapped;
    }
    let t = title.trim();
    if !t.is_empty() {
        return Some(t);
    }
    match kind {
        "url" => Some("Website"),
        "email" => Some("Email"),
        "phone" => Some("Phone"),
        "address" => Some("Address"),
        _ => Some("Field"),
    }
}

fn read_zip_files(archive: &mut zip::ZipArchive<Cursor<&[u8]>>) -> HashMap<String, Vec<u8>> {
    let mut files = HashMap::new();
    for i in 0..archive.len() {
        let Ok(mut f) = archive.by_index(i) else {
            continue;
        };
        if f.is_dir() {
            continue;
        }
        let Ok(name) = f.name().map(std::borrow::Cow::into_owned) else {
            continue;
        };
        if let Some(rest) = name.strip_prefix("files/") {
            let mut buf = Vec::new();
            if f.read_to_end(&mut buf).is_ok() {
                files.insert(rest.to_string(), buf);
            }
        }
    }
    files
}

fn find_attachment<'a>(
    files: &'a HashMap<String, Vec<u8>>,
    doc_id: &str,
    file_name: &str,
) -> Option<&'a [u8]> {
    let prefix_key = format!("{doc_id}__{file_name}");
    if let Some(data) = files.get(&prefix_key) {
        return Some(data.as_slice());
    }
    if let Some(data) = files.get(file_name) {
        return Some(data.as_slice());
    }
    files
        .iter()
        .find(|(k, _)| !doc_id.is_empty() && k.starts_with(doc_id))
        .map(|(_, v)| v.as_slice())
}

pub(crate) fn parse_1pux(bytes: &[u8]) -> Result<ParsedImport> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| ImportError::CorruptedFile)?;

    let mut data_str = String::new();
    archive
        .by_name("export.data")
        .map_err(|_| ImportError::UnsupportedFormat)?
        .read_to_string(&mut data_str)
        .map_err(|_| ImportError::CorruptedFile)?;

    let files = read_zip_files(&mut archive);

    let export: ExportData =
        serde_json::from_str(&data_str).map_err(|_| ImportError::CorruptedFile)?;

    let total_vaults: usize = export.accounts.iter().map(|a| a.vaults.len()).sum();
    let mut entries = Vec::new();

    for account in export.accounts {
        for vault in account.vaults {
            let vault_tag = if total_vaults > 1 {
                Some(vault.attrs.name.trim().to_string()).filter(|s| !s.is_empty())
            } else {
                None
            };

            for item in vault.items {
                if item.state.eq_ignore_ascii_case("trashed")
                    || item.state.eq_ignore_ascii_case("deleted")
                {
                    continue;
                }
                let archived = item.state.eq_ignore_ascii_case("archived");
                let template = map_category(&item.category_uuid);

                let mut urls = Vec::new();
                if !item.overview.url.trim().is_empty() {
                    urls.push(item.overview.url.trim().to_string());
                }
                for u in &item.overview.urls {
                    let trimmed = u.url.trim();
                    if !trimmed.is_empty() && !urls.iter().any(|x| x == trimmed) {
                        urls.push(trimmed.to_string());
                    }
                }

                let mut username = String::new();
                let mut password = item.details.password.clone();
                let mut custom_fields: Vec<CustomField> = Vec::new();
                let mut totp_uri = String::new();
                let mut attachments: Vec<DraftAttachment> = Vec::new();

                for lf in &item.details.login_fields {
                    let val = lf.value.as_str();
                    if val.is_empty() {
                        continue;
                    }
                    match lf.designation.as_str() {
                        "username" if username.is_empty() => username = val.to_string(),
                        "password" if password.is_empty() => password = val.to_string(),
                        _ => {
                            let label = if !lf.name.trim().is_empty() {
                                lf.name.trim()
                            } else if !lf.designation.trim().is_empty() {
                                lf.designation.trim()
                            } else {
                                "Field"
                            };
                            custom_fields.push(CustomField {
                                name: label.to_string(),
                                value: val.to_string(),
                                protected: lf.field_type == "P",
                            });
                        }
                    }
                }

                let mut id_first = String::new();
                let mut id_last = String::new();

                for section in &item.details.sections {
                    for field in &section.fields {
                        let Some(obj) = field.value.as_object() else {
                            continue;
                        };
                        let Some((kind, raw_val)) = obj.iter().next() else {
                            continue;
                        };
                        if raw_val.is_null() {
                            continue;
                        }

                        if kind == "file" {
                            if let Some(fobj) = raw_val.as_object() {
                                let file_name = fobj
                                    .get("fileName")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                let doc_id = fobj
                                    .get("documentId")
                                    .and_then(Value::as_str)
                                    .unwrap_or_default();
                                if !file_name.is_empty()
                                    && let Some(data) = find_attachment(&files, doc_id, file_name)
                                {
                                    attachments.push(DraftAttachment::New {
                                        name: file_name.to_string(),
                                        data: data.to_vec(),
                                        protected: true,
                                    });
                                }
                            }
                            continue;
                        }

                        if kind == "totp" {
                            if let Some(s) = raw_val.as_str() {
                                let trimmed = s.trim();
                                if !trimmed.is_empty() && totp_uri.is_empty() {
                                    totp_uri = normalize_totp_uri(
                                        trimmed,
                                        &item.overview.title,
                                        &username,
                                    );
                                }
                            }
                            continue;
                        }

                        if kind == "url" {
                            if let Some(s) = raw_val.as_str() {
                                let trimmed = s.trim();
                                if !trimmed.is_empty() {
                                    if matches!(
                                        template,
                                        Some(EntryTemplate::Login | EntryTemplate::License)
                                    ) {
                                        if !urls.iter().any(|x| x == trimmed) {
                                            urls.push(trimmed.to_string());
                                        }
                                        continue;
                                    }
                                }
                            }
                        }

                        let (val_str, protected) = match kind.as_str() {
                            "string" | "email" | "phone" | "url" | "creditCardType" | "menu"
                            | "reference" | "gender" | "sshKey" => {
                                let s = raw_val.as_str().unwrap_or_default().trim().to_string();
                                (s, false)
                            }
                            "concealed" | "creditCardNumber" => {
                                let s = raw_val.as_str().unwrap_or_default().trim().to_string();
                                (s, true)
                            }
                            "monthYear" => (
                                raw_val
                                    .as_i64()
                                    .and_then(format_month_year)
                                    .unwrap_or_default(),
                                false,
                            ),
                            "date" => (
                                raw_val
                                    .as_i64()
                                    .and_then(format_unix_date)
                                    .unwrap_or_default(),
                                false,
                            ),
                            "address" => (
                                raw_val.as_object().map(format_address).unwrap_or_default(),
                                false,
                            ),
                            _ => {
                                let s = raw_val
                                    .as_str()
                                    .map(|x| x.trim().to_string())
                                    .unwrap_or_default();
                                (s, false)
                            }
                        };

                        if val_str.is_empty() {
                            continue;
                        }

                        let norm_id = field.id.trim().to_ascii_lowercase();
                        if template == Some(EntryTemplate::Wifi)
                            && norm_id == "wireless_password"
                            && password.is_empty()
                        {
                            password = val_str;
                            continue;
                        }
                        if template == Some(EntryTemplate::Identity) {
                            if norm_id == "firstname" {
                                id_first = val_str;
                                continue;
                            } else if norm_id == "lastname" {
                                id_last = val_str;
                                continue;
                            }
                        }

                        if let Some(name) =
                            canonical_field_name(template, &field.id, &field.title, kind)
                        {
                            custom_fields.push(CustomField {
                                name: name.to_string(),
                                value: val_str,
                                protected,
                            });
                        }
                    }
                }

                if template == Some(EntryTemplate::Identity)
                    && (!id_first.is_empty() || !id_last.is_empty())
                    && !custom_fields
                        .iter()
                        .any(|f| f.name.eq_ignore_ascii_case("Full Name"))
                {
                    let full_name = [id_first.as_str(), id_last.as_str()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    custom_fields.insert(
                        0,
                        CustomField {
                            name: "Full Name".into(),
                            value: full_name,
                            protected: false,
                        },
                    );
                }

                if let Some(doc) = &item.details.document_attributes
                    && !doc.file_name.is_empty()
                    && let Some(data) = find_attachment(&files, &doc.document_id, &doc.file_name)
                {
                    attachments.push(DraftAttachment::New {
                        name: doc.file_name.clone(),
                        data: data.to_vec(),
                        protected: true,
                    });
                }

                let primary_url = urls.first().cloned().unwrap_or_default();
                let additional_urls = if urls.len() > 1 {
                    urls[1..].to_vec()
                } else {
                    Vec::new()
                };

                let title = if !item.overview.title.trim().is_empty() {
                    item.overview.title.trim().to_string()
                } else {
                    let derived = title_from_url(&primary_url);
                    if derived.is_empty() {
                        "Untitled".into()
                    } else {
                        derived
                    }
                };

                let mut tags = Vec::new();
                for t in &item.overview.tags {
                    push_unique_tag(&mut tags, t);
                }
                if let Some(ref vt) = vault_tag {
                    push_unique_tag(&mut tags, vt);
                }

                entries.push(ParsedEntry {
                    draft: EntryDraft {
                        title,
                        username,
                        password,
                        url: primary_url,
                        additional_urls,
                        totp_uri,
                        notes: item.details.notes_plain,
                        custom_fields,
                        attachments: (!attachments.is_empty()).then_some(attachments),
                        tags,
                        favorite: item.fav_index > 0,
                        group_id: None,
                        template,
                        ..Default::default()
                    },
                    passkey: None,
                    archived,
                });
            }
        }
    }

    Ok(ParsedImport {
        source: ImportSource::OnePassword,
        entries,
    })
}
