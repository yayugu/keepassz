import { h, render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { IconBundle } from "../src/shared/types";
import { EntryBadge } from "../src/ui/components/EntryBadge";
import { Detail } from "../src/ui/popup/Detail";
import { estimateStrength, fieldTypography } from "../src/ui/popup/presentation";

const root = document.createElement("div");
afterEach(() => {
  render(null, root);
  vi.unstubAllGlobals();
});

const icons: IconBundle = {
  builtin: {
    example: {
      lightBg: "#ffffff", darkBg: "#303030", svg: "<svg/>", darkSvg: null,
      lightBorder: null, darkBorder: [20, 30, 40, 51], selectedBorder: [255, 255, 255, 102],
    },
  },
  custom: { sample: "data:image/png;base64,AA==" },
  customTile: {
    lightBg: "#ffffff", darkBg: "#222222", lightBorder: [17, 24, 44, 26],
  },
};

describe("entry tiles", () => {
  it("uses the host border, including explicit null and selection overrides, on the same squircle", () => {
    const badge = (dark: boolean, selected: boolean) => {
      render(h(EntryBadge, { title: "Test", iconId: "example", icons, dark, selected }), root);
      return root.querySelector("path");
    };
    expect(badge(false, false)).toBeNull();
    const edge = badge(true, false);
    expect(edge?.getAttribute("stroke")).toBe("rgb(20 30 40 / 0.2)");
    expect(edge?.getAttribute("d")?.match(/C/g)).toHaveLength(12);
    expect(root.querySelector("span")!.style.clipPath).toContain(edge!.getAttribute("d"));
    expect(badge(false, true)?.getAttribute("stroke")).toBe("rgb(255 255 255 / 0.4)");
    expect(badge(true, true)?.getAttribute("stroke")).toBe("rgb(255 255 255 / 0.4)");
  });

  it("prefers custom art and keeps initials borderless even when selected", () => {
    render(h(EntryBadge, { title: "Test", iconId: "example", customIconUuid: "sample", icons, dark: false }), root);
    expect(root.querySelector("img")?.src).toBe(icons.custom.sample);
    expect(root.querySelector("path")?.getAttribute("stroke")).toContain("17 24 44");
    render(h(EntryBadge, { title: "東京", dark: true, selected: true }), root);
    expect(root.textContent).toBe("東");
    expect(root.querySelector("path")).toBeNull();
  });
});

describe("entry presentation", () => {
  it("shows strength, secondary URLs and notes without requesting any secrets", async () => {
    const copy = vi.fn();
    const create = vi.fn();
    const sendMessage = vi.fn((_msg: unknown, reply: (response: unknown) => void) => reply({ entry: {
      title: "Example", hasPassword: true, passwordStrength: "Strong", url: "https://example.org",
      additionalUrls: ["work.example.org"], customFields: [
        { name: "Memo", value: "one\ntwo", protected: false },
        { name: "Private", value: "", protected: true },
      ],
    } }));
    vi.stubGlobal("chrome", { runtime: { sendMessage }, tabs: { create } });
    act(() => render(h(Detail, { uuid: "test", dark: false, icons, copy }), root));
    await vi.waitFor(() => expect(root.querySelector(".kpz-strength")?.textContent).toBe("Strong"));
    expect(root.querySelector(".kpz-notes")?.textContent).toContain("one\ntwo");
    const websites = root.querySelectorAll(".kpz-websites .kpz-field-row");
    expect(websites).toHaveLength(2);
    websites[1].querySelector<HTMLButtonElement>('[title="Copy URL"]')!.click();
    expect(copy).toHaveBeenCalledWith("work.example.org", "URL copied");
    expect(create).not.toHaveBeenCalled();
    websites[1].querySelector<HTMLButtonElement>(".kpz-field")!.click();
    expect(create).toHaveBeenCalledWith({ url: "https://work.example.org" });
    expect(sendMessage).toHaveBeenCalledTimes(1);
    expect(sendMessage.mock.calls[0][0]).toEqual({ type: "get-entry", uuid: "test", includeSecret: false });
  });

  it("matches desktop field tiers for numeric codes, IDs, ordinary text and masks", () => {
    const field = (name: string, value: string, hidden = false) => fieldTypography({ name, value, protected: hidden });
    expect(field("Date", "2025/03/16")).toBe("kpz-tabular");
    expect(field("User ID", "alice")).toBe("kpz-disambig");
    expect(field("Region", "A12")).toBe("kpz-disambig");
    expect(field("Region", "East")).toBe("");
    expect(field("Code", "", true)).toBe("");
  });

  it("accounts for short and repeated characters in generator previews", () => {
    expect(estimateStrength("")).toBe("Empty");
    expect(estimateStrength("Ab3#xyZ")).toBe("Weak");
    expect(estimateStrength("a".repeat(16))).toBe("Weak");
    expect(estimateStrength("abcdefgh")).toBe("Fair");
    expect(estimateStrength("abcdefghijkl")).toBe("Good");
    expect(estimateStrength("abcdefghijklmnop")).toBe("Strong");
    expect(estimateStrength("abcdefghijklmnopQRST")).toBe("Fantastic");
  });
});
