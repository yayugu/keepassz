import { resolveEffectiveTheme, type ThemeSetting } from "../shared/browser-api";
import { resolveLocale, tFor, type LanguageSetting, type Locale } from "../shared/i18n";
import type { CustomFieldMapping } from "../shared/types";
import { PAGE_COLORS } from "../shared/palette";
import controls from "../ui/controls.css";
import { computeFieldSelector } from "./detector/dom";

type Role = "username" | "password" | "totp" | "submit" | "extra";

/**
 * Interactive power-user custom field mapper (inspired by KeePassXC-Browser,
 * modernized as a clean floating top bar in Shadow DOM).
 */
export class CustomFieldPicker {
  private host: HTMLDivElement | null = null;
  private activeRole: Role = "username";
  private picks: Partial<Record<Role, { el: HTMLElement; selector: string }>> = {};
  /** Other inputs, each filled from the entry field the user named. */
  private extras: Array<{ el: HTMLElement; selector: string; field: string }> = [];
  private extraName: HTMLInputElement | null = null;
  private hovered: HTMLElement | null = null;
  private onDone: (mapping: CustomFieldMapping | null) => void;

  private readonly mappingHost: string;

  constructor(onDone: (mapping: CustomFieldMapping | null) => void, host = window.location.hostname) {
    this.onDone = onDone;
    this.mappingHost = host.toLowerCase();
  }

  private theme: ThemeSetting = "system";
  private locale: Locale = resolveLocale("system");
  private readonly appearance = matchMedia("(prefers-color-scheme: dark)");
  private readonly applyTheme = () => {
    if (this.host) this.host.dataset.theme = resolveEffectiveTheme(this.theme);
  };
  private updateButtons?: () => void;
  private updateLabels?: () => void;

  setTheme(theme: ThemeSetting): void {
    this.theme = theme;
    this.applyTheme();
  }

  setLanguage(language: LanguageSetting): void {
    this.locale = resolveLocale(language);
    if (this.host) this.host.lang = this.locale;
    this.updateLabels?.();
  }

  start(theme: ThemeSetting, language: LanguageSetting = "system"): void {
    if (this.host) return;
    this.host = document.createElement("div");
    this.host.setAttribute("data-kpz-custom-picker", "true");
    this.setTheme(theme);
    this.setLanguage(language);
    this.appearance.addEventListener("change", this.applyTheme);
    Object.assign(this.host.style, {
      position: "fixed",
      top: "12px",
      width: "max-content",
      maxWidth: "calc(100vw - 24px)",
      left: "50%",
      transform: "translateX(-50%)",
      zIndex: "2147483647",
    });

    const shadow = this.host.attachShadow({ mode: "closed" });
    shadow.innerHTML = `
      <style>
        ${controls}
        .bar {
          display: flex; align-items: center; flex-wrap: wrap; gap: 8px;
          background: var(--kpz-popover); color: var(--kpz-text);
          border: 1px solid var(--kpz-border);
          border-radius: 12px; padding: 10px 12px;
          box-shadow: var(--kpz-shadow);
          font: 14px/1.4 var(--kpz-ui);
        }
        .title { font-weight: 600; margin-right: 4px; }
        .kpz-seg-tabs { flex-wrap: wrap; }
        .picked { color: var(--kpz-detail-label); }
        .picked::before { content: "✓"; }
        .extra-name { width: 220px; }
        .extra-name[hidden] { display: none; }
        .extra-name.wanted { box-shadow: 0 0 0 2px var(--kpz-ring); }
        [data-action="cancel"] { margin-left: auto; }
      </style>
      <div class="bar">
        <span class="title" data-label="title"></span>
        <div class="kpz-seg-tabs">
          <button data-role="username" class="kpz-seg-btn"></button>
          <button data-role="password" class="kpz-seg-btn"></button>
          <button data-role="totp" class="kpz-seg-btn"></button>
          <button data-role="submit" class="kpz-seg-btn"></button>
          <button data-role="extra" class="kpz-seg-btn"></button>
        </div>
        <input class="kpz-input extra-name" hidden />
        <button data-action="cancel" class="kpz-btn kpz-btn-ghost"></button>
        <button data-action="confirm" class="kpz-btn kpz-btn-primary"></button>
      </div>
    `;

    // A closed shadow root is not exposed through host.shadowRoot.
    this.extraName = shadow.querySelector<HTMLInputElement>(".extra-name");
    this.updateLabels = () => {
      const l = this.locale;
      const set = (selector: string, text: string) => {
        const el = shadow.querySelector(selector);
        if (el) el.textContent = text;
      };
      set('[data-label="title"]', tFor(l, "ext.picker.title"));
      set('button[data-role="username"]', tFor(l, "field.username"));
      set('button[data-role="password"]', tFor(l, "field.password"));
      set('button[data-role="totp"]', tFor(l, "ext.picker.otp_short"));
      set('button[data-role="submit"]', tFor(l, "ext.picker.submit"));
      const extraBtn = shadow.querySelector<HTMLButtonElement>('button[data-role="extra"]');
      if (extraBtn) {
        extraBtn.textContent = tFor(l, "ext.picker.other_field");
        extraBtn.title = tFor(l, "ext.picker.other_field_tooltip");
      }
      if (this.extraName) {
        this.extraName.setAttribute("aria-label", tFor(l, "ext.picker.entry_field_aria"));
        this.extraName.placeholder = tFor(l, "ext.picker.entry_field_placeholder");
      }
      set('button[data-action="cancel"]', tFor(l, "common.cancel"));
      set('button[data-action="confirm"]', tFor(l, "common.save"));
    };
    this.updateButtons = () => {
      shadow.querySelectorAll<HTMLButtonElement>("button[data-role]").forEach((btn) => {
        const r = btn.dataset.role as Role;
        btn.setAttribute("aria-pressed", String(r === this.activeRole));
        btn.classList.toggle("picked", r === "extra" ? this.extras.length > 0 : Boolean(this.picks[r]));
      });
      if (this.extraName) this.extraName.hidden = this.activeRole !== "extra";
    };

    this.updateLabels();
    this.updateButtons();
    shadow.addEventListener("click", (e) => {
      const btn = (e.target as HTMLElement).closest("button");
      if (!btn) return;
      e.stopPropagation();
      if (btn.dataset.role) {
        this.activeRole = btn.dataset.role as Role;
        this.updateButtons?.();
        if (this.activeRole === "extra") this.extraName?.focus();
      } else if (btn.dataset.action === "confirm") {
        const mapping: CustomFieldMapping = {
          host: this.mappingHost,
          usernameSelector: this.picks.username?.selector,
          passwordSelector: this.picks.password?.selector,
          totpSelector: this.picks.totp?.selector,
          submitSelector: this.picks.submit?.selector,
          extraFields: this.extras.length
            ? this.extras.map(({ selector, field }) => ({ selector, field }))
            : undefined,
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
    if (this.hovered && !Object.values(this.picks).some((p) => p?.el === this.hovered)
      && !this.extras.some((x) => x.el === this.hovered)) {
      this.clearOutline(this.hovered);
    }
    this.hovered = target;
    target.style.outline = `2px dashed ${PAGE_COLORS.pickerHoverOutline}`;
    target.style.outlineOffset = "2px";
  };

  private onClick = (ev: MouseEvent): void => {
    const target = ev.target as HTMLElement | null;
    if (!target || target === this.host || this.host?.contains(target)) return;
    ev.preventDefault();
    ev.stopPropagation();

    if (this.activeRole === "extra") {
      const field = this.extraName?.value.trim() ?? "";
      if (!field) {
        this.extraName?.classList.add("wanted");
        this.extraName?.focus();
        return;
      }
      this.extraName!.classList.remove("wanted");
      this.extraName!.value = "";
      this.extras = this.extras.filter((x) => x.el !== target);
      this.extras.push({ el: target, selector: computeFieldSelector(target), field });
      target.style.outline = `2px solid ${PAGE_COLORS.pickerPickedOutline}`;
      target.style.outlineOffset = "2px";
      target.title = `KeePassZ: ${field}`;
      this.updateButtons?.();
      return;
    }

    const prev = this.picks[this.activeRole];
    if (prev) this.clearOutline(prev.el);

    this.picks[this.activeRole] = {
      el: target,
      selector: computeFieldSelector(target),
    };
    target.style.outline = `2px solid ${PAGE_COLORS.pickerPickedOutline}`;
    target.style.outlineOffset = "2px";

    const order: Role[] = ["username", "password", "totp", "submit"];
    const next = order[(order.indexOf(this.activeRole) + 1) % order.length];
    this.activeRole = next;

    this.updateButtons?.();
  };

  private onKeyDown = (ev: KeyboardEvent): void => {
    if (ev.key === "Escape") {
      this.stop();
      this.onDone(null);
    }
  };

  stop(): void {
    this.appearance.removeEventListener("change", this.applyTheme);
    this.updateButtons = undefined;
    this.updateLabels = undefined;
    document.removeEventListener("mouseover", this.onHover, true);
    document.removeEventListener("click", this.onClick, true);
    document.removeEventListener("keydown", this.onKeyDown, true);
    this.clearOutline(this.hovered);
    for (const p of Object.values(this.picks)) {
      if (p) this.clearOutline(p.el);
    }
    for (const x of this.extras) {
      this.clearOutline(x.el as HTMLElement);
      if (x.el.title === `KeePassZ: ${x.field}`) x.el.removeAttribute("title");
    }
    this.extras = [];
    this.extraName = null;
    this.picks = {};
    this.hovered = null;
    this.host?.remove();
    this.host = null;
  }
}
