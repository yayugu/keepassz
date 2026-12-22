import { h, render } from "preact";
import { act } from "preact/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { applyLocale } from "../src/shared/i18n";
import type { EntrySummary, IconBundle } from "../src/shared/types";
import { resolveToolbarActionState, schemeAfterDeviceProbe, toolbarIconPaths } from "../src/background/action-state";
import { EntryBadge } from "../src/ui/components/EntryBadge";
import { KpzLogoMark } from "../src/ui/components/Icons";
import { Detail } from "../src/ui/popup/Detail";
import { fieldTypography, groupPopupEntries, splitGeneratedHistory, usedAgo } from "../src/ui/popup/presentation";

const root = document.createElement("div");
beforeEach(() => {
  applyLocale("en");
});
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
    // jsdom's CSS parser re-serializes `path()` with spaces between commands and numbers.
    const compact = (d: string | null | undefined) => d?.replace(/\s+/g, "");
    expect(compact(root.querySelector("span")!.style.clipPath)).toContain(compact(edge!.getAttribute("d")));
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

  it("sizes tiles and initials in px (unitless numbers are dropped by the DOM)", () => {
    render(h(EntryBadge, { title: "Test", iconId: "example", icons, dark: true, size: 40 }), root);
    const tile = root.querySelector<HTMLElement>(".kpz-badge")!;
    expect([tile.style.width, tile.style.height]).toEqual(["40px", "40px"]);
    render(h(EntryBadge, { title: "Test", dark: false, size: 40 }), root);
    expect(root.querySelector<HTMLElement>(".kpz-badge")!.style.fontSize).toBe("16px");
    render(h(KpzLogoMark, { size: 64 }), root);
    expect(root.querySelector<HTMLElement>(".kpz-logo")!.style.width).toBe("64px");
  });
});

describe("logo artwork", () => {
  it("uses the flat mark through 32 CSS pixels regardless of pixel density", () => {
    for (const density of [1, 2, 3]) {
      vi.stubGlobal("devicePixelRatio", density);
      for (const size of [16, 24, 28, 32, 33, 48, 64]) {
        render(h(KpzLogoMark, { size }), root);
        expect(root.querySelector(".kpz-logo-small") !== null).toBe(size <= 32);
      }
    }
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

  it("groups entries into This Site, Favorites, and All Items without duplicating matched favorites", () => {
    const mk = (uuid: string, matchedForUrl: boolean, favorite: boolean): EntrySummary => ({
      uuid, title: uuid, username: "", subtitle: "", url: "", groupName: "", groupUuid: "",
      favorite, hasTotp: false, hasPasskey: false, iconId: null, customIconUuid: null, matchedForUrl,
    });
    const list = [
      mk("site-fav", true, true),
      mk("other-1", false, false),
      mk("fav-1", false, true),
      mk("site-2", true, false),
      mk("fav-2", false, true),
    ];

    const grouped = groupPopupEntries(list, "");
    expect(grouped.sections).toBe(true);
    expect(grouped.matches.map((e) => e.uuid)).toEqual(["site-fav", "site-2"]);
    expect(grouped.favorites.map((e) => e.uuid)).toEqual(["fav-1", "fav-2"]);
    expect(grouped.other.map((e) => e.uuid)).toEqual(["other-1"]);
    expect(grouped.ordered.map((e) => e.uuid)).toEqual(["site-fav", "site-2", "fav-1", "fav-2", "other-1"]);

    const flat = groupPopupEntries(list, "site");
    expect(flat.sections).toBe(false);
    expect(flat.matches).toEqual(list);
    expect(flat.favorites).toEqual([]);
    expect(flat.other).toEqual([]);
    expect(flat.ordered).toEqual(list);
  });
});

describe("toolbar action state", () => {
  it("carries the state in the icon: active, unavailable (offline/locked), connect, off here", () => {
    const state = (connected: boolean, vaultUnlocked: boolean, associated: boolean, excluded = false) =>
      resolveToolbarActionState({ connected, vaultUnlocked, associated }, excluded);
    expect(state(true, true, true)).toEqual({ icon: "active", title: "KeePassZ" });
    expect(state(true, true, true, true)).toEqual({ icon: "off", title: "KeePassZ — Disabled on this site" });
    expect(state(true, false, true)).toEqual({ icon: "muted", title: "KeePassZ — Locked" });
    expect(state(true, true, false)).toEqual({ icon: "connect", title: "KeePassZ — Connect to KeePassZ" });
    expect(state(false, false, false)).toEqual({ icon: "muted", title: "KeePassZ — Offline" });
    // Disabled sites only show once everything else is fine.
    expect(state(false, false, false, true).icon).toBe("muted");
    expect(state(true, true, false, true).icon).toBe("connect");
  });
  it("lets the device's mode count only where Chrome follows it", () => {
    expect(schemeAfterDeviceProbe(undefined, undefined, "dark")).toBe("dark");
    // Dark picked in Chrome on a light device: a restart keeps it.
    expect(schemeAfterDeviceProbe("dark", "light", "light")).toBe("dark");
    expect(schemeAfterDeviceProbe("dark", undefined, "light")).toBe("dark");
    // Chrome followed the device, which changed while Chrome was closed.
    expect(schemeAfterDeviceProbe("light", "light", "dark")).toBe("dark");
  });
  it("uses light/dark PNGs on Chrome and the self-theming SVG on Firefox", () => {
    expect(toolbarIconPaths("active", "dark", "chrome")).toEqual({
      16: "icons/toolbar-active-dark-16.png", 32: "icons/toolbar-active-dark-32.png",
    });
    expect(toolbarIconPaths("muted", "light", "chrome")[32]).toBe("icons/toolbar-muted-light-32.png");
    expect(toolbarIconPaths("muted", "dark", "firefox")).toEqual({
      16: "icons/toolbar-muted.svg", 32: "icons/toolbar-muted.svg",
    });
    expect(toolbarIconPaths("connect", "light", "chrome")[16]).toBe("icons/toolbar-connect-light-16.png");
    expect(toolbarIconPaths("off", "light", "firefox")[16]).toBe("icons/toolbar-off.svg");
  });

  it("puts this site's generated passwords first, newest first", () => {
    const r = (password: string, host: string, usedAt: number) => ({ password, host, usedAt, createdAt: usedAt, filled: false });
    const { site, other } = splitGeneratedHistory([r("a", "x.test", 1), r("b", "y.test", 3), r("c", "x.test", 2)], "x.test");
    expect(site.map((x) => x.password)).toEqual(["c", "a"]);
    expect(other.map((x) => x.password)).toEqual(["b"]);
    expect(splitGeneratedHistory([r("a", "", 1)], "").other).toHaveLength(1);
  });

  it("describes when a generated password was used", () => {
    const now = 10 * 3_600_000;
    expect(usedAgo(now - 20_000, now)).toBe("Just now");
    expect(usedAgo(now - 5 * 60_000, now)).toBe("5m ago");
    expect(usedAgo(now - 3 * 3_600_000, now)).toBe("3h ago");
  });
});
