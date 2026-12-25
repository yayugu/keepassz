use std::collections::HashMap;
use std::io::{Cursor, Read};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
use serde::Deserialize;

use crate::error::Result;
use crate::import::{
    ImportError, ImportSource, ParsedEntry, ParsedImport, push_folder_tags, title_from_url,
};
use crate::passkey::StoredPasskey;
use crate::template::EntryTemplate;
use crate::vault::{CustomField, DraftAttachment, EntryDraft, normalize_totp_uri};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BitwardenExport {
    #[serde(default)]
    encrypted: bool,
    #[serde(default)]
    folders: Vec<BwFolder>,
    #[serde(default)]
    items: Option<Vec<BwItem>>,
}

#[derive(Deserialize)]
struct BwFolder {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwItem {
    #[serde(default)]
    id: String,
    #[serde(default)]
    folder_id: Option<String>,
    #[serde(rename = "type")]
    item_type: u8,
    #[serde(default)]
    name: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    favorite: bool,
    #[serde(default)]
    archived_date: Option<String>,
    #[serde(default)]
    deleted_date: Option<String>,
    #[serde(default)]
    fields: Option<Vec<BwField>>,
    #[serde(default)]
    attachments: Option<Vec<BwAttachment>>,
    #[serde(default)]
    login: Option<BwLogin>,
    #[serde(default)]
    card: Option<BwCard>,
    #[serde(default)]
    identity: Option<BwIdentity>,
    #[serde(default)]
    ssh_key: Option<BwSshKey>,
}

#[derive(Deserialize)]
struct BwField {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    value: Option<String>,
    #[serde(rename = "type", default)]
    field_type: u8,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwAttachment {
    #[serde(default)]
    id: String,
    #[serde(default)]
    file_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwLogin {
    #[serde(default)]
    uris: Option<Vec<BwUri>>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    totp: Option<String>,
    #[serde(default)]
    fido2_credentials: Option<Vec<BwFido2>>,
}

#[derive(Deserialize)]
struct BwUri {
    #[serde(default)]
    uri: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwFido2 {
    #[serde(default)]
    credential_id: String,
    #[serde(default)]
    key_value: String,
    #[serde(default)]
    rp_id: String,
    #[serde(default)]
    user_handle: String,
    #[serde(default)]
    user_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwCard {
    #[serde(default)]
    cardholder_name: Option<String>,
    #[serde(default)]
    brand: Option<String>,
    #[serde(default)]
    number: Option<String>,
    #[serde(default)]
    exp_month: Option<String>,
    #[serde(default)]
    exp_year: Option<String>,
    #[serde(default)]
    code: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwIdentity {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    first_name: Option<String>,
    #[serde(default)]
    middle_name: Option<String>,
    #[serde(default)]
    last_name: Option<String>,
    #[serde(default)]
    address1: Option<String>,
    #[serde(default)]
    address2: Option<String>,
    #[serde(default)]
    address3: Option<String>,
    #[serde(default)]
    city: Option<String>,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    postal_code: Option<String>,
    #[serde(default)]
    country: Option<String>,
    #[serde(default)]
    company: Option<String>,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    phone: Option<String>,
    #[serde(default)]
    ssn: Option<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    passport_number: Option<String>,
    #[serde(default)]
    license_number: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BwSshKey {
    #[serde(default)]
    private_key: Option<String>,
    #[serde(default)]
    public_key: Option<String>,
    #[serde(default)]
    key_fingerprint: Option<String>,
}

fn der_b64_to_pem(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("-----BEGIN ") {
        return Some(trimmed.to_string());
    }
    let der = URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .or_else(|_| STANDARD.decode(trimmed))
        .ok()?;
    let b64 = STANDARD.encode(der);
    let mut pem = String::from("-----BEGIN PRIVATE KEY-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk).ok()?);
        pem.push('\n');
    }
    pem.push_str("-----END PRIVATE KEY-----\n");
    Some(pem)
}

fn normalize_b64url(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(u) = uuid::Uuid::parse_str(trimmed) {
        return URL_SAFE_NO_PAD.encode(u.as_bytes());
    }
    if let Ok(bytes) = URL_SAFE_NO_PAD
        .decode(trimmed)
        .or_else(|_| URL_SAFE.decode(trimmed))
        .or_else(|_| STANDARD.decode(trimmed))
    {
        return URL_SAFE_NO_PAD.encode(bytes);
    }
    trimmed.trim_end_matches('=').to_string()
}

fn convert_fido2(f: &BwFido2) -> Option<StoredPasskey> {
    if f.rp_id.trim().is_empty() || f.credential_id.trim().is_empty() {
        return None;
    }
    let private_key_pem = der_b64_to_pem(&f.key_value)?;
    Some(StoredPasskey {
        rp_id: f.rp_id.trim().to_string(),
        username: f.user_name.trim().to_string(),
        credential_id: normalize_b64url(&f.credential_id),
        user_handle: normalize_b64url(&f.user_handle),
        private_key_pem,
        backup_eligible: true,
        backup_state: true,
    })
}

fn push_non_empty(fields: &mut Vec<CustomField>, name: &str, value: Option<&str>, protected: bool) {
    if let Some(v) = value {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            fields.push(CustomField {
                name: name.to_string(),
                value: trimmed.to_string(),
                protected,
            });
        }
    }
}

fn format_card_expiry(month: Option<&str>, year: Option<&str>) -> Option<String> {
    let m = month.map(str::trim).filter(|s| !s.is_empty())?;
    let y = year.map(str::trim).filter(|s| !s.is_empty())?;
    let m_num = m
        .parse::<u32>()
        .ok()
        .map(|n| format!("{n:02}"))
        .unwrap_or_else(|| m.to_string());
    let y_short = if y.len() == 4 { &y[2..] } else { y };
    Some(format!("{m_num}/{y_short}"))
}

pub(crate) fn parse_bitwarden_zip(bytes: &[u8]) -> Result<ParsedImport> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| ImportError::CorruptedFile)?;

    let mut json_bytes = Vec::new();
    archive
        .by_name("data.json")
        .map_err(|_| ImportError::UnsupportedFormat)?
        .read_to_end(&mut json_bytes)
        .map_err(|_| ImportError::CorruptedFile)?;

    let mut attachments: HashMap<String, Vec<u8>> = HashMap::new();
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
        if let Some(rest) = name.strip_prefix("attachments/") {
            let mut buf = Vec::new();
            if f.read_to_end(&mut buf).is_ok() {
                attachments.insert(rest.to_string(), buf);
            }
        }
    }

    parse_bitwarden_json(&json_bytes, Some(&attachments))
}

pub(crate) fn parse_bitwarden_json(
    bytes: &[u8],
    zip_attachments: Option<&HashMap<String, Vec<u8>>>,
) -> Result<ParsedImport> {
    let export: BitwardenExport = match serde_json::from_slice(bytes) {
        Ok(export) => export,
        Err(_) => {
            return Err(if zip_attachments.is_some() {
                ImportError::CorruptedFile
            } else {
                ImportError::UnsupportedFormat
            }
            .into());
        }
    };

    if export.encrypted {
        return Err(ImportError::EncryptedBitwarden.into());
    }

    let Some(items) = export.items else {
        return Err(ImportError::UnsupportedFormat.into());
    };

    let folder_names: HashMap<&str, &str> = export
        .folders
        .iter()
        .map(|f| (f.id.as_str(), f.name.as_str()))
        .collect();

    let mut entries = Vec::new();

    for item in items {
        if item.deleted_date.is_some() {
            continue;
        }
        let archived = item.archived_date.is_some();

        let mut tags = Vec::new();
        if let Some(fid) = item.folder_id.as_deref()
            && let Some(folder_name) = folder_names.get(fid)
        {
            push_folder_tags(&mut tags, folder_name);
        }

        let mut username = String::new();
        let mut password = String::new();
        let mut urls = Vec::new();
        let mut totp_uri = String::new();
        let mut custom_fields = Vec::new();
        let mut passkey = None;
        let template;

        match item.item_type {
            1 => {
                template = Some(EntryTemplate::Login);
                if let Some(login) = item.login {
                    username = login.username.unwrap_or_default();
                    password = login.password.unwrap_or_default();
                    if let Some(uris) = login.uris {
                        for u in uris {
                            if let Some(raw) = u.uri {
                                let trimmed = raw.trim();
                                if !trimmed.is_empty() && !urls.iter().any(|x| x == trimmed) {
                                    urls.push(trimmed.to_string());
                                }
                            }
                        }
                    }
                    if let Some(raw_totp) = login.totp {
                        let trimmed = raw_totp.trim();
                        if !trimmed.is_empty() {
                            totp_uri = normalize_totp_uri(trimmed, &item.name, &username);
                        }
                    }
                    if let Some(creds) = login.fido2_credentials {
                        passkey = creds.iter().find_map(convert_fido2);
                    }
                }
            }
            2 => {
                template = Some(EntryTemplate::Note);
            }
            3 => {
                template = Some(EntryTemplate::CreditCard);
                if let Some(card) = item.card {
                    push_non_empty(
                        &mut custom_fields,
                        "Cardholder Name",
                        card.cardholder_name.as_deref(),
                        false,
                    );
                    push_non_empty(
                        &mut custom_fields,
                        "Card Number",
                        card.number.as_deref(),
                        true,
                    );
                    let exp =
                        format_card_expiry(card.exp_month.as_deref(), card.exp_year.as_deref());
                    push_non_empty(&mut custom_fields, "Expiration", exp.as_deref(), false);
                    push_non_empty(&mut custom_fields, "CVV", card.code.as_deref(), true);
                    push_non_empty(&mut custom_fields, "Brand", card.brand.as_deref(), false);
                }
            }
            4 => {
                template = Some(EntryTemplate::Identity);
                if let Some(id) = item.identity {
                    let full_name = [
                        id.title.as_deref(),
                        id.first_name.as_deref(),
                        id.middle_name.as_deref(),
                        id.last_name.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ");
                    push_non_empty(&mut custom_fields, "Full Name", Some(&full_name), false);

                    let id_number = id
                        .passport_number
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            id.license_number
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                        })
                        .or_else(|| id.ssn.as_deref().filter(|s| !s.trim().is_empty()));
                    push_non_empty(&mut custom_fields, "ID Number", id_number, true);

                    if id
                        .passport_number
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                    {
                        push_non_empty(
                            &mut custom_fields,
                            "License Number",
                            id.license_number.as_deref(),
                            true,
                        );
                    }
                    if id
                        .passport_number
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty())
                        || id
                            .license_number
                            .as_deref()
                            .is_some_and(|s| !s.trim().is_empty())
                    {
                        push_non_empty(&mut custom_fields, "SSN", id.ssn.as_deref(), true);
                    }
                    push_non_empty(&mut custom_fields, "Email", id.email.as_deref(), false);
                    push_non_empty(&mut custom_fields, "Phone", id.phone.as_deref(), false);
                    push_non_empty(
                        &mut custom_fields,
                        "Username",
                        id.username.as_deref(),
                        false,
                    );
                    push_non_empty(&mut custom_fields, "Company", id.company.as_deref(), false);
                    let addr = [
                        id.address1.as_deref(),
                        id.address2.as_deref(),
                        id.address3.as_deref(),
                        id.city.as_deref(),
                        id.state.as_deref(),
                        id.postal_code.as_deref(),
                        id.country.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(", ");
                    push_non_empty(&mut custom_fields, "Address", Some(&addr), false);
                }
            }
            5 => {
                template = Some(EntryTemplate::Password);
                if let Some(ssh) = item.ssh_key {
                    push_non_empty(
                        &mut custom_fields,
                        "Private Key",
                        ssh.private_key.as_deref(),
                        true,
                    );
                    push_non_empty(
                        &mut custom_fields,
                        "Public Key",
                        ssh.public_key.as_deref(),
                        false,
                    );
                    push_non_empty(
                        &mut custom_fields,
                        "Fingerprint",
                        ssh.key_fingerprint.as_deref(),
                        false,
                    );
                }
            }
            _ => {
                template = None;
            }
        }

        if let Some(fields) = item.fields {
            for f in fields {
                if f.field_type == 3 {
                    continue;
                }
                let Some(name) = f.name.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Some(val) = f.value.as_deref().filter(|s| !s.is_empty()) else {
                    continue;
                };
                custom_fields.push(CustomField {
                    name: name.to_string(),
                    value: val.to_string(),
                    protected: f.field_type == 1,
                });
            }
        }

        let mut attachments = Vec::new();
        if let (Some(att_map), Some(att_list)) = (zip_attachments, item.attachments.as_ref()) {
            for att in att_list {
                if att.file_name.is_empty() {
                    continue;
                }
                let by_name = format!("{}/{}", item.id, att.file_name);
                let by_id = format!("{}/{}", item.id, att.id);
                if let Some(data) = att_map.get(&by_name).or_else(|| att_map.get(&by_id)) {
                    attachments.push(DraftAttachment::New {
                        name: att.file_name.clone(),
                        data: data.clone(),
                        protected: true,
                    });
                }
            }
        }

        let primary_url = urls.first().cloned().unwrap_or_default();
        let additional_urls = if urls.len() > 1 {
            urls[1..].to_vec()
        } else {
            Vec::new()
        };

        let title = if !item.name.trim().is_empty() {
            item.name.trim().to_string()
        } else {
            let derived = title_from_url(&primary_url);
            if derived.is_empty() {
                "Untitled".into()
            } else {
                derived
            }
        };

        entries.push(ParsedEntry {
            draft: EntryDraft {
                title,
                username,
                password,
                url: primary_url,
                additional_urls,
                totp_uri,
                notes: item.notes.unwrap_or_default(),
                custom_fields,
                attachments: (!attachments.is_empty()).then_some(attachments),
                tags,
                favorite: item.favorite,
                group_id: None,
                template,
                ..Default::default()
            },
            passkey,
            archived,
        });
    }

    Ok(ParsedImport {
        source: ImportSource::Bitwarden,
        entries,
    })
}
