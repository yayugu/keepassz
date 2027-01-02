import type { PasswordStrength } from "./types";
import { WORDLIST } from "./wordlist";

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

// Matches desktop charsets (ambiguous 0 O 1 l I | excluded).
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

export interface FieldRules {
  minLength?: number;
  maxLength?: number;
  required?: string[];
  allowed?: string;
  maxConsecutive?: number;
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

function parseCustomBracketClass(value: string, start: number): { chars: string; nextIndex: number } {
  let j = start + 1;
  let chars = "";
  if (value[j] === "]") chars += value[j++];
  while (j < value.length) {
    // WHATWG passwordrules escapes a literal "]" as "]]".
    if (value[j] === "]" && value[j + 1] !== "]") break;
    chars += value[j++];
  }
  const usable = [...new Set(chars)].filter((c) => !AMBIGUOUS.has(c)).join("");
  return { chars: usable || chars, nextIndex: j + 1 };
}

function parseRuleClasses(value: string): string[] {
  const out: string[] = [];
  let i = 0;
  while (i < value.length) {
    const ch = value[i];
    if (ch === "[") {
      const parsed = parseCustomBracketClass(value, i);
      if (parsed.chars) out.push(parsed.chars);
      i = parsed.nextIndex;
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
    }
  }
  return null;
}

function randomUintBelow(n: number): number {
  const limit = Math.floor(0x1_0000_0000 / n) * n;
  const buf = new Uint32Array(1);
  for (;;) {
    crypto.getRandomValues(buf);
    if (buf[0] < limit) return buf[0] % n;
  }
}

const pick = (chars: string) => chars[randomUintBelow(chars.length)];

export interface GeneratedPassword {
  password: string;
  bits: number;
  adjusted: boolean;
  fallback?: boolean;
}

function shuffleInPlace<T>(items: T[]): void {
  for (let i = items.length - 1; i > 0; i--) {
    const j = randomUintBelow(i + 1);
    [items[i], items[j]] = [items[j], items[i]];
  }
}

function randomPassword(groups: string[], length: number): string {
  const pool = [...new Set(groups.join(""))].join("");
  const chars = groups.slice(0, length).map(pick);
  while (chars.length < length) chars.push(pick(pool));
  shuffleInPlace(chars);
  return chars.join("");
}

function passphrase(o: GeneratorOptions): string {
  const capIndex = o.capitalize ? randomUintBelow(o.words) : -1;
  const numIndex = o.wordNumber ? randomUintBelow(o.words) : -1;
  const words = Array.from({ length: o.words }, (_, i) => {
    let word = WORDLIST[randomUintBelow(WORDLIST.length)];
    if (i === capIndex) word = word.toUpperCase();
    if (i === numIndex) word += String(randomUintBelow(10));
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

const MAX_GENERATION_ATTEMPTS = 200;
const FALLBACK_SUBSET_ATTEMPTS = 40;

function buildCharsetSubsets(groups: string[]): string[][] {
  const subsets: string[][] = [];
  for (let mask = (1 << groups.length) - 2; mask > 0; mask--) {
    subsets.push(groups.filter((_, i) => mask & (1 << (groups.length - 1 - i))));
  }
  return subsets.sort((a, b) => b.length - a.length);
}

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

  // Drop character sets if an HTML pattern forbids one (commonly symbols).
  const candidates = matches && groups.length > 1 ? [groups, ...buildCharsetSubsets(groups)] : [groups];
  let first: GeneratedPassword | null = null;
  for (const [c, sets] of candidates.entries()) {
    const bits = length * Math.log2(new Set(sets.join("")).size);
    const maxTries = c === 0 ? MAX_GENERATION_ATTEMPTS : FALLBACK_SUBSET_ATTEMPTS;
    for (let i = 0; i < maxTries; i++) {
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
    for (let i = 0; i < MAX_GENERATION_ATTEMPTS; i++) {
      const password = passphrase(o);
      if (satisfies(password, rules, matches)) return { password, bits, adjusted: false };
    }
    return { ...generateRandom({ ...o, mode: "random" }, rules, matches), adjusted: true, fallback: true };
  }
  return generateRandom(o, rules, matches);
}

// Matches desktop strength bar thresholds.
export function strengthFromBits(bits: number, length: number): PasswordStrength {
  if (length === 0) return "Empty";
  if (length < 8 || bits < 36) return "Weak";
  if (bits < 52) return "Fair";
  if (bits < 72) return "Good";
  if (bits < 96) return "Strong";
  return "Fantastic";
}
