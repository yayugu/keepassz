import { resolveLocale, tFor, type LanguageSetting, type Locale } from "../shared/i18n";
import { PAGE_COLORS } from "../shared/palette";
import type { CustomFieldMapping } from "../shared/types";
import controls from "../ui/controls.css";
import { computeFieldSelector } from "./detector/dom";
import { schemeAt } from "./surface";

type Role = "username" | "password" | "totp" | "submit" | "extra";

const STANDARD_ROLE_ORDER: readonly Role[] = ["username", "password", "totp", "submit"];
const MAX_Z_INDEX = "2147483647";

const PICKER_BAR_MARKUP = `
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

export class CustomFieldPicker {
  private host: HTMLDivElement | null = null;
  private shadow: ShadowRoot | null = null;
  private activeRole: Role = "username";
  private picks: Partial<Record<Role, { el: HTMLElement; selector: string }>> = {};
  private extraFieldPicks: Array<{ el: HTMLElement; selector: string; field: string }> = [];
  private extraFieldNameInput: HTMLInputElement | null = null;
  private hovered: HTMLElement | null = null;
  private locale: Locale = resolveLocale("system");
  private readonly onDone: (mapping: CustomFieldMapping | null) => void;
  private readonly mappingHost: string;

  constructor(onDone: (mapping: CustomFieldMapping | null) => void, host = window.location.hostname) {
    this.onDone = onDone;
    this.mappingHost = host.toLowerCase();
  }

  applyTheme(): void {
    if (this.host) this.host.dataset.theme = schemeAt(this.host.getBoundingClientRect());
  }

  setLanguage(language: LanguageSetting): void {
    this.locale = resolveLocale(language);
    if (this.host) this.host.lang = this.locale;
    this.renderLabels();
  }

  start(language: LanguageSetting = "system"): void {
    if (this.host) return;
    this.host = document.createElement("div");
    this.host.setAttribute("data-kpz-custom-picker", "true");
    this.setLanguage(language);
    Object.assign(this.host.style, {
      position: "fixed",
      top: "12px",
      width: "max-content",
      maxWidth: "calc(100vw - 24px)",
      left: "50%",
      transform: "translateX(-50%)",
      zIndex: MAX_Z_INDEX,
    });

    this.shadow = this.host.attachShadow({ mode: "closed" });
    this.shadow.innerHTML = PICKER_BAR_MARKUP;
    this.extraFieldNameInput = this.shadow.querySelector<HTMLInputElement>(".extra-name");

    this.renderLabels();
    this.renderRoleButtons();
    this.shadow.addEventListener("click", this.onBarClick);

    (document.documentElement ?? document.body).appendChild(this.host);
    this.applyTheme();
    document.addEventListener("mouseover", this.onHover, true);
    document.addEventListener("click", this.onClick, true);
    document.addEventListener("keydown", this.onKeyDown, true);
  }

  private renderLabels(): void {
    const shadow = this.shadow;
    if (!shadow) return;
    const l = this.locale;
    const setText = (selector: string, text: string) => {
      const el = shadow.querySelector(selector);
      if (el) el.textContent = text;
    };
    setText('[data-label="title"]', tFor(l, "ext.picker.title"));
    setText('button[data-role="username"]', tFor(l, "field.username"));
    setText('button[data-role="password"]', tFor(l, "field.password"));
    setText('button[data-role="totp"]', tFor(l, "ext.picker.otp_short"));
    setText('button[data-role="submit"]', tFor(l, "ext.picker.submit"));
    const extraBtn = shadow.querySelector<HTMLButtonElement>('button[data-role="extra"]');
    if (extraBtn) {
      extraBtn.textContent = tFor(l, "ext.picker.other_field");
      extraBtn.title = tFor(l, "ext.picker.other_field_tooltip");
    }
    if (this.extraFieldNameInput) {
      this.extraFieldNameInput.setAttribute("aria-label", tFor(l, "ext.picker.entry_field_aria"));
      this.extraFieldNameInput.placeholder = tFor(l, "ext.picker.entry_field_placeholder");
    }
    setText('button[data-action="cancel"]', tFor(l, "common.cancel"));
    setText('button[data-action="confirm"]', tFor(l, "common.save"));
  }

  private renderRoleButtons(): void {
    if (!this.shadow) return;
    this.shadow.querySelectorAll<HTMLButtonElement>("button[data-role]").forEach((btn) => {
      const role = btn.dataset.role as Role;
      btn.setAttribute("aria-pressed", String(role === this.activeRole));
      btn.classList.toggle("picked", role === "extra" ? this.extraFieldPicks.length > 0 : Boolean(this.picks[role]));
    });
    if (this.extraFieldNameInput) this.extraFieldNameInput.hidden = this.activeRole !== "extra";
  }

  private buildMapping(): CustomFieldMapping {
    return {
      host: this.mappingHost,
      usernameSelector: this.picks.username?.selector,
      passwordSelector: this.picks.password?.selector,
      totpSelector: this.picks.totp?.selector,
      submitSelector: this.picks.submit?.selector,
      extraFields: this.extraFieldPicks.length
        ? this.extraFieldPicks.map(({ selector, field }) => ({ selector, field }))
        : undefined,
    };
  }

  private onBarClick = (ev: Event): void => {
    const btn = (ev.target as HTMLElement).closest("button");
    if (!btn) return;
    ev.stopPropagation();
    if (btn.dataset.role) {
      this.activeRole = btn.dataset.role as Role;
      this.renderRoleButtons();
      if (this.activeRole === "extra") this.extraFieldNameInput?.focus();
    } else if (btn.dataset.action === "confirm") {
      const mapping = this.buildMapping();
      this.stop();
      this.onDone(mapping);
    } else if (btn.dataset.action === "cancel") {
      this.stop();
      this.onDone(null);
    }
  };

  private setOutline(el: HTMLElement, mode: "hover" | "picked"): void {
    el.style.outline =
      mode === "hover"
        ? `2px dashed ${PAGE_COLORS.pickerHoverOutline}`
        : `2px solid ${PAGE_COLORS.pickerPickedOutline}`;
    el.style.outlineOffset = "2px";
  }

  private clearOutline(el: HTMLElement | null): void {
    if (!el) return;
    el.style.outline = "";
    el.style.outlineOffset = "";
  }

  private isPicked(el: HTMLElement): boolean {
    return (
      Object.values(this.picks).some((p) => p?.el === el) ||
      this.extraFieldPicks.some((x) => x.el === el)
    );
  }

  private onHover = (ev: MouseEvent): void => {
    const target = ev.target as HTMLElement | null;
    if (!target || target === this.host || this.host?.contains(target)) return;
    if (this.hovered && !this.isPicked(this.hovered)) {
      this.clearOutline(this.hovered);
    }
    this.hovered = target;
    this.setOutline(target, "hover");
  };

  private pickExtraField(target: HTMLElement): void {
    const field = this.extraFieldNameInput?.value.trim() ?? "";
    if (!field) {
      this.extraFieldNameInput?.classList.add("wanted");
      this.extraFieldNameInput?.focus();
      return;
    }
    this.extraFieldNameInput!.classList.remove("wanted");
    this.extraFieldNameInput!.value = "";
    this.extraFieldPicks = this.extraFieldPicks.filter((x) => x.el !== target);
    this.extraFieldPicks.push({ el: target, selector: computeFieldSelector(target), field });
    this.setOutline(target, "picked");
    target.title = `KeePassZ: ${field}`;
    this.renderRoleButtons();
  }

  private onClick = (ev: MouseEvent): void => {
    const target = ev.target as HTMLElement | null;
    if (!target || target === this.host || this.host?.contains(target)) return;
    ev.preventDefault();
    ev.stopPropagation();

    if (this.activeRole === "extra") {
      this.pickExtraField(target);
      return;
    }

    const prev = this.picks[this.activeRole];
    if (prev) this.clearOutline(prev.el);

    this.picks[this.activeRole] = {
      el: target,
      selector: computeFieldSelector(target),
    };
    this.setOutline(target, "picked");

    const nextIdx = (STANDARD_ROLE_ORDER.indexOf(this.activeRole) + 1) % STANDARD_ROLE_ORDER.length;
    this.activeRole = STANDARD_ROLE_ORDER[nextIdx];
    this.renderRoleButtons();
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
    for (const pick of Object.values(this.picks)) {
      if (pick) this.clearOutline(pick.el);
    }
    for (const extra of this.extraFieldPicks) {
      this.clearOutline(extra.el);
      if (extra.el.title === `KeePassZ: ${extra.field}`) extra.el.removeAttribute("title");
    }
    this.extraFieldPicks = [];
    this.extraFieldNameInput = null;
    this.picks = {};
    this.hovered = null;
    this.shadow = null;
    this.host?.remove();
    this.host = null;
  }
}
