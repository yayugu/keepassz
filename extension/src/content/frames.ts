const HTTP_URL_RE = /^https?:/i;

export const isTopFrame = window === window.top;

// about:blank and srcdoc frames lack their own URL and inherit their same-origin creator's URL.
export function frameUrl(): string {
  const href = window.location.href;
  if (HTTP_URL_RE.test(href)) return href;
  let cur: Window = window;
  try {
    while (cur !== cur.parent) {
      cur = cur.parent;
      const parentHref = cur.location.href;
      if (HTTP_URL_RE.test(parentHref)) return parentHref;
    }
  } catch {
    // Accessing location.href on a cross-origin ancestor throws; fall back to origin.
  }
  const origin = window.location.origin;
  return origin && origin !== "null" ? `${origin}/` : href;
}

export function frameHost(): string {
  try {
    return new URL(frameUrl()).hostname.toLowerCase();
  } catch {
    return "";
  }
}

export function deepActiveElement(): Element | null {
  let el = document.activeElement;
  while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
  return el;
}

export function frameHasFocus(): boolean {
  if (!document.hasFocus()) return false;
  const active = deepActiveElement();
  return !(active instanceof HTMLIFrameElement || active instanceof HTMLFrameElement);
}
