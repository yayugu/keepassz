//! Generate a realistic KDBX4 fixture vault for screenshots, UI polish, and scrolling tests.
//!
//! Usage:
//!   cargo run -p keepassz-core --example gen_fixture -- /tmp/Personal.kdbx [count] [password]
//!
//! When `count` is omitted, generates the curated showcase set (23 active + 1 archived)
//! with realistic usage counts so sorting by "Frequently Used" surfaces everyday favorites.
//! Pass a larger `count` (e.g. `500`) to pad the vault for scrolling and search benchmarks.

use std::path::PathBuf;

use keepassz_core::passkey::{PasskeyTarget, StoredPasskey};
use keepassz_core::{
    CustomField, DraftAttachment, EntryDraft, EntryTemplate, PasswordOptions, Vault,
    generate_password,
};
use secrecy::SecretString;

fn record_uses(vault: &mut Vault, id: uuid::Uuid, uses: usize) {
    for _ in 0..uses {
        vault.record_entry_usage(id);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("Personal.kdbx"));
    let target_count: Option<usize> = args.get(2).and_then(|s| s.parse().ok());
    let master_pw = args.get(3).map(String::as_str).unwrap_or("demo1234");

    let mut vault = Vault::new("Personal");

    let g_personal = vault.add_group("Personal");
    let g_entertainment = vault.add_group("Entertainment");
    let g_finance = vault.add_group("Finance");
    let g_work = vault.add_group("Work");
    let g_dev = vault.add_group("Developer");

    let pw = PasswordOptions {
        length: 22,
        ..Default::default()
    };

    // Featured entry: GitHub with Passkey, live TOTP, notes, and recovery attachment
    let github_id = vault
        .add_entry(EntryDraft {
            title: "GitHub".into(),
            username: "alex@rivera.dev".into(),
            password: generate_password(&pw),
            url: "https://github.com/login".into(),
            totp_uri: "otpauth://totp/GitHub:alex-rivera?secret=JBSWY3DPEHPK3PXP&issuer=GitHub"
                .into(),
            notes: "Personal & open-source repositories. Hardware key registered as backup.".into(),
            custom_fields: vec![],
            attachments: Some(vec![DraftAttachment::New {
                name: "github-recovery-codes.txt".into(),
                data: b"4c9a1-7e2f0\n8b3d5-10a6e\n2f7e9-44c1b\n9d1a3-68e5c\n".to_vec(),
                protected: true,
            }]),
            tags: vec!["dev".into(), "2fa".into()],
            favorite: true,
            group_id: Some(g_dev),
            template: Some(EntryTemplate::Login),
            ..Default::default()
        })
        .expect("add GitHub");

    vault
        .store_passkey(
            &PasskeyTarget::Existing(github_id),
            &StoredPasskey {
                rp_id: "github.com".into(),
                username: "alex-rivera".into(),
                credential_id: "c2hvd2Nhc2UtZ2l0aHViLXBhc3NrZXktY3JlZGVudGlhbA".into(),
                user_handle: "YWxleC1yaXZlcmE".into(),
                private_key_pem: "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIHNob3djYXNlLWR1bW15LWtleS0xMjM0NTY3ODkwMTIz\n-----END PRIVATE KEY-----\n".into(),
                backup_eligible: true,
                backup_state: true,
            },
            "GitHub",
            "https://github.com",
            Some(g_dev),
        )
        .expect("store GitHub passkey");
    record_uses(&mut vault, github_id, 38);

    // Everyday familiar logins with crisp brand icons and natural usage counts
    let logins: Vec<(
        &str,
        &str,
        &str,
        Option<&str>,
        &[&str],
        bool,
        uuid::Uuid,
        &str,
        bool,
        usize,
    )> = vec![
        (
            "Google",
            "alex@rivera.dev",
            "https://accounts.google.com",
            Some("otpauth://totp/Google:alex@rivera.dev?secret=ONSWG4TFOQ======&issuer=Google"),
            &["personal", "2fa"],
            true,
            g_personal,
            "Primary Google account, Gmail, YouTube, and Drive.",
            true,
            46,
        ),
        (
            "Amazon",
            "alex@rivera.dev",
            "https://www.amazon.com",
            Some("otpauth://totp/Amazon:alex@rivera.dev?secret=MFRGGZDFMZTWQ2LK&issuer=Amazon"),
            &["personal", "2fa"],
            true,
            g_personal,
            "",
            false,
            32,
        ),
        (
            "Discord",
            "alex.rivera",
            "https://discord.com/login",
            Some("otpauth://totp/Discord:alex.rivera?secret=JBSWY3DPEHPK3PXP&issuer=Discord"),
            &["personal", "2fa"],
            true,
            g_personal,
            "",
            false,
            28,
        ),
        (
            "Netflix",
            "alex@rivera.dev",
            "https://www.netflix.com/login",
            None,
            &["streaming"],
            false,
            g_entertainment,
            "",
            false,
            24,
        ),
        (
            "Spotify",
            "alex@rivera.dev",
            "https://accounts.spotify.com/login",
            None,
            &["streaming"],
            false,
            g_entertainment,
            "",
            false,
            20,
        ),
        (
            "Apple Account",
            "alex@rivera.dev",
            "https://account.apple.com",
            None,
            &["personal"],
            true,
            g_personal,
            "",
            true,
            17,
        ),
        (
            "Reddit",
            "alex_rivera",
            "https://www.reddit.com/login",
            None,
            &["personal"],
            false,
            g_personal,
            "",
            false,
            15,
        ),
        (
            "Steam",
            "alexrivera",
            "https://store.steampowered.com/login",
            Some("otpauth://totp/Steam:alexrivera?secret=KRSXG5CTMVRXEZLU&issuer=Steam"),
            &["gaming", "2fa"],
            false,
            g_entertainment,
            "",
            false,
            13,
        ),
        (
            "Dropbox",
            "alex@rivera.dev",
            "https://www.dropbox.com/login",
            Some("otpauth://totp/Dropbox:alex@rivera.dev?secret=NB2HI4DTHIXS653X&issuer=Dropbox"),
            &["cloud", "2fa"],
            false,
            g_personal,
            "",
            false,
            11,
        ),
        (
            "PayPal",
            "alex@rivera.dev",
            "https://www.paypal.com/signin",
            Some("otpauth://totp/PayPal:alex@rivera.dev?secret=ORSXG5A=&issuer=PayPal"),
            &["finance", "2fa"],
            true,
            g_finance,
            "",
            false,
            9,
        ),
        (
            "ChatGPT",
            "alex@rivera.dev",
            "https://chatgpt.com",
            None,
            &["work"],
            false,
            g_work,
            "",
            false,
            8,
        ),
        (
            "Instagram",
            "alex.rivera",
            "https://www.instagram.com/accounts/login/",
            None,
            &["personal"],
            false,
            g_personal,
            "",
            false,
            7,
        ),
        (
            "X",
            "@alexrivera",
            "https://x.com/i/flow/login",
            Some("otpauth://totp/X:alexrivera?secret=JBSWY3DPEHPK3PXP&issuer=X"),
            &["personal", "2fa"],
            false,
            g_personal,
            "",
            false,
            6,
        ),
        (
            "Slack",
            "alex@northstar.studio",
            "https://slack.com/signin",
            None,
            &["work"],
            false,
            g_work,
            "",
            false,
            4,
        ),
        (
            "Twitch",
            "alexrivera",
            "https://www.twitch.tv/login",
            None,
            &["streaming"],
            false,
            g_entertainment,
            "",
            false,
            3,
        ),
        (
            "Cloudflare",
            "alex@rivera.dev",
            "https://dash.cloudflare.com",
            Some(
                "otpauth://totp/Cloudflare:alex@rivera.dev?secret=KRSXG5CTMVRXEZLU&issuer=Cloudflare",
            ),
            &["dev", "2fa"],
            false,
            g_dev,
            "DNS & Pages for personal projects.",
            false,
            3,
        ),
        (
            "Proton Mail",
            "alex.rivera@proton.me",
            "https://account.proton.me",
            Some("otpauth://totp/Proton:alex.rivera@proton.me?secret=ORSXG5A=&issuer=Proton"),
            &["personal", "2fa"],
            false,
            g_personal,
            "Private correspondence & recovery email.",
            false,
            2,
        ),
        (
            "Adobe",
            "alex@northstar.studio",
            "https://account.adobe.com",
            None,
            &["work"],
            false,
            g_work,
            "",
            false,
            1,
        ),
    ];

    for (title, username, url, totp, tags, fav, gid, notes, has_passkey, uses) in logins {
        let id = vault
            .add_entry(EntryDraft {
                title: title.into(),
                username: username.into(),
                password: generate_password(&pw),
                url: url.into(),
                totp_uri: totp.unwrap_or("").into(),
                notes: notes.into(),
                tags: tags.iter().map(|t| (*t).to_string()).collect(),
                favorite: fav,
                group_id: Some(gid),
                template: Some(EntryTemplate::Login),
                ..Default::default()
            })
            .expect("add login");

        if has_passkey {
            let rp_id = url
                .trim_start_matches("https://")
                .split('/')
                .next()
                .unwrap_or("example.com")
                .trim_start_matches("accounts.")
                .trim_start_matches("account.");
            vault
                .store_passkey(
                    &PasskeyTarget::Existing(id),
                    &StoredPasskey {
                        rp_id: rp_id.into(),
                        username: username.into(),
                        credential_id: format!("c2hvd2Nhc2UtcGFzc2tleS0{title}"),
                        user_handle: "YWxleC1yaXZlcmE".into(),
                        private_key_pem: "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIHNob3djYXNlLWR1bW15LWtleS0xMjM0NTY3ODkwMTIz\n-----END PRIVATE KEY-----\n".into(),
                        backup_eligible: true,
                        backup_state: true,
                    },
                    title,
                    url,
                    Some(gid),
                )
                .expect("store passkey");
        }
        record_uses(&mut vault, id, uses);
    }

    // Credit cards
    for (title, holder, brand, number, exp, cvv, fav, uses) in [
        (
            "Visa Signature",
            "ALEX RIVERA",
            "VISA",
            "4532 8910 4421 7704",
            "09/29",
            "482",
            true,
            5usize,
        ),
        (
            "Mastercard World",
            "ALEX RIVERA",
            "Mastercard",
            "5412 7534 8890 1204",
            "04/30",
            "914",
            false,
            1usize,
        ),
    ] {
        let card_id = vault
            .add_entry(EntryDraft {
                title: title.into(),
                custom_fields: vec![
                    CustomField {
                        name: "Cardholder".into(),
                        value: holder.into(),
                        protected: false,
                    },
                    CustomField {
                        name: "Brand".into(),
                        value: brand.into(),
                        protected: false,
                    },
                    CustomField {
                        name: "Card Number".into(),
                        value: number.into(),
                        protected: true,
                    },
                    CustomField {
                        name: "Expiration".into(),
                        value: exp.into(),
                        protected: false,
                    },
                    CustomField {
                        name: "CVV".into(),
                        value: cvv.into(),
                        protected: true,
                    },
                ],
                tags: vec!["card".into()],
                favorite: fav,
                group_id: Some(g_finance),
                template: Some(EntryTemplate::CreditCard),
                ..Default::default()
            })
            .expect("add card");
        record_uses(&mut vault, card_id, uses);
    }

    // Wi-Fi
    let wifi_id = vault
        .add_entry(EntryDraft {
            title: "Home Wi-Fi".into(),
            password: generate_password(&PasswordOptions {
                length: 18,
                ..Default::default()
            }),
            custom_fields: vec![
                CustomField {
                    name: "Network Name (SSID)".into(),
                    value: "Rivera-Home-5G".into(),
                    protected: false,
                },
                CustomField {
                    name: "Security".into(),
                    value: "WPA3-Personal".into(),
                    protected: false,
                },
            ],
            group_id: Some(g_personal),
            template: Some(EntryTemplate::Wifi),
            ..Default::default()
        })
        .expect("add wifi");
    record_uses(&mut vault, wifi_id, 2);

    // Secure Note
    vault
        .add_entry(EntryDraft {
            title: "Passport & Emergency Info".into(),
            notes: "Passport No: X94812034\nExpires: 2033-05-14\nTravel insurance policy: NS-2026-88412"
                .into(),
            group_id: Some(g_personal),
            template: Some(EntryTemplate::Note),
            ..Default::default()
        })
        .expect("add note");

    // Archived legacy item
    let legacy_id = vault
        .add_entry(EntryDraft {
            title: "Heroku (Legacy)".into(),
            username: "alex@rivera.dev".into(),
            password: generate_password(&pw),
            url: "https://id.heroku.com".into(),
            notes: "Migrated in 2025.".into(),
            group_id: Some(g_dev),
            template: Some(EntryTemplate::Login),
            ..Default::default()
        })
        .expect("add archived");
    vault.archive_entry(legacy_id).expect("archive legacy");

    // Optional padding when caller asks for a larger benchmark/scrolling vault
    if let Some(desired) = target_count
        && desired > vault.active_count()
    {
        let extra_services = [
            (
                "Nintendo Account",
                "accounts.nintendo.com",
                "gaming",
                g_entertainment,
            ),
            (
                "PlayStation",
                "www.playstation.com",
                "gaming",
                g_entertainment,
            ),
            (
                "Disney+",
                "www.disneyplus.com",
                "streaming",
                g_entertainment,
            ),
            ("GitLab", "gitlab.com", "dev", g_dev),
            ("Nextcloud", "nextcloud.com", "cloud", g_personal),
            ("JetBrains", "account.jetbrains.com", "dev", g_dev),
            ("Zoom", "zoom.us", "work", g_work),
            ("Docker Hub", "hub.docker.com", "dev", g_dev),
            ("LinkedIn", "www.linkedin.com", "work", g_work),
            ("WordPress", "wordpress.com", "work", g_work),
        ];
        let remaining = desired - vault.active_count();
        for i in 0..remaining {
            let (base_title, domain, tag, gid) = extra_services[i % extra_services.len()];
            let title = if i < extra_services.len() {
                base_title.to_string()
            } else {
                format!("{base_title} #{:03}", i + 1)
            };
            vault
                .add_entry(EntryDraft {
                    title,
                    username: "alex@rivera.dev".into(),
                    password: generate_password(&pw),
                    url: format!("https://{domain}"),
                    totp_uri: if i % 5 == 0 {
                        "JBSWY3DPEHPK3PXP".into()
                    } else {
                        String::new()
                    },
                    tags: vec![tag.into()],
                    group_id: Some(gid),
                    template: Some(EntryTemplate::Login),
                    ..Default::default()
                })
                .expect("add extra fixture entry");
        }
    }

    if let Ok(assoc_key) = std::env::var("KEEPASSZ_FIXTURE_ASSOC_KEY")
        && !assoc_key.is_empty()
    {
        vault.browser_store_association("Google Chrome", &assoc_key);
    }

    let secret = SecretString::from(master_pw.to_string());
    vault
        .save_file(&out_path, &secret, None)
        .expect("save fixture vault");

    println!(
        "Generated {} ({} active entries, master password: {})",
        out_path.display(),
        vault.active_count(),
        master_pw
    );
}
