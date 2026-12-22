import { PAGE_COLORS } from "../shared/palette";

/** Isolated overlays promoted above page dialogs via the popover top layer. */
export type OverlayMessageHandler = (data: Record<string, unknown>) => void;
type Anchor = Pick<DOMRect, "left" | "top" | "bottom" | "width">;
type Bounds = Pick<DOMRect, "left" | "top" | "width" | "height">;

/** Position in page CSS pixels, including at non-default browser zoom. */
export function menuBounds(anchor: Anchor, naturalHeight: number, viewport: { width: number; height: number }): Bounds {
  const margin = 8;
  const gap = 4;
  const width = Math.max(1, Math.min(340, Math.max(300, anchor.width), viewport.width - 2 * margin));
  const left = Math.max(margin, Math.min(anchor.left, viewport.width - width - margin));
  const below = viewport.height - anchor.bottom - gap - margin;
  const above = anchor.top - gap - margin;
  const openBelow = below >= naturalHeight || below >= above;
  const height = Math.max(1, Math.min(naturalHeight, openBelow ? below : above));
  const top = openBelow ? anchor.bottom + gap : anchor.top - gap - height;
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
  private readonly msgListener: (ev: MessageEvent) => void;

  constructor(pagePath: string, onMessage: OverlayMessageHandler) {
    this.autoSize = pagePath !== "inline-button.html";
    const url = chrome.runtime.getURL(`${pagePath}?token=${encodeURIComponent(this.token)}`);
    this.extOrigin = new URL(url).origin;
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
      zIndex: "2147483647",
      pointerEvents: "none",
      display: "none",
    });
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
    this.host.appendChild(this.iframe);
    (document.documentElement ?? document.body).appendChild(this.host);

    this.msgListener = (ev) => {
      if (ev.origin !== this.extOrigin || ev.source !== this.iframe.contentWindow) return;
      const d = ev.data as Record<string, unknown> | null;
      if (!d || d.token !== this.token) return;
      if (d.type === "kpz-iframe-ready") {
        this.ready = true;
        for (const m of this.queued.splice(0)) this.post(m);
      } else if (d.type === "kpz-iframe-resize") {
        if (!this.autoSize || typeof d.height !== "number" || d.height <= 0) return;
        this.measuredHeight = Math.ceil(d.height);
        if (this.anchor) this.positionMenu(this.anchor);
        else this.host.style.height = `${this.measuredHeight}px`;
        this.host.style.visibility = "visible";
      } else {
        onMessage(d);
      }
    };
    window.addEventListener("message", this.msgListener);
  }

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
    this.position(menuBounds(anchor, this.measuredHeight ?? 300, {
      width: window.innerWidth, height: window.innerHeight,
    }));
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
      // Fall back to fixed positioning and z-index.
    }
  }

  hide(): void {
    this.measuredHeight = undefined;
    this.host.style.display = "none";
    this.host.style.visibility = "hidden";
    if (this.host.hidePopover && this.host.matches(":popover-open")) this.host.hidePopover();
  }

  /** Viewport box, for reading what is behind it. */
  bounds(): Bounds {
    const r = this.host.getBoundingClientRect();
    return { left: r.left, top: r.top, width: r.width, height: r.height };
  }

  /** Frame and document agree on the scheme, so Chrome does not back the frame with an opaque canvas. */
  setScheme(scheme: "light" | "dark"): void {
    this.iframe.style.colorScheme = scheme;
  }

  isVisible(): boolean {
    return this.host.style.display !== "none";
  }

  destroy(): void {
    window.removeEventListener("message", this.msgListener);
    this.host.remove();
  }
}
