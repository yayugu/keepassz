import type { CardFieldKind } from "../../shared/types";
import type { FormControl } from "./dom";
import { autocompleteTokens, fieldSignalsText, inputType } from "./signals";

/** Payment card fields of one form. Expiry and type can be selects. */
export interface CardFields {
  name?: FormControl;
  givenName?: FormControl;
  familyName?: FormControl;
  number?: HTMLInputElement;
  /** A number split over several boxes (`4111` `1111` `1111` `1111`). */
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

const HOLDER_RE =
  /\b(card ?holder|holder ?name|name ?on ?(the )?card|cc ?name|card ?name|cardholder|card ?owner|cardowner|owner ?name|karteninhaber)\b|カード名義|名義人|名義|カード所有者/i;
// CVV words nothing else uses. "Security code" alone is also a one-time-code word.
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

/** What a select's options look like: 12 months, a run of years, or card brands. */
export function selectShape(sel: HTMLSelectElement): "month" | "year" | "type" | null {
  const opts = Array.from(sel.options).filter((o) => digitsOf(o.value) || digitsOf(o.text) || BRAND_RE.test(o.text));
  if (opts.filter((o) => BRAND_RE.test(`${o.value} ${o.text}`)).length >= 2) return "type";
  const nums = opts.map((o) => Number(digitsOf(o.value) || digitsOf(o.text)));
  if (nums.length < 3 || nums.some((n) => !Number.isFinite(n))) return null;
  if (nums.length >= 12 && nums.length <= 13 && nums.every((n) => n >= 1 && n <= 12)) return "month";
  const now = new Date().getFullYear();
  const full = nums.every((n) => n >= now - 3 && n <= now + 40);
  const short = nums.every((n) => n >= (now % 100) - 3 && n <= (now % 100) + 40) && nums.some((n) => n > 12);
  return full || short ? "year" : null;
}

function bySignal(el: FormControl, sig: string): CardFieldKind | null {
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
    const short = el.maxLength > 0 && el.maxLength <= 2;
    if (/^m{1,2}$|^月$/.test(placeholder) || (short && MONTH_RE.test(sig) && !YEAR_RE.test(sig))) return "cc-exp-month";
    if (/^y{2,4}$|^年$/.test(placeholder) || ((short || el.maxLength === 4) && YEAR_RE.test(sig) && !MONTH_RE.test(sig))) {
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

const TEXTISH = new Set(["text", "tel", "number", ""]);

/**
 * Card fields among `controls` (one form's inputs and selects, in document order), or null
 * when the form takes no card. Explicit `autocomplete="cc-*"` or a card-number field makes a
 * card form; weaker hints (expiry, "security code", holder) only count inside one.
 */
export function detectCardFields(controls: FormControl[], contextText = ""): CardDetection | null {
  const kinds = new Map<FormControl, CardFieldKind>();
  const explicitAcControls = new Set<FormControl>();
  const candidates: FormControl[] = [];
  let strong = false;

  for (const el of controls) {
    if (el instanceof HTMLInputElement) {
      const type = inputType(el);
      if (!TEXTISH.has(type) && type !== "password") continue;
    }
    const tokens = autocompleteTokens(el);
    if (tokens.some((t) => NOT_CARD_AC_TOKENS.has(t))) continue;

    const ac = tokens.map((t) => AC_KINDS[t]).find(Boolean);
    if (ac) {
      kinds.set(el, refineAutocomplete(ac, el));
      explicitAcControls.add(el);
      strong = true;
      continue;
    }
    const sig = fieldSignalsText(el);
    if (el instanceof HTMLInputElement && inputType(el) === "password") {
      // Some checkouts mask the CVV.
      if (CSC_STRONG_RE.test(sig)) kinds.set(el, "cc-csc");
      continue;
    }
    const kind = bySignal(el, sig);
    if (kind === "cc-number" && el instanceof HTMLInputElement) {
      kinds.set(el, kind);
      strong = true;
    } else if (kind === "cc-csc" && CSC_STRONG_RE.test(sig)) {
      kinds.set(el, kind);
    } else if (kind) {
      candidates.push(el);
      kinds.set(el, kind);
    } else if (el instanceof HTMLSelectElement) {
      candidates.push(el);
    }
  }

  const hasCsc = [...kinds.values()].includes("cc-csc");
  const hasName = [...kinds.values()].includes("cc-name");
  const hasExp =
    [...kinds.values()].includes("cc-exp") ||
    ([...kinds.values()].includes("cc-exp-month") && [...kinds.values()].includes("cc-exp-year"));
  const weakCount = candidates.filter((el) => kinds.has(el)).length;
  // A standalone single-control hosted payment iframe containing only an unambiguous CVV/CVC
  // input (e.g. Payone / Adyen / Worldpay split iframes, no page headings/buttons) is a card form.
  const isStandaloneCscFrame =
    hasCsc &&
    controls.length === 1 &&
    !contextText.trim() &&
    controls.some((el) => CSC_UNAMBIGUOUS_RE.test(fieldSignalsText(el)));
  // Split-iframe checkout parent frame: card number & CVV live in hosted iframes while
  // cardholder name + expiry live in the top frame.
  const isSplitParentCardFrame = hasName && hasExp;
  const isCardForm =
    strong ||
    isStandaloneCscFrame ||
    isSplitParentCardFrame ||
    (hasCsc && (weakCount > 0 || CARD_CONTEXT_RE.test(contextText)));
  if (!isCardForm) return null;

  // Selects without a telling label next to the expiry: decide by their options.
  for (const el of candidates) {
    if (kinds.has(el) || !(el instanceof HTMLSelectElement) || NOT_CARD_RE.test(fieldSignalsText(el))) continue;
    const shape = selectShape(el);
    if (shape === "month") kinds.set(el, "cc-exp-month");
    else if (shape === "year") kinds.set(el, "cc-exp-year");
  }

  const fields: CardFields = {};
  const numbers = controls.filter((el): el is HTMLInputElement =>
    el instanceof HTMLInputElement && kinds.get(el) === "cc-number");
  const first = numbers.find((el) => explicitAcControls.has(el)) ?? numbers[0];
  if (first && first.maxLength >= 3 && first.maxLength <= 6) {
    // Boxes after the labelled first one belong to the number.
    const parts = [first];
    for (let i = controls.indexOf(first) + 1; i < controls.length && parts.length < 5; i++) {
      const el = controls[i];
      if (!(el instanceof HTMLInputElement) || !TEXTISH.has(inputType(el))) break;
      if (el.maxLength < 3 || el.maxLength > 6) break;
      const kind = kinds.get(el);
      if (kind && kind !== "cc-number") break;
      parts.push(el);
    }
    if (parts.length >= 3) {
      for (const el of parts) kinds.set(el, "cc-number");
      fields.numberParts = parts;
    }
  }
  if (!fields.numberParts && first) fields.number = first;

  // Assign explicit autocomplete="cc-*" controls first so they beat heuristic guesses
  const ordered = [
    ...controls.filter((el) => explicitAcControls.has(el)),
    ...controls.filter((el) => !explicitAcControls.has(el)),
  ];
  for (const el of ordered) {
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
  for (const [el] of kinds) {
    const used = Object.values(fields).some((v) => v === el || (Array.isArray(v) && v.includes(el as HTMLInputElement)));
    if (!used) kinds.delete(el);
  }
  return kinds.size ? { fields, kinds } : null;
}
