import type { CardFieldKind } from "../../shared/types";
import type { FormControl } from "./dom";
import { autocompleteTokens, fieldSignalsText, inputType } from "./signals";

export interface CardFields {
  name?: FormControl;
  givenName?: FormControl;
  familyName?: FormControl;
  number?: HTMLInputElement;
  numberParts?: HTMLInputElement[];
  exp?: HTMLInputElement;
  expMonth?: FormControl;
  expYear?: FormControl;
  csc?: HTMLInputElement;
  type?: FormControl;
}

export interface CardDetection {
  fields: CardFields;
  kinds: Map<FormControl, CardFieldKind>;
}

const AC_KINDS: Record<string, CardFieldKind> = {
  "cc-name": "cc-name",
  "cc-given-name": "cc-given-name",
  "cc-family-name": "cc-family-name",
  "cc-number": "cc-number",
  "cc-exp": "cc-exp",
  "cc-exp-month": "cc-exp-month",
  "cc-exp-year": "cc-exp-year",
  "cc-csc": "cc-csc",
  "cc-type": "cc-type",
};

const TEXT_INPUT_TYPES = new Set(["text", "tel", "number", ""]);
const YEAR_LOOKBACK = 3;
const YEAR_LOOKAHEAD = 40;
const SPLIT_CARD_MIN_MAXLEN = 3;
const SPLIT_CARD_MAX_MAXLEN = 6;
const SPLIT_CARD_MIN_PARTS = 3;
const SPLIT_CARD_MAX_PARTS = 5;

const HOLDER_RE =
  /\b(card ?holder|holder ?name|name ?on ?(the )?card|cc ?name|card ?name|cardholder|card ?owner|cardowner|owner ?name|karteninhaber)\b|カード名義|名義人|名義|カード所有者/i;
// Unambiguous CVV terms; "security code" alone also matches OTP fields.
const CSC_UNAMBIGUOUS_RE = /\b(cvv2?|cvc2?|csc|cvn)\b/i;
const CSC_STRONG_RE =
  /\b(cvv2?|cvc2?|csc|cvn|card ?code|card ?verification( ?(code|number|value))?|card ?security ?code)\b|セキュリティ ?コード|セキュリティーコード/i;
const CSC_WEAK_RE = /\b(security ?code|verification ?(number|value))\b/i;
const NUMBER_RE =
  /\b(card ?(number|num|no)|cc ?(number|num|no)|cardnumber|cardnum|cardno|ccnumber|ccnum|ccno|credit ?card|debit ?card|pan)\b|カード番号|クレジットカード/i;
const COMBINED_EXP_RE = /\bmm ?yy(yy)?\b|\bmm ?\/ ?yy/i;
const MONTH_RE = /\b(exp\w* ?(month|mm|mon)|(cc|card) ?month|month|mm)\b|有効期限.{0,4}月|月/i;
const YEAR_RE = /\b(exp\w* ?(year|yy|yyyy)|(cc|card) ?year|year|yy|yyyy)\b|有効期限.{0,4}年|年/i;
const EXP_RE = /\b(exp|expiry|expiration|expires|exp ?date|valid ?(thru|through|until))\b|有効期限/i;
const TYPE_RE = /\b(card ?(type|brand)|cc ?type)\b|カード(の)?(種類|種別)|カードブランド/i;
const NOT_CARD_RE = /\b(birth|bday|dob|born)\b|生年月日|誕生/i;
const NOT_CARD_AC_TOKENS = new Set([
  "bday",
  "bday-day",
  "bday-month",
  "bday-year",
  "street-address",
  "address-line1",
  "address-line2",
  "address-line3",
  "address-level1",
  "address-level2",
  "address-level3",
  "address-level4",
  "postal-code",
  "country",
  "country-name",
]);
const CARD_CONTEXT_RE = /\b(card|credit|payment|checkout|billing)\b|カード|クレジット|お支払|支払い|決済/i;
const BRAND_RE = /visa|master|jcb|amex|american express|diners|discover|unionpay/i;

function digitsOf(raw: string): string {
  return raw.normalize("NFKC").replace(/\D+/g, "");
}

export function selectShape(sel: HTMLSelectElement): "month" | "year" | "type" | null {
  const opts = Array.from(sel.options).filter(
    (o) => digitsOf(o.value) || digitsOf(o.text) || BRAND_RE.test(o.text),
  );
  if (opts.filter((o) => BRAND_RE.test(`${o.value} ${o.text}`)).length >= 2) return "type";
  const nums = opts.map((o) => Number(digitsOf(o.value) || digitsOf(o.text)));
  if (nums.length < 3 || nums.some((n) => !Number.isFinite(n))) return null;
  if (nums.length >= 12 && nums.length <= 13 && nums.every((n) => n >= 1 && n <= 12)) return "month";
  const now = new Date().getFullYear();
  const isFullYearRange = nums.every((n) => n >= now - YEAR_LOOKBACK && n <= now + YEAR_LOOKAHEAD);
  const shortNow = now % 100;
  const isShortYearRange =
    nums.every((n) => n >= shortNow - YEAR_LOOKBACK && n <= shortNow + YEAR_LOOKAHEAD) &&
    nums.some((n) => n > 12);
  return isFullYearRange || isShortYearRange ? "year" : null;
}

function classifyBySignal(el: FormControl, sig: string): CardFieldKind | null {
  if (NOT_CARD_RE.test(sig)) return null;
  if (HOLDER_RE.test(sig)) return "cc-name";
  if (CSC_STRONG_RE.test(sig) || CSC_WEAK_RE.test(sig)) return "cc-csc";
  if (el instanceof HTMLSelectElement) {
    const shape = selectShape(el);
    if (shape === "month" && (MONTH_RE.test(sig) || EXP_RE.test(sig))) return "cc-exp-month";
    if (shape === "year" && (YEAR_RE.test(sig) || EXP_RE.test(sig))) return "cc-exp-year";
    if (shape === "type" || TYPE_RE.test(sig)) return "cc-type";
    return null;
  }
  if (COMBINED_EXP_RE.test(sig)) return "cc-exp";
  if (EXP_RE.test(sig) || MONTH_RE.test(sig) || YEAR_RE.test(sig)) {
    const placeholder = (el.getAttribute("placeholder") ?? "").trim().toLowerCase();
    const isShortMaxLen = el.maxLength > 0 && el.maxLength <= 2;
    if (/^m{1,2}$|^月$/.test(placeholder) || (isShortMaxLen && MONTH_RE.test(sig) && !YEAR_RE.test(sig))) {
      return "cc-exp-month";
    }
    if (
      /^y{2,4}$|^年$/.test(placeholder) ||
      ((isShortMaxLen || el.maxLength === 4) && YEAR_RE.test(sig) && !MONTH_RE.test(sig))
    ) {
      return "cc-exp-year";
    }
    if (EXP_RE.test(sig)) return "cc-exp";
    return null;
  }
  if (TYPE_RE.test(sig)) return "cc-type";
  if (NUMBER_RE.test(sig)) return "cc-number";
  return null;
}

function refineAutocomplete(kind: CardFieldKind, el: FormControl): CardFieldKind {
  if (kind === "cc-exp" && el instanceof HTMLSelectElement) {
    const shape = selectShape(el);
    if (shape === "month") return "cc-exp-month";
    if (shape === "year") return "cc-exp-year";
  }
  return kind;
}

interface InitialCardScan {
  kinds: Map<FormControl, CardFieldKind>;
  explicitAcControls: Set<FormControl>;
  candidates: FormControl[];
  hasStrongCardSignal: boolean;
}

function scanCardControls(controls: FormControl[]): InitialCardScan {
  const kinds = new Map<FormControl, CardFieldKind>();
  const explicitAcControls = new Set<FormControl>();
  const candidates: FormControl[] = [];
  let hasStrongCardSignal = false;

  for (const el of controls) {
    if (el instanceof HTMLInputElement) {
      const type = inputType(el);
      if (!TEXT_INPUT_TYPES.has(type) && type !== "password") continue;
    }
    const tokens = autocompleteTokens(el);
    if (tokens.some((t) => NOT_CARD_AC_TOKENS.has(t))) continue;

    const ac = tokens.map((t) => AC_KINDS[t]).find(Boolean);
    if (ac) {
      kinds.set(el, refineAutocomplete(ac, el));
      explicitAcControls.add(el);
      hasStrongCardSignal = true;
      continue;
    }
    const sig = fieldSignalsText(el);
    if (el instanceof HTMLInputElement && inputType(el) === "password") {
      // Some checkouts mask CVV with type="password".
      if (CSC_STRONG_RE.test(sig)) kinds.set(el, "cc-csc");
      continue;
    }
    const kind = classifyBySignal(el, sig);
    if (kind === "cc-number" && el instanceof HTMLInputElement) {
      kinds.set(el, kind);
      hasStrongCardSignal = true;
    } else if (kind === "cc-csc" && CSC_STRONG_RE.test(sig)) {
      kinds.set(el, kind);
    } else if (kind) {
      candidates.push(el);
      kinds.set(el, kind);
    } else if (el instanceof HTMLSelectElement) {
      candidates.push(el);
    }
  }

  return { kinds, explicitAcControls, candidates, hasStrongCardSignal };
}

function qualifiesAsCardForm(
  controls: FormControl[],
  scan: InitialCardScan,
  contextText: string,
): boolean {
  if (scan.hasStrongCardSignal) return true;
  const detectedKinds = [...scan.kinds.values()];
  const hasCsc = detectedKinds.includes("cc-csc");
  const hasName = detectedKinds.includes("cc-name");
  const hasExp =
    detectedKinds.includes("cc-exp") ||
    (detectedKinds.includes("cc-exp-month") && detectedKinds.includes("cc-exp-year"));
  const weakCount = scan.candidates.filter((el) => scan.kinds.has(el)).length;

  // Hosted payment iframes may isolate a single CVV input or keep holder+expiry in the parent frame.
  const isStandaloneCscFrame =
    hasCsc &&
    controls.length === 1 &&
    !contextText.trim() &&
    controls.some((el) => CSC_UNAMBIGUOUS_RE.test(fieldSignalsText(el)));
  const isSplitParentCardFrame = hasName && hasExp;

  return (
    isStandaloneCscFrame ||
    isSplitParentCardFrame ||
    (hasCsc && (weakCount > 0 || CARD_CONTEXT_RE.test(contextText)))
  );
}

function inferUnlabeledExpirySelects(
  candidates: FormControl[],
  kinds: Map<FormControl, CardFieldKind>,
): void {
  for (const el of candidates) {
    if (kinds.has(el) || !(el instanceof HTMLSelectElement) || NOT_CARD_RE.test(fieldSignalsText(el))) {
      continue;
    }
    const shape = selectShape(el);
    if (shape === "month") kinds.set(el, "cc-exp-month");
    else if (shape === "year") kinds.set(el, "cc-exp-year");
  }
}

function extractSplitNumberParts(
  controls: FormControl[],
  first: HTMLInputElement,
  kinds: Map<FormControl, CardFieldKind>,
): HTMLInputElement[] | undefined {
  if (first.maxLength < SPLIT_CARD_MIN_MAXLEN || first.maxLength > SPLIT_CARD_MAX_MAXLEN) {
    return undefined;
  }
  const parts = [first];
  for (let i = controls.indexOf(first) + 1; i < controls.length && parts.length < SPLIT_CARD_MAX_PARTS; i++) {
    const el = controls[i];
    if (!(el instanceof HTMLInputElement) || !TEXT_INPUT_TYPES.has(inputType(el))) break;
    if (el.maxLength < SPLIT_CARD_MIN_MAXLEN || el.maxLength > SPLIT_CARD_MAX_MAXLEN) break;
    const kind = kinds.get(el);
    if (kind && kind !== "cc-number") break;
    parts.push(el);
  }
  if (parts.length < SPLIT_CARD_MIN_PARTS) return undefined;
  for (const el of parts) kinds.set(el, "cc-number");
  return parts;
}

function assembleCardFields(
  controls: FormControl[],
  kinds: Map<FormControl, CardFieldKind>,
  explicitAcControls: Set<FormControl>,
): CardFields {
  const fields: CardFields = {};
  const numbers = controls.filter(
    (el): el is HTMLInputElement => el instanceof HTMLInputElement && kinds.get(el) === "cc-number",
  );
  const firstNumber = numbers.find((el) => explicitAcControls.has(el)) ?? numbers[0];
  if (firstNumber) {
    const splitParts = extractSplitNumberParts(controls, firstNumber, kinds);
    if (splitParts) fields.numberParts = splitParts;
    else fields.number = firstNumber;
  }

  const prioritizedControls = [
    ...controls.filter((el) => explicitAcControls.has(el)),
    ...controls.filter((el) => !explicitAcControls.has(el)),
  ];
  for (const el of prioritizedControls) {
    const kind = kinds.get(el);
    if (!kind) continue;
    const input = el instanceof HTMLInputElement ? el : undefined;
    switch (kind) {
      case "cc-name": fields.name ??= el; break;
      case "cc-given-name": fields.givenName ??= el; break;
      case "cc-family-name": fields.familyName ??= el; break;
      case "cc-exp": if (input) fields.exp ??= input; break;
      case "cc-exp-month": fields.expMonth ??= el; break;
      case "cc-exp-year": fields.expYear ??= el; break;
      case "cc-csc": if (input) fields.csc ??= input; break;
      case "cc-type": fields.type ??= el; break;
      default: break;
    }
  }
  return fields;
}

export function detectCardFields(controls: FormControl[], contextText = ""): CardDetection | null {
  const scan = scanCardControls(controls);
  if (!qualifiesAsCardForm(controls, scan, contextText)) return null;

  inferUnlabeledExpirySelects(scan.candidates, scan.kinds);
  const fields = assembleCardFields(controls, scan.kinds, scan.explicitAcControls);

  for (const [el] of scan.kinds) {
    const used = Object.values(fields).some(
      (v) => v === el || (Array.isArray(v) && v.includes(el as HTMLInputElement)),
    );
    if (!used) scan.kinds.delete(el);
  }
  return scan.kinds.size ? { fields, kinds: scan.kinds } : null;
}
