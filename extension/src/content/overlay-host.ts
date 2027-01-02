import { PAGE_COLORS } from "../shared/palette";

export type OverlayMessageHandler = (data: Record<string, unknown>) => void;
type Anchor = Pick<DOMRect, "left" | "top" | "bottom" | "width">;
type Bounds = Pick<DOMRect, "left" | "top" | "width" | "height">;

const MENU_VIEWPORT_MARGIN = 8;
const MENU_ANCHOR_GAP = 4;
const MENU_MIN_WIDTH = 300;
const MENU_MAX_WIDTH = 340;
const DEFAULT_MENU_HEIGHT = 300;
const MAX_Z_INDEX = "2147483647";

export function menuBounds(
  anchor: Anchor,
  naturalHeight: number,
  viewport: { width: number; height: number },
): Bounds {
  const width = Math.max(
    1,
    Math.min(MENU_MAX_WIDTH, Math.max(MENU_MIN_WIDTH, anchor.width), viewport.width - 2 * MENU_VIEWPORT_MARGIN),
  );
  const left = Math.max(MENU_VIEWPORT_MARGIN, Math.min(anchor.left, viewport.width - width - MENU_VIEWPORT_MARGIN));
  const spaceBelow = viewport.height - anchor.bottom - MENU_ANCHOR_GAP - MENU_VIEWPORT_MARGIN;
  const spaceAbove = anchor.top - MENU_ANCHOR_GAP - MENU_VIEWPORT_MARGIN;
  const openBelow = spaceBelow >= naturalHeight || spaceBelow >= spaceAbove;
  const height = Math.max(1, Math.min(naturalHeight, openBelow ? spaceBelow : spaceAbove));
  const top = openBelow ? anchor.bottom + MENU_ANCHOR_GAP : anchor.top - MENU_ANCHOR_GAP - height;
  return { left, top, width, height };
}

export class IframeOverlay {
  readonly token = Math.random().toString(36).slice(2) + Date.now().toString(36);
  readonly host = document.createElement("div");
  readonly iframe = document.createElement("iframe");
  private readonly autoSize: boolean;
  private ready = false;
  private measuredHeight?: number;
  private anchor?: Anchor;
  private queued: Record<string, unknown>[] = [];
  private readonly extOrigin: string;
  private readonly onMessage: OverlayMessageHandler;

  constructor(pagePath: string, onMessage: OverlayMessageHandler) {
    this.autoSize = pagePath !== "inline-button.html";
    this.onMessage = onMessage;
    const url = chrome.runtime.getURL(`${pagePath}?token=${encodeURIComponent(this.token)}`);
    this.extOrigin = new URL(url).origin;

    this.configureHost(pagePath);
    this.configureIframe(url);
    this.host.appendChild(this.iframe);
    (document.documentElement ?? document.body).appendChild(this.host);
    window.addEventListener("message", this.handleWindowMessage);
  }

  private configureHost(pagePath: string): void {
    this.host.setAttribute("data-kpz-overlay", pagePath);
    Object.assign(this.host.style, {
      position: "fixed",
      inset: "auto",
      margin: "0",
      padding: "0",
      border: "none",
      background: "transparent",
      overflow: "hidden",
      borderRadius: this.autoSize ? "12px" : "6px",
      boxShadow: this.autoSize ? PAGE_COLORS.overlayShadow : "none",
      maxWidth: pagePath === "toast.html" ? "calc(100vw - 32px)" : "none",
      maxHeight: pagePath === "toast.html" ? "calc(100vh - 28px)" : "none",
      zIndex: MAX_Z_INDEX,
      pointerEvents: "none",
      display: "none",
    });
  }

  private configureIframe(url: string): void {
    this.iframe.src = url;
    this.iframe.setAttribute("aria-label", "KeePassZ");
    this.iframe.setAttribute("tabindex", "-1");
    this.iframe.setAttribute("allowtransparency", "true");
    Object.assign(this.iframe.style, {
      width: "100%",
      height: "100%",
      border: "none",
      margin: "0",
      padding: "0",
      background: "transparent",
      display: "block",
      pointerEvents: "auto",
    });
  }

  private handleWindowMessage = (ev: MessageEvent): void => {
    if (ev.origin !== this.extOrigin || ev.source !== this.iframe.contentWindow) return;
    const data = ev.data as Record<string, unknown> | null;
    if (!data || data.token !== this.token) return;
    if (data.type === "kpz-iframe-ready") {
      this.ready = true;
      for (const message of this.queued.splice(0)) this.post(message);
    } else if (data.type === "kpz-iframe-resize") {
      if (!this.autoSize || typeof data.height !== "number" || data.height <= 0) return;
      this.measuredHeight = Math.ceil(data.height);
      if (this.anchor) this.positionMenu(this.anchor);
      else this.host.style.height = `${this.measuredHeight}px`;
      this.host.style.visibility = "visible";
    } else {
      this.onMessage(data);
    }
  };

  post(data: Record<string, unknown>): void {
    if (!this.ready || !this.iframe.contentWindow) {
      this.queued.push(data);
      return;
    }
    this.iframe.contentWindow.postMessage({ ...data, token: this.token }, this.extOrigin);
  }

  private position(rect: Bounds): void {
    this.host.style.left = `${Math.round(rect.left)}px`;
    this.host.style.top = `${Math.round(rect.top)}px`;
    this.host.style.width = `${Math.round(rect.width)}px`;
    this.host.style.height = `${Math.round(rect.height)}px`;
  }

  private positionMenu(anchor: Anchor): void {
    this.position(
      menuBounds(anchor, this.measuredHeight ?? DEFAULT_MENU_HEIGHT, {
        width: window.innerWidth,
        height: window.innerHeight,
      }),
    );
  }

  private show(): void {
    this.host.style.display = "block";
    this.host.style.visibility = this.autoSize && !this.measuredHeight ? "hidden" : "visible";
    this.promote();
  }

  showAt(rect: Bounds): void {
    this.position(rect);
    this.show();
  }

  showMenu(anchor: Anchor): void {
    this.anchor = anchor;
    this.positionMenu(anchor);
    this.show();
  }

  showTopRight(width: number, height: number): void {
    this.host.style.right = "16px";
    this.host.style.top = "14px";
    this.host.style.width = `${width}px`;
    this.host.style.height = `${this.measuredHeight ?? height}px`;
    this.show();
  }

  promote(): void {
    if (!this.isVisible() || !this.host.showPopover) return;
    try {
      this.host.popover = "manual";
      if (this.host.matches(":popover-open")) this.host.hidePopover();
      this.host.showPopover();
    } catch {
      // Fall back to fixed positioning and z-index when Popover API is unavailable.
    }
  }

  hide(): void {
    this.measuredHeight = undefined;
    this.host.style.display = "none";
    this.host.style.visibility = "hidden";
    if (this.host.hidePopover && this.host.matches(":popover-open")) this.host.hidePopover();
  }

  bounds(): Bounds {
    const r = this.host.getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  }

  // Matching color-scheme prevents Chrome from backing the iframe with an opaque canvas.
  setScheme(scheme: "light" | "dark"): void {
    this.iframe.style.colorScheme = scheme;
  }

  isVisible(): boolean {
    return this.host.style.display !== "none";
  }

  destroy(): void {
    window.removeEventListener("message", this.handleWindowMessage);
    this.host.remove();
  }
}
