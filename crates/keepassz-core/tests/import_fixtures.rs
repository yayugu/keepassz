use std::path::PathBuf;

use keepassz_core::passkey::{AssertionRequest, UserVerification, get_assertion};
use keepassz_core::{EntryTemplate, ImportSource, SidebarFilter, SortField, Vault};
use secrecy::ExposeSecret;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/import")
        .join(name)
}

#[test]
fn golden_1password_1pux_fixture() {
    let mut vault = Vault::new("Fixture1P");
    let report = vault.import_file(fixture("1password.1pux")).unwrap();
    assert_eq!(report.source, ImportSource::OnePassword);
    assert_eq!(report.imported, 5);
    assert_eq!(report.duplicates, 0);

    let active = vault.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(active.len(), 4);

    let identity = vault.get_entry(active[0].id).unwrap();
    assert_eq!(identity.title, "Alice Identity");
    assert_eq!(identity.explicit_template, Some(EntryTemplate::Identity));
    assert!(identity.tags.contains(&"Starter Kit".to_string()));
    assert!(
        identity
            .custom_fields
            .iter()
            .any(|f| f.name == "Full Name" && f.value == "Alice Rivera")
    );
    assert!(
        identity
            .custom_fields
            .iter()
            .any(|f| f.name == "Website" && f.value == "https://example.com/profile")
    );
    assert!(
        !identity
            .custom_fields
            .iter()
            .any(|f| f.name == "vqar7ih2wrg2w3tcpb6uzke57a")
    );

    let login = vault.get_entry(active[1].id).unwrap();
    assert_eq!(login.title, "KeePassZ テスト");
    assert_eq!(login.explicit_template, Some(EntryTemplate::Login));
    assert_eq!(login.username, "alice@example.com");
    assert_eq!(login.password.expose_secret(), "Gh!1Pux#Fixture99");
    assert_eq!(login.url, "https://github.com/login");
    assert_eq!(login.additional_urls, vec!["https://gist.github.com"]);
    assert!(login.totp.is_some());
    assert!(login.favorite);
    assert_eq!(login.notes, "Primary GitHub login");
    assert!(login.tags.contains(&"Work".to_string()));
    assert_eq!(login.attachments.len(), 1);
    assert_eq!(login.attachments[0].name, "recovery.txt");
    let att_bytes = vault.get_attachment_data(login.id, "recovery.txt").unwrap();
    assert_eq!(att_bytes, b"RECOVERY-1111\nRECOVERY-2222\n");

    let note = vault.get_entry(active[2].id).unwrap();
    assert_eq!(note.title, "Secure Note");
    assert_eq!(note.explicit_template, Some(EntryTemplate::Note));
    assert_eq!(note.notes, "Line 1\n日本語ノート");

    let card = vault.get_entry(active[3].id).unwrap();
    assert_eq!(card.title, "Test VISA");
    assert_eq!(card.explicit_template, Some(EntryTemplate::CreditCard));
    assert!(
        card.custom_fields
            .iter()
            .any(|f| f.name == "Cardholder Name" && !f.protected && f.value == "ALICE RIVERA")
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
            .any(|f| f.name == "Expiration" && !f.protected && f.value == "08/29")
    );

    let archived = vault.list_entries(&SidebarFilter::Archive, "", SortField::Title);
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].title, "Archived Service");

    let dup = vault.import_file(fixture("1password.1pux")).unwrap();
    assert_eq!(dup.imported, 0);
    assert_eq!(dup.duplicates, 5);
}

#[test]
fn golden_bitwarden_json_and_zip_fixtures() {
    for (file, expect_attachment) in [("bitwarden.json", false), ("bitwarden.zip", true)] {
        let mut vault = Vault::new("FixtureBW");
        let report = vault.import_file(fixture(file)).unwrap();
        assert_eq!(report.source, ImportSource::Bitwarden, "{file}");
        assert_eq!(report.imported, 6, "{file}");
        assert_eq!(report.duplicates, 0, "{file}");

        let active = vault.list_entries(&SidebarFilter::All, "", SortField::Title);
        assert_eq!(active.len(), 5, "{file}");

        let id_entry = vault.get_entry(active[0].id).unwrap();
        assert_eq!(id_entry.title, "Alice Identity");
        assert_eq!(id_entry.explicit_template, Some(EntryTemplate::Identity));
        assert!(
            id_entry
                .custom_fields
                .iter()
                .any(|f| f.name == "Full Name" && f.value == "Ms Alice Rivera")
        );
        assert!(
            id_entry
                .custom_fields
                .iter()
                .any(|f| f.name == "ID Number" && f.protected && f.value == "TZ9012834")
        );

        let note = vault.get_entry(active[1].id).unwrap();
        assert_eq!(note.title, "Emergency Recovery Codes");
        assert_eq!(note.explicit_template, Some(EntryTemplate::Note));
        assert_eq!(note.notes, "ALPHA-1111\nBRAVO-2222\n日本語メモ");

        let gh = vault.get_entry(active[2].id).unwrap();
        assert_eq!(gh.title, "GitHub");
        assert_eq!(gh.explicit_template, Some(EntryTemplate::Login));
        assert_eq!(gh.username, "alice@example.com");
        assert_eq!(gh.password.expose_secret(), "Gh!Bitwarden#9912");
        assert_eq!(gh.url, "https://github.com/login");
        assert_eq!(
            gh.additional_urls,
            vec!["https://gist.github.com", "https://enterprise.example.com"]
        );
        assert!(gh.totp.is_some());
        assert!(gh.favorite);
        assert!(gh.tags.contains(&"Work".to_string()));
        assert!(gh.tags.contains(&"Cloud".to_string()));
        assert!(
            gh.custom_fields
                .iter()
                .any(|f| f.name == "Recovery PIN" && f.protected && f.value == "8899")
        );
        assert!(!gh.custom_fields.iter().any(|f| f.name == "Linked User"));

        let pk = vault.entry_passkey(gh.id).expect("passkey imported");
        assert_eq!(pk.rp_id, "github.com");
        assert_eq!(pk.username, "alice-gh");
        let signed = get_assertion(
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
            signed.is_ok(),
            "passkey must sign WebAuthn assertion ({file})"
        );

        if expect_attachment {
            assert_eq!(gh.attachments.len(), 1);
            assert_eq!(gh.attachments[0].name, "recovery-codes.txt");
            assert_eq!(
                vault
                    .get_attachment_data(gh.id, "recovery-codes.txt")
                    .unwrap(),
                b"BW-CODE-1111\nBW-CODE-2222\n"
            );
        } else {
            assert!(gh.attachments.is_empty());
        }

        let ssh = vault.get_entry(active[3].id).unwrap();
        assert_eq!(ssh.title, "Prod SSH Key");
        assert_eq!(ssh.explicit_template, Some(EntryTemplate::Password));
        assert!(
            ssh.custom_fields
                .iter()
                .any(|f| f.name == "Private Key" && f.protected)
        );

        let card = vault.get_entry(active[4].id).unwrap();
        assert_eq!(card.title, "Visa Gold");
        assert_eq!(card.explicit_template, Some(EntryTemplate::CreditCard));
        assert!(card.favorite);
        assert!(
            card.custom_fields
                .iter()
                .any(|f| f.name == "Expiration" && f.value == "08/29")
        );

        let archived = vault.list_entries(&SidebarFilter::Archive, "", SortField::Title);
        assert_eq!(archived.len(), 1);
        assert_eq!(archived[0].title, "Archived Note");

        let dup = vault.import_file(fixture(file)).unwrap();
        assert_eq!(dup.imported, 0);
        assert_eq!(dup.duplicates, 6);
    }
}

#[test]
fn golden_chrome_firefox_and_apple_csv_fixtures() {
    let mut vc = Vault::new("Chrome");
    let rc = vc.import_file(fixture("chrome.csv")).unwrap();
    assert_eq!(rc.source, ImportSource::Chrome);
    assert_eq!(rc.imported, 4);
    assert_eq!(rc.duplicates, 0);
    let ec = vc.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(ec[0].title, "com.example.wallet");
    assert_eq!(ec[1].title, "example.org");
    assert_eq!(ec[2].title, "github.com");
    assert_eq!(ec[3].title, "www.amazon.co.jp");
    let gh = vc.get_entry(ec[2].id).unwrap();
    assert_eq!(gh.notes, "Work GitHub\nSecond line");
    let amz = vc.get_entry(ec[3].id).unwrap();
    assert_eq!(amz.notes, "日本語メモ, カンマ入り");

    let mut vf = Vault::new("Firefox");
    let rf = vf.import_file(fixture("firefox.csv")).unwrap();
    assert_eq!(rf.source, ImportSource::Firefox);
    assert_eq!(rf.imported, 2);
    assert_eq!(rf.duplicates, 0);
    let ef = vf.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(ef[0].title, "github.com");
    assert_eq!(ef[1].title, "intranet.example.com");
    let basic = vf.get_entry(ef[1].id).unwrap();
    assert_eq!(basic.notes, "HTTP Realm: Corp Portal");

    let mut va = Vault::new("Apple");
    let ra = va.import_file(fixture("apple_passwords.csv")).unwrap();
    assert_eq!(ra.source, ImportSource::ApplePasswords);
    assert_eq!(ra.imported, 2);
    assert_eq!(ra.duplicates, 0);
    let ea = va.list_entries(&SidebarFilter::All, "", SortField::Title);
    assert_eq!(ea[0].title, "example.org");
    assert_eq!(ea[1].title, "GitHub");
    let agh = va.get_entry(ea[1].id).unwrap();
    assert!(agh.totp.is_some());
    assert_eq!(agh.notes, "Main account\r\nLine 2");
}
