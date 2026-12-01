//! Generate a realistic large KDBX4 fixture vault (default 500 entries) for
//! performance, scrolling, search, and UI polish verification.
//!
//! Usage:
//!   cargo run -p keepassz-core --example gen_fixture -- /tmp/fixture_500.kdbx 500 demo1234

use std::path::PathBuf;

use keepassz_core::{
    CustomField, DraftAttachment, EntryDraft, PasswordOptions, Vault, generate_password,
};
use secrecy::SecretString;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out_path = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("keepassz_fixture_500.kdbx"));
    let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(500);
    let master_pw = args
        .get(3)
        .map(String::as_str)
        .unwrap_or("fixture-pass-2026");

    let mut vault = Vault::new("Benchmark Vault");
    let group_names = [
        "Login",
        "Finance",
        "Work",
        "Shopping",
        "Developer",
        "Travel",
    ];
    let group_ids: Vec<_> = group_names.iter().map(|n| vault.add_group(*n)).collect();
    let cards_gid = vault.add_group("クレジットカード");

    // Realistic credit card items (empty username/password, rich custom fields)
    for (name, holder, brand, number, exp, cvv) in [
        (
            "JCB",
            "YAYUGU TARO",
            "JCB Gold",
            "3528-0000-1234-5678",
            "08/29",
            "412",
        ),
        (
            "三井住友カード (NL Gold)",
            "YAYUGU TARO",
            "Mastercard",
            "5123-4567-8901-2345",
            "11/28",
            "839",
        ),
        (
            "楽天カード VISA",
            "YAYUGU TARO",
            "VISA",
            "4532-1111-2222-3333",
            "04/30",
            "195",
        ),
    ] {
        vault
            .add_entry(EntryDraft {
                title: name.into(),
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
                favorite: name == "JCB",
                group_id: Some(cards_gid),
                ..Default::default()
            })
            .expect("add card fixture");
    }

    let services = [
        ("GitHub", "github.com", "dev"),
        ("AWS Console", "console.aws.amazon.com", "cloud"),
        ("Google Workspace", "accounts.google.com", "work"),
        ("Cloudflare", "dash.cloudflare.com", "infra"),
        ("Amazon JP", "www.amazon.co.jp", "shopping"),
        ("楽天カード (Rakuten)", "www.rakuten-card.co.jp", "finance"),
        ("三菱UFJ銀行", "entry11.bk.mufg.jp", "finance"),
        ("Airbnb", "www.airbnb.com/login", "travel"),
        ("ANA マイレージクラブ", "www.ana.co.jp", "travel"),
        ("Notion", "www.notion.so", "work"),
        ("Linear", "linear.app", "dev"),
        ("Stripe Dashboard", "dashboard.stripe.com", "finance"),
        ("Dropbox", "www.dropbox.com", "cloud"),
        ("1Password Test", "my.1password.com", "security"),
        ("ヨドバシ・ドット・コム", "www.yodobashi.com", "shopping"),
        ("Docker Hub", "hub.docker.com", "dev"),
        ("Figma", "www.figma.com", "work"),
        ("Vercel", "vercel.com", "cloud"),
        ("Fastmail", "www.fastmail.com", "personal"),
        ("Discord", "discord.com/login", "social"),
    ];

    let pw_opts = PasswordOptions {
        length: 20,
        ..Default::default()
    };

    for i in 0..count {
        let (base_title, domain, tag) = services[i % services.len()];
        let suffix = if i < services.len() {
            String::new()
        } else {
            format!(" #{:03}", i + 1)
        };
        let title = format!("{base_title}{suffix}");
        let username = match i % 4 {
            0 => format!("yayugu+{}@example.com", i + 1),
            1 => format!("admin_{:03}", i + 1),
            2 => "yayugu@gmail.com".to_string(),
            _ => format!("dev.user.{}@company.co.jp", i + 1),
        };
        let totp_uri = if i % 5 == 0 {
            "JBSWY3DPEHPK3PXP".to_string()
        } else {
            String::new()
        };
        let url = if i % 11 == 0 {
            format!(
                "https://{domain}/auth/oauth2/authorize?client_id=very_long_url_parameter_test_{i}&redirect_uri=https://callback.example.com/v2/session"
            )
        } else {
            format!("https://{domain}")
        };
        let notes = if i % 3 == 0 {
            format!(
                "Fixture entry #{i} for testing 500+ entry scrolling, search, and detail layout."
            )
        } else {
            String::new()
        };
        let mut tags = vec![tag.to_string()];
        if !totp_uri.is_empty() {
            tags.push("2fa".to_string());
        }
        let gid = group_ids[i % group_ids.len()];

        let attachments = if i == 0 {
            // Valid 16x16 teal-and-white QR-like PNG for in-memory image preview verification.
            let sample_png: Vec<u8> = vec![
                0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
                0x44, 0x52, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x10, 0x08, 0x02, 0x00, 0x00,
                0x00, 0x90, 0x91, 0x68, 0x36, 0x00, 0x00, 0x00, 0x45, 0x49, 0x44, 0x41, 0x54, 0x78,
                0xda, 0x63, 0x90, 0xe8, 0xaf, 0x43, 0x46, 0xff, 0x31, 0x00, 0x9a, 0x02, 0x06, 0x64,
                0x45, 0xb8, 0x34, 0x20, 0xb3, 0xa1, 0x1a, 0x90, 0x49, 0xac, 0x1a, 0xe0, 0x24, 0x59,
                0x36, 0x90, 0xe6, 0x07, 0xfc, 0x0e, 0xc0, 0xd4, 0xcf, 0x40, 0xd0, 0xd1, 0x04, 0x34,
                0x0c, 0x49, 0x1b, 0x08, 0x06, 0x2b, 0x16, 0x0d, 0xf8, 0x23, 0x0e, 0xbb, 0x06, 0x3c,
                0x8e, 0xa6, 0x86, 0x0d, 0x24, 0xf9, 0x01, 0x00, 0xb4, 0xa5, 0x7d, 0xe7, 0x43, 0xc5,
                0x0d, 0xf9, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
            ];
            Some(vec![
                DraftAttachment::New {
                    name: "github-recovery-codes.txt".into(),
                    data: b"3f9a1-8c2d0\n7b4e2-91a0f\n5d8c6-12b3e\n9a0f4-67c8d\n".to_vec(),
                    protected: true,
                },
                DraftAttachment::New {
                    name: "totp-qr-backup.png".into(),
                    data: sample_png,
                    protected: true,
                },
                DraftAttachment::New {
                    name: "hardware-key-backup.bin".into(),
                    data: vec![0xde, 0xad, 0xbe, 0xef, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05],
                    protected: true,
                },
            ])
        } else {
            None
        };

        vault
            .add_entry(EntryDraft {
                title,
                username,
                password: generate_password(&pw_opts),
                url,
                totp_uri,
                notes,
                custom_fields: Vec::new(),
                attachments,
                tags,
                favorite: i % 17 == 0,
                group_id: Some(gid),
                ..Default::default()
            })
            .expect("add fixture entry");
    }

    let secret = SecretString::from(master_pw.to_string());
    vault
        .save_file(&out_path, &secret, None)
        .expect("save fixture vault");

    println!(
        "Generated {} ({} entries, master password: {})",
        out_path.display(),
        vault.active_count(),
        master_pw
    );
}
