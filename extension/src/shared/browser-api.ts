import type { ColorScheme } from "./types";

export async function sendBackgroundMessage<T = unknown>(msg: Record<string, unknown>): Promise<T> {
  return new Promise((resolve, reject) => {
    try {
      chrome.runtime.sendMessage(msg, (response) => {
        const err = chrome.runtime.lastError;
        if (err) {
          reject(new Error(err.message));
          return;
        }
        resolve(response as T);
      });
    } catch (e) {
      reject(e);
    }
  });
}

export async function getActiveTab(): Promise<chrome.tabs.Tab | null> {
  const tabs = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
  return tabs[0] ?? null;
}

export type ThemeSetting = "system" | "light" | "dark";

export function resolveEffectiveTheme(setting: ThemeSetting): "light" | "dark" {
  if (setting === "light" || setting === "dark") return setting;
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  return "dark";
}

export function applyThemeAttribute(theme: "light" | "dark"): void {
  document.documentElement.dataset.theme = theme;
}

export function subscribeEffectiveTheme(
  setting: ThemeSetting,
  onChange?: (theme: "light" | "dark") => void,
): () => void {
  const apply = () => {
    const eff = resolveEffectiveTheme(setting);
    applyThemeAttribute(eff);
    onChange?.(eff);
  };
  apply();

  if (setting !== "system" || typeof window === "undefined" || typeof window.matchMedia !== "function") {
    return () => {};
  }

  const mql = window.matchMedia("(prefers-color-scheme: dark)");
  const listener = () => apply();
  if (typeof mql.addEventListener === "function") {
    mql.addEventListener("change", listener);
    return () => mql.removeEventListener("change", listener);
  }
  mql.addListener(listener);
  return () => mql.removeListener(listener);
}

// Chrome has no toolbar color API or service-worker matchMedia; only top-level pages report true browser mode (iframes follow embedder color-scheme).
export function browserColorScheme(): ColorScheme | null {
  if (__KPZ_TARGET__ !== "chrome") return null;
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return null;
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

export type PasskeyFallbackEnv = "windows" | "macos" | "linux-browser" | "linux-security-key";

export function passkeyFallbackEnv(
  platform = typeof navigator !== "undefined"
    ? ((navigator as Navigator & { userAgentData?: { platform?: string } }).userAgentData?.platform
        || navigator.platform
        || navigator.userAgent
        || "")
    : "",
  target: "chrome" | "firefox" = __KPZ_TARGET__,
): PasskeyFallbackEnv {
  const p = platform.toLowerCase();
  if (p.includes("win")) return "windows";
  if (p.includes("mac")) return "macos";
  return target === "firefox" ? "linux-security-key" : "linux-browser";
}

export function watchBrowserColorScheme(reportNow = true): () => void {
  if (browserColorScheme() === null) return () => {};
  const report = () => {
    void sendBackgroundMessage({ type: "color-scheme", scheme: browserColorScheme() }).catch(() => {});
  };
  if (reportNow) report();
  const mql = window.matchMedia("(prefers-color-scheme: dark)");
  mql.addEventListener("change", report);
  return () => mql.removeEventListener("change", report);
}

export function formatPasswordColored(pw: string): Array<{ ch: string; cls: string }> {
  return Array.from(pw).map((ch) => {
    if (ch >= "0" && ch <= "9") return { ch, cls: "kpz-ch-digit" };
    if (/[\p{L}\p{N}\s]/u.test(ch)) return { ch, cls: "kpz-ch-alpha" };
    return { ch, cls: "kpz-ch-symbol" };
  });
}
