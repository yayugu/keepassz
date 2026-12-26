import type { CardData, CustomField } from "../shared/types";
import type { CardFields, DetectedForm, ExtraField } from "./detector/classifier";
import { fieldSignalsText } from "./detector/signals";

const nativeInputValueSetter = Object.getOwnPropertyDescriptor(
  HTMLInputElement.prototype,
  "value",
)?.set;
const nativeSelectValueSetter = Object.getOwnPropertyDescriptor(
  HTMLSelectElement.prototype,
  "value",
)?.set;

/**
 * Framework-safe value injection (React, Vue, Angular, Svelte controlled inputs).
 */
export function setInputValueSafely(input: HTMLInputElement, value: string): void {
  if (input.disabled) return;
  if (input.readOnly && input.value.length > 0) return;

  input.focus({ preventScroll: true });
  // Empty `readonly` inputs are commonly anti-autofill traps unlocked on focus/mousedown.
  if (input.readOnly && input.value.length === 0) {
    input.readOnly = false;
  }

  if (nativeInputValueSetter) {
    nativeInputValueSetter.call(input, value);
  } else {
    input.value = value;
  }

  // React 16+ internal _valueTracker invalidation
  const tracker = (input as unknown as { _valueTracker?: { setValue: (v: string) => void } })
    ._valueTracker;
  if (tracker) {
    tracker.setValue("");
  }

  try {
    input.dispatchEvent(
      new InputEvent("beforeinput", {
        bubbles: true,
        cancelable: true,
        composed: true,
        data: value,
        inputType: "insertReplacementText",
      }),
    );
  } catch {
    // older environments
  }

  input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  input.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
}

/** Select the first option `matches` accepts. */
export function setSelectValueSafely(
  select: HTMLSelectElement,
  matches: (value: string, text: string) => boolean,
): boolean {
  if (select.disabled) return false;
  const option = Array.from(select.options).find((o) => !o.disabled && matches(o.value.trim(), o.text.trim()));
  if (!option) return false;
  if (nativeSelectValueSetter) nativeSelectValueSetter.call(select, option.value);
  else select.value = option.value;
  const tracker = (select as unknown as { _valueTracker?: { setValue: (v: string) => void } })._valueTracker;
  tracker?.setValue("");
  select.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  select.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
  return true;
}

export function fillSplitOtp(fields: HTMLInputElement[], code: string): boolean {
  const digits = code.replace(/\s+/g, "").slice(0, fields.length);
  if (!digits) return false;
  for (let i = 0; i < digits.length && i < fields.length; i++) {
    setInputValueSafely(fields[i], digits[i]);
  }
  return true;
}

const EMAIL_VALUE_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

export function looksLikeEmailAddress(value: string): boolean {
  return EMAIL_VALUE_RE.test(value.trim());
}

function pickIdentifierField(
  form: DetectedForm,
  username: string,
  targetInput?: HTMLInputElement,
): HTMLInputElement | undefined {
  const { usernameField, emailField } = form;
  if (!usernameField && !emailField) return undefined;
  if (!emailField || usernameField === emailField) return usernameField ?? emailField;
  if (!usernameField) return emailField;

  if (targetInput === emailField) return emailField;
  if (targetInput === usernameField) return usernameField;
  return looksLikeEmailAddress(username) ? emailField : usernameField;
}

// ---- The entry's own fields (branch number, PIN, secret answer, …) -------------------------

const KPH_PREFIX_RE = /^kph:\s*/i;

/** Lowercase, width-folded, without spaces and punctuation, so `店番号` ≈ `店 番号：`. */
export function normalizeFieldLabel(raw: string): string {
  return raw
    .normalize("NFKC")
    .replace(KPH_PREFIX_RE, "")
    .toLowerCase()
    .replace(/[\s\p{P}\p{S}]+/gu, "");
}

/** Names Japanese banks, brokers and services use for the same thing. */
const FIELD_ALIASES: string[][] = [
  ["店番号", "支店番号", "店番", "支店コード", "店舗番号", "branch", "branchcode", "branchnumber", "branchno", "sortcode"],
  ["口座番号", "accountnumber", "accountno", "acctno"],
  ["契約者番号", "契約番号", "ご契約番号", "お客さま番号", "お客様番号", "顧客番号", "会員番号", "利用者番号", "customernumber", "customerid", "customerno", "contractnumber", "membernumber", "memberno"],
  ["暗証番号", "pin", "pincode", "pinnumber", "第一暗証番号"],
  ["取引パスワード", "取引暗証番号", "第2暗証番号", "第二暗証番号", "tradingpassword", "tradingpin"],
  ["ログインパスワード", "loginpassword"],
  ["合言葉", "秘密の質問", "秘密の答え", "secretanswer", "securityanswer"],
  ["生年月日", "誕生日", "birthday", "birthdate", "dateofbirth", "dob"],
  ["電話番号", "携帯電話番号", "携帯番号", "phone", "phonenumber", "mobile", "tel"],
];

function aliasGroup(norm: string): string[] | undefined {
  return FIELD_ALIASES.find((group) => group.some((alias) => norm === alias || (alias.length >= 3 && norm.includes(alias))));
}

/** How well an entry field name describes a page input: 3 exact, 2 alias, 0 no match. */
function matchScore(fieldName: string, extra: ExtraField): number {
  const name = normalizeFieldLabel(fieldName);
  if (name.length < 2) return 0;
  if (extra.mappedField !== undefined) {
    return normalizeFieldLabel(extra.mappedField) === name ? 10 : 0;
  }
  const signals = normalizeFieldLabel(extra.signals);
  if (!signals) return 0;
  if (signals.includes(name)) return 3;
  const group = aliasGroup(name);
  if (group?.some((alias) => alias.length >= 2 && signals.includes(alias))) return 2;
  return 0;
}

/**
 * Pair the entry's fields with page inputs: inputs mapped in "Map Login Fields" first, then
 * label matches. Unmatched KeePassXC `KPH:` fields go to the remaining inputs in order.
 */
export function assignExtraFields(
  extras: ExtraField[],
  fields: Array<Pick<CustomField, "name" | "value">>,
): Map<HTMLInputElement, string> {
  const out = new Map<HTMLInputElement, string>();
  const usable = fields.filter((f) => f.value !== "");
  const pairs: Array<{ score: number; extra: ExtraField; field: (typeof usable)[number] }> = [];
  for (const extra of extras) {
    for (const field of usable) {
      const score = matchScore(field.name, extra);
      if (score > 0) pairs.push({ score, extra, field });
    }
  }
  pairs.sort((a, b) => b.score - a.score);
  const usedFields = new Set<(typeof usable)[number]>();
  for (const { extra, field } of pairs) {
    if (out.has(extra.element) || usedFields.has(field)) continue;
    out.set(extra.element, field.value);
    usedFields.add(field);
  }
  const kph = usable.filter((f) => KPH_PREFIX_RE.test(f.name) && !usedFields.has(f));
  const free = extras.filter((x) => !out.has(x.element) && x.mappedField === undefined);
  kph.forEach((field, i) => {
    if (free[i]) out.set(free[i].element, field.value);
  });
  return out;
}

export interface FillCredentials {
  username?: string;
  password?: string;
  totp?: string;
  customFields?: Array<Pick<CustomField, "name" | "value">>;
}

export function fillFormCredentials(
  form: DetectedForm,
  creds: FillCredentials,
  options: { targetInput?: HTMLInputElement } = {},
): boolean {
  let filled = false;

  if (form.totpSplitFields && creds.totp) {
    filled = fillSplitOtp(form.totpSplitFields, creds.totp) || filled;
  }
  if (form.totpField && creds.totp) {
    setInputValueSafely(form.totpField, creds.totp);
    filled = true;
  }

  // The entry's own fields first: a guessed username box may really be the branch number.
  const assigned = new Map<HTMLInputElement, string>();
  let fields = creds.customFields ?? [];
  if (fields.length) {
    const guess = form.usernamePositional && form.usernameField
      ? { element: form.usernameField, signals: fieldSignalsText(form.usernameField) }
      : undefined;
    // Only an exact label match beats the username for the guessed box.
    const exact = guess && fields.find((f) => f.value && matchScore(f.name, guess) === 3);
    if (guess && exact) {
      assigned.set(guess.element, exact.value);
      fields = fields.filter((f) => f !== exact);
    }
    const extras = form.extraFields ?? [];
    const mapped = new Set(extras.flatMap((x) => (x.mappedField === undefined ? [] : [normalizeFieldLabel(x.mappedField)])));
    const standard = [
      { name: "UserName", value: creds.username ?? "" },
      { name: "Password", value: creds.password ?? "" },
    ].filter((f) => mapped.has(normalizeFieldLabel(f.name)));
    for (const [el, value] of assignExtraFields(extras, [...fields, ...standard])) assigned.set(el, value);
  }
  for (const [el, value] of assigned) {
    setInputValueSafely(el, value);
    filled = true;
  }

  if (creds.username) {
    const targetUserField = pickIdentifierField(form, creds.username, options.targetInput);
    if (targetUserField && !assigned.has(targetUserField)) {
      setInputValueSafely(targetUserField, creds.username);
      filled = true;
    }
  }
  const pwField =
    form.passwordField ??
    (form.intent !== "change-password" && !form.confirmPasswordField
      ? form.newPasswordField
      : undefined);
  if (pwField && creds.password && !assigned.has(pwField)) {
    setInputValueSafely(pwField, creds.password);
    filled = true;
  }
  return filled;
}

export function fillNewPassword(form: DetectedForm, password: string): boolean {
  let filled = false;
  if (form.newPasswordField) {
    setInputValueSafely(form.newPasswordField, password);
    filled = true;
  }
  if (form.confirmPasswordField) {
    setInputValueSafely(form.confirmPasswordField, password);
    filled = true;
  }
  if (!filled && form.passwordField) {
    setInputValueSafely(form.passwordField, password);
    filled = true;
  }
  return filled;
}

// ---- Payment cards -------------------------------------------------------------------------

function digits(raw: string): string {
  return raw.normalize("NFKC").replace(/\D+/g, "");
}

/** Expiry as the field wants it: `MM/YY`, `MM / YY`, `MM/YYYY` or `MMYY`. */
export function formatExpiry(input: HTMLInputElement, month: string, year: string): string {
  const placeholder = (input.getAttribute("placeholder") ?? "").toLowerCase();
  const yy = year.slice(-2);
  const max = input.maxLength;
  if (/yyyy|aaaa|jjjj/.test(placeholder) || max === 7 || max === 9) {
    return placeholder.includes(" / ") ? `${month} / ${year}` : `${month}/${year}`;
  }
  if (max === 4) return `${month}${yy}`;
  if (placeholder.includes(" / ") || max === 7) return `${month} / ${yy}`;
  if (placeholder.includes("-")) return `${month}-${yy}`;
  return `${month}/${yy}`;
}

const BRAND_NAMES: Record<string, RegExp> = {
  visa: /visa/i,
  mastercard: /master/i,
  amex: /amex|american ?express|アメックス|アメリカン/i,
  jcb: /jcb/i,
  diners: /diners|ダイナース/i,
  discover: /discover/i,
  unionpay: /union ?pay|銀聯/i,
};

function fillMonth(el: HTMLInputElement | HTMLSelectElement, month: string): boolean {
  const m = Number(month);
  if (el instanceof HTMLSelectElement) {
    return setSelectValueSafely(el, (value) => Number(digits(value)) === m && digits(value) !== "")
      || setSelectValueSafely(el, (_value, text) => Number(digits(text)) === m && digits(text) !== "");
  }
  setInputValueSafely(el, el.maxLength === 1 ? String(m) : month);
  return true;
}

function fillYear(el: HTMLInputElement | HTMLSelectElement, year: string): boolean {
  const full = Number(year);
  const short = full % 100;
  const sameYear = (raw: string) => {
    const d = digits(raw);
    return d.length === 4 ? Number(d) === full : d.length === 2 ? Number(d) === short : false;
  };
  if (el instanceof HTMLSelectElement) {
    return setSelectValueSafely(el, (value) => sameYear(value)) || setSelectValueSafely(el, (_v, text) => sameYear(text));
  }
  setInputValueSafely(el, el.maxLength > 0 && el.maxLength <= 2 ? year.slice(-2) : year);
  return true;
}

/** Fill a checkout form's card fields. Returns whether anything was filled. */
export function fillCard(fields: CardFields, card: CardData): boolean {
  let filled = false;
  const set = (el: HTMLInputElement | HTMLSelectElement | undefined, value: string) => {
    if (!el || !value) return;
    if (el instanceof HTMLSelectElement) {
      filled = setSelectValueSafely(el, (v, t) => v.toLowerCase() === value.toLowerCase() || t.toLowerCase() === value.toLowerCase()) || filled;
    } else {
      setInputValueSafely(el, value);
      filled = true;
    }
  };

  const [given, ...rest] = card.holder.trim().split(/\s+/);
  set(fields.name, card.holder);
  set(fields.givenName, given ?? "");
  set(fields.familyName, rest.join(" "));

  if (fields.numberParts && card.number) {
    let offset = 0;
    fields.numberParts.forEach((part, i) => {
      const last = i === fields.numberParts!.length - 1;
      const size = last ? card.number.length - offset : part.maxLength > 0 ? part.maxLength : 4;
      setInputValueSafely(part, card.number.slice(offset, offset + size));
      offset += size;
    });
    filled = true;
  } else {
    set(fields.number, card.number);
  }

  if (card.expMonth && card.expYear && fields.exp) {
    setInputValueSafely(fields.exp, formatExpiry(fields.exp, card.expMonth, card.expYear));
    filled = true;
  }
  if (card.expMonth && fields.expMonth) filled = fillMonth(fields.expMonth, card.expMonth) || filled;
  if (card.expYear && fields.expYear) filled = fillYear(fields.expYear, card.expYear) || filled;
  set(fields.csc, card.cvv);

  if (fields.type && card.brand) {
    const re = BRAND_NAMES[card.brand];
    if (fields.type instanceof HTMLSelectElement) {
      if (re) filled = setSelectValueSafely(fields.type, (v, t) => re.test(v) || re.test(t)) || filled;
    } else {
      set(fields.type, card.brand);
    }
  }
  return filled;
}
