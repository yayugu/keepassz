/**
 * Iframe-isolated overlay host with Top-Layer (popover="manual") promotion so
 * KeePassZ inline icons, autofill cards, and right-top toasts never get styled
 * by host pages or hidden behind <dialog>.showModal().
 */

export type OverlayMessageHandler = (data: Record<string, unknown>) => void;

function supportsPopover(el: HTMLElement): boolean {
  return typeof (el as HTMLElement & { showPopover?: () => void }).showPopover === "function";
}

function promoteTopLayer(el: HTMLElement): void {
  if (!supportsPopover(el)) return;
  const p = el as HTMLElement & {
    popover: string;
    showPopover: () => void;
    hidePopover: () => void;
  };
  try {
    p.popover = "manual";
    try {
      p.hidePopover();
    } catch {
      // not yet open
    }
    p.showPopover();
  } catch {
    // fallback to z-index
  }
}

export class IframeOverlay {
  readonly token = Math.random().toString(36).slice(2) + Date.now().toString(36);
  readonly host: HTMLDivElement;
  readonly iframe: HTMLIFrameElement;
  private readonly autoSize: boolean;
  private ready = false;
  private measuredHeight: number | null = null;
  private queued: Record<string, unknown>[] = [];
  private extOrigin: string;
  private onMsg: OverlayMessageHandler;
  private msgListener: (ev: MessageEvent) => void;

  constructor(pagePath: string, onMessage: OverlayMessageHandler) {
    this.onMsg = onMessage;
    this.autoSize = pagePath !== "inline-button.html";
    const url = chrome.runtime.getURL(`${pagePath}?token=${encodeURIComponent(this.token)}`);
    this.extOrigin = new URL(url).origin;

    this.host = document.createElement("div");
    this.host.setAttribute("data-kpz-overlay", pagePath);
    Object.assign(this.host.style, {
      position: "fixed",
      inset: "auto",
      margin: "0",
      padding: "0",
      border: "none",
      background: "transparent",
      overflow: "hidden",
      borderRadius: pagePath === "inline-button.html" ? "6px" : "12px",
      boxShadow:
        pagePath === "inline-button.html"
          ? "none"
          : "0 12px 32px rgba(0, 0, 0, 0.38), 0 2px 8px rgba(0, 0, 0, 0.22)",
      zIndex: "2147483647",
      pointerEvents: "none",
      display: "none",
    });

    this.iframe = document.createElement("iframe");
    this.iframe.src = url;
    this.iframe.setAttribute("aria-label", "KeePassZ");
    this.iframe.setAttribute("tabindex", "-1");
    this.iframe.setAttribute("allowtransparency", "true");
    // Omit `colorScheme` so Firefox keeps the iframe transparent on light pages with dark overlays.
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

    this.msgListener = (ev: MessageEvent) => {
      if (ev.origin !== this.extOrigin) return;
      if (ev.source !== this.iframe.contentWindow) return;
      const d = ev.data as Record<string, unknown> | null;
      if (!d || d.token !== this.token) return;
      if (d.type === "kpz-iframe-ready") {
        this.ready = true;
        const pending = this.queued.splice(0, this.queued.length);
        for (const m of pending) this.post(m);
        return;
      }
      if (d.type === "kpz-iframe-resize") {
        const w = typeof d.width === "number" ? Math.ceil(d.width) : undefined;
        const h = typeof d.height === "number" ? Math.ceil(d.height) : undefined;
        if (w !== undefined && w > 0) this.host.style.width = `${w}px`;
        if (h !== undefined && h > 0) {
          this.measuredHeight = h;
          this.host.style.height = `${h}px`;
          this.host.style.visibility = "visible";
        }
        return;
      }
      this.onMsg(d);
    };
    window.addEventListener("message", this.msgListener);
  }

  post(data: Record<string, unknown>): void {
    const msg = { ...data, token: this.token };
    if (!this.ready || !this.iframe.contentWindow) {
      this.queued.push(data);
      return;
    }
    this.iframe.contentWindow.postMessage(msg, this.extOrigin);
  }

  showAt(rect: { left: number; top: number; width: number; height: number }): void {
    const effectiveH = this.autoSize && this.measuredHeight !== null ? this.measuredHeight : rect.height;
    this.host.style.display = "block";
    if (this.autoSize && this.measuredHeight === null) {
      this.host.style.visibility = "hidden";
    } else {
      this.host.style.visibility = "visible";
    }
    this.host.style.left = `${Math.round(rect.left)}px`;
    this.host.style.top = `${Math.round(rect.top)}px`;
    this.host.style.right = "auto";
    this.host.style.width = `${Math.round(rect.width)}px`;
    this.host.style.height = `${Math.round(effectiveH)}px`;
    promoteTopLayer(this.host);
  }

  showTopRight(width: number, height: number): void {
    const effectiveH = this.autoSize && this.measuredHeight !== null ? this.measuredHeight : height;
    this.host.style.display = "block";
    if (this.autoSize && this.measuredHeight === null) {
      this.host.style.visibility = "hidden";
    } else {
      this.host.style.visibility = "visible";
    }
    this.host.style.left = "auto";
    this.host.style.right = "16px";
    this.host.style.top = "14px";
    this.host.style.width = `${Math.round(width)}px`;
    this.host.style.height = `${Math.round(effectiveH)}px`;
    promoteTopLayer(this.host);
  }

  promote(): void {
    if (this.host.style.display !== "none") {
      promoteTopLayer(this.host);
    }
  }

  hide(): void {
    this.measuredHeight = null;
    this.host.style.display = "none";
    this.host.style.visibility = "hidden";
    if (supportsPopover(this.host)) {
      try {
        (this.host as HTMLElement & { hidePopover: () => void }).hidePopover();
      } catch {
        // ignore
      }
    }
  }

  isVisible(): boolean {
    return this.host.style.display !== "none";
  }

  destroy(): void {
    window.removeEventListener("message", this.msgListener);
    this.host.remove();
  }
}
