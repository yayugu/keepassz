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

const EMAIL_VALUE_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;
const KPH_PREFIX_RE = /^kph:\s*/i;

const SCORE_MAPPED_FIELD = 10;
const SCORE_EXACT_LABEL = 3;
const SCORE_ALIAS_LABEL = 2;

const FIELD_ALIAS_GROUPS: Record<string, readonly string[]> = {
  branch: ["店番号", "支店番号", "店番", "支店コード", "店舗番号", "branch", "branchcode", "branchnumber", "branchno", "sortcode"],
  accountNumber: ["口座番号", "accountnumber", "accountno", "acctno"],
  customerNumber: ["契約者番号", "契約番号", "ご契約番号", "お客さま番号", "お客様番号", "顧客番号", "会員番号", "利用者番号", "customernumber", "customerid", "customerno", "contractnumber", "membernumber", "memberno"],
  pin: ["暗証番号", "pin", "pincode", "pinnumber", "第一暗証番号"],
  tradingPassword: ["取引パスワード", "取引暗証番号", "第2暗証番号", "第二暗証番号", "tradingpassword", "tradingpin"],
  loginPassword: ["ログインパスワード", "loginpassword"],
  secretAnswer: ["合言葉", "秘密の質問", "秘密の答え", "secretanswer", "securityanswer"],
  birthDate: ["生年月日", "誕生日", "birthday", "birthdate", "dateofbirth", "dob"],
  phone: ["電話番号", "携帯電話番号", "携帯番号", "phone", "phonenumber", "mobile", "tel"],
};

const FIELD_ALIASES = Object.values(FIELD_ALIAS_GROUPS);

const BRAND_NAMES: Record<string, RegExp> = {
  visa: /visa/i,
  mastercard: /master/i,
  amex: /amex|american ?express|アメックス|アメリカン/i,
  jcb: /jcb/i,
  diners: /diners|ダイナース/i,
  discover: /discover/i,
  unionpay: /union ?pay|銀聯/i,
};

// Invalidate React 16+ internal _valueTracker so controlled inputs register the new value.
function invalidateReactValueTracker(el: HTMLInputElement | HTMLSelectElement): void {
  const tracker = (el as unknown as { _valueTracker?: { setValue: (v: string) => void } })
    ._valueTracker;
  tracker?.setValue("");
}

export function setInputValueSafely(input: HTMLInputElement, value: string): void {
  if (input.disabled) return;
  if (input.readOnly && input.value.length > 0) return;

  input.focus({ preventScroll: true });
  // Empty readonly inputs are commonly anti-autofill traps unlocked on focus.
  if (input.readOnly && input.value.length === 0) {
    input.readOnly = false;
  }

  if (nativeInputValueSetter) {
    nativeInputValueSetter.call(input, value);
  } else {
    input.value = value;
  }

  invalidateReactValueTracker(input);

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
    // InputEvent constructor is unsupported in some test/legacy environments.
  }

  input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  input.dispatchEvent(new Event("change", { bubbles: true, composed: true }));
}

export function setSelectValueSafely(
  select: HTMLSelectElement,
  matches: (value: string, text: string) => boolean,
): boolean {
  if (select.disabled) return false;
  const option = Array.from(select.options).find(
    (o) => !o.disabled && matches(o.value.trim(), o.text.trim()),
  );
  if (!option) return false;
  if (nativeSelectValueSetter) nativeSelectValueSetter.call(select, option.value);
  else select.value = option.value;
  invalidateReactValueTracker(select);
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

export function normalizeFieldLabel(raw: string): string {
  return raw
    .normalize("NFKC")
    .replace(KPH_PREFIX_RE, "")
    .toLowerCase()
    .replace(/[\s\p{P}\p{S}]+/gu, "");
}

function findAliasGroup(norm: string): readonly string[] | undefined {
  return FIELD_ALIASES.find((group) =>
    group.some((alias) => norm === alias || (alias.length >= 3 && norm.includes(alias))),
  );
}

function matchScore(fieldName: string, extra: ExtraField): number {
  const name = normalizeFieldLabel(fieldName);
  if (name.length < 2) return 0;
  if (extra.mappedField !== undefined) {
    return normalizeFieldLabel(extra.mappedField) === name ? SCORE_MAPPED_FIELD : 0;
  }
  const signals = normalizeFieldLabel(extra.signals);
  if (!signals) return 0;
  if (signals.includes(name)) return SCORE_EXACT_LABEL;
  const group = findAliasGroup(name);
  if (group?.some((alias) => alias.length >= 2 && signals.includes(alias))) return SCORE_ALIAS_LABEL;
  return 0;
}

export function assignExtraFields(
  extras: ExtraField[],
  fields: Array<Pick<CustomField, "name" | "value">>,
): Map<HTMLInputElement, string> {
  const assigned = new Map<HTMLInputElement, string>();
  const usable = fields.filter((f) => f.value !== "");
  const scoredPairs: Array<{ score: number; extra: ExtraField; field: (typeof usable)[number] }> = [];
  for (const extra of extras) {
    for (const field of usable) {
      const score = matchScore(field.name, extra);
      if (score > 0) scoredPairs.push({ score, extra, field });
    }
  }
  scoredPairs.sort((a, b) => b.score - a.score);
  const usedFields = new Set<(typeof usable)[number]>();
  for (const { extra, field } of scoredPairs) {
    if (assigned.has(extra.element) || usedFields.has(field)) continue;
    assigned.set(extra.element, field.value);
    usedFields.add(field);
  }
  const unmatchedKphFields = usable.filter((f) => KPH_PREFIX_RE.test(f.name) && !usedFields.has(f));
  const freeExtras = extras.filter((x) => !assigned.has(x.element) && x.mappedField === undefined);
  unmatchedKphFields.forEach((field, i) => {
    if (freeExtras[i]) assigned.set(freeExtras[i].element, field.value);
  });
  return assigned;
}

export interface FillCredentials {
  username?: string;
  password?: string;
  totp?: string;
  customFields?: Array<Pick<CustomField, "name" | "value">>;
}

// Resolve custom fields first so a positionally-guessed username box that exactly matches a custom field gets it.
function assignEntryExtraFields(
  form: DetectedForm,
  creds: FillCredentials,
): Map<HTMLInputElement, string> {
  const assigned = new Map<HTMLInputElement, string>();
  let fields = creds.customFields ?? [];
  if (!fields.length) return assigned;

  const positionalGuess =
    form.isUsernameGuessedByPosition && form.usernameField
      ? { element: form.usernameField, signals: fieldSignalsText(form.usernameField) }
      : undefined;
  const exactMatch =
    positionalGuess && fields.find((f) => f.value && matchScore(f.name, positionalGuess) === SCORE_EXACT_LABEL);
  if (positionalGuess && exactMatch) {
    assigned.set(positionalGuess.element, exactMatch.value);
    fields = fields.filter((f) => f !== exactMatch);
  }

  const extras = form.extraFields ?? [];
  const mappedNames = new Set(
    extras.flatMap((x) => (x.mappedField === undefined ? [] : [normalizeFieldLabel(x.mappedField)])),
  );
  const mappedStandardFields = [
    { name: "UserName", value: creds.username ?? "" },
    { name: "Password", value: creds.password ?? "" },
  ].filter((f) => mappedNames.has(normalizeFieldLabel(f.name)));

  for (const [el, value] of assignExtraFields(extras, [...fields, ...mappedStandardFields])) {
    assigned.set(el, value);
  }
  return assigned;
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

  const assigned = assignEntryExtraFields(form, creds);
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

function digits(raw: string): string {
  return raw.normalize("NFKC").replace(/\D+/g, "");
}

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

function fillMonth(el: HTMLInputElement | HTMLSelectElement, month: string): boolean {
  const monthNum = Number(month);
  if (el instanceof HTMLSelectElement) {
    const matchesMonth = (raw: string) => digits(raw) !== "" && Number(digits(raw)) === monthNum;
    return (
      setSelectValueSafely(el, (value) => matchesMonth(value)) ||
      setSelectValueSafely(el, (_value, text) => matchesMonth(text))
    );
  }
  setInputValueSafely(el, el.maxLength === 1 ? String(monthNum) : month);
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
    return (
      setSelectValueSafely(el, (value) => sameYear(value)) ||
      setSelectValueSafely(el, (_v, text) => sameYear(text))
    );
  }
  setInputValueSafely(el, el.maxLength > 0 && el.maxLength <= 2 ? year.slice(-2) : year);
  return true;
}

function fillSplitCardNumber(parts: HTMLInputElement[], number: string): void {
  let offset = 0;
  parts.forEach((part, i) => {
    const isLast = i === parts.length - 1;
    const size = isLast ? number.length - offset : part.maxLength > 0 ? part.maxLength : 4;
    setInputValueSafely(part, number.slice(offset, offset + size));
    offset += size;
  });
}

export function fillCard(fields: CardFields, card: CardData): boolean {
  let filled = false;
  const setControl = (el: HTMLInputElement | HTMLSelectElement | undefined, value: string) => {
    if (!el || !value) return;
    if (el instanceof HTMLSelectElement) {
      const target = value.toLowerCase();
      filled =
        setSelectValueSafely(el, (v, t) => v.toLowerCase() === target || t.toLowerCase() === target) ||
        filled;
    } else {
      setInputValueSafely(el, value);
      filled = true;
    }
  };

  const [given, ...rest] = card.holder.trim().split(/\s+/);
  setControl(fields.name, card.holder);
  setControl(fields.givenName, given ?? "");
  setControl(fields.familyName, rest.join(" "));

  if (fields.numberParts && card.number) {
    fillSplitCardNumber(fields.numberParts, card.number);
    filled = true;
  } else {
    setControl(fields.number, card.number);
  }

  if (card.expMonth && card.expYear && fields.exp) {
    setInputValueSafely(fields.exp, formatExpiry(fields.exp, card.expMonth, card.expYear));
    filled = true;
  }
  if (card.expMonth && fields.expMonth) filled = fillMonth(fields.expMonth, card.expMonth) || filled;
  if (card.expYear && fields.expYear) filled = fillYear(fields.expYear, card.expYear) || filled;
  setControl(fields.csc, card.cvv);

  if (fields.type && card.brand) {
    const brandRe = BRAND_NAMES[card.brand];
    if (fields.type instanceof HTMLSelectElement) {
      if (brandRe) {
        filled = setSelectValueSafely(fields.type, (v, t) => brandRe.test(v) || brandRe.test(t)) || filled;
      }
    } else {
      setControl(fields.type, card.brand);
    }
  }
  return filled;
}
