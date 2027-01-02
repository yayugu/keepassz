import { useLayoutEffect, useState } from "preact/hooks";
import { applyThemeAttribute } from "../shared/browser-api";
import { applyLocale, isLanguageSetting, useLocale } from "../shared/i18n";

const token = new URLSearchParams(location.search).get("token") ?? "";

export function postParent(data: Record<string, unknown>): void {
  window.parent.postMessage({ ...data, token }, "*");
}

export function reportHeight() {
  const height = Math.ceil(document.getElementById("root")!.getBoundingClientRect().height);
  if (height > 0) postParent({ type: "kpz-iframe-resize", height });
}

export function useOverlay(onMessage: (data: Record<string, unknown>) => void, autoSize = true) {
  const [theme, setTheme] = useState<"light" | "dark">("light");
  useLocale();
  useLayoutEffect(() => applyThemeAttribute(theme), [theme]);
  // Hidden cross-origin frames can have ResizeObserver suspended, even on a same-size reopen.
  useLayoutEffect(() => {
    if (autoSize) reportHeight();
  });
  useLayoutEffect(() => {
    const receive = (event: MessageEvent) => {
      const data = event.data;
      if (event.source !== window.parent || !data || data.token !== token) return;
      if (data.theme === "light" || data.theme === "dark") setTheme(data.theme);
      if (isLanguageSetting(data.language)) applyLocale(data.language);
      onMessage(data);
    };
    window.addEventListener("message", receive);
    postParent({ type: "kpz-iframe-ready" });
    const observer = autoSize ? new ResizeObserver(reportHeight) : null;
    observer?.observe(document.getElementById("root")!);
    return () => {
      window.removeEventListener("message", receive);
      observer?.disconnect();
    };
  }, []);
  return theme === "dark";
}
