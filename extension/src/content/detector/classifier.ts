import type { CustomFieldMapping, FieldKind, FormIntent } from "../../shared/types";
import {
  collectInputsDeep,
  computeFieldSelector,
  findLogicalContainer,
  getContainerContextText,
  getLabelTextForInput,
  isElementVisible,
} from "./dom";

export interface ClassifiedField {
  element: HTMLInputElement;
  kind: FieldKind;
  confidence: number;
  selector: string;
}

export interface DetectedForm {
  id: string;
  container: Element;
  intent: FormIntent;
  usernameField?: HTMLInputElement;
  emailField?: HTMLInputElement;
  passwordField?: HTMLInputElement;
  newPasswordField?: HTMLInputElement;
  confirmPasswordField?: HTMLInputElement;
  totpField?: HTMLInputElement;
  totpSplitFields?: HTMLInputElement[];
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

function normalizeSignalText(raw: string): string {
  return raw
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/([A-Z]+)([A-Z][a-z])/g, "$1 $2")
    .replace(/[_\-./[\]]+/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

function fieldSignalsText(input: HTMLInputElement): string {
  const attrs = [
    input.getAttribute("name") ?? "",
    input.getAttribute("id") ?? "",
    input.getAttribute("placeholder") ?? "",
    input.getAttribute("aria-label") ?? "",
    input.getAttribute("data-testid") ?? "",
    input.getAttribute("title") ?? "",
    getLabelTextForInput(input),
  ];
  return normalizeSignalText(attrs.join(" "));
}

function isNegativeField(
  type: string,
  acTokens: string[],
  sig: string,
): boolean {
  if (acTokens.some((tok) => NEGATIVE_AC_TOKENS.has(tok))) return true;
  if (HARD_NEGATIVE_RE.test(sig)) return true;

  const isExplicitEmail = type === "email" || acTokens.includes("email");
  const sigWithoutEmailAddr = sig.replace(EMAIL_ADDRESS_PHRASE_RE, " ");
  if (ADDRESS_NEGATIVE_RE.test(sigWithoutEmailAddr) && !isExplicitEmail) {
    return true;
  }

  const hasPhoneSignal =
    PHONE_NEGATIVE_RE.test(sig) || acTokens.some((tok) => tok === "tel" || tok.startsWith("tel-"));
  if (hasPhoneSignal && !isExplicitEmail && !STRONG_IDENTIFIER_RE.test(sig)) {
    return true;
  }

  return false;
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
  const type = (input.getAttribute("type") ?? input.type ?? "text").toLowerCase();
  const acTokens = (input.getAttribute("autocomplete") ?? "")
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean);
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

  if (isNegativeField(type, acTokens, sig)) {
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

/**
 * Group 4..8 adjacent single-character inputs into a split OTP group.
 */
function findSplitOtpGroup(inputs: HTMLInputElement[]): HTMLInputElement[] | undefined {
  const candidates = inputs.filter((el) => {
    const t = (el.getAttribute("type") ?? el.type ?? "text").toLowerCase();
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
  const hasStrongLoginSubmit = STRONG_LOGIN_CONTEXT_RE.test(submitText);
  const hasSignupSubmit = SIGNUP_CONTEXT_RE.test(submitText);
  const hasStrongLoginHeading = STRONG_LOGIN_CONTEXT_RE.test(ctx.firstHeading);
  const hasSignupHeading = SIGNUP_CONTEXT_RE.test(ctx.firstHeading);

  // Explicit login submit or primary heading beats secondary signup links/buttons in the same form.
  if ((hasStrongLoginSubmit && !hasSignupSubmit) || (hasStrongLoginHeading && !hasSignupHeading)) {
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

/**
 * Main Smart Form Detection Engine entry point.
 */
export function detectForms(
  doc: Document = document,
  opts: DetectOptions = {},
): DetectedForm[] {
  const host = (opts.host ?? window.location.hostname).toLowerCase();

  // 1. Custom field mapping override (KeePassXC-style power-user escape hatch)
  const custom = opts.customMapping;
  if (custom && custom.host.toLowerCase() === host) {
    const u = resolveBySelector(doc, custom.usernameSelector);
    const p = resolveBySelector(doc, custom.passwordSelector);
    const t = resolveBySelector(doc, custom.totpSelector);
    const s = custom.submitSelector
      ? doc.querySelector<HTMLElement>(custom.submitSelector) ?? undefined
      : undefined;
    const anchor = u ?? p ?? t;
    if (anchor) {
      const container = findLogicalContainer(anchor);
      const fields: ClassifiedField[] = [];
      if (u) fields.push({ element: u, kind: "username", confidence: 1, selector: computeFieldSelector(u) });
      if (p) fields.push({ element: p, kind: "current-password", confidence: 1, selector: computeFieldSelector(p) });
      if (t) fields.push({ element: t, kind: "otp-single", confidence: 1, selector: computeFieldSelector(t) });
      return [
        {
          id: "custom-0",
          container,
          intent: t && !p ? "totp-single" : "login-standard",
          usernameField: u,
          passwordField: p,
          totpField: t,
          submitElement: s,
          fields,
        },
      ];
    }
  }

  // 2. Deep collect visible inputs
  const allInputs = collectInputsDeep(doc).filter((el) => isElementVisible(el));

  if (allInputs.length === 0) return [];

  // 3. Group inputs by logical container (<form> or SPA pseudo-form)
  const containerMap = new Map<Element, HTMLInputElement[]>();
  for (const input of allInputs) {
    const container = findLogicalContainer(input);
    const list = containerMap.get(container) ?? [];
    list.push(input);
    containerMap.set(container, list);
  }

  const detected: DetectedForm[] = [];
  let formIdx = 0;

  for (const [container, inputs] of containerMap.entries()) {
    const classified = inputs.map(classifyField);
    const ctx = getContainerContextText(container);
    const combinedCtx = `${ctx.headings} ${ctx.buttons}`;
    const submitElement = findSubmitElement(container);

    // Check split OTP first
    const splitOtp = findSplitOtpGroup(inputs);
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

    // Positional fallback: if there's a password field and an unclassified text input immediately before it,
    // treat that text input as the username field (very common on minimal login forms).
    if (!userField && pwFields.length > 0) {
      const firstPwIdx = classified.indexOf(pwFields[0]);
      for (let i = firstPwIdx - 1; i >= 0; i--) {
        const cand = classified[i];
        const t = (cand.element.getAttribute("type") ?? cand.element.type ?? "text").toLowerCase();
        if (cand.kind === "other" && (t === "text" || t === "" || t === "tel" || t === "email")) {
          const acTokens = (cand.element.getAttribute("autocomplete") ?? "")
            .toLowerCase()
            .split(/\s+/)
            .filter(Boolean);
          const sig = fieldSignalsText(cand.element);
          if (!isNegativeField(t, acTokens, sig) && !isSearchContext(cand.element)) {
            cand.kind = t === "email" ? "email" : "username";
            cand.confidence = 0.72;
            userField = cand;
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
      const isChange =
        CHANGE_PW_CONTEXT_RE.test(combinedCtx) ||
        pwFields[0].kind === "current-password" &&
          CURRENT_PW_RE.test(fieldSignalsText(pwFields[0].element));
      if (isChange && !CONFIRM_PW_RE.test(fieldSignalsText(pwFields[1].element))) {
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
    }

    if (intent === "unknown") continue;

    detected.push({
      id: `form-${formIdx++}`,
      container,
      intent,
      usernameField: userField?.element,
      emailField: emailField?.element ?? (userField?.kind === "email" ? userField.element : undefined),
      passwordField,
      newPasswordField,
      confirmPasswordField,
      totpField: otpSingle?.element,
      submitElement,
      fields: classified.filter((c) => c.kind !== "other"),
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
