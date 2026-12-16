//! Payment card data for browser autofill, read from a Credit Card entry's custom fields.
//!
//! Card entries keep their data in ordinary KDBX `<String>` fields whose names vary by app and
//! language (`Card Number`, `カード番号`, `Expiration`, `有効期限`, `MM/YY` values or separate
//! month / year fields). This module reduces them to the parts a checkout form asks for.

use serde_json::{Value, json};

use crate::entry_icon::{detect_card_brand_icon, is_card_number_field};
use crate::vault::{CustomField, normalize_field_name, semantic_field_rank};

/// What a checkout form can be filled with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CardFill {
    pub holder: String,
    /// Digits only.
    pub number: String,
    /// `01`..`12`, or empty when unknown.
    pub exp_month: String,
    /// Four digits, or empty when unknown.
    pub exp_year: String,
    pub cvv: String,
    /// `visa`, `mastercard`, `amex`, `jcb`, `diners`, `discover`, `unionpay`, or empty.
    pub brand: String,
}

impl CardFill {
    pub fn last4(&self) -> &str {
        let n = self.number.len();
        &self.number[n.saturating_sub(4)..]
    }

    /// JSON for the extension. Without `include_secret`, the number and CVV stay out (the last
    /// four digits are shown in lists, like a printed receipt).
    pub fn to_json(&self, include_secret: bool) -> Value {
        json!({
            "holder": self.holder,
            "number": if include_secret { self.number.as_str() } else { "" },
            "last4": self.last4(),
            "expMonth": self.exp_month,
            "expYear": self.exp_year,
            "cvv": if include_secret { self.cvv.as_str() } else { "" },
            "brand": self.brand,
        })
    }
}

fn ascii_digits(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32).unwrap_or(c),
            other => other,
        })
        .collect()
}

fn digits_only(raw: &str) -> String {
    ascii_digits(raw)
        .chars()
        .filter(char::is_ascii_digit)
        .collect()
}

fn names_month(norm: &str) -> bool {
    norm.split_whitespace()
        .any(|w| matches!(w, "month" | "mm" | "mon"))
        || norm.contains('月')
}

fn names_year(norm: &str) -> bool {
    norm.split_whitespace()
        .any(|w| matches!(w, "year" | "yy" | "yyyy"))
        || norm.contains('年')
}

fn names_expiry(norm: &str) -> bool {
    norm.split_whitespace()
        .any(|w| w.starts_with("exp") || w == "valid")
        || norm.contains("有効期限")
        || norm.contains("期限")
}

fn parse_month(raw: &str) -> Option<u32> {
    raw.parse::<u32>().ok().filter(|m| (1..=12).contains(m))
}

fn parse_year(raw: &str) -> Option<u32> {
    let y = raw.parse::<u32>().ok()?;
    match raw.len() {
        2 => Some(2000 + y),
        4 if (2000..=2099).contains(&y) => Some(y),
        _ => None,
    }
}

/// `(month, four-digit year)` from the usual ways an expiry is written: `03/27`, `03/2027`,
/// `0327`, `2027-03`, `202703` (1Password export), `2027年3月`, `2027-03-31`.
pub fn parse_expiry(raw: &str) -> Option<(u32, u32)> {
    let s = ascii_digits(raw);
    let groups: Vec<&str> = s
        .split(|c: char| !c.is_ascii_digit())
        .filter(|g| !g.is_empty())
        .collect();
    let (month, year) = match groups.as_slice() {
        [one] if one.len() == 4 => (&one[..2], &one[2..]),
        [one] if one.len() == 6 => {
            let yyyymm = one.starts_with("20") && parse_month(&one[4..]).is_some();
            if yyyymm {
                (&one[4..], &one[..4])
            } else {
                (&one[..2], &one[2..])
            }
        }
        [a, b] if a.len() == 4 => (*b, *a),
        [a, b] => (*a, *b),
        [a, b, _] if a.len() == 4 => (*b, *a),
        [a, _, c] if c.len() == 4 => (*a, *c),
        _ => return None,
    };
    Some((parse_month(month)?, parse_year(year)?))
}

fn brand_from_name(raw: &str) -> &'static str {
    let lower = raw.to_lowercase();
    if lower.contains("visa") {
        "visa"
    } else if lower.contains("master") {
        "mastercard"
    } else if lower.contains("amex") || lower.contains("american express") {
        "amex"
    } else if lower.contains("jcb") {
        "jcb"
    } else if lower.contains("diners") {
        "diners"
    } else if lower.contains("discover") {
        "discover"
    } else if lower.contains("union") || lower.contains("銀聯") {
        "unionpay"
    } else {
        ""
    }
}

fn brand_from_number(digits: &str) -> &'static str {
    match detect_card_brand_icon(digits) {
        "card-visa" => return "visa",
        "card-mastercard" => return "mastercard",
        "card-amex" => return "amex",
        "card-jcb" => return "jcb",
        _ => {}
    }
    let p2 = digits.get(..2).and_then(|p| p.parse::<u32>().ok());
    let p3 = digits.get(..3).and_then(|p| p.parse::<u32>().ok());
    if matches!(p2, Some(36 | 38 | 39)) || p3.is_some_and(|p| (300..=305).contains(&p)) {
        "diners"
    } else if digits.starts_with("6011") || digits.starts_with("65") {
        "discover"
    } else if digits.starts_with("62") {
        "unionpay"
    } else {
        ""
    }
}

/// Card parts of a Credit Card entry, or `None` when it has no card number.
pub fn card_fill(fields: &[CustomField]) -> Option<CardFill> {
    let mut card = CardFill::default();
    let mut brand_text = String::new();
    let mut expiry = String::new();
    for cf in fields {
        let value = cf.value.trim();
        if value.is_empty() {
            continue;
        }
        let norm = normalize_field_name(&cf.name);
        if names_expiry(&norm) && names_month(&norm) {
            if let Some(m) = parse_month(&digits_only(value)) {
                card.exp_month = format!("{m:02}");
            }
            continue;
        }
        if names_expiry(&norm) && names_year(&norm) {
            if let Some(y) = parse_year(&digits_only(value)) {
                card.exp_year = y.to_string();
            }
            continue;
        }
        match semantic_field_rank(&cf.name).0 {
            10 if card.holder.is_empty() => card.holder = value.to_string(),
            20 if brand_text.is_empty() => brand_text = value.to_string(),
            30 if card.number.is_empty() => {
                let digits = digits_only(value);
                if (12..=19).contains(&digits.len()) {
                    card.number = digits;
                }
            }
            40 if expiry.is_empty() => expiry = value.to_string(),
            45 if card.cvv.is_empty() => card.cvv = digits_only(value),
            _ if card.number.is_empty() && is_card_number_field(&cf.name, value) => {
                card.number = digits_only(value);
            }
            _ => {}
        }
    }
    if card.number.is_empty() {
        return None;
    }
    if let Some((m, y)) = parse_expiry(&expiry) {
        if card.exp_month.is_empty() {
            card.exp_month = format!("{m:02}");
        }
        if card.exp_year.is_empty() {
            card.exp_year = y.to_string();
        }
    }
    card.brand = match brand_from_name(&brand_text) {
        "" => brand_from_number(&card.number),
        named => named,
    }
    .to_string();
    Some(card)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, value: &str) -> CustomField {
        CustomField {
            name: name.into(),
            value: value.into(),
            protected: false,
        }
    }

    #[test]
    fn expiry_formats() {
        for (raw, want) in [
            ("03/27", (3, 2027)),
            ("3/27", (3, 2027)),
            ("03 / 2027", (3, 2027)),
            ("0327", (3, 2027)),
            ("2027-03", (3, 2027)),
            ("202703", (3, 2027)),
            ("032027", (3, 2027)),
            ("2027年3月", (3, 2027)),
            ("3月/2027年", (3, 2027)),
            ("０３／２７", (3, 2027)),
            ("2027-03-31", (3, 2027)),
        ] {
            assert_eq!(parse_expiry(raw), Some(want), "{raw}");
        }
        for raw in ["", "13/27", "abc", "3", "03/1999"] {
            assert_eq!(parse_expiry(raw), None, "{raw}");
        }
    }

    #[test]
    fn keepassz_template_fields() {
        let card = card_fill(&[
            field("Cardholder Name", "TARO YAMADA"),
            field("Card Number", "4532 0151 1283 0366"),
            field("Expiration", "07/29"),
            field("CVV", "123"),
            field("PIN", "9999"),
        ])
        .unwrap();
        assert_eq!(
            card,
            CardFill {
                holder: "TARO YAMADA".into(),
                number: "4532015112830366".into(),
                exp_month: "07".into(),
                exp_year: "2029".into(),
                cvv: "123".into(),
                brand: "visa".into(),
            }
        );
        assert_eq!(card.last4(), "0366");
        let public = card.to_json(false);
        assert_eq!(public["number"], "");
        assert_eq!(public["cvv"], "");
        assert_eq!(public["last4"], "0366");
    }

    #[test]
    fn japanese_and_split_expiry_fields() {
        let card = card_fill(&[
            field("カード名義", "HANAKO SATO"),
            field("カード番号", "3530-1113-3330-0000"),
            field("有効期限（月）", "4"),
            field("有効期限（年）", "2030"),
            field("セキュリティコード", "４５６"),
        ])
        .unwrap();
        assert_eq!(card.number, "3530111333300000");
        assert_eq!(
            (card.exp_month.as_str(), card.exp_year.as_str()),
            ("04", "2030")
        );
        assert_eq!(card.cvv, "456");
        assert_eq!(card.brand, "jcb");
        assert_eq!(card.holder, "HANAKO SATO");

        let card = card_fill(&[
            field("Exp Month", "11"),
            field("Exp Year", "31"),
            field("number", "378282246310005"),
            field("Brand", "American Express"),
        ])
        .unwrap();
        assert_eq!(
            (card.exp_month.as_str(), card.exp_year.as_str()),
            ("11", "2031")
        );
        assert_eq!(card.brand, "amex");
    }

    #[test]
    fn no_number_no_card() {
        assert_eq!(
            card_fill(&[field("Cardholder Name", "X"), field("CVV", "1")]),
            None
        );
    }
}
