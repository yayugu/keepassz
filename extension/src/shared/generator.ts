import type { PasswordStrength } from "./types";
import { WORDLIST } from "./wordlist";

/**
 * Password generator for every extension surface (popup, field suggestions, context menu).
 * It runs locally, so it works the same whether KeePassZ is connected, locked or closed.
 */

export interface GeneratorOptions {
  mode: "random" | "passphrase";
  length: number;
  upper: boolean;
  lower: boolean;
  digits: boolean;
  symbols: boolean;
  words: number;
  separator: string;
  capitalize: boolean;
  /** Passphrase only; independent of the random mode's `digits`. */
  wordNumber: boolean;
}

export const DEFAULT_GENERATOR_OPTIONS: GeneratorOptions = {
  mode: "random",
  length: 20,
  upper: true,
  lower: true,
  digits: true,
  symbols: true,
  words: 5,
  separator: "-",
  capitalize: true,
  wordNumber: true,
};

export const LENGTH_RANGE = { min: 8, max: 64 } as const;
export const WORDS_RANGE = { min: 3, max: 10 } as const;
export const SEPARATORS = ["-", "_", ".", " "] as const;

// Same sets as the desktop app: look-alikes (0 O 1 l I |) are left out.
const UPPER = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const LOWER = "abcdefghijkmnopqrstuvwxyz";
const DIGITS = "23456789";
const SYMBOLS = "!@#$%^&*()-_=+[]{};:,.<>?";
const AMBIGUOUS = new Set("0O1lI|");

const clamp = (n: number, min: number, max: number) => Math.min(max, Math.max(min, n));

export function normalizeGeneratorOptions(raw: unknown): GeneratorOptions {
  const o = (raw && typeof raw === "object" ? raw : {}) as Partial<Record<keyof GeneratorOptions, unknown>>;
  const d = DEFAULT_GENERATOR_OPTIONS;
  const bool = (v: unknown, fallback: boolean) => (typeof v === "boolean" ? v : fallback);
  const int = (v: unknown, fallback: number, range: { min: number; max: number }) =>
    typeof v === "number" && Number.isFinite(v) ? clamp(Math.round(v), range.min, range.max) : fallback;
  const next: GeneratorOptions = {
    mode: o.mode === "passphrase" ? "passphrase" : "random",
    length: int(o.length, d.length, LENGTH_RANGE),
    upper: bool(o.upper, d.upper),
    lower: bool(o.lower, d.lower),
    digits: bool(o.digits, d.digits),
    symbols: bool(o.symbols, d.symbols),
    words: int(o.words, d.words, WORDS_RANGE),
    separator: SEPARATORS.find((s) => s === o.separator) ?? d.separator,
    capitalize: bool(o.capitalize, d.capitalize),
    wordNumber: bool(o.wordNumber, d.wordNumber),
  };
  if (!next.upper && !next.lower && !next.digits && !next.symbols) next.lower = true;
  return next;
}

const KEY_OPTIONS = "kpz_generator_options";

export async function loadGeneratorOptions(): Promise<GeneratorOptions> {
  const data = await chrome.storage.local.get(KEY_OPTIONS);
  return normalizeGeneratorOptions(data[KEY_OPTIONS]);
}

export async function saveGeneratorOptions(options: GeneratorOptions): Promise<void> {
  await chrome.storage.local.set({ [KEY_OPTIONS]: normalizeGeneratorOptions(options) });
}

// ---------------------------------------------------------------------------
// Site requirements: maxlength/minlength, `passwordrules` and `pattern`.

export interface FieldRules {
  minLength?: number;
  maxLength?: number;
  /** `passwordrules` "required:" classes; each needs at least one character. */
  required?: string[];
  /** Union of every character the site accepts, when `passwordrules` limits it. */
  allowed?: string;
  maxConsecutive?: number;
  /** HTML `pattern`, matched against the whole value. */
  pattern?: string;
}

const RULE_CLASSES: Record<string, string> = {
  upper: UPPER,
  lower: LOWER,
  digit: DIGITS,
  special: SYMBOLS,
  "ascii-printable": UPPER + LOWER + DIGITS + SYMBOLS,
  unicode: UPPER + LOWER + DIGITS + SYMBOLS,
};

function parseRuleClasses(value: string): string[] {
  const out: string[] = [];
  let i = 0;
  while (i < value.length) {
    const ch = value[i];
    if (ch === "[") {
      // A custom class: literal characters up to the closing bracket (a leading "]" is literal).
      let j = i + 1;
      let chars = "";
      if (value[j] === "]") chars += value[j++];
      while (j < value.length) {
        // "]]" keeps a literal bracket inside the class.
        if (value[j] === "]" && value[j + 1] !== "]") break;
        chars += value[j++];
      }
      const usable = [...new Set(chars)].filter((c) => !AMBIGUOUS.has(c)).join("");
      if (usable || chars) out.push(usable || chars);
      i = j + 1;
    } else if (/[a-z]/i.test(ch)) {
      let j = i;
      while (j < value.length && /[a-z-]/i.test(value[j])) j++;
      const cls = RULE_CLASSES[value.slice(i, j).toLowerCase()];
      if (cls) out.push(cls);
      i = j;
    } else {
      i++;
    }
  }
  return out;
}

/** Parses the WHATWG/Apple `passwordrules` attribute. Unknown properties are ignored. */
export function parsePasswordRules(text: string): FieldRules {
  const rules: FieldRules = {};
  const required: string[] = [];
  let allowed = "";
  let limitsChars = false;
  for (const part of text.split(";")) {
    const idx = part.indexOf(":");
    if (idx < 0) continue;
    const name = part.slice(0, idx).trim().toLowerCase();
    const value = part.slice(idx + 1).trim();
    if (name === "required" || name === "allowed") {
      const classes = parseRuleClasses(value);
      if (!classes.length) continue;
      limitsChars = true;
      if (name === "required") required.push(classes.join(""));
      allowed += classes.join("");
    } else if (name === "minlength" || name === "maxlength" || name === "max-consecutive") {
      const n = Number.parseInt(value, 10);
      if (!Number.isFinite(n) || n <= 0) continue;
      if (name === "minlength") rules.minLength = n;
      else if (name === "maxlength") rules.maxLength = n;
      else rules.maxConsecutive = n;
    }
  }
  if (required.length) rules.required = required;
  if (limitsChars) rules.allowed = [...new Set(allowed)].join("");
  return rules;
}

/** Requirements of a new-password field and its confirmation field. */
export function fieldRulesFor(inputs: (HTMLInputElement | null | undefined)[]): FieldRules {
  let rules: FieldRules = {};
  for (const input of inputs) {
    if (!input) continue;
    const attr = input.getAttribute("passwordrules");
    if (attr) rules = { ...parsePasswordRules(attr), ...rules };
    if (input.maxLength > 0) rules.maxLength = Math.min(rules.maxLength ?? Infinity, input.maxLength);
    if (input.minLength > 0) rules.minLength = Math.max(rules.minLength ?? 0, input.minLength);
    if (input.pattern && !rules.pattern) rules.pattern = input.pattern;
  }
  return rules;
}

function patternMatcher(pattern: string | undefined): ((value: string) => boolean) | null {
  if (!pattern) return null;
  for (const flags of ["v", "u"]) {
    try {
      const re = new RegExp(`^(?:${pattern})$`, flags);
      return (value) => re.test(value);
    } catch {
      // An invalid pattern is ignored by the browser too.
    }
  }
  return null;
}

// ---------------------------------------------------------------------------
// Generation

/** Uniform integer in `0..n` from the CSPRNG, rejecting the biased tail. */
function randomBelow(n: number): number {
  const limit = Math.floor(0x1_0000_0000 / n) * n;
  const buf = new Uint32Array(1);
  for (;;) {
    crypto.getRandomValues(buf);
    if (buf[0] < limit) return buf[0] % n;
  }
}

const pick = (chars: string) => chars[randomBelow(chars.length)];

export interface GeneratedPassword {
  password: string;
  /** Estimated entropy of the scheme that produced `password`. */
  bits: number;
  /** The site's requirements changed the length, character sets or mode. */
  adjusted: boolean;
  /** A passphrase could not meet them, so `password` is random characters instead. */
  fallback?: boolean;
}

function randomPassword(groups: string[], length: number): string {
  const pool = [...new Set(groups.join(""))].join("");
  // At least one character from every set, then shuffle so they are not up front.
  const chars = groups.slice(0, length).map(pick);
  while (chars.length < length) chars.push(pick(pool));
  for (let i = chars.length - 1; i > 0; i--) {
    const j = randomBelow(i + 1);
    [chars[i], chars[j]] = [chars[j], chars[i]];
  }
  return chars.join("");
}

function passphrase(o: GeneratorOptions): string {
  const capIndex = o.capitalize ? randomBelow(o.words) : -1;
  const numIndex = o.wordNumber ? randomBelow(o.words) : -1;
  const words = Array.from({ length: o.words }, (_, i) => {
    let word = WORDLIST[randomBelow(WORDLIST.length)];
    if (i === capIndex) word = word.toUpperCase();
    if (i === numIndex) word += String(randomBelow(10));
    return word;
  });
  return words.join(o.separator);
}

function maxRun(value: string): number {
  let best = 0;
  let run = 0;
  for (let i = 0; i < value.length; i++) {
    run = i > 0 && value[i] === value[i - 1] ? run + 1 : 1;
    best = Math.max(best, run);
  }
  return best;
}

function satisfies(value: string, rules: FieldRules, matches: ((v: string) => boolean) | null): boolean {
  if (rules.maxLength && value.length > rules.maxLength) return false;
  if (rules.minLength && value.length < rules.minLength) return false;
  if (rules.allowed && [...value].some((c) => !rules.allowed!.includes(c))) return false;
  if (rules.required?.some((set) => ![...value].some((c) => set.includes(c)))) return false;
  if (rules.maxConsecutive && maxRun(value) > rules.maxConsecutive) return false;
  return matches ? matches(value) : true;
}

const ATTEMPTS = 200;

function generateRandom(o: GeneratorOptions, rules: FieldRules, matches: ((v: string) => boolean) | null): GeneratedPassword {
  const chosen = [
    o.upper && UPPER,
    o.lower && LOWER,
    o.digits && DIGITS,
    o.symbols && SYMBOLS,
  ].filter((s): s is string => Boolean(s));
  let groups = chosen;
  let adjusted = false;
  if (rules.allowed) {
    groups = chosen.map((s) => [...s].filter((c) => rules.allowed!.includes(c)).join("")).filter(Boolean);
    for (const req of rules.required ?? []) {
      if (!groups.some((g) => [...g].every((c) => req.includes(c)))) groups.push(req);
    }
    if (!groups.length) groups = [rules.allowed];
    adjusted = groups.join("") !== chosen.join("");
  }
  const min = Math.max(rules.minLength ?? 0, groups.length, 4);
  const max = Math.max(min, Math.min(rules.maxLength ?? Infinity, 128));
  const length = clamp(o.length, min, max);
  if (length !== o.length) adjusted = true;

  // A `pattern` can rule out a whole set (often symbols). If no password fits, drop sets, the
  // last enabled first, and keep the largest combination that works.
  const candidates = [groups];
  if (matches && groups.length > 1) {
    const subsets: string[][] = [];
    for (let mask = (1 << groups.length) - 2; mask > 0; mask--) {
      subsets.push(groups.filter((_, i) => mask & (1 << (groups.length - 1 - i))));
    }
    subsets.sort((a, b) => b.length - a.length);
    candidates.push(...subsets);
  }
  let first: GeneratedPassword | null = null;
  for (const [c, sets] of candidates.entries()) {
    const bits = length * Math.log2(new Set(sets.join("")).size);
    for (let i = 0; i < (c === 0 ? ATTEMPTS : 40); i++) {
      const password = randomPassword(sets, length);
      first ??= { password, bits, adjusted };
      if (satisfies(password, rules, matches)) return { password, bits, adjusted: adjusted || c > 0 };
    }
  }
  return first!;
}

export function generatePassword(options: GeneratorOptions, rules: FieldRules = {}): GeneratedPassword {
  const o = normalizeGeneratorOptions(options);
  const matches = patternMatcher(rules.pattern);
  if (o.mode === "passphrase") {
    const bits = o.words * Math.log2(WORDLIST.length)
      + (o.capitalize ? Math.log2(o.words) : 0)
      + (o.wordNumber ? Math.log2(10 * o.words) : 0);
    for (let i = 0; i < ATTEMPTS; i++) {
      const password = passphrase(o);
      if (satisfies(password, rules, matches)) return { password, bits, adjusted: false };
    }
    // The site cannot take this passphrase (too long, no separator allowed, ...).
    return { ...generateRandom({ ...o, mode: "random" }, rules, matches), adjusted: true, fallback: true };
  }
  return generateRandom(o, rules, matches);
}

/** Same bands as the desktop strength bar, applied to the generator's entropy. */
export function strengthFromBits(bits: number, length: number): PasswordStrength {
  if (length === 0) return "Empty";
  if (length < 8 || bits < 36) return "Weak";
  if (bits < 52) return "Fair";
  if (bits < 72) return "Good";
  if (bits < 96) return "Strong";
  return "Fantastic";
}
