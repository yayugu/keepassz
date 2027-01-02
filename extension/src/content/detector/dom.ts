export type FormControl = HTMLInputElement | HTMLSelectElement;

const BUTTON_INPUT_TYPES = new Set(["submit", "button", "image"]);
const ANTI_AUTOFILL_READONLY_TYPES = new Set(["text", "email", "password", "tel", ""]);
const NON_VALUE_INPUT_TYPES = new Set([
  "hidden",
  "checkbox",
  "radio",
  "submit",
  "button",
  "reset",
  "image",
]);

const CARD_AC_RE = /\bcc-(number|exp|exp-month|exp-year|csc|name|given-name|family-name)\b/;
const NON_SUBMIT_BTN_RE =
  /^(show|hide|reveal|toggle|view|toon|verberg|anzeigen|verbergen|afficher|masquer|mostrar|ocultar|mostra|nascondi|pokaż|ukryj|visa|dölj|göster|gizle|показать|скрыть|보기|숨기기|显示|隐藏|顯示|隱藏|表示|非表示|パスワードを表示|passwort anzeigen|clear|reset|close|cancel|back|forgot\b.*)$|忘れた|お忘れ|vergessen|oubli[eé]|olvid[eé]|dimenticat|esqueci|vergeten|잊으셨|忘记|忘記|نسيت|فراموش|ลืม|याद\s+नहीं/i;
const TOGGLE_BTN_META_RE = /visibility[-_]?toggle|show[-_]?pass|hide[-_]?pass|eye|clear|forgot/i;
const BUTTON_ANCHOR_META_RE = /\b(btn|button|submit|login)\b|btn[-_]|button[-_]/i;
const STYLED_SUBMIT_DIV_RE = /\b(submit|btn[-_]?primary|btn[-_]?login|login[-_]?btn)\b/i;

const OFFSCREEN_HONEYPOT_THRESHOLD = -50;
const MAX_LABEL_TEXT_LEN = 80;
const MAX_HEADING_TEXT_LEN = 120;
const MAX_CONTAINER_WALK_DEPTH = 14;
const MAX_META_ANCESTOR_DEPTH = 3;
const MAX_STRUCTURAL_SELECTOR_DEPTH = 4;

function parentCrossingShadow(el: Element): Element | null {
  if (el.parentElement) return el.parentElement;
  const root = el.getRootNode();
  return root instanceof ShadowRoot ? root.host : null;
}

function escapeCssIdent(value: string): string {
  return typeof CSS !== "undefined" && typeof CSS.escape === "function"
    ? CSS.escape(value)
    : value.replace(/([^\w-])/g, "\\$1");
}

function isCssHidden(style: CSSStyleDeclaration): boolean {
  return (
    style.display === "none" ||
    style.visibility === "hidden" ||
    style.visibility === "collapse"
  );
}

function isZeroOpacity(style: CSSStyleDeclaration): boolean {
  const opacity = Number.parseFloat(style.opacity || "1");
  return !Number.isNaN(opacity) && opacity === 0;
}

function hasHiddenAncestorCss(el: Element): boolean {
  let cur: Element | null = el;
  while (cur) {
    if (cur.hasAttribute("hidden") || cur.hasAttribute("inert")) return true;
    if (isCssHidden(window.getComputedStyle(cur))) return true;
    cur = parentCrossingShadow(cur);
  }
  return false;
}

// Payment widgets (e.g. Stripe Elements) briefly mount focusable cc-* inputs inside opacity:0 fade-in wrappers.
function isFocusableOpacityFadeCardInput(el: HTMLElement): boolean {
  if (!(el instanceof HTMLInputElement)) return false;
  if (el.getAttribute("tabindex") === "-1") return false;
  const ac = (el.getAttribute("autocomplete") ?? "").toLowerCase();
  if (!CARD_AC_RE.test(ac)) return false;
  const rect = el.getBoundingClientRect();
  if (rect.width < 24 || rect.height < 10) return false;
  if (rect.right < OFFSCREEN_HONEYPOT_THRESHOLD || rect.bottom < OFFSCREEN_HONEYPOT_THRESHOLD) {
    return false;
  }
  return !hasHiddenAncestorCss(el);
}

function isInputVisibleForDetection(el: HTMLInputElement): boolean {
  const type = (el.getAttribute("type") ?? el.type ?? "text").toLowerCase();
  if (type === "hidden") return false;
  // Keep disabled submit/button inputs visible so submit detection still finds them.
  if (BUTTON_INPUT_TYPES.has(type)) return true;
  if (el.disabled) return false;
  // Empty readonly text-like inputs are commonly anti-autofill traps unlocked on focus.
  if (el.readOnly && (!ANTI_AUTOFILL_READONLY_TYPES.has(type) || el.value.length > 0)) {
    return false;
  }
  return true;
}

// Fallback when checkVisibility() is unavailable (e.g. jsdom); omit ancestor aria-hidden since some sites leave it on wrappers.
function hasVisibleAncestorsCss(el: Element): boolean {
  let cur: Element | null = el;
  while (cur) {
    if (cur.hasAttribute("hidden") || cur.hasAttribute("inert")) return false;
    const style = window.getComputedStyle(cur);
    if (isCssHidden(style) || isZeroOpacity(style)) return false;
    cur = parentCrossingShadow(cur);
  }
  return true;
}

// Skip geometry checks in layout-less environments (e.g. jsdom) where all rects are zero.
function hasVisibleLayoutBox(el: HTMLElement): boolean {
  const rect = el.getBoundingClientRect();
  const docRect = el.ownerDocument?.documentElement?.getBoundingClientRect();
  const bodyRect = el.ownerDocument?.body?.getBoundingClientRect();
  const hasLayout =
    rect.width > 0 ||
    rect.height > 0 ||
    el.offsetWidth > 0 ||
    el.offsetHeight > 0 ||
    (docRect ? docRect.width > 0 || docRect.height > 0 : false) ||
    (bodyRect ? bodyRect.width > 0 || bodyRect.height > 0 : false);
  if (!hasLayout) return true;
  if (rect.width < 2 || rect.height < 2) return false;
  // Reject 2x2 sentinel inputs (e.g. StripeField--fake) while allowing wide short iframes.
  if (rect.width <= 2 && rect.height <= 2) return false;
  if (rect.right < OFFSCREEN_HONEYPOT_THRESHOLD || rect.bottom < OFFSCREEN_HONEYPOT_THRESHOLD) {
    return false;
  }
  return true;
}

export function isElementVisible(el: HTMLElement): boolean {
  if (!el.isConnected) return false;
  if (el instanceof HTMLInputElement && !isInputVisibleForDetection(el)) return false;
  if (el instanceof HTMLSelectElement && el.disabled) return false;
  if (el.getAttribute("aria-hidden") === "true") return false;
  if (el.hasAttribute("hidden") || el.hasAttribute("inert")) return false;

  let checkedWithNativeApi = false;
  if (typeof el.checkVisibility === "function") {
    try {
      if (!el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) {
        if (!isFocusableOpacityFadeCardInput(el)) return false;
      }
      checkedWithNativeApi = true;
    } catch {}
  }

  if (checkedWithNativeApi) {
    const style = window.getComputedStyle(el);
    if (isCssHidden(style) || isZeroOpacity(style)) return false;
  } else if (!hasVisibleAncestorsCss(el)) {
    return false;
  }

  return hasVisibleLayoutBox(el);
}

export function collectFieldsDeep(root: Document | ShadowRoot | Element): FormControl[] {
  const out: FormControl[] = [];
  const visited = new Set<Node>();

  function walk(node: Node): void {
    if (visited.has(node)) return;
    visited.add(node);

    if (node instanceof HTMLInputElement || node instanceof HTMLSelectElement) {
      out.push(node);
    }
    if (node instanceof Element && node.shadowRoot) {
      walk(node.shadowRoot);
    }
    const children = node.childNodes;
    for (let i = 0; i < children.length; i++) {
      walk(children[i]);
    }
  }

  walk(root);
  return out;
}

export function querySelectorAllDeep<T extends Element = Element>(
  root: Document | ShadowRoot | Element,
  selector: string,
): T[] {
  const out: T[] = [];
  const visited = new Set<Node>();

  function walk(scope: Document | ShadowRoot | Element): void {
    if (visited.has(scope)) return;
    visited.add(scope);

    try {
      const hits = scope.querySelectorAll<T>(selector);
      for (let i = 0; i < hits.length; i++) out.push(hits[i]);
    } catch {}

    if (scope instanceof Element && scope.shadowRoot) {
      walk(scope.shadowRoot);
    }

    const all = scope.querySelectorAll("*");
    for (let i = 0; i < all.length; i++) {
      const sr = all[i].shadowRoot;
      if (sr) walk(sr);
    }
  }

  walk(root);
  return out;
}

export function containsDeep(ancestor: Node, descendant: Node | null): boolean {
  let cur: Node | null = descendant;
  while (cur) {
    if (cur === ancestor) return true;
    if (cur.parentNode) {
      cur = cur.parentNode;
    } else if (cur instanceof ShadowRoot) {
      cur = cur.host;
    } else {
      return false;
    }
  }
  return false;
}

export function getAccessibleElementText(el: Element): string {
  const parts: string[] = [];

  if (el instanceof HTMLInputElement) {
    if (el.value?.trim()) parts.push(el.value.trim());
    const alt = el.getAttribute("alt")?.trim();
    if (alt) parts.push(alt);
  } else {
    const txt = el.textContent?.trim();
    if (txt) parts.push(txt);
  }

  const ariaLabel = el.getAttribute("aria-label")?.trim();
  if (ariaLabel) parts.push(ariaLabel);

  const labelledBy = el.getAttribute("aria-labelledby");
  if (labelledBy) {
    const root = el.getRootNode() as Document | ShadowRoot;
    for (const id of labelledBy.split(/\s+/)) {
      if (!id) continue;
      const target =
        "getElementById" in root
          ? root.getElementById(id)
          : el.ownerDocument?.getElementById(id) ?? null;
      const text = target?.textContent?.trim();
      if (text) parts.push(text);
    }
  }

  const title = el.getAttribute("title")?.trim();
  if (title) parts.push(title);

  if (parts.length === 0) {
    const imgAlt = el.querySelector("img[alt]")?.getAttribute("alt")?.trim();
    if (imgAlt) parts.push(imgAlt);
  }

  // Shadow buttons with <slot> render their label text in the light-DOM host.
  if (parts.length === 0 && el.querySelector("slot")) {
    const root = el.getRootNode();
    if (root instanceof ShadowRoot) {
      const hostText = root.host.textContent?.trim();
      if (hostText && hostText.length <= MAX_LABEL_TEXT_LEN) parts.push(hostText);
    }
  }

  return parts.join(" ").replace(/\s+/g, " ").trim();
}

export function getLabelTextForInput(input: FormControl): string {
  const parts: string[] = [];

  if (input.labels && input.labels.length > 0) {
    for (const lbl of Array.from(input.labels)) {
      if (lbl.textContent) parts.push(lbl.textContent);
    }
  }

  const labelledBy = input.getAttribute("aria-labelledby");
  if (labelledBy) {
    const doc = input.getRootNode() as Document | ShadowRoot;
    for (const id of labelledBy.split(/\s+/)) {
      const target = "getElementById" in doc ? doc.getElementById(id) : null;
      if (target?.textContent) parts.push(target.textContent);
    }
  }

  const prev = input.previousElementSibling;
  if (prev?.textContent && prev.textContent.trim().length <= MAX_LABEL_TEXT_LEN) {
    parts.push(prev.textContent);
  }

  const parentLabel = input.parentElement?.querySelector("label");
  if (parentLabel?.textContent) parts.push(parentLabel.textContent);

  return parts.join(" ").replace(/\s+/g, " ").trim();
}

export interface ContainerContextText {
  headings: string;
  firstHeading: string;
  buttons: string;
  containerMeta: string;
}

function collectVisibleHeadings(container: Element): string[] {
  const headings: string[] = [];
  for (const el of querySelectorAllDeep(container, "h1, h2, h3, h4, legend, [role='heading']")) {
    if (el instanceof HTMLElement && !isElementVisible(el)) continue;
    const text = el.textContent?.trim();
    if (text && text.length <= MAX_HEADING_TEXT_LEN) headings.push(text);
  }
  if (headings.length === 0 && container.ownerDocument) {
    for (const el of querySelectorAllDeep(container.ownerDocument, "h1, h2")) {
      if (el instanceof HTMLElement && !isElementVisible(el)) continue;
      const text = el.textContent?.trim();
      if (text && text.length <= MAX_HEADING_TEXT_LEN) headings.push(text);
    }
  }
  return headings;
}

function collectVisibleButtonTexts(container: Element): string[] {
  const buttons: string[] = [];
  const appendVisibleText = (el: Element) => {
    if (el instanceof HTMLElement && !isElementVisible(el)) return;
    const text = getAccessibleElementText(el);
    if (text && text.length <= MAX_LABEL_TEXT_LEN) buttons.push(text);
  };

  for (const el of querySelectorAllDeep(
    container,
    "button, input[type='submit'], input[type='button'], [role='button'], a[class*='btn'], a[class*='button'], a[id*='login' i], a[id*='submit' i]",
  )) {
    appendVisibleText(el);
  }

  if (container instanceof HTMLFormElement && container.id) {
    const root = container.getRootNode() as Document | ShadowRoot;
    const esc = escapeCssIdent(container.id);
    for (const el of querySelectorAllDeep(
      root,
      `button[form="${esc}"], input[type="submit"][form="${esc}"], input[type="button"][form="${esc}"]`,
    )) {
      appendVisibleText(el);
    }
  }

  return buttons;
}

function collectContainerMeta(container: Element): string {
  const metaParts = [
    container.tagName,
    container.getAttribute("id") ?? "",
    typeof container.className === "string" ? container.className : "",
    container.getAttribute("name") ?? "",
    container.getAttribute("action") ?? "",
    container.getAttribute("data-testid") ?? "",
  ];
  let anc = container.parentElement;
  for (let i = 0; i < MAX_META_ANCESTOR_DEPTH && anc && anc.tagName.toLowerCase() !== "body"; i++) {
    metaParts.push(
      anc.tagName,
      anc.getAttribute("id") ?? "",
      typeof anc.className === "string" ? anc.className : "",
    );
    anc = anc.parentElement;
  }
  return metaParts.join(" ").toLowerCase();
}

export function getContainerContextText(container: Element): ContainerContextText {
  const headings = collectVisibleHeadings(container);
  const buttons = collectVisibleButtonTexts(container);
  return {
    headings: headings.join(" ").toLowerCase(),
    firstHeading: (headings[0] ?? "").toLowerCase(),
    buttons: buttons.join(" ").toLowerCase(),
    containerMeta: collectContainerMeta(container),
  };
}

function isLikelyFormActionControl(el: Element): boolean {
  if (!(el instanceof HTMLElement) || !isElementVisible(el)) return false;
  if (el.getAttribute("role") === "tab" || el.closest("[role='tablist']")) return false;
  const popup = el.getAttribute("aria-haspopup");
  if (popup === "true" || popup === "dialog") return false;
  if (el instanceof HTMLInputElement && (el.type === "submit" || el.type === "button")) {
    return true;
  }

  const text = getAccessibleElementText(el);
  if (el instanceof HTMLButtonElement) {
    if (el.getAttribute("type")?.toLowerCase() === "submit") return true;
    if (!text || NON_SUBMIT_BTN_RE.test(text) || /[?？؟]$/.test(text)) return false;
    const idCls = `${el.id} ${typeof el.className === "string" ? el.className : ""}`;
    return !TOGGLE_BTN_META_RE.test(idCls);
  }
  if (el.getAttribute("role") === "button") {
    return text.length > 0 && !NON_SUBMIT_BTN_RE.test(text) && !/[?？؟]$/.test(text);
  }
  if (el.tagName.toLowerCase() === "a") {
    const clsId = `${el.id} ${typeof el.className === "string" ? el.className : ""}`;
    return BUTTON_ANCHOR_META_RE.test(clsId) && text.length > 0 && !/[?？؟]$/.test(text);
  }
  const cls = typeof el.className === "string" ? el.className : "";
  return STYLED_SUBMIT_DIV_RE.test(cls) && text.length > 0 && text.length <= 32;
}

export function findLogicalContainer(input: FormControl): Element {
  if (input.form) return input.form;

  let cur: Element | null = parentCrossingShadow(input);
  let best: Element = cur ?? input;
  let bestMulti: Element | null = null;
  let depth = 0;

  while (cur && depth < MAX_CONTAINER_WALK_DEPTH) {
    const tag = cur.tagName.toLowerCase();
    if (tag === "body" || tag === "html") break;
    const role = cur.getAttribute("role");

    if (tag === "form" || role === "form" || tag.endsWith("-form")) {
      return cur;
    }

    const visibleInputs = collectFieldsDeep(cur).filter(
      (el) =>
        el instanceof HTMLInputElement &&
        !NON_VALUE_INPUT_TYPES.has((el.getAttribute("type") ?? el.type ?? "text").toLowerCase()) &&
        isElementVisible(el),
    ).length;

    const actionEls = querySelectorAllDeep(
      cur,
      "button, input[type='submit'], input[type='button'], [role='button'], a[class*='btn'], a[class*='button'], a[id*='login' i], div.submit, div[class*='btn_primary'], div[class*='btn-primary']",
    );
    const hasAction = actionEls.some(isLikelyFormActionControl);

    if (role === "dialog" || tag === "dialog" || tag === "main") return cur;
    if ((tag === "section" || tag === "article") && (hasAction || visibleInputs >= 2)) return cur;
    if (hasAction && visibleInputs >= 1 && visibleInputs <= 12) {
      best = cur;
      if (visibleInputs >= 2) return cur;
    } else if (visibleInputs >= 2 && visibleInputs <= 10) {
      bestMulti = cur;
    }

    cur = parentCrossingShadow(cur);
    depth++;
  }

  return best !== (parentCrossingShadow(input) ?? input) ? best : (bestMulti ?? best);
}

function structuralCssPath(el: Element): string {
  const segs: string[] = [];
  let cur: Element | null = el;
  for (let i = 0; i < MAX_STRUCTURAL_SELECTOR_DEPTH && cur && cur.tagName.toLowerCase() !== "body"; i++) {
    const tag = cur.tagName.toLowerCase();
    const parent: Element | null = cur.parentElement;
    if (!parent) {
      segs.unshift(tag);
      break;
    }
    const siblings = Array.from(parent.children).filter((c) => c.tagName === cur!.tagName);
    const idx = siblings.indexOf(cur) + 1;
    segs.unshift(siblings.length > 1 ? `${tag}:nth-of-type(${idx})` : tag);
    cur = parent;
  }
  return segs.join(" > ");
}

export function computeFieldSelector(el: Element): string {
  const id = el.getAttribute("id");
  if (id && /^[A-Za-z_][\w-]*$/.test(id)) {
    return `#${escapeCssIdent(id)}`;
  }
  const testId = el.getAttribute("data-testid") ?? el.getAttribute("data-test");
  if (testId) {
    const attr = el.hasAttribute("data-testid") ? "data-testid" : "data-test";
    return `${el.tagName.toLowerCase()}[${attr}="${testId.replace(/"/g, '\\"')}"]`;
  }
  const name = el.getAttribute("name");
  if (name) {
    const type = el.getAttribute("type");
    const typePart = type ? `[type="${type}"]` : "";
    return `${el.tagName.toLowerCase()}${typePart}[name="${name.replace(/"/g, '\\"')}"]`;
  }
  return structuralCssPath(el);
}
