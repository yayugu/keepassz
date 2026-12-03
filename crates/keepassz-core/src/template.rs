//! Built-in item templates and KDBX4 `<CustomData>` template persistence.
//!
//! Templates stay 100% KDBX4-interoperable: entry data is always stored in standard KDBX4 fields
//! (`UserName`, `Password`, `URL`, `Notes`, custom `<String>` fields), while KeePassZ records the
//! template ID in `entry.custom_data["keepassz.template"]` (invisible in KeePassXC / KeePassium /
//! KeePassDX and preserved across saves and merges). Entries without an explicit template fall
//! back seamlessly to field-derived classification.

use crate::vault::{CustomField, normalize_field_name, semantic_field_rank};

/// KDBX4 `Entry.custom_data` key storing an entry's explicit [`EntryTemplate`] ID.
pub const ENTRY_TEMPLATE_CUSTOM_DATA_KEY: &str = "keepassz.template";

/// Definition of a custom field row suggested by an [`EntryTemplate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateFieldSpec {
    pub name: &'static str,
    pub placeholder: &'static str,
    pub protected: bool,
}

/// Custom field paired with its editor placeholder after merging with a template's slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateEditorField {
    pub field: CustomField,
    pub placeholder: &'static str,
}

/// Curated item templates offered in the `+ New Item` picker and Editor type switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntryTemplate {
    Login,
    CreditCard,
    Note,
    Password,
    Wifi,
    BankAccount,
    License,
    Identity,
}

impl EntryTemplate {
    /// Display order in the 2×4 New Item template picker and Editor type switcher.
    pub const ALL: [EntryTemplate; 8] = [
        EntryTemplate::Login,
        EntryTemplate::CreditCard,
        EntryTemplate::Note,
        EntryTemplate::Password,
        EntryTemplate::Wifi,
        EntryTemplate::BankAccount,
        EntryTemplate::License,
        EntryTemplate::Identity,
    ];

    /// Canonical identifier stored in `entry.custom_data["keepassz.template"]`.
    pub fn id(self) -> &'static str {
        match self {
            EntryTemplate::Login => "login",
            EntryTemplate::CreditCard => "credit_card",
            EntryTemplate::Note => "note",
            EntryTemplate::Password => "password",
            EntryTemplate::Wifi => "wifi",
            EntryTemplate::BankAccount => "bank_account",
            EntryTemplate::License => "license",
            EntryTemplate::Identity => "identity",
        }
    }

    /// Parse a stored `keepassz.template` ID (case-insensitive, accepts `-` or `_`).
    pub fn from_id(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase().replace('-', "_");
        match norm.as_str() {
            "login" => Some(EntryTemplate::Login),
            "credit_card" | "card" => Some(EntryTemplate::CreditCard),
            "note" | "secure_note" => Some(EntryTemplate::Note),
            "password" => Some(EntryTemplate::Password),
            "wifi" | "wi_fi" => Some(EntryTemplate::Wifi),
            "bank_account" | "bank" => Some(EntryTemplate::BankAccount),
            "license" | "software_license" => Some(EntryTemplate::License),
            "identity" | "id" => Some(EntryTemplate::Identity),
            _ => None,
        }
    }

    /// Human-readable template title.
    pub fn label(self) -> &'static str {
        match self {
            EntryTemplate::Login => "Login",
            EntryTemplate::CreditCard => "Credit Card",
            EntryTemplate::Note => "Secure Note",
            EntryTemplate::Password => "Password",
            EntryTemplate::Wifi => "Wi-Fi",
            EntryTemplate::BankAccount => "Bank Account",
            EntryTemplate::License => "Software License",
            EntryTemplate::Identity => "Identity",
        }
    }

    /// Concise 1-line description shown under the title in the New Item modal.
    pub fn description(self) -> &'static str {
        match self {
            EntryTemplate::Login => "Website, username & password",
            EntryTemplate::CreditCard => "Card number, expiry & CVV",
            EntryTemplate::Note => "Freeform encrypted note",
            EntryTemplate::Password => "PIN, recovery key or secret",
            EntryTemplate::Wifi => "Network SSID & password",
            EntryTemplate::BankAccount => "Bank, branch & account",
            EntryTemplate::License => "Product key & registration",
            EntryTemplate::Identity => "Passport, ID & license",
        }
    }

    /// Context-aware placeholder for the Editor's Title input.
    pub fn title_placeholder(self) -> &'static str {
        match self {
            EntryTemplate::Login => "e.g. GitHub, Amazon",
            EntryTemplate::CreditCard => "e.g. Visa, JCB Card",
            EntryTemplate::Note => "e.g. Recovery Codes, Tax Note",
            EntryTemplate::Password => "e.g. FileVault Key, Device PIN",
            EntryTemplate::Wifi => "e.g. Home Wi-Fi, Office 5G",
            EntryTemplate::BankAccount => "e.g. SMBC Checking, Savings",
            EntryTemplate::License => "e.g. JetBrains, Sublime Text",
            EntryTemplate::Identity => "e.g. Passport, Driver License",
        }
    }

    /// Context-aware placeholder for the standard Password input.
    pub fn password_placeholder(self) -> &'static str {
        match self {
            EntryTemplate::Wifi => "Wi-Fi password",
            EntryTemplate::Password => "Password, PIN or recovery key",
            _ => "Password",
        }
    }

    /// Context-aware placeholder for the standard Website / URL input.
    pub fn url_placeholder(self) -> &'static str {
        match self {
            EntryTemplate::License => "https://vendor.example.com",
            EntryTemplate::Wifi => "http://192.168.1.1",
            _ => "https://example.com",
        }
    }

    /// Built-in Category EntryIcon ID for this template (`None` for Login, which uses service/monogram).
    pub fn builtin_icon_id(self) -> Option<&'static str> {
        match self {
            EntryTemplate::Login => None,
            EntryTemplate::CreditCard => Some("card"),
            EntryTemplate::Note => Some("note"),
            EntryTemplate::Password => Some("password"),
            EntryTemplate::Wifi => Some("wifi"),
            EntryTemplate::BankAccount => Some("bank"),
            EntryTemplate::License => Some("license"),
            EntryTemplate::Identity => Some("id-card"),
        }
    }

    /// Whether this template includes the standard KDBX `UserName` field by default.
    pub fn has_username(self) -> bool {
        matches!(self, EntryTemplate::Login)
    }

    /// Whether this template includes the standard KDBX `Password` field by default.
    pub fn has_password(self) -> bool {
        matches!(
            self,
            EntryTemplate::Login | EntryTemplate::Password | EntryTemplate::Wifi
        )
    }

    /// Whether this template includes the standard KDBX `URL` (Website) field by default.
    pub fn has_url(self) -> bool {
        matches!(self, EntryTemplate::Login | EntryTemplate::License)
    }

    /// Whether `Notes` is the primary field of this template (larger default editor area).
    pub fn prominent_notes(self) -> bool {
        matches!(self, EntryTemplate::Note)
    }

    /// Predefined custom fields for this template in natural display order.
    pub fn custom_fields(self) -> &'static [TemplateFieldSpec] {
        match self {
            EntryTemplate::Login | EntryTemplate::Note | EntryTemplate::Password => &[],
            EntryTemplate::CreditCard => &[
                TemplateFieldSpec {
                    name: "Cardholder Name",
                    placeholder: "Name on card",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Card Number",
                    placeholder: "4532 •••• •••• 1234",
                    protected: true,
                },
                TemplateFieldSpec {
                    name: "Expiration",
                    placeholder: "MM/YY",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "CVV",
                    placeholder: "3 or 4 digits",
                    protected: true,
                },
                TemplateFieldSpec {
                    name: "PIN",
                    placeholder: "4 digits",
                    protected: true,
                },
            ],
            EntryTemplate::Wifi => &[
                TemplateFieldSpec {
                    name: "Network Name",
                    placeholder: "SSID (e.g. HomeWiFi)",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Security Type",
                    placeholder: "e.g. WPA3, WPA2",
                    protected: false,
                },
            ],
            EntryTemplate::BankAccount => &[
                TemplateFieldSpec {
                    name: "Bank Name",
                    placeholder: "e.g. SMBC, MUFG",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Branch Name",
                    placeholder: "e.g. Shibuya (001)",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Account Type",
                    placeholder: "e.g. Checking, Ordinary",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Account Number",
                    placeholder: "Account number",
                    protected: true,
                },
                TemplateFieldSpec {
                    name: "Account Holder",
                    placeholder: "Name on account",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "PIN",
                    placeholder: "ATM / bank PIN",
                    protected: true,
                },
            ],
            EntryTemplate::License => &[
                TemplateFieldSpec {
                    name: "License Key",
                    placeholder: "XXXX-XXXX-XXXX-XXXX",
                    protected: true,
                },
                TemplateFieldSpec {
                    name: "Licensed To",
                    placeholder: "Name or organization",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Registered Email",
                    placeholder: "you@example.com",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Version",
                    placeholder: "e.g. 2026, v4",
                    protected: false,
                },
            ],
            EntryTemplate::Identity => &[
                TemplateFieldSpec {
                    name: "Full Name",
                    placeholder: "Full legal name",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "ID Number",
                    placeholder: "Passport, license or ID number",
                    protected: true,
                },
                TemplateFieldSpec {
                    name: "Issued Date",
                    placeholder: "YYYY-MM-DD",
                    protected: false,
                },
                TemplateFieldSpec {
                    name: "Expiry Date",
                    placeholder: "YYYY-MM-DD",
                    protected: false,
                },
            ],
        }
    }

    /// Return template custom fields not yet covered by `existing` (matching EN/JP/app aliases via
    /// [`same_semantic_field`] so imported entries like `カード番号` never duplicate `Card Number`).
    pub fn missing_custom_fields(self, existing: &[CustomField]) -> Vec<TemplateFieldSpec> {
        self.custom_fields()
            .iter()
            .copied()
            .filter(|spec| {
                !existing
                    .iter()
                    .any(|cf| same_semantic_field(&cf.name, spec.name))
            })
            .collect()
    }

    /// Look up the template's placeholder text for an existing custom field (if it matches a slot).
    pub fn placeholder_for_field(self, field_name: &str) -> Option<&'static str> {
        self.custom_fields()
            .iter()
            .find(|spec| same_semantic_field(field_name, spec.name))
            .map(|spec| spec.placeholder)
    }

    /// Merge existing custom fields with any missing slots from `self`, preserving the relative
    /// order of `existing` while inserting each missing template slot at its natural position
    /// within `self.custom_fields()`.
    pub fn merge_editor_custom_fields(
        self,
        existing: Vec<CustomField>,
    ) -> Vec<TemplateEditorField> {
        let specs = self.custom_fields();
        let mut out: Vec<TemplateEditorField> = existing
            .into_iter()
            .map(|field| {
                let placeholder = self.placeholder_for_field(&field.name).unwrap_or("Value");
                TemplateEditorField { field, placeholder }
            })
            .collect();

        for (spec_idx, spec) in specs.iter().enumerate() {
            if out
                .iter()
                .any(|row| same_semantic_field(&row.field.name, spec.name))
            {
                continue;
            }
            let insert_at = out
                .iter()
                .position(|row| {
                    specs
                        .iter()
                        .position(|s| same_semantic_field(&row.field.name, s.name))
                        .is_some_and(|row_idx| row_idx > spec_idx)
                })
                .unwrap_or(out.len());
            out.insert(
                insert_at,
                TemplateEditorField {
                    field: CustomField {
                        name: spec.name.to_string(),
                        value: String::new(),
                        protected: spec.protected,
                    },
                    placeholder: spec.placeholder,
                },
            );
        }
        out
    }

    /// True if `field_name` matches one of this template's predefined custom field slots.
    pub fn owns_custom_field(self, field_name: &str) -> bool {
        self.custom_fields()
            .iter()
            .any(|spec| same_semantic_field(field_name, spec.name))
    }
}

/// True when two custom field names refer to the same semantic slot across EN/JP/app aliases
/// (e.g. `"カード番号"` and `"Card Number"`, `"有効期限"` and `"Expiration"`).
pub fn same_semantic_field(a: &str, b: &str) -> bool {
    let na = normalize_field_name(a);
    let nb = normalize_field_name(b);
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let ra = semantic_field_rank(a);
    let rb = semantic_field_rank(b);
    ra == rb && ra.0 < 1000
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn template_id_round_trips_all_variants() {
        for tpl in EntryTemplate::ALL {
            assert_eq!(EntryTemplate::from_id(tpl.id()), Some(tpl));
        }
        assert_eq!(
            EntryTemplate::from_id("credit-card"),
            Some(EntryTemplate::CreditCard)
        );
        assert_eq!(EntryTemplate::from_id("unknown"), None);
    }

    #[test]
    fn template_custom_fields_have_distinct_semantic_ranks() {
        for tpl in EntryTemplate::ALL {
            let mut seen = HashSet::new();
            for spec in tpl.custom_fields() {
                let rank = semantic_field_rank(spec.name);
                assert!(
                    rank.0 < 1000,
                    "template {tpl:?} field `{}` should have a known semantic rank",
                    spec.name
                );
                assert!(
                    seen.insert(rank),
                    "template {tpl:?} has duplicate semantic rank {rank:?} for `{}`",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn missing_custom_fields_deduplicates_japanese_and_app_aliases() {
        let jp_card = vec![
            CustomField {
                name: "カード名義".into(),
                value: "TARO YAMADA".into(),
                protected: false,
            },
            CustomField {
                name: "カード番号".into(),
                value: "4532 1111 2222 3333".into(),
                protected: true,
            },
            CustomField {
                name: "有効期限".into(),
                value: "12/29".into(),
                protected: false,
            },
            CustomField {
                name: "セキュリティコード".into(),
                value: "123".into(),
                protected: true,
            },
        ];
        let missing = EntryTemplate::CreditCard.missing_custom_fields(&jp_card);
        let names: Vec<_> = missing.into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["PIN"]);

        let jp_bank = vec![
            CustomField {
                name: "銀行名".into(),
                value: "SMBC".into(),
                protected: false,
            },
            CustomField {
                name: "支店名".into(),
                value: "渋谷".into(),
                protected: false,
            },
            CustomField {
                name: "口座番号".into(),
                value: "1234567".into(),
                protected: true,
            },
        ];
        let missing_bank = EntryTemplate::BankAccount.missing_custom_fields(&jp_bank);
        let bank_names: Vec<_> = missing_bank.into_iter().map(|s| s.name).collect();
        assert_eq!(bank_names, vec!["Account Type", "Account Holder", "PIN"]);
    }

    #[test]
    fn merge_editor_custom_fields_places_missing_slots_in_natural_order() {
        let jp_card = vec![
            CustomField {
                name: "カード名義".into(),
                value: "TARO".into(),
                protected: false,
            },
            CustomField {
                name: "カード番号".into(),
                value: "4532 1111 2222 3333".into(),
                protected: true,
            },
            CustomField {
                name: "セキュリティコード".into(),
                value: "123".into(),
                protected: true,
            },
        ];
        let merged = EntryTemplate::CreditCard.merge_editor_custom_fields(jp_card);
        let names: Vec<_> = merged.iter().map(|r| r.field.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "カード名義",
                "カード番号",
                "Expiration",
                "セキュリティコード",
                "PIN",
            ]
        );
        assert_eq!(merged[2].placeholder, "MM/YY");
        assert!(merged[2].field.value.is_empty());
        assert_eq!(merged[3].field.value, "123");

        // Fresh templates must keep their exact canonical order (e.g. PIN stays last on BankAccount,
        // Issued/Expiry stay after Full Name & ID Number on Identity).
        for tpl in EntryTemplate::ALL {
            let fresh = tpl.merge_editor_custom_fields(Vec::new());
            let got: Vec<_> = fresh.iter().map(|r| r.field.name.as_str()).collect();
            let expected: Vec<_> = tpl.custom_fields().iter().map(|s| s.name).collect();
            assert_eq!(got, expected, "fresh template order mismatch for {tpl:?}");
        }

        // Partial JP Bank Account inserts Branch Name & Account Type before 口座番号, PIN last.
        let jp_bank = vec![
            CustomField {
                name: "銀行名".into(),
                value: "MUFG".into(),
                protected: false,
            },
            CustomField {
                name: "口座番号".into(),
                value: "1234567".into(),
                protected: true,
            },
        ];
        let merged_bank = EntryTemplate::BankAccount.merge_editor_custom_fields(jp_bank);
        let bank_names: Vec<_> = merged_bank.iter().map(|r| r.field.name.as_str()).collect();
        assert_eq!(
            bank_names,
            vec![
                "銀行名",
                "Branch Name",
                "Account Type",
                "口座番号",
                "Account Holder",
                "PIN",
            ]
        );
    }
}
