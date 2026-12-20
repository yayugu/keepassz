import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import {
  EXTENSION_ROOT,
  MANIFEST_KEY_MAP,
  extractPlaceholders,
  loadLocales,
  toWebExtLocaleDir,
  writeManifestLocales,
} from "../scripts/i18n.mjs";

function walkSourceFiles(dir) {
  const out = [];
  for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) out.push(...walkSourceFiles(full));
    else if (/\.(ts|tsx)$/.test(ent.name) && ent.name !== "i18n.generated.ts") out.push(full);
  }
  return out;
}

describe("i18n catalogs", () => {
  it("keeps full key and placeholder parity across all locales", () => {
    const catalogs = loadLocales();
    const en = catalogs.get("en");
    expect(en.size).toBeGreaterThan(0);

    const enKeys = [...en.keys()].sort();
    for (const [code, catalog] of catalogs.entries()) {
      const keys = [...catalog.keys()].sort();
      expect(keys, `key mismatch in ${code}.yml`).toEqual(enKeys);

      for (const [key, enVal] of en.entries()) {
        const val = catalog.get(key);
        expect(val.trim().length, `empty value for ${key} in ${code}.yml`).toBeGreaterThan(0);
        expect(
          extractPlaceholders(val),
          `placeholder mismatch for ${key} in ${code}.yml`,
        ).toEqual(extractPlaceholders(enVal));
      }
    }
  });

  it("satisfies Chrome Web Store / AMO manifest string length limits", () => {
    const catalogs = loadLocales();
    for (const [code, catalog] of catalogs.entries()) {
      const name = catalog.get("ext.manifest.name");
      const shortName = catalog.get("ext.manifest.short_name");
      const description = catalog.get("ext.manifest.description");

      expect(name.length, `${code}: ext.manifest.name too long`).toBeLessThanOrEqual(45);
      expect(shortName.length, `${code}: ext.manifest.short_name too long`).toBeLessThanOrEqual(12);
      expect(description.length, `${code}: ext.manifest.description exceeds 132 chars`).toBeLessThanOrEqual(132);
    }
  });

  it("uses every ext.* runtime translation key in extension/src", () => {
    const en = loadLocales().get("en");
    const extKeys = [...en.keys()].filter(
      (k) => k.startsWith("ext.") && !k.startsWith("ext.manifest.") && k !== "ext.locale_name",
    );
    const sourceText = walkSourceFiles(path.join(EXTENSION_ROOT, "src"))
      .map((file) => fs.readFileSync(file, "utf8"))
      .join("\n");

    const unused = extKeys.filter((key) => !sourceText.includes(`"${key}"`) && !sourceText.includes(`'${key}'`));
    expect(unused, "unused ext.* translation keys").toEqual([]);
  });

  it("generates WebExtension _locales/<lang>/messages.json files", () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "kpz-i18n-"));
    try {
      const catalogs = loadLocales();
      writeManifestLocales(tmp, catalogs);
      for (const code of catalogs.keys()) {
        const msgPath = path.join(tmp, "_locales", toWebExtLocaleDir(code), "messages.json");
        const parsed = JSON.parse(fs.readFileSync(msgPath, "utf8"));
        for (const msgName of Object.keys(MANIFEST_KEY_MAP)) {
          expect(parsed[msgName]?.message?.length).toBeGreaterThan(0);
        }
      }
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});
