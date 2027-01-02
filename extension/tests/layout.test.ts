import { afterEach, describe, expect, it, vi } from "vitest";
import { menuBounds } from "../src/content/overlay-host";
import { loadPopupListWidth, loadSettings, savePopupListWidth, saveSettings } from "../src/shared/storage";
import { POPUP_ZOOM_STEPS } from "../src/shared/types";
import { clampListWidth } from "../src/ui/popup/presentation";

describe("popup zoom", () => {
  afterEach(() => vi.unstubAllGlobals());

  function mockSettings(settings: Record<string, unknown>) {
    const data = { kpz_settings: settings };
    const local = {
      get: async () => data,
      set: async (patch: object) => Object.assign(data, patch),
    };
    vi.stubGlobal("chrome", { storage: { local } });
  }

  it("uses the default for pre-zoom profiles and unknown values", async () => {
    for (const popupZoom of [undefined, null, 0, 150, "110"]) {
      mockSettings({ popupZoom, theme: "dark" });
      expect(await loadSettings()).toMatchObject({ popupZoom: 100, theme: "dark" });
    }
  });

  it.each(POPUP_ZOOM_STEPS)("persists %i%% independently of theme changes", async (popupZoom) => {
    mockSettings({});
    await saveSettings({ popupZoom });
    await saveSettings({ theme: "light" });
    expect(await loadSettings()).toMatchObject({ popupZoom, theme: "light" });
  });

  it("turns the old field-icon select into the toggle", async () => {
    for (const [inlineIconMode, showInlineIcon] of [["off", false], ["always", true], ["focus", true], [undefined, true]]) {
      mockSettings({ inlineIconMode });
      const settings = await loadSettings();
      expect(settings.showInlineIcon).toBe(showInlineIcon);
      expect(settings).not.toHaveProperty("inlineIconMode");
    }
    mockSettings({ inlineIconMode: "off", showInlineIcon: true });
    expect((await loadSettings()).showInlineIcon).toBe(true);
  });
});

describe("inline suggestions in page CSS pixels", () => {
  const anchor = { top: 420, bottom: 460, left: 520, width: 360 };
  const viewport = { width: 800, height: 600 };

  it("prefers below the field, aligned inside the right edge", () => {
    expect(menuBounds(anchor, 120, viewport)).toEqual({ left: 452, top: 464, width: 340, height: 120 });
  });

  it("anchors the bottom edge above the input as search and results change height", () => {
    for (const height of [160, 200, 300]) {
      const rect = menuBounds(anchor, height, viewport);
      expect(rect.top + rect.height).toBe(anchor.top - 4);
      expect(rect.height).toBe(height);
    }
  });

  it("constrains both axes to the larger available side at high page zoom", () => {
    const input = { top: 68, bottom: 100, left: -5, width: 180 };
    expect(menuBounds(input, 300, { width: 240, height: 220 })).toEqual({
      left: 8, top: 104, width: 224, height: 108,
    });
  });
});

describe("popup list/detail divider", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("keeps the list and detail panes at their minimum widths", () => {
    expect(clampListWidth(300.4, 640)).toBe(300);
    expect(clampListWidth(120, 640)).toBe(200);
    expect(clampListWidth(500, 640)).toBe(340);
  });

  it("keeps the list minimum when a browser-constrained popup cannot fit both panes", () => {
    expect(clampListWidth(260, 420)).toBe(200);
  });

  it("persists the dragged width apart from the settings", async () => {
    const data: Record<string, unknown> = { kpz_popup_layout: { listWidth: "wide" } };
    const local = {
      get: async (key: string) => ({ [key]: data[key] }),
      set: async (patch: object) => Object.assign(data, patch),
    };
    vi.stubGlobal("chrome", { storage: { local } });
    expect(await loadPopupListWidth()).toBeNull();
    await savePopupListWidth(288);
    expect(await loadPopupListWidth()).toBe(288);
    expect(data).not.toHaveProperty("kpz_settings");
  });
});
