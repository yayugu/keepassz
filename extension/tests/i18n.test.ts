import { afterEach, describe, expect, it } from "vitest";
import { resolveToolbarActionState } from "../src/background/action-state";
import {
  activeLocale,
  applyLocale,
  customFieldDisplayLabel,
  localizeError,
  normalizeSupportedLocale,
  strengthLabel,
  t,
  tFor,
  tParts,
} from "../src/shared/i18n";
import { usedAgo } from "../src/ui/popup/presentation";

afterEach(() => {
  applyLocale("en");
});

describe("i18n runtime", () => {
  it("normalizes BCP 47 and POSIX locale tags", () => {
    expect(normalizeSupportedLocale("en")).toBe("en");
    expect(normalizeSupportedLocale("en-US")).toBe("en");
    expect(normalizeSupportedLocale("en_GB.UTF-8")).toBe("en");
    expect(normalizeSupportedLocale("ja")).toBe("ja");
    expect(normalizeSupportedLocale("ja-JP")).toBe("ja");
    expect(normalizeSupportedLocale("JA_jp")).toBe("ja");
    expect(normalizeSupportedLocale("fr-FR")).toBeNull();
    expect(normalizeSupportedLocale("")).toBeNull();
  });

  it("switches active locale, updates <html lang>, and formats interpolated & rich messages", () => {
    expect(applyLocale("ja")).toBe("ja");
    expect(activeLocale()).toBe("ja");
    expect(document.documentElement.lang).toBe("ja");
    expect(t("ext.popup.hidden_on_host", { host: "example.com" })).toBe("example.comでは非表示");
    expect(tFor("en", "ext.popup.hidden_on_host", { host: "example.com" })).toBe("Hidden on example.com");

    expect(tParts("ext.toast.add_url_prompt", { host: "HOST", title: "TITLE" })).toEqual([
      "「",
      "TITLE",
      "」に",
      "HOST",
      "を追加しますか？",
    ]);
    expect(tParts("ext.toast.add_url_prompt", { host: "HOST", title: "TITLE" }, "en")).toEqual([
      "Add ",
      "HOST",
      " to “",
      "TITLE",
      "”?",
    ]);
  });

  it("localizes domain helpers (strength, custom fields, errors, toolbar, relative time)", () => {
    applyLocale("ja");
    expect(strengthLabel("Strong")).toBe("強い");
    expect(customFieldDisplayLabel("Card Number")).toBe("カード番号");
    expect(customFieldDisplayLabel("MyCustomField")).toBe("MyCustomField");
    expect(localizeError("Not connected to KeePassZ")).toBe("KeePassZに接続されていません");
    expect(localizeError("Timeout waiting for get-logins")).toBe("get-loginsの応答がタイムアウトしました");
    expect(localizeError("Arbitrary host error")).toBe("Arbitrary host error");
    expect(resolveToolbarActionState({ connected: false, vaultUnlocked: false, associated: false }, false).title).toBe(
      "KeePassZ — オフライン",
    );

    const now = 10 * 3_600_000;
    expect(usedAgo(now - 20_000, now)).toBe("たった今");
    expect(usedAgo(now - 5 * 60_000, now)).toBe("5分前");
    expect(usedAgo(now - 3 * 3_600_000, now)).toBe("3時間前");
  });
});
