use std::io::{Cursor, Write};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::ExposeSecret;
use zip::write::SimpleFileOptions;

use crate::import::ImportSource;
use crate::passkey::{
    AssertionRequest, RegistrationRequest, UserVerification, create_credential, get_assertion,
};
use crate::template::EntryTemplate;
use crate::vault::{SidebarFilter, SortField, Vault};

fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut buf);
        for (name, data) in files {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(data).unwrap();
        }
        w.finish().unwrap();
    }
    buf.into_inner()
}

#[test]
fn import_1password_1pux_full_features_and_dedup() {
    let export_data = r#"{
      "accounts": [{
        "vaults": [{
          "attrs": {"name": "Personal"},
          "items": [
            {
              "favIndex": 1,
              "state": "active",
              "categoryUuid": "001",
              "overview": {
                "title": "GitHub",
                "url": "https://github.com/login",
                "urls": [
                  {"url": "https://github.com/login"},
                  {"url": "https://gist.github.com"}
                ],
                "tags": ["Dev", "Work"]
              },
              "details": {
                "notesPlain": "Main account",
                "loginFields": [
                  {"designation": "username", "fieldType": "E", "name": "email", "value": "alice@acme.dev"},
                  {"designation": "password", "fieldType": "P", "name": "password", "value": "Gh!1Pux#99"}
                ],
                "sections": [{
                  "title": "",
                  "fields": [
                    {"id": "totp_1", "title": "one-time password", "value": {"totp": "otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXP&issuer=GitHub"}},
                    {"id": "att_1", "title": "recovery", "value": {"file": {"fileName": "recovery.txt", "documentId": "doc123"}}}
                  ]
                }]
              }
            },
            {
              "favIndex": 0,
              "state": "active",
              "categoryUuid": "002",
              "overview": {"title": "Visa Gold", "url": "", "tags": []},
              "details": {
                "sections": [{
                  "title": "",
                  "fields": [
                    {"id": "cardholder", "title": "cardholder name", "value": {"string": "Alice Rivera"}},
                    {"id": "ccnum", "title": "number", "value": {"creditCardNumber": "4532111122223333"}},
                    {"id": "cvv", "title": "verification number", "value": {"concealed": "195"}},
                    {"id": "expiry", "title": "expiry date", "value": {"monthYear": 202908}},
                    {"id": "validFrom", "title": "valid from", "value": {"monthYear": null}}
                  ]
                }]
              }
            },
            {
              "favIndex": 0,
              "state": "archived",
              "categoryUuid": "001",
              "overview": {"title": "Old Service", "url": "https://old.example.com"},
              "details": {
                "loginFields": [
                  {"designation": "username", "fieldType": "T", "value": "olduser"},
                  {"designation": "password", "fieldType": "P", "value": "oldpass"}
                ]
              }
            },
            {
              "favIndex": 0,
              "state": "trashed",
              "categoryUuid": "001",
              "overview": {"title": "Deleted Item"}
            }
          ]
        }]
      }]
    }"#;

    let bytes = build_zip(&[
        ("export.attributes", br#"{"version":3}"#),
        ("export.data", export_data.as_bytes()),
        ("files/doc123__recovery.txt", b"CODE-1111\nCODE-2222\n"),
    ]);

    let mut vault = Vault::new("Test");
    let report = vault.import_bytes(&bytes).unwrap();
    assert_eq!(report.source, ImportSource::OnePassword);
    assert_eq!(report.imported, 3);
    assert_eq!(report.duplicates, 0);

    let active = vault.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(active.len(), 2);

    let gh = vault.get_entry(active[0].id).unwrap();
    assert_eq!(gh.title, "GitHub");
    assert_eq!(gh.username, "alice@acme.dev");
    assert_eq!(gh.password.expose_secret(), "Gh!1Pux#99");
    assert_eq!(gh.url, "https://github.com/login");
    assert_eq!(gh.additional_urls, vec!["https://gist.github.com"]);
    assert!(gh.totp.is_some());
    assert!(gh.favorite);
    assert_eq!(gh.attachments.len(), 1);
    assert_eq!(gh.attachments[0].name, "recovery.txt");

    let card = vault.get_entry(active[1].id).unwrap();
    assert_eq!(card.explicit_template, Some(EntryTemplate::CreditCard));
    assert!(
        card.custom_fields
            .iter()
            .any(|f| f.name == "Cardholder Name" && f.value == "Alice Rivera")
    );
    assert!(
        card.custom_fields
            .iter()
            .any(|f| f.name == "Card Number" && f.protected && f.value == "4532111122223333")
    );
    assert!(
        card.custom_fields
            .iter()
            .any(|f| f.name == "CVV" && f.protected && f.value == "195")
    );
    assert!(
        card.custom_fields
            .iter()
            .any(|f| f.name == "Expiration" && f.value == "08/29")
    );
    assert!(!card.custom_fields.iter().any(|f| f.name == "valid from"));

    let archived = vault.list_entries(&SidebarFilter::Archive, "", SortField::Title);
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].title, "Old Service");

    let report2 = vault.import_bytes(&bytes).unwrap();
    assert_eq!(report2.imported, 0);
    assert_eq!(report2.duplicates, 3);
}

#[test]
fn import_bitwarden_zip_with_passkey_attachments_and_archive() {
    let (generated_pk, _) = create_credential(&RegistrationRequest {
        rp_id: "github.com".into(),
        rp_name: "GitHub".into(),
        origin: "https://github.com".into(),
        challenge: "Y3JlYXRlLWNoYWxsZW5nZQ".into(),
        user_id: "YWxpY2UtZ2g".into(),
        user_name: "alice-gh".into(),
        user_display_name: "Alice".into(),
        algorithm: -7,
        exclude_credentials: vec![],
        user_verification: UserVerification::Preferred,
        verified: true,
        cred_props: false,
    })
    .unwrap();

    let pem_body: String = generated_pk
        .private_key_pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(pem_body)
        .unwrap();
    let key_value_b64url = URL_SAFE_NO_PAD.encode(&der);

    let data_json = serde_json::json!({
        "encrypted": false,
        "folders": [
            {"id": "f1", "name": "Work/Cloud"}
        ],
        "items": [
            {
                "id": "item-1",
                "folderId": "f1",
                "type": 1,
                "name": "GitHub",
                "notes": "Main dev",
                "favorite": true,
                "fields": [
                    {"name": "PIN", "value": "9988", "type": 1},
                    {"name": "Linked", "type": 3}
                ],
                "attachments": [
                    {"id": "att-1", "fileName": "backup.txt"}
                ],
                "login": {
                    "uris": [
                        {"uri": "https://github.com/login"},
                        {"uri": "https://gist.github.com"}
                    ],
                    "username": "alice@acme.dev",
                    "password": "Gh!Bw#1234",
                    "totp": "JBSWY3DPEHPK3PXP",
                    "fido2Credentials": [{
                        "credentialId": generated_pk.credential_id,
                        "keyValue": key_value_b64url,
                        "rpId": "github.com",
                        "userHandle": generated_pk.user_handle,
                        "userName": "alice-gh"
                    }]
                }
            },
            {
                "id": "item-2",
                "type": 3,
                "name": "Visa",
                "card": {
                    "cardholderName": "Alice",
                    "brand": "Visa",
                    "number": "4532015112830366",
                    "expMonth": "8",
                    "expYear": "2029",
                    "code": "482"
                }
            },
            {
                "id": "item-3",
                "type": 2,
                "name": "Archived Note",
                "notes": "Old note",
                "archivedDate": "2026-01-01T00:00:00Z"
            },
            {
                "id": "item-4",
                "type": 1,
                "name": "Deleted",
                "deletedDate": "2026-02-01T00:00:00Z"
            }
        ]
    });

    let zip_bytes = build_zip(&[
        ("data.json", data_json.to_string().as_bytes()),
        ("attachments/item-1/backup.txt", b"secret-backup"),
    ]);

    let mut vault = Vault::new("Test");
    let report = vault.import_bytes(&zip_bytes).unwrap();
    assert_eq!(report.source, ImportSource::Bitwarden);
    assert_eq!(report.imported, 3);
    assert_eq!(report.duplicates, 0);

    let active = vault.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(active.len(), 2);

    let gh = vault.get_entry(active[0].id).unwrap();
    assert_eq!(gh.title, "GitHub");
    assert_eq!(gh.additional_urls, vec!["https://gist.github.com"]);
    assert!(gh.totp.is_some());
    assert!(gh.favorite);
    assert!(gh.tags.contains(&"Work".to_string()));
    assert!(gh.tags.contains(&"Cloud".to_string()));
    assert_eq!(gh.attachments.len(), 1);
    assert_eq!(gh.attachments[0].name, "backup.txt");
    assert!(
        gh.custom_fields
            .iter()
            .any(|f| f.name == "PIN" && f.protected)
    );
    assert!(!gh.custom_fields.iter().any(|f| f.name == "Linked"));

    let pk = vault.entry_passkey(active[0].id).expect("passkey imported");
    let assertion = get_assertion(
        &AssertionRequest {
            rp_id: "github.com".into(),
            origin: "https://github.com".into(),
            challenge: "dGVzdC1jaGFsbGVuZ2U".into(),
            allow_credentials: vec![pk.credential_id.clone()],
            user_verification: UserVerification::Preferred,
            verified: true,
        },
        &pk,
    );
    assert!(
        assertion.is_ok(),
        "migrated Bitwarden passkey must sign WebAuthn assertion"
    );

    let visa = vault.get_entry(active[1].id).unwrap();
    assert_eq!(visa.explicit_template, Some(EntryTemplate::CreditCard));
    assert!(
        visa.custom_fields
            .iter()
            .any(|f| f.name == "Expiration" && f.value == "08/29")
    );

    let archived = vault.list_entries(&SidebarFilter::Archive, "", SortField::Title);
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].title, "Archived Note");
}

#[test]
fn import_error_classification_is_clean_and_never_leaks_csv_on_binary() {
    let mut vault = Vault::new("Test");

    assert!(matches!(
        vault.import_bytes(b""),
        Err(crate::VaultError::Import(crate::ImportError::EmptyFile))
    ));
    assert!(matches!(
        vault.import_bytes(b"   \r\n  "),
        Err(crate::VaultError::Import(crate::ImportError::EmptyFile))
    ));

    let png_bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\xff\xfe";
    let err = vault.import_bytes(png_bytes).unwrap_err();
    assert!(matches!(
        err,
        crate::VaultError::Import(crate::ImportError::UnsupportedFormat)
    ));
    assert!(!err.to_string().contains("CSV error"));

    let kdbx_bytes = &[0x03, 0xD9, 0xA2, 0x9A, 0x67, 0xFB, 0x4B, 0xB5, 0x00];
    assert!(matches!(
        vault.import_bytes(kdbx_bytes),
        Err(crate::VaultError::Import(
            crate::ImportError::KeePassDatabase
        ))
    ));

    let random_zip = build_zip(&[("readme.txt", b"hello")]);
    assert!(matches!(
        vault.import_bytes(&random_zip),
        Err(crate::VaultError::Import(
            crate::ImportError::UnsupportedFormat
        ))
    ));

    assert!(matches!(
        vault.import_bytes(br#"{"name":"package","version":"1.0.0"}"#),
        Err(crate::VaultError::Import(
            crate::ImportError::UnsupportedFormat
        ))
    ));

    assert!(matches!(
        vault.import_bytes(br#"{"encrypted":true,"encKeyValidation_DO_NOT_EDIT":"abc"}"#),
        Err(crate::VaultError::Import(
            crate::ImportError::EncryptedBitwarden
        ))
    ));

    let bw_csv = b"folder,favorite,type,name,notes,fields,reprompt,archivedDate,login_uri,login_username,login_password,login_totp\r\n,,login,GitHub,,,,,https://github.com,u,p,\r\n";
    assert!(matches!(
        vault.import_bytes(bw_csv),
        Err(crate::VaultError::Import(crate::ImportError::BitwardenCsv))
    ));

    let op_csv =
        b"Title,Website,Username,Password,OTPAuth,Notes\r\nGitHub,https://github.com,u,p,,\r\n";
    assert!(matches!(
        vault.import_bytes(op_csv),
        Err(crate::VaultError::Import(
            crate::ImportError::OnePasswordCsv
        ))
    ));
}

#[test]
fn import_chrome_apple_and_firefox_csvs() {
    let chrome = b"name,url,username,password,note\n\
github.com,https://github.com/,alice@acme.dev,Gh!1,\"Line 1\nLine 2\"\n\
,https://example.org/,,OnlyPass,\n";

    let mut v1 = Vault::new("Chrome");
    let r1 = v1.import_bytes(chrome).unwrap();
    assert_eq!(r1.source, ImportSource::Chrome);
    assert_eq!(r1.imported, 2);
    let e1 = v1.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(e1[0].title, "example.org");
    assert_eq!(e1[1].title, "github.com");

    let apple = b"\xef\xbb\xbfTitle,URL,Username,Password,Notes,OTPAuth\r\n\
GitHub,https://github.com,alice,Ap!1,My note,otpauth://totp/GitHub:alice?secret=JBSWY3DPEHPK3PXP&issuer=GitHub\r\n";
    let mut v2 = Vault::new("Apple");
    let r2 = v2.import_bytes(apple).unwrap();
    assert_eq!(r2.source, ImportSource::ApplePasswords);
    assert_eq!(r2.imported, 1);
    let e2 = v2.list_entries(&SidebarFilter::All, "", SortField::Title);
    let d2 = v2.get_entry(e2[0].id).unwrap();
    assert!(d2.totp.is_some());
    assert_eq!(d2.notes, "My note");

    let firefox = b"\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\r\n\
\"chrome://FirefoxAccounts\",\"default\",\"tok\",,\"chrome://FirefoxAccounts\",\"{1}\",\"1\",\"1\",\"1\"\r\n\
\"https://www.github.com\",\"alice\",\"Ff!1\",,\"https://www.github.com\",\"{2}\",\"1\",\"1\",\"1\"\r\n";
    let mut v3 = Vault::new("Firefox");
    let r3 = v3.import_bytes(firefox).unwrap();
    assert_eq!(r3.source, ImportSource::Firefox);
    assert_eq!(r3.imported, 1);
    assert_eq!(r3.duplicates, 0);
    let e3 = v3.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(e3[0].title, "github.com");
}
