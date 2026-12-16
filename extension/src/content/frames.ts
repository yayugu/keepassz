/** Frame identity for content scripts that also run in iframes and about:blank frames. */

export const isTopFrame = window === window.top;

/**
 * The page URL this frame stands for. about:blank and srcdoc frames have no URL of their own:
 * they belong to the same-origin document that created them.
 */
export function frameUrl(): string {
  const href = window.location.href;
  if (/^https?:/i.test(href)) return href;
  let w: Window = window;
  try {
    while (w !== w.parent) {
      w = w.parent;
      const parentHref = w.location.href; // throws once a parent is cross-origin
      if (/^https?:/i.test(parentHref)) return parentHref;
    }
  } catch {
    // Cross-origin creator: its origin is all this frame may know.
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

/** The frame the user is typing in: it has focus, and not on a child frame. */
export function frameHasFocus(): boolean {
  if (!document.hasFocus()) return false;
  let el = document.activeElement;
  while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
  return !(el instanceof HTMLIFrameElement || el instanceof HTMLFrameElement);
}

/** The focused element, through open shadow roots. */
export function deepActiveElement(): Element | null {
  let el = document.activeElement;
  while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
  return el;
}
