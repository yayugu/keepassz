use std::collections::HashSet;

// Look-alike characters (`0 O 1 l I |`) are omitted for readability.
const UPPERCASE: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const LOWERCASE: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
const DIGITS: &[u8] = b"23456789";
const SYMBOLS: &[u8] = b"!@#$%^&*()-_=+[]{};:,.<>?";

const DEFAULT_PASSWORD_LENGTH: usize = 20;
const MIN_PASSWORD_LENGTH: usize = 4;
const MAX_PASSWORD_LENGTH: usize = 128;

const DEFAULT_PASSPHRASE_WORDS: usize = 5;
const MIN_PASSPHRASE_WORDS: usize = 3;
const MAX_PASSPHRASE_WORDS: usize = 12;

const LOWERCASE_POOL_SIZE: f64 = 26.0;
const UPPERCASE_POOL_SIZE: f64 = 26.0;
const DIGIT_POOL_SIZE: f64 = 10.0;
const SYMBOL_POOL_SIZE: f64 = 32.0;
const MIN_UNIQUENESS_FACTOR: f64 = 0.4;
const MIN_NON_WEAK_LENGTH: f64 = 8.0;
const ENTROPY_FAIR_BITS: f64 = 36.0;
const ENTROPY_GOOD_BITS: f64 = 52.0;
const ENTROPY_STRONG_BITS: f64 = 72.0;
const ENTROPY_FANTASTIC_BITS: f64 = 96.0;

#[rustfmt::skip]
const WORDLIST: &[&str] = &[
    "acorn", "agate", "alder", "amber", "anchor", "anise", "anvil", "apex", "apricot", "arbor",
    "arrow", "aspen", "atlas", "aurora", "autumn", "badger", "bamboo", "banjo", "barley", "basalt",
    "beacon", "beaver", "belfry", "beryl", "birch", "bison", "bloom", "boulder", "breeze", "briar",
    "bridge", "brook", "cactus", "cairn", "canopy", "canyon", "caribou", "cedar", "chalet", "chalk",
    "cherry", "cider", "cinder", "citron", "clover", "cobalt", "comet", "compass", "condor", "copper",
    "coral", "cornet", "cosmos", "cougar", "cradle", "crane", "creek", "crest", "crimson", "crocus",
    "crystal", "cypress", "dagger", "dahlia", "dancer", "dawn", "delta", "desert", "dewdrop", "diadem",
    "dolphin", "domino", "dragon", "drift", "drizzle", "dune", "eagle", "ebony", "echo", "eclipse",
    "eddy", "egret", "elder", "elm", "ember", "emerald", "ermine", "estuary", "falcon", "fathom",
    "feather", "fennel", "fern", "fiddle", "fjord", "flame", "flint", "flora", "flute", "forest",
    "fossil", "foxglove", "fresco", "frost", "galaxy", "garnet", "gazelle", "gecko", "geyser", "ginger",
    "glacier", "glade", "glimmer", "granite", "griffin", "grove", "harbor", "harvest", "haven", "hazel",
    "heather", "helmet", "heron", "hickory", "horizon", "ibex", "icicle", "indigo", "inlet", "iris",
    "island", "ivory", "jackal", "jade", "jaguar", "jasmine", "jasper", "juniper", "kayak", "kestrel",
    "kettle", "kinglet", "lagoon", "lantern", "larch", "lark", "laurel", "lavender", "ledge", "lemur",
    "lichen", "lilac", "linden", "linnet", "lotus", "lynx", "magnet", "magpie", "maple", "marble",
    "marigold", "marmot", "meadow", "melody", "mercury", "mesa", "meteor", "mica", "minnow", "mirage",
    "monarch", "moonbeam", "mosaic", "moss", "mulberry", "mustang", "myrtle", "narwhal", "nebula", "nectar",
    "nettle", "nimbus", "nutmeg", "oasis", "obsidian", "ocelot", "ochre", "olive", "onyx", "opal",
    "orchard", "orchid", "oriole", "osprey", "otter", "owl", "oyster", "pagoda", "paladin", "panther",
    "papaya", "parable", "parchment", "pebble", "pelican", "peony", "pepper", "peregrine", "peridot", "petal",
    "pewter", "phoenix", "piccolo", "pigeon", "pillar", "pinecone", "plover", "plum", "polar", "poplar",
    "porpoise", "prairie", "prism", "puffin", "puma", "quartz", "quasar", "quince", "quiver", "rabbit",
    "raccoon", "radish", "rainbow", "rapids", "raven", "redwood", "reef", "ridge", "ripple", "river",
    "robin", "rosemary", "rowan", "ruby", "russet", "saffron", "sage", "salmon", "sandal", "sapphire",
    "savanna", "scarlet", "schooner", "sequoia", "serene", "shadow", "shell", "sherbet", "shimmer", "sierra",
    "silver", "skylark", "slate", "snowdrop", "solstice", "sonnet", "sorrel", "sparrow", "spectra", "spruce",
    "starling", "steeple", "stone", "stork", "summit", "sunbeam", "sundial", "swallow", "sycamore", "tamarind",
    "tanager", "tapestry", "tartan", "tempest", "terrace", "thistle", "thrush", "thunder", "thyme", "tiger",
    "timber", "topaz", "toucan", "trail", "trident", "trillium", "tundra", "tulip", "turbot", "turquoise",
    "twilight", "umber", "unicorn", "upland", "urchin", "valley", "velvet", "verbena", "vermilion", "vesper",
    "violet", "viola", "vireo", "voyager", "walnut", "walrus", "warbler", "waterfall", "wattle", "weasel",
    "whistle", "wildfire", "willow", "wisteria", "wombat", "woodlark", "wren", "yarrow", "yew", "zephyr",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordOptions {
    pub length: usize,
    pub uppercase: bool,
    pub lowercase: bool,
    pub digits: bool,
    pub symbols: bool,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: DEFAULT_PASSWORD_LENGTH,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassphraseOptions {
    pub word_count: usize,
    pub separator: String,
    pub capitalize: bool,
    pub include_number: bool,
}

impl Default for PassphraseOptions {
    fn default() -> Self {
        Self {
            word_count: DEFAULT_PASSPHRASE_WORDS,
            separator: "-".to_string(),
            capitalize: true,
            include_number: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PasswordStrength {
    Empty,
    Weak,
    Fair,
    Good,
    Strong,
    Fantastic,
}

impl PasswordStrength {
    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "Empty",
            Self::Weak => "Weak",
            Self::Fair => "Fair",
            Self::Good => "Good",
            Self::Strong => "Strong",
            Self::Fantastic => "Fantastic",
        }
    }
}

fn random_below(upper: usize) -> usize {
    assert!(upper > 0);
    let upper_u64 = upper as u64;
    let rejection_limit = u64::MAX - (u64::MAX % upper_u64);
    let mut buf = [0u8; 8];
    loop {
        getrandom::fill(&mut buf).expect("OS CSPRNG failure");
        let n = u64::from_le_bytes(buf);
        if n < rejection_limit {
            return (n % upper_u64) as usize;
        }
    }
}

fn enabled_charsets(opts: &PasswordOptions) -> Vec<&'static [u8]> {
    let mut sets: Vec<&'static [u8]> = Vec::new();
    if opts.uppercase {
        sets.push(UPPERCASE);
    }
    if opts.lowercase {
        sets.push(LOWERCASE);
    }
    if opts.digits {
        sets.push(DIGITS);
    }
    if opts.symbols {
        sets.push(SYMBOLS);
    }
    if sets.is_empty() {
        sets.push(LOWERCASE);
    }
    sets
}

fn fisher_yates_shuffle(bytes: &mut [u8]) {
    for i in (1..bytes.len()).rev() {
        let j = random_below(i + 1);
        bytes.swap(i, j);
    }
}

pub fn generate_password(opts: &PasswordOptions) -> String {
    let length = opts.length.clamp(MIN_PASSWORD_LENGTH, MAX_PASSWORD_LENGTH);
    let sets = enabled_charsets(opts);
    let pool: Vec<u8> = sets.iter().flat_map(|s| s.iter().copied()).collect();
    let mut chars: Vec<u8> = Vec::with_capacity(length);

    for set in &sets {
        if chars.len() < length && !set.is_empty() {
            chars.push(set[random_below(set.len())]);
        }
    }
    while chars.len() < length {
        chars.push(pool[random_below(pool.len())]);
    }
    fisher_yates_shuffle(&mut chars);

    String::from_utf8(chars).expect("ASCII charset is valid UTF-8")
}

pub fn generate_passphrase(opts: &PassphraseOptions) -> String {
    let count = opts
        .word_count
        .clamp(MIN_PASSPHRASE_WORDS, MAX_PASSPHRASE_WORDS);
    let mut words: Vec<String> = Vec::with_capacity(count);
    let cap_index = opts.capitalize.then(|| random_below(count));
    let num_index = opts.include_number.then(|| random_below(count));

    for i in 0..count {
        let raw = WORDLIST[random_below(WORDLIST.len())];
        let mut word = if cap_index == Some(i) {
            raw.to_ascii_uppercase()
        } else {
            raw.to_string()
        };

        if num_index == Some(i) {
            let digit = random_below(10);
            word.push_str(&digit.to_string());
        }
        words.push(word);
    }

    words.join(&opts.separator)
}

pub fn estimate_strength(password: &str) -> PasswordStrength {
    if password.is_empty() {
        return PasswordStrength::Empty;
    }

    let mut has_lower = false;
    let mut has_upper = false;
    let mut has_digit = false;
    let mut has_symbol = false;
    let mut unique_chars = HashSet::new();

    for ch in password.chars() {
        unique_chars.insert(ch);
        if ch.is_ascii_lowercase() {
            has_lower = true;
        } else if ch.is_ascii_uppercase() {
            has_upper = true;
        } else if ch.is_ascii_digit() {
            has_digit = true;
        } else {
            has_symbol = true;
        }
    }

    let mut pool: f64 = 0.0;
    if has_lower {
        pool += LOWERCASE_POOL_SIZE;
    }
    if has_upper {
        pool += UPPERCASE_POOL_SIZE;
    }
    if has_digit {
        pool += DIGIT_POOL_SIZE;
    }
    if has_symbol {
        pool += SYMBOL_POOL_SIZE;
    }

    let len = password.chars().count() as f64;
    let uniqueness_factor = (unique_chars.len() as f64 / len).clamp(MIN_UNIQUENESS_FACTOR, 1.0);
    let entropy_bits = len * pool.max(1.0).log2() * uniqueness_factor;

    if entropy_bits < ENTROPY_FAIR_BITS || len < MIN_NON_WEAK_LENGTH {
        PasswordStrength::Weak
    } else if entropy_bits < ENTROPY_GOOD_BITS {
        PasswordStrength::Fair
    } else if entropy_bits < ENTROPY_STRONG_BITS {
        PasswordStrength::Good
    } else if entropy_bits < ENTROPY_FANTASTIC_BITS {
        PasswordStrength::Strong
    } else {
        PasswordStrength::Fantastic
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_requested_length_and_classes() {
        let opts = PasswordOptions {
            length: 24,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
        };
        let pw = generate_password(&opts);
        assert_eq!(pw.len(), 24);
        assert!(pw.chars().any(|c| c.is_ascii_uppercase()));
        assert!(pw.chars().any(|c| c.is_ascii_lowercase()));
        assert!(pw.chars().any(|c| c.is_ascii_digit()));
        assert!(pw.chars().any(|c| SYMBOLS.contains(&(c as u8))));
        assert!(!pw.bytes().any(|b| b"0O1lI|".contains(&b)));
        assert!(estimate_strength(&pw) >= PasswordStrength::Strong);
    }

    #[test]
    fn charsets_leave_out_look_alike_characters() {
        for set in [UPPERCASE, LOWERCASE, DIGITS, SYMBOLS] {
            assert!(!set.iter().any(|b| b"0O1lI|".contains(b)));
        }
    }

    #[test]
    fn generates_passphrase_with_separator() {
        let opts = PassphraseOptions {
            word_count: 5,
            separator: "-".into(),
            capitalize: true,
            include_number: true,
        };
        let phrase = generate_passphrase(&opts);
        let parts: Vec<&str> = phrase.split('-').collect();
        assert_eq!(parts.len(), 5);
        let upper_words = parts
            .iter()
            .filter(|w| {
                w.chars()
                    .filter(|c| c.is_ascii_alphabetic())
                    .all(|c| c.is_ascii_uppercase())
            })
            .count();
        let lower_words = parts
            .iter()
            .filter(|w| {
                w.chars()
                    .filter(|c| c.is_ascii_alphabetic())
                    .all(|c| c.is_ascii_lowercase())
            })
            .count();
        assert_eq!(upper_words, 1);
        assert_eq!(lower_words, 4);
        assert!(phrase.chars().any(|c| c.is_ascii_digit()));
        assert!(estimate_strength(&phrase) >= PasswordStrength::Strong);
    }

    #[test]
    fn generates_lowercase_passphrase_without_number() {
        let opts = PassphraseOptions {
            word_count: 4,
            separator: ".".into(),
            capitalize: false,
            include_number: false,
        };
        let phrase = generate_passphrase(&opts);
        let parts: Vec<&str> = phrase.split('.').collect();
        assert_eq!(parts.len(), 4);
        assert!(
            parts
                .iter()
                .all(|w| w.chars().all(|c| c.is_ascii_lowercase()))
        );
        assert!(!phrase.chars().any(|c| c.is_ascii_digit()));
    }

    #[test]
    fn estimates_strength_buckets() {
        assert_eq!(estimate_strength(""), PasswordStrength::Empty);
        assert_eq!(estimate_strength("123456"), PasswordStrength::Weak);
        assert_eq!(estimate_strength("password12"), PasswordStrength::Fair);
        assert!(estimate_strength("Tr0ub4dor&3!ExtraStrong99") >= PasswordStrength::Strong);
    }
}
