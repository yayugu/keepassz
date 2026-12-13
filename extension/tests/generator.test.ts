import { describe, expect, it } from "vitest";
import {
  DEFAULT_GENERATOR_OPTIONS, type GeneratorOptions, fieldRulesFor, generatePassword, normalizeGeneratorOptions,
  parsePasswordRules, strengthFromBits,
} from "../src/shared/generator";

const opts = (patch: Partial<GeneratorOptions> = {}): GeneratorOptions => ({ ...DEFAULT_GENERATOR_OPTIONS, ...patch });
const many = (o: GeneratorOptions, rules = {}) => Array.from({ length: 200 }, () => generatePassword(o, rules));

describe("generatePassword", () => {
  it("uses every enabled set, only those sets, at the requested length", () => {
    for (const { password, adjusted } of many(opts({ length: 12 }))) {
      expect(password).toHaveLength(12);
      expect(password).toMatch(/[A-Z]/);
      expect(password).toMatch(/[a-z]/);
      expect(password).toMatch(/[0-9]/);
      expect(password).toMatch(/[^A-Za-z0-9]/);
      expect(password).not.toMatch(/[0O1lI|]/);
      expect(adjusted).toBe(false);
    }
    for (const { password } of many(opts({ upper: false, symbols: false }))) {
      expect(password).toMatch(/^[a-z2-9]{20}$/);
    }
  });

  it("builds passphrases from words with independent capitalize and number options", () => {
    const plain = many(opts({ mode: "passphrase", words: 4, capitalize: false, wordNumber: false, digits: true }));
    for (const { password } of plain) expect(password).toMatch(/^[a-z]+(-[a-z]+){3}$/);
    for (const { password } of many(opts({ mode: "passphrase", words: 3, separator: ".", digits: false }))) {
      const words = password.split(".");
      expect(words).toHaveLength(3);
      expect(words.filter((w) => /^[A-Z]+\d?$/.test(w))).toHaveLength(1);
      expect(password.match(/\d/g)).toHaveLength(1);
    }
  });

  it("rates passphrases by word entropy rather than character variety", () => {
    const { password, bits } = generatePassword(opts({ mode: "passphrase", words: 5 }));
    expect(password.length).toBeGreaterThan(25);
    expect(strengthFromBits(bits, password.length)).toBe("Fair");
    const random = generatePassword(opts({ length: 20 }));
    expect(strengthFromBits(random.bits, 20)).toBe("Fantastic");
    expect(strengthFromBits(0, 0)).toBe("Empty");
  });

  it("fits maxlength, minlength and passwordrules", () => {
    for (const { password, adjusted } of many(opts({ length: 30 }), { maxLength: 16 })) {
      expect(password).toHaveLength(16);
      expect(adjusted).toBe(true);
    }
    expect(generatePassword(opts({ length: 8 }), { minLength: 12 }).password).toHaveLength(12);

    const rules = parsePasswordRules("minlength: 10; maxlength: 14; required: lower; required: digit; required: [-_]; max-consecutive: 2;");
    for (const { password } of many(opts({ length: 20, upper: true, symbols: false }), rules)) {
      expect(password).toHaveLength(14);
      expect(password).toMatch(/^[A-Za-z2-9_-]+$/);
      expect(password).toMatch(/[a-z]/);
      expect(password).toMatch(/\d/);
      expect(password).toMatch(/[-_]/);
      expect(password).not.toMatch(/(.)\1\1/);
    }
  });

  it("switches a passphrase to random characters when the site cannot take it", () => {
    const { password, adjusted, fallback } = generatePassword(opts({ mode: "passphrase", words: 6 }), { maxLength: 12 });
    expect(password).toHaveLength(12);
    expect(adjusted).toBe(true);
    expect(fallback).toBe(true);
    const digitsOnly = generatePassword(opts({ mode: "passphrase" }), parsePasswordRules("allowed: digit; maxlength: 6"));
    expect(digitsOnly.password).toMatch(/^[2-9]{6}$/);
  });

  it("honors the pattern attribute", () => {
    for (const { password } of many(opts({ length: 10 }), { pattern: "[A-Za-z0-9]+" })) {
      expect(password).toMatch(/^[A-Za-z0-9]{10}$/);
    }
  });
});

describe("parsePasswordRules / fieldRulesFor", () => {
  it("parses classes, custom sets and limits", () => {
    const rules = parsePasswordRules("required: upper, lower; allowed: [!]]; max-consecutive: 3; maxlength: 20; bogus: 1");
    expect(rules.maxLength).toBe(20);
    expect(rules.maxConsecutive).toBe(3);
    expect(rules.required).toHaveLength(1);
    expect(rules.allowed).toContain("!");
    expect(rules.allowed).toContain("]");
    expect(rules.allowed).toContain("A");
    expect(parsePasswordRules("")).toEqual({});
  });

  it("combines the new and confirmation fields", () => {
    document.body.innerHTML = `
      <input id="a" type="password" maxlength="24" minlength="10" passwordrules="required: digit">
      <input id="b" type="password" maxlength="16" pattern="[a-z0-9]+">`;
    const rules = fieldRulesFor([document.getElementById("a") as HTMLInputElement, document.getElementById("b") as HTMLInputElement]);
    expect(rules).toMatchObject({ maxLength: 16, minLength: 10, pattern: "[a-z0-9]+" });
    expect(rules.required?.[0]).toContain("5");
  });
});

describe("normalizeGeneratorOptions", () => {
  it("clamps values and keeps one character set", () => {
    const o = normalizeGeneratorOptions({ length: 500, words: 1, separator: "/", upper: false, lower: false, digits: false, symbols: false });
    expect(o).toMatchObject({ length: 64, words: 3, separator: "-", lower: true });
    expect(normalizeGeneratorOptions(null)).toEqual(DEFAULT_GENERATOR_OPTIONS);
  });
});
