use std::collections::HashMap;

use chrono::NaiveDateTime;
use keepass::db::{EntryRef, GroupId, GroupRef, Value, fields};

use super::{Vault, is_additional_url_field, is_standard_field, natural_cmp, normalize_field_name};
use crate::passkey::is_passkey_field;

const MATCH_TIER_PREFIX: u8 = 0;
const MATCH_TIER_WORD_START: u8 = 1;
const MATCH_TIER_SUBSTRING: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentitySuggestion {
    pub value: String,
    pub count: usize,
    pub last_used: Option<NaiveDateTime>,
}

impl IdentitySuggestion {
    pub fn is_email(&self) -> bool {
        looks_like_email(&self.value)
    }
}

pub fn is_email_field_name(name: &str) -> bool {
    let norm = normalize_field_name(name);
    let is_secret_field =
        norm.contains("pass") || norm.contains("パスワード") || norm.contains("暗証");
    if is_secret_field {
        return false;
    }
    // Match whole words so "Voicemail" and "Mailing Address" are excluded.
    let words: Vec<&str> = norm.split_whitespace().collect();
    words.iter().any(|w| w.starts_with("email") || *w == "mail")
        || words
            .windows(2)
            .any(|pair| pair[0] == "e" && pair[1].starts_with("mail"))
        || norm.contains("メール")
}

fn looks_like_email(value: &str) -> bool {
    value
        .split_once('@')
        .is_some_and(|(local, domain)| !local.is_empty() && !domain.is_empty())
}

fn is_kdbx_field_reference(value: &str) -> bool {
    value.to_ascii_uppercase().contains("{REF:")
}

#[derive(Default)]
struct Tally {
    spellings: Vec<(String, usize)>,
    count: usize,
    last_used: Option<NaiveDateTime>,
}

impl Tally {
    fn record(&mut self, spelling: &str, last_used: Option<NaiveDateTime>) {
        self.count += 1;
        self.last_used = self.last_used.max(last_used);
        match self.spellings.iter_mut().find(|(s, _)| s == spelling) {
            Some((_, n)) => *n += 1,
            None => self.spellings.push((spelling.to_string(), 1)),
        }
    }

    fn most_common_spelling(&self) -> Option<String> {
        let mut best: Option<&(String, usize)> = None;
        for spelling in &self.spellings {
            if best.is_none_or(|b| spelling.1 > b.1) {
                best = Some(spelling);
            }
        }
        best.map(|(s, _)| s.clone())
    }
}

impl Vault {
    pub fn identity_suggestions(&self) -> Vec<IdentitySuggestion> {
        let skip = [self.recycle_bin_id(), self.archive_group_id()];
        let mut tallies: HashMap<String, Tally> = HashMap::new();
        collect_identities(self.db.root(), &skip, &mut tallies);

        let mut out: Vec<IdentitySuggestion> = tallies
            .into_values()
            .filter_map(|tally| {
                Some(IdentitySuggestion {
                    value: tally.most_common_spelling()?,
                    count: tally.count,
                    last_used: tally.last_used,
                })
            })
            .collect();
        out.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| b.last_used.cmp(&a.last_used))
                .then_with(|| natural_cmp(&a.value, &b.value))
                .then_with(|| a.value.cmp(&b.value))
        });
        out
    }
}

fn collect_entry_identities(entry: &EntryRef<'_>, tallies: &mut HashMap<String, Tally>) {
    let last_used = entry.times.last_modification.max(entry.times.last_access);
    let mut values: Vec<&str> = Vec::new();
    // Usernames count even when protected because list rows display them.
    if let Some(username) = entry.get(fields::USERNAME) {
        values.push(username.trim());
    }
    for (key, value) in entry.fields.iter() {
        if is_standard_field(key)
            || is_passkey_field(key)
            || is_additional_url_field(key)
            || !is_email_field_name(key)
        {
            continue;
        }
        if let Value::Unprotected(s) = value
            && looks_like_email(s.trim())
        {
            values.push(s.trim());
        }
    }

    let mut seen_keys: Vec<String> = Vec::with_capacity(values.len());
    for value in values {
        if value.is_empty() || is_kdbx_field_reference(value) {
            continue;
        }
        let key = if looks_like_email(value) {
            value.to_lowercase()
        } else {
            value.to_string()
        };
        if seen_keys.contains(&key) {
            continue;
        }
        tallies
            .entry(key.clone())
            .or_default()
            .record(value, last_used);
        seen_keys.push(key);
    }
}

fn collect_identities(
    group: GroupRef<'_>,
    skip: &[Option<GroupId>; 2],
    tallies: &mut HashMap<String, Tally>,
) {
    if skip.contains(&Some(group.id())) {
        return;
    }
    for entry in group.entries() {
        collect_entry_identities(&entry, tallies);
    }
    for sub in group.groups() {
        collect_identities(sub, skip, tallies);
    }
}

fn suggestion_match_tier(value_lower: &str, query_lower: &str) -> Option<u8> {
    if query_lower.is_empty() {
        return Some(MATCH_TIER_PREFIX);
    }
    if value_lower == query_lower {
        return None;
    }
    if value_lower.starts_with(query_lower) {
        Some(MATCH_TIER_PREFIX)
    } else if matches_after_delimiter(value_lower, query_lower) {
        Some(MATCH_TIER_WORD_START)
    } else if value_lower.contains(query_lower) {
        Some(MATCH_TIER_SUBSTRING)
    } else {
        None
    }
}

pub fn rank_identity_suggestions(
    pool: &[IdentitySuggestion],
    query: &str,
    emails_only: bool,
    limit: usize,
) -> Vec<String> {
    let query = query.trim().to_lowercase();
    let mut ranked: Vec<(u8, usize)> = pool
        .iter()
        .enumerate()
        .filter(|(_, s)| !emails_only || s.is_email())
        .filter_map(|(idx, s)| {
            let value = s.value.to_lowercase();
            suggestion_match_tier(&value, &query).map(|tier| (tier, idx))
        })
        .collect();
    ranked.sort();
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, idx)| pool[idx].value.clone())
        .collect()
}

fn matches_after_delimiter(value: &str, query: &str) -> bool {
    value.match_indices(query).any(|(pos, _)| {
        value[..pos]
            .chars()
            .next_back()
            .is_some_and(|c| matches!(c, '@' | '.' | '+' | '_' | '-' | ' '))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{CustomField, EntryDraft};

    fn login(username: &str, custom_fields: Vec<CustomField>) -> EntryDraft {
        EntryDraft {
            title: format!("Login {username}"),
            username: username.into(),
            password: "pw".into(),
            custom_fields,
            ..Default::default()
        }
    }

    fn field(name: &str, value: &str, protected: bool) -> CustomField {
        CustomField {
            name: name.into(),
            value: value.into(),
            protected,
        }
    }

    fn values(pool: &[IdentitySuggestion]) -> Vec<&str> {
        pool.iter().map(|s| s.value.as_str()).collect()
    }

    #[test]
    fn email_field_names() {
        for name in [
            "Email",
            "E-mail",
            "email_address",
            "Recovery Email",
            "Registered Email",
            "Mail",
            "メールアドレス",
            "登録メール",
        ] {
            assert!(is_email_field_name(name), "{name}");
        }
        for name in [
            "Email Password",
            "メールパスワード",
            "Phone",
            "Voicemail",
            "Mailing Address",
            "Username",
        ] {
            assert!(!is_email_field_name(name), "{name}");
        }
    }

    #[test]
    fn collects_usernames_and_email_fields_most_used_first() {
        let mut vault = Vault::new("x");
        vault.add_entry(login("me@gmail.com", vec![])).unwrap();
        vault.add_entry(login("Me@Gmail.com", vec![])).unwrap();
        vault.add_entry(login("me@gmail.com", vec![])).unwrap();
        vault.add_entry(login("admin", vec![])).unwrap();
        vault
            .add_entry(login(
                "admin",
                vec![
                    field("Email", "work@corp.example", false),
                    field("Recovery Email", "Me@gmail.com", false),
                    field("Backup Email", "secret@hidden.example", true),
                    field("Notes Email", "not an address", false),
                    field("Website", "https://x@y.example", false),
                ],
            ))
            .unwrap();
        vault.add_entry(login("", vec![])).unwrap();
        vault
            .add_entry(login("{REF:U@I:46C9B1FFBD4ABC4BBB260C6190BAD20C}", vec![]))
            .unwrap();

        let pool = vault.identity_suggestions();
        assert_eq!(
            values(&pool),
            ["me@gmail.com", "admin", "work@corp.example"],
            "{pool:?}"
        );
        assert_eq!(
            pool[0].count, 4,
            "case variants of one email are one identifier"
        );
        assert_eq!(pool[1].count, 2);
    }

    #[test]
    fn leaves_out_trash_and_archive() {
        let mut vault = Vault::new("x");
        vault.add_entry(login("active", vec![])).unwrap();
        let trashed = vault.add_entry(login("trashed", vec![])).unwrap();
        let archived = vault.add_entry(login("archived", vec![])).unwrap();
        vault.move_to_trash(trashed).unwrap();
        vault.archive_entry(archived).unwrap();

        assert_eq!(values(&vault.identity_suggestions()), ["active"]);
    }

    #[test]
    fn ranks_prefix_then_part_then_substring() {
        let pool: Vec<IdentitySuggestion> = [
            "yayugu@gmail.com",
            "dev.user@company.co.jp",
            "gmail-fan",
            "admin",
            "agm",
        ]
        .into_iter()
        .map(|v| IdentitySuggestion {
            value: v.into(),
            count: 1,
            last_used: None,
        })
        .collect();

        assert_eq!(
            rank_identity_suggestions(&pool, "gm", false, 6),
            ["gmail-fan", "yayugu@gmail.com", "agm"]
        );
        assert_eq!(
            rank_identity_suggestions(&pool, "GM", true, 6),
            ["yayugu@gmail.com"]
        );
        assert_eq!(
            rank_identity_suggestions(&pool, "user", false, 6),
            ["dev.user@company.co.jp"]
        );
        assert_eq!(
            rank_identity_suggestions(&pool, "", false, 2),
            ["yayugu@gmail.com", "dev.user@company.co.jp"]
        );
        assert!(rank_identity_suggestions(&pool, " Admin ", false, 6).is_empty());
        assert!(rank_identity_suggestions(&pool, "zzz", false, 6).is_empty());
    }
}
