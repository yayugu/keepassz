// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { resolveEffectiveTheme, subscribeEffectiveTheme } from "../src/shared/browser-api";

function installMatchMedia(initialDark: boolean) {
  let matches = initialDark;
  const listeners = new Set<(ev: MediaQueryListEvent) => void>();

  const mql = {
    get matches() {
      return matches;
    },
    media: "(prefers-color-scheme: dark)",
    addEventListener: vi.fn((_ev: string, fn: (e: MediaQueryListEvent) => void) => {
      listeners.add(fn);
    }),
    removeEventListener: vi.fn((_ev: string, fn: (e: MediaQueryListEvent) => void) => {
      listeners.delete(fn);
    }),
  };

  Object.defineProperty(window, "matchMedia", {
    writable: true,
    value: vi.fn(() => mql),
  });

  return {
    setDark(next: boolean) {
      matches = next;
      for (const fn of listeners) {
        fn({ matches: next } as MediaQueryListEvent);
      }
    },
    listenerCount: () => listeners.size,
  };
}

describe("extension theme resolution", () => {
  afterEach(() => {
    delete document.documentElement.dataset.theme;
  });

  it("honors explicit light/dark overrides regardless of prefers-color-scheme", () => {
    installMatchMedia(true);
    expect(resolveEffectiveTheme("light")).toBe("light");
    expect(resolveEffectiveTheme("dark")).toBe("dark");
    expect(resolveEffectiveTheme("system")).toBe("dark");

    installMatchMedia(false);
    expect(resolveEffectiveTheme("light")).toBe("light");
    expect(resolveEffectiveTheme("dark")).toBe("dark");
    expect(resolveEffectiveTheme("system")).toBe("light");
  });

  it("reacts live to prefers-color-scheme changes in system mode and cleans up", () => {
    const media = installMatchMedia(false);
    const seen: Array<"light" | "dark"> = [];

    const unsub = subscribeEffectiveTheme("system", (t) => seen.push(t));
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(seen).toEqual(["light"]);
    expect(media.listenerCount()).toBe(1);

    media.setDark(true);
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(seen).toEqual(["light", "dark"]);

    media.setDark(false);
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(seen).toEqual(["light", "dark", "light"]);

    unsub();
    expect(media.listenerCount()).toBe(0);
  });

  it("does not attach matchMedia listeners for explicit light/dark settings", () => {
    const media = installMatchMedia(false);
    const unsub = subscribeEffectiveTheme("dark");
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(media.listenerCount()).toBe(0);
    unsub();
  });
});
