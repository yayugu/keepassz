//! Internationalization (i18n) helpers, locale resolution, and domain localization.
//!
//! Translation files live under `crates/keepassz/locales/<lang>.yml` and are compiled into the
//! binary by `rust-i18n` with `"en"` as the fallback locale. Calling [`apply_locale`] keeps
//! KeePassZ's own strings, `gpui-component`'s built-in widget translations, and CJK font
//! fallbacks in sync without restarting the app.

use std::sync::RwLock;

use gpui_kit::SharedString;
use keepassz_auth::Method;
use keepassz_core::{
    EntryCategory, EntryTemplate, PasswordStrength, SortField, SyncBackendKind, SyncOutcome,
    VaultError,
};

/// Metadata for a UI language supported by KeePassZ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocaleInfo {
    /// Canonical BCP 47 locale tag matching `locales/<code>.yml`.
    pub code: &'static str,
    /// Native endonym displayed in the language picker regardless of the active UI language.
    pub native_name: &'static str,
}

/// All bundled UI languages in display order.
pub const SUPPORTED_LOCALES: &[LocaleInfo] = &[
    LocaleInfo {
        code: "en",
        native_name: "English",
    },
    LocaleInfo {
        code: "ja",
        native_name: "日本語",
    },
];

static ACTIVE_LOCALE: RwLock<&'static str> = RwLock::new("en");

/// Normalize a BCP 47 or POSIX locale string (e.g. `"ja_JP.UTF-8"`, `"ja-JP"`, `"en-US"`)
/// into a supported KeePassZ locale code, if available.
pub fn normalize_supported_locale(raw: &str) -> Option<&'static str> {
    let base = raw
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    if base.is_empty() {
        return None;
    }
    if let Some(exact) = SUPPORTED_LOCALES
        .iter()
        .find(|info| info.code.eq_ignore_ascii_case(&base))
    {
        return Some(exact.code);
    }
    let primary = base.split('-').next().unwrap_or("");
    SUPPORTED_LOCALES
        .iter()
        .find(|info| info.code.eq_ignore_ascii_case(primary))
        .map(|info| info.code)
}

/// Detect the OS UI locale tag (BCP 47 / POSIX), checking `sys-locale` first and falling back
/// to Unix environment variables (`LC_ALL`, `LC_MESSAGES`, `LANG`).
pub fn detect_system_locale_tag() -> Option<String> {
    if let Some(tag) = sys_locale::get_locale()
        && !tag.trim().is_empty()
        && !matches!(tag.trim(), "C" | "POSIX")
    {
        return Some(tag);
    }
    #[cfg(not(target_os = "windows"))]
    {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty() && !matches!(trimmed, "C" | "POSIX") {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

/// Resolve an optional persisted language preference (`None` = follow system) into a supported
/// locale code, defaulting to `"en"`.
pub fn resolve_locale(preference: Option<&str>) -> &'static str {
    if let Some(pref) = preference
        && let Some(code) = normalize_supported_locale(pref)
    {
        return code;
    }
    if let Some(sys) = detect_system_locale_tag()
        && let Some(code) = normalize_supported_locale(&sys)
    {
        return code;
    }
    "en"
}

/// Apply the UI language across `rust-i18n`, `gpui-component`, and CJK font fallbacks.
/// Returns the resolved canonical locale code (e.g. `"en"` or `"ja"`).
pub fn apply_locale(preference: Option<&str>) -> &'static str {
    let resolved = resolve_locale(preference);
    rust_i18n::set_locale(resolved);
    gpui_kit::component::set_locale(resolved);
    crate::theme::set_ui_locale_override(preference.and_then(normalize_supported_locale));
    if let Ok(mut guard) = ACTIVE_LOCALE.write() {
        *guard = resolved;
    }
    resolved
}

/// Currently active canonical locale code (e.g. `"en"`, `"ja"`).
#[cfg(test)]
pub fn active_locale() -> &'static str {
    ACTIVE_LOCALE.read().map(|g| *g).unwrap_or("en")
}

/// Look up a translation key as a GPUI [`SharedString`].
#[inline]
pub fn tr(key: &str) -> SharedString {
    SharedString::from(rust_i18n::t!(key).into_owned())
}

/// Look up a translation key as a [`String`].
#[inline]
pub fn ts(key: &str) -> String {
    rust_i18n::t!(key).into_owned()
}

/// Localized label for a built-in item template (used in New Item picker & Editor type switcher).
pub fn template_label(tpl: EntryTemplate) -> SharedString {
    tr(match tpl {
        EntryTemplate::Login => "template.login.label",
        EntryTemplate::CreditCard => "template.credit_card.label",
        EntryTemplate::Note => "template.note.label",
        EntryTemplate::Password => "template.password.label",
        EntryTemplate::Wifi => "template.wifi.label",
        EntryTemplate::BankAccount => "template.bank_account.label",
        EntryTemplate::License => "template.license.label",
        EntryTemplate::Identity => "template.identity.label",
    })
}

/// Compact localized label for an [`EntryCategory`] shown in the narrow Sidebar Categories list.
pub fn category_sidebar_label(cat: EntryCategory) -> SharedString {
    tr(match cat {
        EntryCategory::Login => "sidebar.category.login",
        EntryCategory::CreditCard => "sidebar.category.credit_card",
        EntryCategory::Note => "sidebar.category.note",
        EntryCategory::Password => "sidebar.category.password",
        EntryCategory::Wifi => "sidebar.category.wifi",
        EntryCategory::BankAccount => "sidebar.category.bank_account",
        EntryCategory::License => "sidebar.category.license",
        EntryCategory::Identity => "sidebar.category.identity",
        EntryCategory::Server => "sidebar.category.server",
    })
}

/// Compact localized label for a category icon in the Entry Icon Picker.
pub fn icon_category_label(icon_id: &str, fallback: &'static str) -> SharedString {
    match icon_id {
        "card" => tr("sidebar.category.credit_card"),
        "note" => tr("sidebar.category.note"),
        "password" => tr("sidebar.category.password"),
        "wifi" => tr("sidebar.category.wifi"),
        "server" => tr("sidebar.category.server"),
        "bank" => tr("sidebar.category.bank_account"),
        "id-card" => tr("sidebar.category.identity"),
        "license" => tr("sidebar.category.license"),
        _ => SharedString::from(fallback),
    }
}

/// Localized 1-line description for a template in the New Item picker.
pub fn template_description(tpl: EntryTemplate) -> SharedString {
    tr(match tpl {
        EntryTemplate::Login => "template.login.description",
        EntryTemplate::CreditCard => "template.credit_card.description",
        EntryTemplate::Note => "template.note.description",
        EntryTemplate::Password => "template.password.description",
        EntryTemplate::Wifi => "template.wifi.description",
        EntryTemplate::BankAccount => "template.bank_account.description",
        EntryTemplate::License => "template.license.description",
        EntryTemplate::Identity => "template.identity.description",
    })
}

/// Context-aware localized placeholder for the Editor's Title input.
pub fn template_title_placeholder(tpl: EntryTemplate) -> SharedString {
    tr(match tpl {
        EntryTemplate::Login => "template.login.title_placeholder",
        EntryTemplate::CreditCard => "template.credit_card.title_placeholder",
        EntryTemplate::Note => "template.note.title_placeholder",
        EntryTemplate::Password => "template.password.title_placeholder",
        EntryTemplate::Wifi => "template.wifi.title_placeholder",
        EntryTemplate::BankAccount => "template.bank_account.title_placeholder",
        EntryTemplate::License => "template.license.title_placeholder",
        EntryTemplate::Identity => "template.identity.title_placeholder",
    })
}

/// Context-aware localized placeholder for the standard Password input.
pub fn template_password_placeholder(tpl: EntryTemplate) -> SharedString {
    tr(match tpl {
        EntryTemplate::Wifi => "template.wifi.password_placeholder",
        EntryTemplate::Password => "template.password.password_placeholder",
        _ => "field.password",
    })
}

/// Display label for a KDBX custom field.
///
/// Built-in template field keys are kept canonical in English inside KDBX4 for interoperability
/// with KeePassXC and other clients, and mapped to localized labels only for display.
/// User-defined custom field names pass through unchanged.
pub fn custom_field_display_label(canonical_name: &str) -> SharedString {
    let key = match canonical_name {
        "Cardholder Name" | "Cardholder" => Some("field.cardholder_name"),
        "Card Number" => Some("field.card_number"),
        "Expiration" => Some("field.expiration"),
        "CVV" => Some("field.cvv"),
        "PIN" => Some("field.pin"),
        "Network Name" => Some("field.network_name"),
        "Security Type" => Some("field.security_type"),
        "Bank Name" => Some("field.bank_name"),
        "Branch Name" => Some("field.branch_name"),
        "Account Type" => Some("field.account_type"),
        "Account Number" => Some("field.account_number"),
        "Account Holder" => Some("field.account_holder"),
        "License Key" => Some("field.license_key"),
        "Licensed To" => Some("field.licensed_to"),
        "Registered Email" => Some("field.registered_email"),
        "Version" => Some("field.version"),
        "Full Name" => Some("field.full_name"),
        "ID Number" => Some("field.id_number"),
        "Issued Date" => Some("field.issued_date"),
        "Expiry Date" => Some("field.expiry_date"),
        "Email" => Some("field.email"),
        "Phone" => Some("field.phone"),
        "Recovery Code" => Some("field.recovery_code"),
        "Security Question" => Some("field.security_question"),
        "Security Answer" => Some("field.security_answer"),
        _ => None,
    };
    match key {
        Some(k) => tr(k),
        None => SharedString::from(canonical_name.to_string()),
    }
}

/// Localized editor placeholder for a built-in template custom field.
pub fn custom_field_placeholder(
    tpl: EntryTemplate,
    canonical_name: &str,
    fallback: &str,
) -> SharedString {
    let key = match (tpl, canonical_name) {
        (_, "Cardholder Name") => Some("field_placeholder.cardholder_name"),
        (_, "Card Number") => Some("field_placeholder.card_number"),
        (_, "Expiration") => Some("field_placeholder.expiration"),
        (_, "CVV") => Some("field_placeholder.cvv"),
        (EntryTemplate::CreditCard, "PIN") => Some("field_placeholder.card_pin"),
        (EntryTemplate::BankAccount, "PIN") => Some("field_placeholder.bank_pin"),
        (_, "Network Name") => Some("field_placeholder.network_name"),
        (_, "Security Type") => Some("field_placeholder.security_type"),
        (_, "Bank Name") => Some("field_placeholder.bank_name"),
        (_, "Branch Name") => Some("field_placeholder.branch_name"),
        (_, "Account Type") => Some("field_placeholder.account_type"),
        (_, "Account Number") => Some("field_placeholder.account_number"),
        (_, "Account Holder") => Some("field_placeholder.account_holder"),
        (_, "License Key") => Some("field_placeholder.license_key"),
        (_, "Licensed To") => Some("field_placeholder.licensed_to"),
        (_, "Registered Email") => Some("field_placeholder.registered_email"),
        (_, "Version") => Some("field_placeholder.version"),
        (_, "Full Name") => Some("field_placeholder.full_name"),
        (_, "ID Number") => Some("field_placeholder.id_number"),
        (_, "Issued Date") => Some("field_placeholder.issued_date"),
        (_, "Expiry Date") => Some("field_placeholder.expiry_date"),
        _ => None,
    };
    match key {
        Some(k) => tr(k),
        None => SharedString::from(fallback.to_string()),
    }
}

/// Localized label for a [`PasswordStrength`] level.
pub fn strength_label(strength: PasswordStrength) -> SharedString {
    tr(match strength {
        PasswordStrength::Empty => "strength.empty",
        PasswordStrength::Weak => "strength.weak",
        PasswordStrength::Fair => "strength.fair",
        PasswordStrength::Good => "strength.good",
        PasswordStrength::Strong => "strength.strong",
        PasswordStrength::Fantastic => "strength.fantastic",
    })
}

/// Localized label for a [`SortField`].
pub fn sort_field_label(sort: SortField) -> SharedString {
    tr(match sort {
        SortField::Title => "sort.title",
        SortField::Created => "sort.created",
        SortField::Modified => "sort.modified",
        SortField::FrequentlyUsed => "sort.frequently_used",
        SortField::RecentlyUsed => "sort.recently_used",
    })
}

/// Localized label for an OS authentication [`Method`].
pub fn auth_method_label(method: Method) -> SharedString {
    tr(match method {
        Method::Fingerprint => "auth.method.fingerprint",
        Method::SystemPassword => "auth.method.system_password",
        Method::TouchId => "auth.method.touch_id",
        Method::FaceId => "auth.method.face_id",
        Method::OpticId => "auth.method.optic_id",
        Method::MacPassword => "auth.method.mac_password",
        Method::WindowsHello => "auth.method.windows_hello",
    })
}

/// Localized display label for a [`SyncBackendKind`].
pub fn sync_backend_label(kind: SyncBackendKind) -> SharedString {
    tr(match kind {
        SyncBackendKind::Dropbox => "sync.backend.dropbox",
        SyncBackendKind::GoogleDrive => "sync.backend.google_drive",
        SyncBackendKind::OneDrive => "sync.backend.onedrive",
        SyncBackendKind::WebDav => "sync.backend.webdav",
    })
}

/// Localized summary text for a live [`SyncOutcome`].
pub fn sync_outcome_summary(outcome: &SyncOutcome) -> String {
    match outcome {
        SyncOutcome::UpToDate => ts("sync.outcome.up_to_date"),
        SyncOutcome::Uploaded => ts("sync.outcome.uploaded"),
        SyncOutcome::Pushed => ts("sync.outcome.pushed"),
        SyncOutcome::Pulled => ts("sync.outcome.pulled"),
        SyncOutcome::Merged { merged_events } => t_count(
            "sync.outcome.merged_one",
            "sync.outcome.merged_other",
            *merged_events,
        ),
    }
}

/// Localize a persisted `SyncState.last_summary` string (stored in English in config for
/// compatibility across language changes).
pub fn localize_sync_summary(raw: &str) -> String {
    match raw {
        "Up to date" => ts("sync.outcome.up_to_date"),
        "Uploaded initial vault" => ts("sync.outcome.uploaded"),
        "Pushed local changes" => ts("sync.outcome.pushed"),
        "Pulled remote changes" => ts("sync.outcome.pulled"),
        "Downloaded from cloud" => ts("sync.outcome.downloaded_from_cloud"),
        _ => {
            if let Some(rest) = raw.strip_prefix("Merged (")
                && let Some(num_str) = rest.strip_suffix(" changes)")
                && let Ok(count) = num_str.parse::<usize>()
            {
                return t_count(
                    "sync.outcome.merged_one",
                    "sync.outcome.merged_other",
                    count,
                );
            }
            raw.to_string()
        }
    }
}

/// Localized pluralized count for generic "1 X" / "N Xs" messages.
pub fn t_count(key_one: &str, key_other: &str, count: usize) -> String {
    if count == 1 {
        rust_i18n::t!(key_one, count = count).into_owned()
    } else {
        rust_i18n::t!(key_other, count = count).into_owned()
    }
}

/// Localized user-facing message for a [`VaultError`].
pub fn vault_error_message(err: &VaultError) -> String {
    match err {
        VaultError::ExternalChangeUnreadable(_) => ts("error.vault_external_change_unreadable"),
        VaultError::ExternalChangeRace => ts("error.vault_external_change_race"),
        _ => err.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;

    /// Parse our flat/nested `locales/<lang>.yml` catalog into dot-separated `key -> value` pairs.
    fn parse_locale_yaml(src: &str) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let mut stack: Vec<(usize, String)> = Vec::new();
        for (line_no, raw_line) in src.lines().enumerate() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = raw_line.len() - raw_line.trim_start_matches(' ').len();
            let Some((key_raw, val_raw)) = trimmed.split_once(':') else {
                panic!(
                    "line {}: expected `key: value`, got {:?}",
                    line_no + 1,
                    raw_line
                );
            };
            let key = key_raw.trim().to_string();
            let val = val_raw.trim();

            while stack
                .last()
                .is_some_and(|(prev_indent, _)| *prev_indent >= indent)
            {
                stack.pop();
            }

            if val.is_empty() {
                stack.push((indent, key));
            } else {
                let mut full_key = stack
                    .iter()
                    .map(|(_, seg)| seg.as_str())
                    .collect::<Vec<_>>();
                full_key.push(&key);
                let joined = full_key.join(".");
                let unquoted = val
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    .unwrap_or(val)
                    .replace("\\\"", "\"")
                    .replace("\\n", "\n");
                let prev = out.insert(joined.clone(), unquoted);
                assert!(
                    prev.is_none(),
                    "duplicate translation key `{joined}` at line {}",
                    line_no + 1
                );
            }
        }
        out
    }

    fn extract_placeholders(s: &str) -> BTreeSet<String> {
        let mut vars = BTreeSet::new();
        let bytes = s.as_bytes();
        let mut i = 0;
        while i + 2 < bytes.len() {
            if bytes[i] == b'%' && bytes[i + 1] == b'{' {
                if let Some(rel_end) = s[i + 2..].find('}') {
                    vars.insert(s[i + 2..i + 2 + rel_end].to_string());
                    i += 2 + rel_end + 1;
                    continue;
                }
            }
            i += 1;
        }
        vars
    }

    #[test]
    fn normalizes_locale_tags() {
        assert_eq!(normalize_supported_locale("en"), Some("en"));
        assert_eq!(normalize_supported_locale("en-US"), Some("en"));
        assert_eq!(normalize_supported_locale("en_GB.UTF-8"), Some("en"));
        assert_eq!(normalize_supported_locale("ja"), Some("ja"));
        assert_eq!(normalize_supported_locale("ja-JP"), Some("ja"));
        assert_eq!(normalize_supported_locale("ja_JP.UTF-8"), Some("ja"));
        assert_eq!(normalize_supported_locale("JA_jp"), Some("ja"));
        assert_eq!(normalize_supported_locale("fr_FR.UTF-8"), None);
        assert_eq!(normalize_supported_locale(""), None);
    }

    #[test]
    fn en_and_ja_catalogs_have_full_key_and_placeholder_parity() {
        let en = parse_locale_yaml(include_str!("../locales/en.yml"));
        let ja = parse_locale_yaml(include_str!("../locales/ja.yml"));

        assert!(!en.is_empty(), "en.yml should not be empty");
        assert!(!ja.is_empty(), "ja.yml should not be empty");

        let en_keys: BTreeSet<&String> = en.keys().collect();
        let ja_keys: BTreeSet<&String> = ja.keys().collect();

        let missing_in_ja: Vec<&String> = en_keys.difference(&ja_keys).copied().collect();
        let extra_in_ja: Vec<&String> = ja_keys.difference(&en_keys).copied().collect();
        assert!(
            missing_in_ja.is_empty(),
            "keys present in en.yml but missing from ja.yml: {missing_in_ja:?}"
        );
        assert!(
            extra_in_ja.is_empty(),
            "keys present in ja.yml but missing from en.yml: {extra_in_ja:?}"
        );

        for (key, en_val) in &en {
            let ja_val = &ja[key];
            assert!(
                !en_val.trim().is_empty(),
                "en.yml has empty value for `{key}`"
            );
            assert!(
                !ja_val.trim().is_empty(),
                "ja.yml has empty value for `{key}`"
            );

            let en_vars = extract_placeholders(en_val);
            let ja_vars = extract_placeholders(ja_val);
            assert_eq!(
                en_vars, ja_vars,
                "placeholder mismatch for `{key}`: en={en_val:?}, ja={ja_val:?}"
            );
        }
    }

    #[test]
    fn all_rust_i18n_keys_resolve_in_en_and_ja() {
        let en = parse_locale_yaml(include_str!("../locales/en.yml"));
        for locale in ["en", "ja"] {
            rust_i18n::set_locale(locale);
            for key in en.keys() {
                let resolved = rust_i18n::t!(key.as_str());
                assert_ne!(
                    resolved.as_ref(),
                    key.as_str(),
                    "key `{key}` failed to resolve in locale `{locale}`"
                );
            }
        }
        apply_locale(Some("ja"));
        assert_eq!(active_locale(), "ja");
        assert_eq!(custom_field_display_label("Card Number"), "カード番号");
        assert_eq!(custom_field_display_label("CustomUserKey"), "CustomUserKey");
        assert_eq!(localize_sync_summary("Up to date"), "最新です");
        assert_eq!(
            localize_sync_summary("Merged (3 changes)"),
            "マージ完了（3件の変更）"
        );

        apply_locale(Some("en"));
        assert_eq!(active_locale(), "en");
        assert_eq!(custom_field_display_label("Card Number"), "Card Number");
    }
}
