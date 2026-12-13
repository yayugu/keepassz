export async function sendBg<T = unknown>(msg: Record<string, unknown>): Promise<T> {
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

/**
 * Applies the resolved theme immediately and keeps it synchronized with live
 * browser/OS `prefers-color-scheme` changes when `setting === "system"`.
 */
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

export function formatPasswordColored(pw: string): Array<{ ch: string; cls: string }> {
  return Array.from(pw).map((ch) => {
    if (ch >= "0" && ch <= "9") return { ch, cls: "kpz-ch-digit" };
    if ((ch >= "a" && ch <= "z") || (ch >= "A" && ch <= "Z")) return { ch, cls: "kpz-ch-alpha" };
    return { ch, cls: "kpz-ch-symbol" };
  });
}
