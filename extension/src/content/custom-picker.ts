import type { CustomFieldMapping } from "../shared/types";
import { computeFieldSelector } from "./detector/dom";

type Role = "username" | "password" | "totp" | "submit";

/**
 * Interactive power-user custom field mapper (inspired by KeePassXC-Browser,
 * modernized as a clean floating top bar in Shadow DOM).
 */
export class CustomFieldPicker {
  private host: HTMLDivElement | null = null;
  private activeRole: Role = "username";
  private picks: Partial<Record<Role, { el: HTMLElement; selector: string }>> = {};
  private hovered: HTMLElement | null = null;
  private onDone: (mapping: CustomFieldMapping | null) => void;

  constructor(onDone: (mapping: CustomFieldMapping | null) => void) {
    this.onDone = onDone;
  }

  start(): void {
    if (this.host) return;
    this.host = document.createElement("div");
    this.host.setAttribute("data-kpz-custom-picker", "true");
    Object.assign(this.host.style, {
      position: "fixed",
      top: "12px",
      left: "50%",
      transform: "translateX(-50%)",
      zIndex: "2147483647",
    });

    const shadow = this.host.attachShadow({ mode: "closed" });
    shadow.innerHTML = `
      <style>
        .bar {
          display: flex; align-items: center; gap: 8px;
          background: #25272d; color: #f0f2f5;
          border: 1px solid #343740;
          border-radius: 12px; padding: 8px 12px;
          box-shadow: 0 12px 32px rgba(0,0,0,0.45);
          font: 13px/1.3 "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
        }
        .title { font-weight: 600; margin-right: 4px; color: #5ec2b3; }
        button {
          border: 1px solid #343740;
          background: #26282e; color: #f0f2f5;
          border-radius: 7px; padding: 5px 10px;
          font: 12px/1.2 inherit; cursor: pointer;
        }
        button.active { background: #229e8d; border-color: #34b5a2; color: #fff; font-weight: 600; }
        button.picked { border-color: #34b5a2; color: #5ec2b3; }
        button.confirm { background: #229e8d; border-color: #229e8d; color: #fff; font-weight: 600; }
        button.cancel { background: transparent; border-color: transparent; color: #9499a6; }
      </style>
      <div class="bar">
        <span class="title">KeePassZ Field Picker</span>
        <button data-role="username" class="active">1. Username</button>
        <button data-role="password">2. Password</button>
        <button data-role="totp">3. TOTP</button>
        <button data-role="submit">4. Submit</button>
        <button data-action="confirm" class="confirm">Save</button>
        <button data-action="cancel" class="cancel">Cancel</button>
      </div>
    `;

    const updateButtons = () => {
      shadow.querySelectorAll<HTMLButtonElement>("button[data-role]").forEach((btn) => {
        const r = btn.dataset.role as Role;
        btn.classList.toggle("active", r === this.activeRole);
        btn.classList.toggle("picked", Boolean(this.picks[r]));
      });
    };

    shadow.addEventListener("click", (e) => {
      const btn = (e.target as HTMLElement).closest("button");
      if (!btn) return;
      e.stopPropagation();
      if (btn.dataset.role) {
        this.activeRole = btn.dataset.role as Role;
        updateButtons();
      } else if (btn.dataset.action === "confirm") {
        const mapping: CustomFieldMapping = {
          host: window.location.hostname.toLowerCase(),
          usernameSelector: this.picks.username?.selector,
          passwordSelector: this.picks.password?.selector,
          totpSelector: this.picks.totp?.selector,
          submitSelector: this.picks.submit?.selector,
        };
        this.stop();
        this.onDone(mapping);
      } else if (btn.dataset.action === "cancel") {
        this.stop();
        this.onDone(null);
      }
    });

    (document.documentElement ?? document.body).appendChild(this.host);
    document.addEventListener("mouseover", this.onHover, true);
    document.addEventListener("click", this.onClick, true);
    document.addEventListener("keydown", this.onKeyDown, true);
  }

  private clearOutline(el: HTMLElement | null): void {
    if (!el) return;
    el.style.outline = "";
    el.style.outlineOffset = "";
  }

  private onHover = (ev: MouseEvent): void => {
    const target = ev.target as HTMLElement | null;
    if (!target || target === this.host || this.host?.contains(target)) return;
    if (this.hovered && !Object.values(this.picks).some((p) => p?.el === this.hovered)) {
      this.clearOutline(this.hovered);
    }
    this.hovered = target;
    target.style.outline = "2px dashed #34b5a2";
    target.style.outlineOffset = "2px";
  };

  private onClick = (ev: MouseEvent): void => {
    const target = ev.target as HTMLElement | null;
    if (!target || target === this.host || this.host?.contains(target)) return;
    ev.preventDefault();
    ev.stopPropagation();

    const prev = this.picks[this.activeRole];
    if (prev) this.clearOutline(prev.el);

    this.picks[this.activeRole] = {
      el: target,
      selector: computeFieldSelector(target),
    };
    target.style.outline = "2px solid #229e8d";
    target.style.outlineOffset = "2px";

    const order: Role[] = ["username", "password", "totp", "submit"];
    const next = order[(order.indexOf(this.activeRole) + 1) % order.length];
    this.activeRole = next;

    const shadow = this.host?.shadowRoot;
    shadow?.querySelectorAll<HTMLButtonElement>("button[data-role]").forEach((btn) => {
      const r = btn.dataset.role as Role;
      btn.classList.toggle("active", r === this.activeRole);
      btn.classList.toggle("picked", Boolean(this.picks[r]));
    });
  };

  private onKeyDown = (ev: KeyboardEvent): void => {
    if (ev.key === "Escape") {
      this.stop();
      this.onDone(null);
    }
  };

  stop(): void {
    document.removeEventListener("mouseover", this.onHover, true);
    document.removeEventListener("click", this.onClick, true);
    document.removeEventListener("keydown", this.onKeyDown, true);
    this.clearOutline(this.hovered);
    for (const p of Object.values(this.picks)) {
      if (p) this.clearOutline(p.el);
    }
    this.picks = {};
    this.hovered = null;
    this.host?.remove();
    this.host = null;
  }
}
