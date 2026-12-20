import type { ComponentChild } from "preact";
import { useLayoutEffect, useState } from "preact/hooks";
import {
  LOCALE_NATIVE_NAMES,
  MESSAGES,
  SUPPORTED_LOCALES,
  type LanguageSetting,
  type Locale,
  type MessageKey,
  type MessageParams,
} from "./i18n.generated";
import type { PasswordStrength } from "./types";

export {
  LOCALE_NATIVE_NAMES,
  SUPPORTED_LOCALES,
  type LanguageSetting,
  type Locale,
  type MessageKey,
  type MessageParams,
};

type KeysWithParams = keyof MessageParams;
type KeysWithoutParams = Exclude<MessageKey, KeysWithParams>;

let currentLocale: Locale = detectBrowserLocale();
const listeners = new Set<(locale: Locale) => void>();

/** Normalizes a BCP 47 / POSIX locale tag (e.g. `ja-JP`, `ja_JP`) to a bundled locale. */
export function normalizeSupportedLocale(raw: string | null | undefined): Locale | null {
  if (!raw) return null;
  const base = raw.split(/[.@]/)[0].trim().toLowerCase().replace(/_/g, "-");
  if (!base) return null;
  const exact = SUPPORTED_LOCALES.find((code) => code.toLowerCase() === base);
  if (exact) return exact;
  const primary = base.split("-")[0];
  return SUPPORTED_LOCALES.find((code) => code.toLowerCase() === primary) ?? null;
}

export function isLanguageSetting(value: unknown): value is LanguageSetting {
  return value === "system" || (typeof value === "string" && SUPPORTED_LOCALES.includes(value as Locale));
}

/** Detects the browser's UI language, falling back to `"en"`. */
export function detectBrowserLocale(): Locale {
  try {
    const uiLang = typeof chrome !== "undefined" ? chrome.i18n?.getUILanguage?.() : undefined;
    const matched = normalizeSupportedLocale(uiLang);
    if (matched) return matched;
  } catch {
    // ignore outside extension runtime
  }
  if (typeof navigator !== "undefined") {
    const candidates = [navigator.language, ...(navigator.languages ?? [])];
    for (const tag of candidates) {
      const matched = normalizeSupportedLocale(tag);
      if (matched) return matched;
    }
  }
  return "en";
}

export function resolveLocale(setting: LanguageSetting = "system"): Locale {
  if (setting !== "system" && SUPPORTED_LOCALES.includes(setting)) {
    return setting;
  }
  return detectBrowserLocale();
}

export function activeLocale(): Locale {
  return currentLocale;
}

/** Applies the resolved locale, updates `<html lang>`, and notifies reactive listeners. */
export function applyLocale(setting: LanguageSetting = "system"): Locale {
  const resolved = resolveLocale(setting);
  const changed = resolved !== currentLocale;
  currentLocale = resolved;
  if (typeof document !== "undefined" && document.documentElement) {
    document.documentElement.lang = resolved;
  }
  if (changed) {
    for (const listener of listeners) listener(resolved);
  }
  return resolved;
}

export function subscribeLocale(listener: (locale: Locale) => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** React/Preact hook that applies an optional setting and re-renders on locale changes. */
export function useLocale(setting?: LanguageSetting): Locale {
  const [locale, setLocale] = useState<Locale>(() =>
    setting !== undefined ? resolveLocale(setting) : currentLocale,
  );
  useLayoutEffect(() => {
    if (setting !== undefined) {
      setLocale(applyLocale(setting));
    }
  }, [setting]);
  useLayoutEffect(() => subscribeLocale(setLocale), []);
  return locale;
}

export function useDocumentTitle(key: KeysWithoutParams): void {
  const locale = useLocale();
  useLayoutEffect(() => {
    if (typeof document !== "undefined") {
      document.title = tFor(locale, key);
    }
  }, [locale, key]);
}

function interpolate(template: string, params?: Record<string, string | number>): string {
  if (!params) return template;
  return template.replace(/%\{([a-zA-Z0-9_]+)\}/g, (match, name: string) =>
    Object.prototype.hasOwnProperty.call(params, name) ? String(params[name]) : match,
  );
}

export function tFor<K extends KeysWithoutParams>(locale: Locale, key: K): string;
export function tFor<K extends KeysWithParams>(locale: Locale, key: K, params: MessageParams[K]): string;
export function tFor(locale: Locale, key: MessageKey, params?: Record<string, string | number>): string {
  const template = (MESSAGES[locale]?.[key] ?? MESSAGES.en[key]) as string;
  return interpolate(template, params);
}

export function t<K extends KeysWithoutParams>(key: K): string;
export function t<K extends KeysWithParams>(key: K, params: MessageParams[K]): string;
export function t(key: MessageKey, params?: Record<string, string | number>): string {
  return tFor(currentLocale, key as never, params as never);
}

/**
 * Formats a message into an array of strings and JSX nodes so inline markup
 * (e.g. `<strong>{host}</strong>`) respects target-language word order.
 */
export function tParts<K extends KeysWithParams>(
  key: K,
  values: { [P in keyof MessageParams[K]]: ComponentChild },
  locale: Locale = currentLocale,
): ComponentChild[] {
  const template = (MESSAGES[locale]?.[key] ?? MESSAGES.en[key]) as string;
  const parts: ComponentChild[] = [];
  const re = /%\{([a-zA-Z0-9_]+)\}/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = re.exec(template)) !== null) {
    if (match.index > lastIndex) {
      parts.push(template.slice(lastIndex, match.index));
    }
    const name = match[1] as keyof MessageParams[K];
    parts.push(Object.prototype.hasOwnProperty.call(values, name) ? values[name] : match[0]);
    lastIndex = match.index + match[0].length;
  }
  if (lastIndex < template.length) {
    parts.push(template.slice(lastIndex));
  }
  return parts;
}

const STRENGTH_KEYS: Record<PasswordStrength, KeysWithoutParams> = {
  Empty: "strength.empty",
  Weak: "strength.weak",
  Fair: "strength.fair",
  Good: "strength.good",
  Strong: "strength.strong",
  Fantastic: "strength.fantastic",
};

export function strengthLabel(strength: PasswordStrength, locale: Locale = currentLocale): string {
  return tFor(locale, STRENGTH_KEYS[strength]);
}

// Mirrors `crates/keepassz/src/i18n.rs::custom_field_display_label`.
const CUSTOM_FIELD_KEYS: Record<string, KeysWithoutParams> = {
  "Cardholder Name": "field.cardholder_name",
  Cardholder: "field.cardholder_name",
  "Card Number": "field.card_number",
  Expiration: "field.expiration",
  CVV: "field.cvv",
  PIN: "field.pin",
  "Network Name": "field.network_name",
  "Security Type": "field.security_type",
  "Bank Name": "field.bank_name",
  "Branch Name": "field.branch_name",
  "Account Type": "field.account_type",
  "Account Number": "field.account_number",
  "Account Holder": "field.account_holder",
  "License Key": "field.license_key",
  "Licensed To": "field.licensed_to",
  "Registered Email": "field.registered_email",
  Version: "field.version",
  "Full Name": "field.full_name",
  "ID Number": "field.id_number",
  "Issued Date": "field.issued_date",
  "Expiry Date": "field.expiry_date",
  Email: "field.email",
  Phone: "field.phone",
  "Recovery Code": "field.recovery_code",
  "Security Question": "field.security_question",
  "Security Answer": "field.security_answer",
};

export function customFieldDisplayLabel(canonicalName: string, locale: Locale = currentLocale): string {
  const key = CUSTOM_FIELD_KEYS[canonicalName];
  return key ? tFor(locale, key) : canonicalName;
}

const KNOWN_ERROR_KEYS: Record<string, KeysWithoutParams> = {
  "Disconnected from KeePassZ": "ext.error.disconnected",
  "Invalid encrypted response from KeePassZ": "ext.error.invalid_response",
  "Failed to decrypt response from KeePassZ": "ext.error.decrypt_failed",
  "Missing server public key": "ext.error.missing_key",
  "Not connected to KeePassZ": "ext.error.not_connected",
  "No NaCl session": "ext.error.no_session",
  "Not associated with KeePassZ": "ext.error.not_associated",
  "Association did not return an ID": "ext.error.missing_association_id",
};

export function localizeError(message: string, locale: Locale = currentLocale): string {
  const key = KNOWN_ERROR_KEYS[message];
  if (key) return tFor(locale, key);
  const timeoutMatch = /^Timeout waiting for (.+)$/.exec(message);
  if (timeoutMatch) return tFor(locale, "ext.error.timeout", { action: timeoutMatch[1] });
  return message;
}
