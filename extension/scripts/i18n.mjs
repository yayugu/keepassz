import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const EXTENSION_ROOT = path.resolve(__dirname, "..");
export const LOCALES_DIR = path.resolve(EXTENSION_ROOT, "../crates/keepassz/locales");
export const GENERATED_TS_PATH = path.join(EXTENSION_ROOT, "src/shared/i18n.generated.ts");

/** Keys written into WebExtension `_locales/<lang>/messages.json` for `manifest.json`. */
export const MANIFEST_KEY_MAP = {
  extName: "ext.manifest.name",
  extShortName: "ext.manifest.short_name",
  extDescription: "ext.manifest.description",
  cmdOpenPopup: "ext.manifest.cmd_open_popup",
  cmdAutofill: "ext.manifest.cmd_autofill",
};

const SHARED_EXACT_KEYS = new Set([
  "common.cancel",
  "common.save",
  "common.close",
  "common.back",
  "common.remove",
  "common.copy",
  "common.add",
  "common.open",
  "common.untitled",
  "time.just_now",
  "time.minutes_ago",
  "time.hours_ago",
  "strength.empty",
  "strength.weak",
  "strength.fair",
  "strength.good",
  "strength.strong",
  "strength.fantastic",
  "field.title",
  "field.username",
  "field.password",
  "field.website",
  "field.notes",
  "field.otp",
  "field.passkey",
  "field.cardholder_name",
  "field.card_number",
  "field.expiration",
  "field.cvv",
  "field.pin",
  "field.network_name",
  "field.security_type",
  "field.bank_name",
  "field.branch_name",
  "field.account_type",
  "field.account_number",
  "field.account_holder",
  "field.license_key",
  "field.licensed_to",
  "field.registered_email",
  "field.version",
  "field.full_name",
  "field.id_number",
  "field.issued_date",
  "field.expiry_date",
  "field.email",
  "field.phone",
  "field.recovery_code",
  "field.security_question",
  "field.security_answer",
  "generator.title",
  "generator.pronounceable",
  "generator.words",
  "generator.length",
  "generator.characters",
  "generator.charset_upper",
  "generator.charset_lower",
  "generator.charset_digits",
  "generator.charset_symbols",
  "generator.separator",
  "generator.sep_hyphen",
  "generator.sep_period",
  "generator.sep_underscore",
  "generator.sep_space",
  "generator.capitalize",
  "generator.include_number",
  "generator.use_password",
  "settings.general.group_appearance",
  "settings.general.theme",
  "settings.general.theme_system",
  "settings.general.theme_light",
  "settings.general.theme_dark",
  "settings.general.language",
  "settings.general.zoom_reset",
  "settings.general.zoom_in",
  "settings.general.zoom_out",
  "workspace.sidebar.favorites",
  "workspace.sidebar.all_items",
  "workspace.toast.copied",
]);

/**
 * Strict parser for the 2-space nested YAML subset used by `crates/keepassz/locales/*.yml`
 * (mirrors `crates/keepassz/src/i18n.rs::parse_locale_yaml`).
 */
export function parseLocaleYaml(content, sourceName = "<yaml>") {
  const out = new Map();
  const stack = [];
  const lines = content.split(/\r?\n/);

  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    const trimmed = raw.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;

    const indent = raw.length - raw.trimStart().length;
    const colon = trimmed.indexOf(":");
    if (colon <= 0) {
      throw new Error(`${sourceName}:${i + 1}: expected "key:" or "key: \\"value\\""`);
    }
    const key = trimmed.slice(0, colon).trim();
    if (!/^[a-z0-9_]+$/.test(key)) {
      throw new Error(`${sourceName}:${i + 1}: invalid key "${key}"`);
    }
    const valRaw = trimmed.slice(colon + 1).trim();

    while (stack.length > 0 && stack[stack.length - 1].indent >= indent) {
      stack.pop();
    }

    if (!valRaw) {
      stack.push({ indent, key });
      continue;
    }

    if (!valRaw.startsWith('"') || !valRaw.endsWith('"')) {
      throw new Error(`${sourceName}:${i + 1}: translation values must be double-quoted strings`);
    }
    let value;
    try {
      value = JSON.parse(valRaw);
    } catch (err) {
      throw new Error(`${sourceName}:${i + 1}: invalid string literal: ${err.message}`);
    }

    const fullKey = [...stack.map((s) => s.key), key].join(".");
    if (out.has(fullKey)) {
      throw new Error(`${sourceName}:${i + 1}: duplicate translation key "${fullKey}"`);
    }
    out.set(fullKey, value);
  }
  return out;
}

export function extractPlaceholders(str) {
  const vars = new Set();
  const re = /%\{([a-zA-Z0-9_]+)\}/g;
  let m;
  while ((m = re.exec(str)) !== null) {
    vars.add(m[1]);
  }
  return [...vars].sort();
}

export function isExtensionRuntimeKey(key) {
  if (key.startsWith("ext.")) {
    return !key.startsWith("ext.manifest.") && key !== "ext.locale_name";
  }
  return SHARED_EXACT_KEYS.has(key);
}

/** Converts BCP 47 locale codes (e.g. `zh-CN`) to WebExtension `_locales/` folder names (`zh_CN`). */
export function toWebExtLocaleDir(code) {
  return code.replace(/-/g, "_");
}

export function loadLocales(localesDir = LOCALES_DIR) {
  const files = fs
    .readdirSync(localesDir)
    .filter((name) => name.endsWith(".yml"))
    .sort((a, b) => (a === "en.yml" ? -1 : b === "en.yml" ? 1 : a.localeCompare(b)));

  if (!files.includes("en.yml")) {
    throw new Error(`Missing source-of-truth locale: ${path.join(localesDir, "en.yml")}`);
  }

  const catalogs = new Map();
  for (const file of files) {
    const code = file.slice(0, -4);
    const fullPath = path.join(localesDir, file);
    catalogs.set(code, parseLocaleYaml(fs.readFileSync(fullPath, "utf8"), fullPath));
  }
  return catalogs;
}

export function buildGeneratedI18nSource(catalogs) {
  const localeCodes = [...catalogs.keys()];
  const en = catalogs.get("en");
  if (!en) throw new Error("Missing en catalog");

  for (const key of SHARED_EXACT_KEYS) {
    if (!en.has(key)) {
      throw new Error(`Shared key "${key}" does not exist in en.yml`);
    }
  }

  const runtimeKeys = [...en.keys()].filter(isExtensionRuntimeKey);

  const nativeNames = {};
  const messages = {};
  for (const code of localeCodes) {
    const catalog = catalogs.get(code);
    const nativeName = catalog.get("ext.locale_name");
    if (!nativeName) {
      throw new Error(`Locale "${code}" is missing required key "ext.locale_name"`);
    }
    nativeNames[code] = nativeName;

    const bucket = {};
    for (const key of runtimeKeys) {
      const value = catalog.get(key);
      if (value === undefined) {
        throw new Error(`Locale "${code}" is missing key "${key}"`);
      }
      bucket[key] = value;
    }
    messages[code] = bucket;
  }

  const paramEntries = [];
  for (const key of runtimeKeys) {
    const vars = extractPlaceholders(en.get(key));
    if (vars.length > 0) {
      const fields = vars.map((v) => `${v}: string | number`).join("; ");
      paramEntries.push(`  ${JSON.stringify(key)}: { ${fields} };`);
    }
  }

  return [
    "// Auto-generated by scripts/i18n.mjs from crates/keepassz/locales/*.yml — do not edit.",
    "",
    `export const SUPPORTED_LOCALES = ${JSON.stringify(localeCodes)} as const;`,
    "export type Locale = (typeof SUPPORTED_LOCALES)[number];",
    'export type LanguageSetting = "system" | Locale;',
    "",
    `export const LOCALE_NATIVE_NAMES: Record<Locale, string> = ${JSON.stringify(nativeNames, null, 2)};`,
    "",
    `export const MESSAGES = ${JSON.stringify(messages, null, 2)} as const;`,
    "",
    "export type MessageKey = keyof typeof MESSAGES.en;",
    "",
    "export interface MessageParams {",
    ...paramEntries,
    "}",
    "",
  ].join("\n");
}

export function writeGeneratedI18n(localesDir = LOCALES_DIR, outPath = GENERATED_TS_PATH) {
  const catalogs = loadLocales(localesDir);
  const content = buildGeneratedI18nSource(catalogs);
  const prev = fs.existsSync(outPath) ? fs.readFileSync(outPath, "utf8") : null;
  if (prev !== content) {
    fs.writeFileSync(outPath, content, "utf8");
  }
  return catalogs;
}

export function writeManifestLocales(outdir, catalogs = loadLocales()) {
  for (const [code, catalog] of catalogs.entries()) {
    const dir = path.join(outdir, "_locales", toWebExtLocaleDir(code));
    fs.mkdirSync(dir, { recursive: true });
    const out = {};
    for (const [msgName, yamlKey] of Object.entries(MANIFEST_KEY_MAP)) {
      const message = catalog.get(yamlKey);
      if (!message) {
        throw new Error(`Locale "${code}" is missing manifest key "${yamlKey}"`);
      }
      out[msgName] = { message };
    }
    fs.writeFileSync(path.join(dir, "messages.json"), JSON.stringify(out, null, 2) + "\n", "utf8");
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  writeGeneratedI18n();
}
