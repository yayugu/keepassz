//! Generate a realistic KDBX4 fixture vault for screenshots, UI polish, and scrolling tests.
//!
//! Usage:
//!   cargo run -p keepassz-core --example gen_fixture -- /tmp/Personal.kdbx [count] [password]
//!
//! When `count` is omitted, generates the curated showcase set (23 active + 1 archived).
//! Pass a larger `count` (e.g. `500`) to pad the vault for scrolling and search benchmarks.

use std::path::PathBuf;

use keepassz_core::passkey::{PasskeyTarget, StoredPasskey};
use keepassz_core::{
    CustomField, DraftAttachment, EntryDraft, EntryTemplate, PasswordOptions, Vault,
    generate_password,
};
use secrecy::SecretString;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("Personal.kdbx"));
    let target_count: Option<usize> = args.get(2).and_then(|s| s.parse().ok());
    let master_pw = args.get(3).map(String::as_str).unwrap_or("demo1234");

    let mut vault = Vault::new("Personal");

    let g_dev = vault.add_group("Developer");
    let g_work = vault.add_group("Work");
    let g_finance = vault.add_group("Finance");
    let g_personal = vault.add_group("Personal");
    let g_travel = vault.add_group("Travel");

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

    // Curated daily logins with crisp brand icons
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
    )> = vec![
        (
            "Cloudflare",
            "alex@rivera.dev",
            "https://dash.cloudflare.com",
            Some(
                "otpauth://totp/Cloudflare:alex@rivera.dev?secret=KRSXG5CTMVRXEZLU&issuer=Cloudflare",
            ),
            &["infra", "2fa"],
            true,
            g_dev,
            "DNS & Workers for rivera.dev and personal projects.",
            false,
        ),
        (
            "Linear",
            "alex@northstar.studio",
            "https://linear.app",
            None,
            &["work"],
            true,
            g_work,
            "Product roadmap & sprint tracking.",
            true,
        ),
        (
            "AWS Console",
            "alex-admin",
            "https://console.aws.amazon.com",
            Some("otpauth://totp/AWS:alex-admin?secret=MFRGGZDFMZTWQ2LK&issuer=AWS"),
            &["cloud", "2fa"],
            false,
            g_dev,
            "Production eu-central-1 and us-east-1 IAM admin.",
            false,
        ),
        (
            "Figma",
            "alex@northstar.studio",
            "https://www.figma.com/login",
            None,
            &["design", "work"],
            false,
            g_work,
            "Design system & component libraries.",
            false,
        ),
        (
            "Stripe Dashboard",
            "billing@northstar.studio",
            "https://dashboard.stripe.com",
            Some(
                "otpauth://totp/Stripe:billing@northstar.studio?secret=NB2HI4DTHIXS653X&issuer=Stripe",
            ),
            &["finance", "2fa"],
            true,
            g_finance,
            "Live payout account — require 2FA for bank changes.",
            false,
        ),
        (
            "Google Workspace",
            "alex@rivera.dev",
            "https://accounts.google.com",
            Some("otpauth://totp/Google:alex@rivera.dev?secret=ONSWG4TFOQ======&issuer=Google"),
            &["personal", "2fa"],
            true,
            g_personal,
            "",
            true,
        ),
        (
            "Tailscale",
            "alex@rivera.dev",
            "https://login.tailscale.com",
            None,
            &["infra"],
            false,
            g_dev,
            "Home lab & workstation mesh tailnet.",
            false,
        ),
        (
            "Notion",
            "alex@northstar.studio",
            "https://www.notion.so/login",
            None,
            &["work"],
            false,
            g_work,
            "",
            false,
        ),
        (
            "Vercel",
            "alex@rivera.dev",
            "https://vercel.com/login",
            None,
            &["dev", "cloud"],
            false,
            g_dev,
            "",
            false,
        ),
        (
            "Anthropic Console",
            "alex@rivera.dev",
            "https://console.anthropic.com",
            None,
            &["dev"],
            false,
            g_dev,
            "",
            false,
        ),
        (
            "Proton Mail",
            "alex.rivera@proton.me",
            "https://account.proton.me",
            Some("otpauth://totp/Proton:alex.rivera@proton.me?secret=ORSXG5A=&issuer=Proton"),
            &["personal", "2fa"],
            false,
            g_personal,
            "Private correspondence & banking recovery email.",
            false,
        ),
        (
            "Apple Account",
            "alex@rivera.dev",
            "https://account.apple.com",
            None,
            &["personal"],
            false,
            g_personal,
            "",
            false,
        ),
        (
            "Discord",
            "alex.rivera",
            "https://discord.com/login",
            Some("otpauth://totp/Discord:alex.rivera?secret=JBSWY3DPEHPK3PXP&issuer=Discord"),
            &["personal", "2fa"],
            false,
            g_personal,
            "",
            false,
        ),
        (
            "Spotify",
            "alex@rivera.dev",
            "https://accounts.spotify.com",
            None,
            &["personal"],
            false,
            g_personal,
            "",
            false,
        ),
        (
            "Docker Hub",
            "alexrivera",
            "https://hub.docker.com",
            None,
            &["dev"],
            false,
            g_dev,
            "",
            false,
        ),
        (
            "Airbnb",
            "alex@rivera.dev",
            "https://www.airbnb.com/login",
            None,
            &["travel"],
            false,
            g_travel,
            "",
            false,
        ),
        (
            "Wise",
            "alex@rivera.dev",
            "https://wise.com/login",
            None,
            &["finance", "travel"],
            false,
            g_finance,
            "Multi-currency travel & freelance payouts.",
            false,
        ),
        (
            "Amazon",
            "alex@rivera.dev",
            "https://www.amazon.com",
            None,
            &["personal"],
            false,
            g_personal,
            "",
            false,
        ),
    ];

    for (title, username, url, totp, tags, fav, gid, notes, has_passkey) in logins {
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
                .trim_start_matches("accounts.");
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
    }

    // Credit cards
    for (title, holder, brand, number, exp, cvv, fav) in [
        (
            "Sapphire Reserve",
            "ALEX RIVERA",
            "VISA",
            "4532 8910 4421 7704",
            "09/29",
            "482",
            true,
        ),
        (
            "Amex Platinum",
            "ALEX RIVERA",
            "American Express",
            "3782 822463 00005",
            "04/30",
            "9104",
            false,
        ),
    ] {
        vault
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
    }

    // Wi-Fi
    vault
        .add_entry(EntryDraft {
            title: "Studio Fiber 6G".into(),
            password: generate_password(&PasswordOptions {
                length: 18,
                ..Default::default()
            }),
            custom_fields: vec![
                CustomField {
                    name: "Network Name (SSID)".into(),
                    value: "Northstar-Studio-6G".into(),
                    protected: false,
                },
                CustomField {
                    name: "Security".into(),
                    value: "WPA3-Personal".into(),
                    protected: false,
                },
            ],
            group_id: Some(g_work),
            template: Some(EntryTemplate::Wifi),
            ..Default::default()
        })
        .expect("add wifi");

    // Secure Note
    vault
        .add_entry(EntryDraft {
            title: "Passport & Emergency Info".into(),
            notes: "Passport No: X94812034\nExpires: 2033-05-14\nTravel insurance policy: NS-2026-88412"
                .into(),
            group_id: Some(g_travel),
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
            notes: "Migrated to Cloudflare Workers in 2025.".into(),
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
            ("GitLab", "gitlab.com", "dev", g_dev),
            ("Slack", "slack.com", "work", g_work),
            ("Dropbox", "www.dropbox.com", "cloud", g_personal),
            ("Nextcloud", "cloud.rivera.dev", "infra", g_dev),
            ("OpenAI", "platform.openai.com", "dev", g_dev),
            ("JetBrains", "account.jetbrains.com", "dev", g_dev),
            ("Datadog", "app.datadoghq.com", "infra", g_dev),
            ("Zoom", "zoom.us", "work", g_work),
            ("Booking.com", "www.booking.com", "travel", g_travel),
            ("PayPal", "www.paypal.com", "finance", g_finance),
            ("Reddit", "www.reddit.com", "personal", g_personal),
            ("Steam", "store.steampowered.com", "personal", g_personal),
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
                    username: if i % 2 == 0 {
                        "alex@rivera.dev".into()
                    } else {
                        "alex@northstar.studio".into()
                    },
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
