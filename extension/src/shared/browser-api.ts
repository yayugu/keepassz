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

export function resolveEffectiveTheme(
  setting: "system" | "light" | "dark",
  desktopTheme?: "light" | "dark",
): "light" | "dark" {
  if (setting === "light" || setting === "dark") return setting;
  if (desktopTheme === "light" || desktopTheme === "dark") return desktopTheme;
  if (typeof window !== "undefined" && window.matchMedia) {
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  return "dark";
}

export function applyThemeAttribute(theme: "light" | "dark"): void {
  document.documentElement.dataset.theme = theme;
}

export function formatPasswordColored(pw: string): Array<{ ch: string; cls: string }> {
  return Array.from(pw).map((ch) => {
    if (ch >= "0" && ch <= "9") return { ch, cls: "kpz-ch-digit" };
    if ((ch >= "a" && ch <= "z") || (ch >= "A" && ch <= "Z")) return { ch, cls: "kpz-ch-alpha" };
    return { ch, cls: "kpz-ch-symbol" };
  });
}
