import type { CardFieldKind, CustomFieldMapping, FieldKind, FormIntent } from "../../shared/types";
import { type CardFields, detectCardFields } from "./card";
import {
  collectFieldsDeep,
  computeFieldSelector,
  findLogicalContainer,
  type FormControl,
  getContainerContextText,
  isElementVisible,
} from "./dom";
import { autocompleteTokens, fieldSignalsText, inputType } from "./signals";

export { fieldSignalsText, normalizeSignalText } from "./signals";
export type { CardFields } from "./card";

export interface ClassifiedField {
  element: HTMLInputElement;
  kind: FieldKind;
  confidence: number;
  selector: string;
}

/** An input of a login form that is none of username / password / OTP (branch number, PIN…). */
export interface ExtraField {
  element: HTMLInputElement;
  /** Name, id, placeholder and label text, for matching the entry's own fields. */
  signals: string;
  /** Entry field name chosen in "Map Login Fields". */
  mappedField?: string;
}

export interface DetectedForm {
  id: string;
  container: Element;
  intent: FormIntent;
  usernameField?: HTMLInputElement;
  /** The username field was only guessed from its position before the password. */
  usernamePositional?: boolean;
  emailField?: HTMLInputElement;
  passwordField?: HTMLInputElement;
  newPasswordField?: HTMLInputElement;
  confirmPasswordField?: HTMLInputElement;
  totpField?: HTMLInputElement;
  totpSplitFields?: HTMLInputElement[];
  extraFields?: ExtraField[];
  cardFields?: CardFields;
  submitElement?: HTMLElement;
  fields: ClassifiedField[];
}

export interface DetectOptions {
  host?: string;
  customMapping?: CustomFieldMapping;
}

const SUPPORTED_INPUT_TYPES = new Set(["text", "email", "password", "tel", "number", ""]);

// Hard negative keywords that indicate non-credential fields even if paired with email/user words
// (e.g. "Search by email", "Email subject", "Shipping street address").
const HARD_NEGATIVE_RE =
  /\b(search|query|keyword|filter|coupon|promo|voucher|discount|giftcard|zip|postal|postcode|fax|amount|price|qty|quantity|comment|message|subject|captcha|cvv|cvc|card[-_ ]?number|expir|street|city|state|country|first[-_ ]?name|last[-_ ]?name)\b|検索|キーワード|絞り込み|クーポン|プロモ|郵便番号|金額|数量|コメント|お問い合わせ|住所|氏名|フリガナ|カード番号|セキュリティコード/i;

// Context-sensitive negatives: physical address and phone inputs should be rejected on their own,
// but "Email Address" and combined login identifiers like "Email or phone" / "メールアドレスまたは電話番号"
// are legitimate login fields.
const ADDRESS_NEGATIVE_RE = /\baddress\b/i;
const EMAIL_ADDRESS_PHRASE_RE = /\b(e[-_ ]?mail|mail)[-_\s]+address\b/gi;
const PHONE_NEGATIVE_RE = /\b(phone|mobile|cell)\b|電話番号|携帯/i;

const NEGATIVE_AC_TOKENS = new Set([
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
  "given-name",
  "additional-name",
  "family-name",
  "cc-name",
  "cc-given-name",
  "cc-family-name",
  "cc-number",
  "cc-exp",
  "cc-exp-month",
  "cc-exp-year",
  "cc-csc",
  "cc-type",
  "bday",
  "bday-day",
  "bday-month",
  "bday-year",
]);

const USERNAME_RE =
  /\b(user[-_ ]?name|user[-_ ]?id|userid|login[-_ ]?id|login|account|acct|member[-_ ]?id|handle|identifier|uid|uname|e[-_ ]?mail|emailaddress|mailaddress|mail)\b|ユーザー名|ユーザ名|ユーザーid|ユーザid|ログインid|会員id|アカウント|メールアドレス|メール/i;

const STRONG_IDENTIFIER_RE =
  /\b(user[-_ ]?name|user[-_ ]?id|userid|login[-_ ]?id|login|e[-_ ]?mail|emailaddress|mailaddress|mail)\b|ユーザー名|ユーザ名|ユーザーid|ユーザid|ログインid|メールアドレス|メール/i;

const EMAIL_RE = /\b(e[-_ ]?mail|emailaddress|mailaddress|mail)\b|メールアドレス|メール/i;

const NEW_PW_RE =
  /\b(new[-_ ]?pass|create[-_ ]?pass|choose[-_ ]?pass|set[-_ ]?pass|signup[-_ ]?pass|register[-_ ]?pass)\b|新しいパスワード|新規パスワード/i;

const CONFIRM_PW_RE =
  /\b(confirm|re[-_ ]?enter|retype|repeat|verify|again|pass2|password2|pw2)\b|確認|再入力|もう一度/i;

const CURRENT_PW_RE =
  /\b(current[-_ ]?pass|old[-_ ]?pass|existing[-_ ]?pass)\b|現在のパスワード|旧パスワード/i;

const OTP_RE =
  /\b(otp|totp|2fa|mfa|two[-_ ]?factor|auth[-_ ]?code|verif(y|ication)[-_ ]?code|one[-_ ]?time|security[-_ ]?code|passcode|token|pin[-_ ]?code)\b|ワンタイム|認証コード|確認コード|二段階|2段階|セキュリティコード/i;

const STRONG_LOGIN_CONTEXT_RE =
  /\b(sign[-_ ]?in|log[-_ ]?in|signin|login|authenticate)\b|ログイン|サインイン/i;

const LOGIN_CONTEXT_RE =
  /\b(sign[-_ ]?in|log[-_ ]?in|signin|login|authenticate|continue|next)\b|ログイン|サインイン|次へ|続ける|進む/i;

const SIGNUP_CONTEXT_RE =
  /\b(sign[-_ ]?up|signup|register|create[-_ ]?(an[-_ ]?)?account|join|get[-_ ]?started)\b|新規登録|アカウント作成|会員登録|無料で始める/i;

const CHANGE_PW_CONTEXT_RE =
  /\b(change[-_ ]?pass|update[-_ ]?pass|reset[-_ ]?pass)\b|パスワード変更|パスワードを再設定|パスワードの更新/i;

type NegativeReason = "hard" | "address" | "phone" | null;

function negativeReason(type: string, acTokens: string[], sig: string): NegativeReason {
  if (acTokens.some((tok) => NEGATIVE_AC_TOKENS.has(tok))) return "hard";
  if (HARD_NEGATIVE_RE.test(sig)) return "hard";

  const isExplicitEmail = type === "email" || acTokens.includes("email");
  const sigWithoutEmailAddr = sig.replace(EMAIL_ADDRESS_PHRASE_RE, " ");
  if (ADDRESS_NEGATIVE_RE.test(sigWithoutEmailAddr) && !isExplicitEmail) {
    return "address";
  }

  const hasPhoneSignal =
    PHONE_NEGATIVE_RE.test(sig) || acTokens.some((tok) => tok === "tel" || tok.startsWith("tel-"));
  if (hasPhoneSignal && !isExplicitEmail && !STRONG_IDENTIFIER_RE.test(sig)) {
    return "phone";
  }

  return null;
}

function isSearchContext(input: HTMLInputElement): boolean {
  if (input.type.toLowerCase() === "search") return true;
  if (input.getAttribute("role") === "searchbox") return true;
  if (input.closest("[role='search'], header nav, nav")) {
    // Allow if explicitly marked as login/password
    const ac = (input.getAttribute("autocomplete") ?? "").toLowerCase();
    if (ac.includes("username") || ac.includes("password") || input.type === "password") {
      return false;
    }
    const sig = fieldSignalsText(input);
    if (!USERNAME_RE.test(sig)) return true;
  }
  return false;
}

export function classifyField(input: HTMLInputElement): ClassifiedField {
  const selector = computeFieldSelector(input);
  const type = inputType(input);
  const acTokens = autocompleteTokens(input);
  const sig = fieldSignalsText(input);

  // 1. Explicit HTML autocomplete tokens (highest precision)
  if (acTokens.includes("one-time-code")) {
    const isDigit = input.maxLength === 1;
    return { element: input, kind: isDigit ? "otp-digit" : "otp-single", confidence: 0.98, selector };
  }
  if (acTokens.includes("new-password")) {
    const kind = CONFIRM_PW_RE.test(sig) ? "confirm-password" : "new-password";
    return { element: input, kind, confidence: 0.97, selector };
  }
  if (acTokens.includes("current-password")) {
    return { element: input, kind: "current-password", confidence: 0.97, selector };
  }
  if (acTokens.includes("username")) {
    return { element: input, kind: "username", confidence: 0.96, selector };
  }

  // 2. Password input type
  if (type === "password") {
    if (CONFIRM_PW_RE.test(sig)) {
      return { element: input, kind: "confirm-password", confidence: 0.9, selector };
    }
    if (NEW_PW_RE.test(sig)) {
      return { element: input, kind: "new-password", confidence: 0.9, selector };
    }
    if (CURRENT_PW_RE.test(sig)) {
      return { element: input, kind: "current-password", confidence: 0.92, selector };
    }
    return { element: input, kind: "current-password", confidence: 0.85, selector };
  }

  // 3. Reject unsupported types & search / negative fields
  if (!SUPPORTED_INPUT_TYPES.has(type) || isSearchContext(input)) {
    return { element: input, kind: "other", confidence: 0, selector };
  }

  // OTP single-digit or single-field checks BEFORE negative check (because tel/numeric can overlap)
  if (OTP_RE.test(sig)) {
    const isDigit = input.maxLength === 1;
    return { element: input, kind: isDigit ? "otp-digit" : "otp-single", confidence: 0.88, selector };
  }

  if (negativeReason(type, acTokens, sig)) {
    return { element: input, kind: "other", confidence: 0, selector };
  }

  // 4. Email / username detection
  if (type === "email" || acTokens.includes("email")) {
    return { element: input, kind: "email", confidence: 0.9, selector };
  }
  if (USERNAME_RE.test(sig)) {
    const kind = EMAIL_RE.test(sig) ? "email" : "username";
    return { element: input, kind, confidence: 0.82, selector };
  }

  // 5. Single-digit numeric input candidate (checked at container level for split OTP)
  const inputMode = (input.getAttribute("inputmode") ?? "").toLowerCase();
  if (input.maxLength === 1 && (inputMode === "numeric" || type === "tel" || type === "number" || type === "text")) {
    return { element: input, kind: "otp-digit", confidence: 0.5, selector };
  }

  return { element: input, kind: "other", confidence: 0.1, selector };
}

/** A phone number used to sign in (`携帯電話番号` + password, `Mobile number` → Next). */
function isPhoneIdentifier(input: HTMLInputElement): boolean {
  const type = inputType(input);
  if (!["text", "tel", "number", ""].includes(type) || isSearchContext(input)) return false;
  return negativeReason(type, autocompleteTokens(input), fieldSignalsText(input)) === "phone";
}

/**
 * Group 4..8 adjacent single-character inputs into a split OTP group.
 */
function findSplitOtpGroup(inputs: HTMLInputElement[]): HTMLInputElement[] | undefined {
  const candidates = inputs.filter((el) => {
    const t = inputType(el);
    if (!["text", "tel", "number", ""].includes(t)) return false;
    if (el.maxLength === 1) return true;
    const rect = el.getBoundingClientRect();
    if (rect.width > 0 && rect.width <= 56 && el.getAttribute("inputmode") === "numeric") {
      return true;
    }
    return false;
  });
  if (candidates.length >= 4 && candidates.length <= 8) {
    return candidates;
  }
  return undefined;
}

function findSubmitElement(container: Element): HTMLElement | undefined {
  const explicit = container.querySelector<HTMLElement>(
    "button[type='submit'], input[type='submit']",
  );
  if (explicit) return explicit;
  const btns = Array.from(container.querySelectorAll<HTMLElement>("button, [role='button']"));
  return btns.find((b) => {
    const text = b.textContent?.trim() ?? "";
    return LOGIN_CONTEXT_RE.test(text) || SIGNUP_CONTEXT_RE.test(text) || CHANGE_PW_CONTEXT_RE.test(text);
  });
}

function elementActionText(el?: HTMLElement): string {
  if (!el) return "";
  return (el instanceof HTMLInputElement ? el.value : el.textContent)?.trim().toLowerCase() ?? "";
}

/** The page clearly says "sign in" (submit button or first heading), not "sign up". */
function hasStrongLoginCue(ctx: { firstHeading: string }, submitElement?: HTMLElement): boolean {
  const submitText = elementActionText(submitElement);
  return (STRONG_LOGIN_CONTEXT_RE.test(submitText) && !SIGNUP_CONTEXT_RE.test(submitText)) ||
    (STRONG_LOGIN_CONTEXT_RE.test(ctx.firstHeading) && !SIGNUP_CONTEXT_RE.test(ctx.firstHeading));
}

/**
 * Determine whether a single-password-field form is a signup form rather than a login form.
 * Login pages (especially in JP) often include a secondary "Create account / 新規会員登録"
 * button or section inside the same <form>; primary submit / heading login cues must win
 * unless the password input itself explicitly asks for a new password.
 */
function isSinglePasswordSignup(
  single: ClassifiedField,
  ctx: { headings: string; firstHeading: string; buttons: string },
  submitElement?: HTMLElement,
): boolean {
  const sig = fieldSignalsText(single.element);
  if (NEW_PW_RE.test(sig)) return true;

  const submitText = elementActionText(submitElement);
  const hasSignupSubmit = SIGNUP_CONTEXT_RE.test(submitText);
  const hasSignupHeading = SIGNUP_CONTEXT_RE.test(ctx.firstHeading);

  // Explicit login submit or primary heading beats secondary signup links/buttons in the same form.
  if (hasStrongLoginCue(ctx, submitElement)) {
    return false;
  }

  if (single.kind === "new-password") return true;
  if (hasSignupSubmit || hasSignupHeading) return true;

  const combinedCtx = `${ctx.headings} ${ctx.buttons}`;
  return SIGNUP_CONTEXT_RE.test(combinedCtx) && !STRONG_LOGIN_CONTEXT_RE.test(combinedCtx);
}

function resolveBySelector(
  root: Document | ShadowRoot,
  selector?: string,
): HTMLInputElement | undefined {
  if (!selector) return undefined;
  try {
    const el = root.querySelector(selector);
    return el instanceof HTMLInputElement ? el : undefined;
  } catch {
    return undefined;
  }
}

function extraFieldOf(el: HTMLInputElement, mappedField?: string): ExtraField {
  return { element: el, signals: fieldSignalsText(el), mappedField };
}

function detectCustomMapping(doc: Document, custom: CustomFieldMapping): DetectedForm | null {
  const u = resolveBySelector(doc, custom.usernameSelector);
  const p = resolveBySelector(doc, custom.passwordSelector);
  const t = resolveBySelector(doc, custom.totpSelector);
  const s = custom.submitSelector
    ? doc.querySelector<HTMLElement>(custom.submitSelector) ?? undefined
    : undefined;
  const extras = (custom.extraFields ?? [])
    .map((m) => ({ el: resolveBySelector(doc, m.selector), field: m.field }))
    .filter((m): m is { el: HTMLInputElement; field: string } => Boolean(m.el));
  const anchor = u ?? p ?? t ?? extras[0]?.el;
  if (!anchor) return null;
  const container = findLogicalContainer(anchor);
  const fields: ClassifiedField[] = [];
  const add = (element: HTMLInputElement, kind: FieldKind) =>
    fields.push({ element, kind, confidence: 1, selector: computeFieldSelector(element) });
  if (u) add(u, "username");
  if (p) add(p, "current-password");
  if (t) add(t, "otp-single");
  for (const m of extras) add(m.el, "other");
  return {
    id: "custom-0",
    container,
    intent: t && !p ? "totp-single" : "login-standard",
    usernameField: u,
    passwordField: p,
    totpField: t,
    extraFields: extras.map((m) => extraFieldOf(m.el, m.field)),
    submitElement: s,
    fields,
  };
}

const EXTRA_INPUT_TYPES = new Set(["text", "tel", "number", "password", ""]);

/**
 * Main Smart Form Detection Engine entry point.
 */
export function detectForms(
  doc: Document = document,
  opts: DetectOptions = {},
): DetectedForm[] {
  const host = (opts.host ?? window.location.hostname).toLowerCase();

  // 1. Custom field mapping override (KeePassXC-style power-user escape hatch). A mapping of
  // extra fields only adds them to the detected login form.
  const custom = opts.customMapping?.host.toLowerCase() === host ? opts.customMapping : undefined;
  if (custom && (custom.usernameSelector || custom.passwordSelector || custom.totpSelector)) {
    const mapped = detectCustomMapping(doc, custom);
    if (mapped) return [mapped];
  }
  const detected = detectAutomatically(doc);
  if (custom?.extraFields?.length) addMappedExtras(doc, detected, custom);
  return detected;
}

function addMappedExtras(doc: Document, forms: DetectedForm[], custom: CustomFieldMapping): void {
  for (const m of custom.extraFields ?? []) {
    const el = resolveBySelector(doc, m.selector);
    if (!el) continue;
    const form = forms.find((f) => f.container.contains(el) && f.intent.startsWith("login"))
      ?? forms.find((f) => f.intent.startsWith("login"));
    if (!form) continue;
    const extras = (form.extraFields ??= []);
    const existing = extras.find((x) => x.element === el);
    if (existing) existing.mappedField = m.field;
    else extras.push(extraFieldOf(el, m.field));
    if (!form.fields.some((f) => f.element === el)) {
      form.fields.push({ element: el, kind: "other", confidence: 1, selector: computeFieldSelector(el) });
    }
  }
}

function detectAutomatically(doc: Document): DetectedForm[] {

  // 2. Deep collect visible inputs and selects
  const allControls = collectFieldsDeep(doc).filter((el) => isElementVisible(el));
  if (allControls.length === 0) return [];

  // 3. Group by logical container (<form> or SPA pseudo-form)
  const containerMap = new Map<Element, FormControl[]>();
  for (const control of allControls) {
    const container = findLogicalContainer(control);
    const list = containerMap.get(container) ?? [];
    list.push(control);
    containerMap.set(container, list);
  }

  const detected: DetectedForm[] = [];
  let formIdx = 0;

  for (const [container, controls] of containerMap.entries()) {
    const inputs = controls.filter((el): el is HTMLInputElement => el instanceof HTMLInputElement);
    const ctx = getContainerContextText(container);
    const combinedCtx = `${ctx.headings} ${ctx.buttons}`;
    const submitElement = findSubmitElement(container);

    // Payment card fields take their inputs out of login detection.
    let card = detectCardFields(controls, combinedCtx);
    // "Card number + password" is how some card issuers sign in.
    let cardNumberLogin: HTMLInputElement | undefined;
    if (card) {
      const kinds = [...card.kinds.values()];
      const hasPassword = inputs.some((el) => inputType(el) === "password" && card!.kinds.get(el) !== "cc-csc");
      if (hasPassword && kinds.every((k) => k === "cc-number") && !card.fields.numberParts) {
        cardNumberLogin = card.fields.number;
        card = null;
      }
    }
    const cardKinds = card?.kinds ?? new Map<FormControl, CardFieldKind>();
    const loginInputs = inputs.filter((el) => !cardKinds.has(el));
    const cardClassified: ClassifiedField[] = inputs
      .filter((el) => cardKinds.has(el))
      .map((el) => ({ element: el, kind: cardKinds.get(el)!, confidence: 0.9, selector: computeFieldSelector(el) }));

    const classified = loginInputs.map(classifyField);

    // Check split OTP first
    const splitOtp = findSplitOtpGroup(loginInputs);
    if (splitOtp && !classified.some((c) => c.element.type === "password")) {
      const hasOtpCue =
        OTP_RE.test(combinedCtx) ||
        splitOtp.some((el) => (el.getAttribute("autocomplete") ?? "").includes("one-time-code")) ||
        splitOtp.every((el) => el.maxLength === 1);
      if (hasOtpCue) {
        detected.push({
          id: `form-${formIdx++}`,
          container,
          intent: "totp-split",
          totpSplitFields: splitOtp,
          submitElement,
          fields: splitOtp.map((el) => ({
            element: el,
            kind: "otp-digit",
            confidence: 0.92,
            selector: computeFieldSelector(el),
          })),
        });
        continue;
      }
    }

    const pwFields = classified.filter(
      (c) =>
        c.kind === "current-password" ||
        c.kind === "new-password" ||
        c.kind === "confirm-password",
    );
    const otpSingle = classified.find((c) => c.kind === "otp-single");
    const emailField = classified.find((c) => c.kind === "email");
    const explicitUsernameField = classified.find((c) => c.kind === "username");
    let userField = explicitUsernameField ?? emailField;
    let usernamePositional = false;

    // Positional fallback: if there's a password field and an unclassified text input immediately before it,
    // treat that text input as the username field (very common on minimal login forms). A phone
    // number right before a password is how many services sign in.
    if (!userField && pwFields.length > 0) {
      const firstPwIdx = classified.indexOf(pwFields[0]);
      for (let i = firstPwIdx - 1; i >= 0; i--) {
        const cand = classified[i];
        const t = inputType(cand.element);
        if (cand.kind === "other" && (t === "text" || t === "" || t === "tel" || t === "email" || t === "number")) {
          const reason = cand.element === cardNumberLogin
            ? "phone"
            : negativeReason(t, autocompleteTokens(cand.element), fieldSignalsText(cand.element));
          if ((reason === null || reason === "phone") && !isSearchContext(cand.element)) {
            cand.kind = t === "email" ? "email" : "username";
            cand.confidence = 0.72;
            userField = cand;
            usernamePositional = reason === null;
            break;
          }
        }
      }
    }

    // 4. Form intent inference
    let intent: FormIntent = "unknown";
    let passwordField: HTMLInputElement | undefined;
    let newPasswordField: HTMLInputElement | undefined;
    let confirmPasswordField: HTMLInputElement | undefined;

    if (pwFields.length >= 3) {
      intent = "change-password";
      pwFields[0].kind = "current-password";
      pwFields[1].kind = "new-password";
      pwFields[2].kind = "confirm-password";
      passwordField = pwFields[0].element;
      newPasswordField = pwFields[1].element;
      confirmPasswordField = pwFields[2].element;
    } else if (pwFields.length === 2) {
      const firstSig = fieldSignalsText(pwFields[0].element);
      const secondSig = fieldSignalsText(pwFields[1].element);
      const isChange =
        CHANGE_PW_CONTEXT_RE.test(combinedCtx) ||
        pwFields[0].kind === "current-password" &&
          CURRENT_PW_RE.test(firstSig);
      // "Password + PIN" logins (banks, brokers): two secrets, a clear sign-in, and nothing
      // saying "new" or "again".
      const isLoginPair =
        !isChange &&
        pwFields.every((f) => f.kind === "current-password") &&
        !CONFIRM_PW_RE.test(secondSig) &&
        !NEW_PW_RE.test(firstSig) &&
        hasStrongLoginCue(ctx, submitElement);
      if (isLoginPair) {
        intent = "login-standard";
        passwordField = pwFields[0].element;
        pwFields[1].kind = "other";
      } else if (isChange && !CONFIRM_PW_RE.test(secondSig)) {
        intent = "change-password";
        pwFields[0].kind = "current-password";
        pwFields[1].kind = "new-password";
        passwordField = pwFields[0].element;
        newPasswordField = pwFields[1].element;
      } else {
        intent = CHANGE_PW_CONTEXT_RE.test(combinedCtx) ? "change-password" : "signup";
        pwFields[0].kind = "new-password";
        pwFields[1].kind = "confirm-password";
        newPasswordField = pwFields[0].element;
        confirmPasswordField = pwFields[1].element;
      }
    } else if (pwFields.length === 1) {
      const single = pwFields[0];
      if (isSinglePasswordSignup(single, ctx, submitElement)) {
        intent = "signup";
        single.kind = "new-password";
        newPasswordField = single.element;
      } else {
        single.kind = "current-password";
        intent = userField ? "login-standard" : "login-multistep-pw";
        passwordField = single.element;
      }
    } else if (otpSingle) {
      intent = "totp-single";
    } else if (userField) {
      // Multi-step Step 1: no password field yet, require login/next context or explicit autocomplete="username"
      const hasExplicitUserAc = (userField.element.getAttribute("autocomplete") ?? "")
        .toLowerCase()
        .includes("username");
      if (
        hasExplicitUserAc ||
        LOGIN_CONTEXT_RE.test(combinedCtx) ||
        SIGNUP_CONTEXT_RE.test(combinedCtx)
      ) {
        intent = "login-multistep-user";
      }
    } else {
      // Step 1 by phone number: the only text field, on a page that clearly says "sign in".
      const texty = classified.filter((c) => c.kind === "other" && ["text", "tel", "number", ""].includes(inputType(c.element)));
      const phone = texty.length === 1 && isPhoneIdentifier(texty[0].element) ? texty[0] : undefined;
      if (phone && hasStrongLoginCue(ctx, submitElement)) {
        phone.kind = "username";
        phone.confidence = 0.7;
        userField = phone;
        intent = "login-multistep-user";
      }
    }

    if (intent === "unknown" && !card) continue;
    if (intent === "unknown") intent = "credit-card";

    const isLogin = intent === "login-standard" || intent === "login-multistep-pw" || intent === "login-multistep-user";
    const extraFields = isLogin
      ? classified
        .filter((c) => c.kind === "other" && EXTRA_INPUT_TYPES.has(inputType(c.element)) && !isSearchContext(c.element))
        .map((c) => extraFieldOf(c.element))
      : [];

    detected.push({
      id: `form-${formIdx++}`,
      container,
      intent,
      usernameField: userField?.element,
      usernamePositional: usernamePositional || undefined,
      emailField: emailField?.element ?? (userField?.kind === "email" ? userField.element : undefined),
      passwordField,
      newPasswordField,
      confirmPasswordField,
      totpField: otpSingle?.element,
      extraFields: extraFields.length ? extraFields : undefined,
      cardFields: card?.fields,
      submitElement,
      fields: [...classified.filter((c) => c.kind !== "other"), ...cardClassified],
    });
  }

  return detected;
}

export function findFormForInput(
  forms: DetectedForm[],
  input: HTMLInputElement,
): { form: DetectedForm; field: ClassifiedField } | null {
  for (const form of forms) {
    const field = form.fields.find((f) => f.element === input);
    if (field) return { form, field };
    if (form.totpSplitFields?.includes(input)) {
      return {
        form,
        field: {
          element: input,
          kind: "otp-digit",
          confidence: 0.92,
          selector: computeFieldSelector(input),
        },
      };
    }
  }
  return null;
}

export function isCardFieldKind(kind: FieldKind): kind is CardFieldKind {
  return kind.startsWith("cc-");
}
