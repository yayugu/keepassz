//! Account identifier suggestions (usernames and email addresses) for the entry editor.
//!
//! The editor offers the usernames and email addresses already used across the vault while the
//! user fills a Username or email field, most used first, like 1Password's username dropdown.

use std::collections::HashMap;

use chrono::NaiveDateTime;
use keepass::db::{GroupId, GroupRef, Value, fields};

use super::{Vault, is_additional_url_field, is_standard_field, natural_cmp, normalize_field_name};
use crate::passkey::is_passkey_field;

/// A username or email address already used in the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentitySuggestion {
    pub value: String,
    /// Number of active entries using it.
    pub count: usize,
    /// Latest modification or access among those entries.
    pub last_used: Option<NaiveDateTime>,
}

impl IdentitySuggestion {
    pub fn is_email(&self) -> bool {
        looks_like_email(&self.value)
    }
}

/// True when a custom field name means an email address (`Email`, `E-mail`, `Recovery Email`,
/// `Registered Email`, `メールアドレス`, ...), but not a password for one (`Email Password`).
pub fn is_email_field_name(name: &str) -> bool {
    let norm = normalize_field_name(name);
    if norm.contains("pass") || norm.contains("パスワード") || norm.contains("暗証") {
        return false;
    }
    // Whole words only, so `Voicemail` or `Mailing Address` don't count.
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

/// Field references (`{REF:U@I:...}`) resolve to another entry's value; never suggest them.
fn is_field_reference(value: &str) -> bool {
    value.to_ascii_uppercase().contains("{REF:")
}

#[derive(Default)]
struct Tally {
    /// Spellings seen for this identifier with their counts; emails differing only in case
    /// are one identifier, shown in their most used spelling.
    spellings: Vec<(String, usize)>,
    count: usize,
    last_used: Option<NaiveDateTime>,
}

impl Vault {
    /// Usernames and unprotected email-field values of active entries (Trash and Archive are
    /// left out), most used first, then most recently used.
    pub fn identity_suggestions(&self) -> Vec<IdentitySuggestion> {
        let skip = [self.recycle_bin_id(), self.archive_group_id()];
        let mut tallies: HashMap<String, Tally> = HashMap::new();
        collect_identities(self.db.root(), &skip, &mut tallies);

        let mut out: Vec<IdentitySuggestion> = tallies
            .into_values()
            .filter_map(|tally| {
                let mut best: Option<&(String, usize)> = None;
                for spelling in &tally.spellings {
                    if best.is_none_or(|b| spelling.1 > b.1) {
                        best = Some(spelling);
                    }
                }
                Some(IdentitySuggestion {
                    value: best?.0.clone(),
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

fn collect_identities(
    group: GroupRef<'_>,
    skip: &[Option<GroupId>; 2],
    tallies: &mut HashMap<String, Tally>,
) {
    if skip.contains(&Some(group.id())) {
        return;
    }
    for entry in group.entries() {
        let last_used = entry.times.last_modification.max(entry.times.last_access);
        let mut values: Vec<&str> = Vec::new();
        // Usernames count even when memory-protected: the app shows them in every list row.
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
            if value.is_empty() || is_field_reference(value) {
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
            let tally = tallies.entry(key.clone()).or_default();
            seen_keys.push(key);
            tally.count += 1;
            tally.last_used = tally.last_used.max(last_used);
            match tally.spellings.iter_mut().find(|(s, _)| s == value) {
                Some((_, n)) => *n += 1,
                None => tally.spellings.push((value.to_string(), 1)),
            }
        }
    }
    for sub in group.groups() {
        collect_identities(sub, skip, tallies);
    }
}

/// Up to `limit` values from `pool` (already sorted by [`Vault::identity_suggestions`]) matching
/// what the user typed, case-insensitively: values starting with it first, then values where it
/// starts a part (after `@ . + _ -` or a space), then any other containing it. An empty query
/// returns the most used values. A value equal to the query is left out, as is anything but an
/// email address when `emails_only`.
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
            if query.is_empty() {
                return Some((0, idx));
            }
            let value = s.value.to_lowercase();
            if value == query {
                return None;
            }
            let tier = if value.starts_with(&query) {
                0
            } else if starts_a_part(&value, &query) {
                1
            } else if value.contains(&query) {
                2
            } else {
                return None;
            };
            Some((tier, idx))
        })
        .collect();
    ranked.sort();
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, idx)| pool[idx].value.clone())
        .collect()
}

fn starts_a_part(value: &str, query: &str) -> bool {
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
