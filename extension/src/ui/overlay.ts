import { useLayoutEffect, useState } from "preact/hooks";
import { resolveEffectiveTheme, subscribeEffectiveTheme, type ThemeSetting } from "../shared/browser-api";
import { applyLocale, isLanguageSetting, useLocale } from "../shared/i18n";

const token = new URLSearchParams(location.search).get("token") ?? "";

export function postParent(data: Record<string, unknown>): void {
  window.parent.postMessage({ ...data, token }, "*");
}

/** Reports the content height now; for children that change size without a parent render. */
export function reportHeight() {
  const height = Math.ceil(document.getElementById("root")!.getBoundingClientRect().height);
  if (height > 0) postParent({ type: "kpz-iframe-resize", height });
}

/** Iframe contents own their natural height. The host bounds it to available page space. */
export function useOverlay(onMessage: (data: Record<string, unknown>) => void, autoSize = true) {
  const [setting, setSetting] = useState<ThemeSetting>("system");
  const [theme, setTheme] = useState(() => resolveEffectiveTheme("system"));
  useLocale();
  useLayoutEffect(() => subscribeEffectiveTheme(setting, setTheme), [setting]);
  // The host hides unmeasured frames. Hidden cross-origin frames can have
  // ResizeObserver and animation frames suspended, even on a same-size reopen.
  useLayoutEffect(() => {
    if (autoSize) reportHeight();
  });
  useLayoutEffect(() => {
    const receive = (event: MessageEvent) => {
      const data = event.data;
      if (event.source !== window.parent || !data || data.token !== token) return;
      if (["light", "dark", "system"].includes(data.theme)) setSetting(data.theme);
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
