/** Form controls KeePassZ fills: inputs, plus selects for card expiry and type. */
export type FormControl = HTMLInputElement | HTMLSelectElement;

function hasHiddenAncestorCss(el: Element): boolean {
  let cur: Element | null = el;
  while (cur) {
    if (cur.hasAttribute("hidden") || cur.hasAttribute("inert")) return true;
    const style = window.getComputedStyle(cur);
    if (
      style.display === "none" ||
      style.visibility === "hidden" ||
      style.visibility === "collapse"
    ) {
      return true;
    }
    const parent: Element | null = cur.parentElement;
    if (parent) {
      cur = parent;
    } else {
      const root = cur.getRootNode();
      cur = root instanceof ShadowRoot ? root.host : null;
    }
  }
  return false;
}

/**
 * Payment widgets (e.g. Stripe Elements) briefly mount focusable `autocomplete="cc-*"` inputs
 * inside an `opacity: 0` wrapper while fonts/styles fade in, even though the input itself has
 * normal layout geometry and `display: block; visibility: visible`.
 */
function isFocusableOpacityFadeCardInput(el: HTMLElement): boolean {
  if (!(el instanceof HTMLInputElement)) return false;
  if (el.getAttribute("tabindex") === "-1") return false;
  const ac = (el.getAttribute("autocomplete") ?? "").toLowerCase();
  if (!/\bcc-(number|exp|exp-month|exp-year|csc|name|given-name|family-name)\b/.test(ac)) {
    return false;
  }
  const rect = el.getBoundingClientRect();
  if (rect.width < 24 || rect.height < 10) return false;
  if (rect.right < -50 || rect.bottom < -50) return false;
  return !hasHiddenAncestorCss(el);
}

export function isElementVisible(el: HTMLElement): boolean {
  if (!el.isConnected) return false;
  if (el instanceof HTMLInputElement) {
    const t = (el.getAttribute("type") ?? el.type ?? "text").toLowerCase();
    if (t === "hidden") return false;
    // Submit/button inputs are often disabled until the user fills fields (just like <button disabled>);
    // keep them visible so findSubmitElement picks them instead of falling back to hidden inputs.
    if (t !== "submit" && t !== "button" && t !== "image") {
      if (el.disabled) return false;
      // Many sites set `readonly` on empty credential inputs and remove it on focus to block
      // browser autofill (e.g. `readonly onfocus="this.removeAttribute('readonly')"`). Keep empty
      // readonly text/email/password/tel inputs visible, while still skipping pre-filled readonly
      // display fields.
      if (el.readOnly) {
        const isAntiAutofillType = t === "text" || t === "email" || t === "password" || t === "tel" || t === "";
        if (!isAntiAutofillType || el.value.length > 0) return false;
      }
    }
  }
  if (el instanceof HTMLSelectElement && el.disabled) return false;
  if (el.getAttribute("aria-hidden") === "true") return false;
  if (el.hasAttribute("hidden") || el.hasAttribute("inert")) return false;

  // Modern browsers (Chrome 105+, Firefox 106+, Safari 17.4+) expose checkVisibility(),
  // which checks ancestor display:none, content-visibility:hidden, visibility:hidden,
  // and opacity:0 natively across Shadow DOM boundaries.
  let checkedVis = false;
  if (typeof el.checkVisibility === "function") {
    try {
      if (!el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) {
        if (!isFocusableOpacityFadeCardInput(el)) return false;
      }
      checkedVis = true;
    } catch {
      // Fallback to ancestor walk below
    }
  }

  if (!checkedVis) {
    // Fallback ancestor walk for environments without checkVisibility() (e.g. jsdom unit tests).
    // Do NOT check aria-hidden on ancestors: some real sites leave aria-hidden="true" on a wrapper.
    let cur: Element | null = el;
    while (cur) {
      if (cur.hasAttribute("hidden") || cur.hasAttribute("inert")) return false;
      const style = window.getComputedStyle(cur);
      if (
        style.display === "none" ||
        style.visibility === "hidden" ||
        style.visibility === "collapse"
      ) {
        return false;
      }
      const opacity = Number.parseFloat(style.opacity || "1");
      if (!Number.isNaN(opacity) && opacity === 0) return false;

      const parent: Element | null = cur.parentElement;
      if (parent) {
        cur = parent;
      } else {
        const root = cur.getRootNode();
        cur = root instanceof ShadowRoot ? root.host : null;
      }
    }
  } else {
    const style = window.getComputedStyle(el);
    if (
      style.display === "none" ||
      style.visibility === "hidden" ||
      style.visibility === "collapse"
    ) {
      return false;
    }
    const opacity = Number.parseFloat(style.opacity || "1");
    if (!Number.isNaN(opacity) && opacity === 0) return false;
  }

  // Geometry checks when layout exists (real browser or geometry-patched DOM).
  // In bare jsdom unit tests, getBoundingClientRect() returns all zeros for every element
  // including <html>/<body>; only enforce geometry checks when layout is active.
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
  if (hasLayout) {
    if (rect.width < 2 || rect.height < 2) return false;
    // Reject tiny 2x2 square sentinel inputs (e.g. StripeField--fake) while allowing wide short iframes (e.g. 299x2)
    if (rect.width <= 2 && rect.height <= 2) return false;
    // Common off-screen honeypot pattern
    if (rect.right < -50 || rect.bottom < -50) return false;
  }
  return true;
}

/** Inputs and selects in document order, through open shadow roots. */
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

/** Query all matching elements across `root` and any nested open Shadow DOMs. */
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
    } catch {
      // ignore invalid selector in older engines
    }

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

/** Like `ancestor.contains(descendant)`, but crosses open Shadow DOM boundaries. */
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

function parentCrossingShadow(el: Element): Element | null {
  if (el.parentElement) return el.parentElement;
  const root = el.getRootNode();
  return root instanceof ShadowRoot ? root.host : null;
}

/** Accessible label/text of a button, link, or submit input (including aria-label / aria-labelledby / img alt). */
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
      const t = target?.textContent?.trim();
      if (t) parts.push(t);
    }
  }

  const title = el.getAttribute("title")?.trim();
  if (title) parts.push(title);

  if (parts.length === 0) {
    const imgAlt = el.querySelector("img[alt]")?.getAttribute("alt")?.trim();
    if (imgAlt) parts.push(imgAlt);
  }

  // Web Components (e.g. <ion-button>Log in<#shadow><button><slot></slot></button></#shadow></ion-button>):
  // when a shadow button renders slotted light-DOM text, fall back to its shadow host's text.
  if (parts.length === 0 && el.querySelector("slot")) {
    const root = el.getRootNode();
    if (root instanceof ShadowRoot) {
      const hostText = root.host.textContent?.trim();
      if (hostText && hostText.length <= 80) parts.push(hostText);
    }
  }

  return parts.join(" ").replace(/\s+/g, " ").trim();
}

export function getLabelTextForInput(input: FormControl): string {
  const parts: string[] = [];

  // 1. Standard HTML labels API
  if (input.labels && input.labels.length > 0) {
    for (const lbl of Array.from(input.labels)) {
      if (lbl.textContent) parts.push(lbl.textContent);
    }
  }

  // 2. aria-labelledby
  const labelledBy = input.getAttribute("aria-labelledby");
  if (labelledBy) {
    const doc = input.getRootNode() as Document | ShadowRoot;
    for (const id of labelledBy.split(/\s+/)) {
      const target = "getElementById" in doc ? doc.getElementById(id) : null;
      if (target?.textContent) parts.push(target.textContent);
    }
  }

  // 3. Previous sibling label/span/div within short distance
  const prev = input.previousElementSibling;
  if (prev && prev.textContent && prev.textContent.trim().length <= 80) {
    parts.push(prev.textContent);
  }

  // 4. Parent wrapper label text (without child input/button noise)
  const parent = input.parentElement;
  if (parent) {
    const lbl = parent.querySelector("label");
    if (lbl?.textContent) parts.push(lbl.textContent);
  }

  return parts.join(" ").replace(/\s+/g, " ").trim();
}

export interface ContainerContextText {
  headings: string;
  firstHeading: string;
  buttons: string;
  containerMeta: string;
}

export function getContainerContextText(container: Element): ContainerContextText {
  const headings: string[] = [];
  const buttons: string[] = [];

  for (const el of querySelectorAllDeep(container, "h1, h2, h3, h4, legend, [role='heading']")) {
    if (el instanceof HTMLElement && !isElementVisible(el)) continue;
    const t = el.textContent?.trim();
    if (t && t.length <= 120) headings.push(t);
  }

  // Also peek at visible document H1/H2 when container itself has no heading
  if (headings.length === 0 && container.ownerDocument) {
    for (const el of querySelectorAllDeep(container.ownerDocument, "h1, h2")) {
      if (el instanceof HTMLElement && !isElementVisible(el)) continue;
      const t = el.textContent?.trim();
      if (t && t.length <= 120) headings.push(t);
    }
  }

  for (const el of querySelectorAllDeep(
    container,
    "button, input[type='submit'], input[type='button'], [role='button'], a[class*='btn'], a[class*='button'], a[id*='login' i], a[id*='submit' i]",
  )) {
    if (el instanceof HTMLElement && !isElementVisible(el)) continue;
    const t = getAccessibleElementText(el);
    if (t && t.length <= 80) buttons.push(t);
  }

  // Also check external buttons bound via form="<id>"
  if (container instanceof HTMLFormElement && container.id) {
    const root = container.getRootNode() as Document | ShadowRoot;
    const esc =
      typeof CSS !== "undefined" && typeof CSS.escape === "function"
        ? CSS.escape(container.id)
        : container.id.replace(/([^\w-])/g, "\\$1");
    for (const el of querySelectorAllDeep(
      root,
      `button[form="${esc}"], input[type="submit"][form="${esc}"], input[type="button"][form="${esc}"]`,
    )) {
      if (el instanceof HTMLElement && !isElementVisible(el)) continue;
      const t = getAccessibleElementText(el);
      if (t && t.length <= 80) buttons.push(t);
    }
  }

  const metaParts = [
    container.tagName,
    container.getAttribute("id") ?? "",
    typeof container.className === "string" ? container.className : "",
    container.getAttribute("name") ?? "",
    container.getAttribute("action") ?? "",
    container.getAttribute("data-testid") ?? "",
  ];
  let anc = container.parentElement;
  for (let i = 0; i < 3 && anc && anc.tagName.toLowerCase() !== "body"; i++) {
    metaParts.push(
      anc.tagName,
      anc.getAttribute("id") ?? "",
      typeof anc.className === "string" ? anc.className : "",
    );
    anc = anc.parentElement;
  }

  return {
    headings: headings.join(" ").toLowerCase(),
    firstHeading: (headings[0] ?? "").toLowerCase(),
    buttons: buttons.join(" ").toLowerCase(),
    containerMeta: metaParts.join(" ").toLowerCase(),
  };
}

const NON_SUBMIT_BTN_RE =
  /^(show|hide|reveal|toggle|view|toon|verberg|anzeigen|verbergen|afficher|masquer|mostrar|ocultar|mostra|nascondi|pokaż|ukryj|visa|dölj|göster|gizle|показать|скрыть|보기|숨기기|显示|隐藏|顯示|隱藏|表示|非表示|パスワードを表示|passwort anzeigen|clear|reset|close|cancel|back|forgot\b.*)$|忘れた|お忘れ|vergessen|oubli[eé]|olvid[eé]|dimenticat|esqueci|vergeten|잊으셨|忘记|忘記|نسيت|فراموش|ลืม|याद\s+नहीं/i;

function isLikelyFormActionControl(el: Element): boolean {
  if (!(el instanceof HTMLElement) || !isElementVisible(el)) return false;
  if (el.getAttribute("role") === "tab" || el.closest("[role='tablist']")) return false;
  if (el.getAttribute("aria-haspopup") === "true" || el.getAttribute("aria-haspopup") === "dialog") {
    return false;
  }
  if (el instanceof HTMLInputElement && (el.type === "submit" || el.type === "button")) {
    return true;
  }
  const text = getAccessibleElementText(el);
  if (el instanceof HTMLButtonElement) {
    if (el.getAttribute("type")?.toLowerCase() === "submit") return true;
    // Skip icon-only, password-visibility toggle, forgot-link, or question buttons inside field wrappers
    if (!text) return false;
    if (NON_SUBMIT_BTN_RE.test(text) || /[?？؟]$/.test(text)) return false;
    const idCls = `${el.id} ${typeof el.className === "string" ? el.className : ""}`;
    if (/visibility[-_]?toggle|show[-_]?pass|hide[-_]?pass|eye|clear|forgot/i.test(idCls)) return false;
    return true;
  }
  if (el.getAttribute("role") === "button") {
    return text.length > 0 && !NON_SUBMIT_BTN_RE.test(text) && !/[?？؟]$/.test(text);
  }
  if (el.tagName.toLowerCase() === "a") {
    const clsId = `${el.id} ${typeof el.className === "string" ? el.className : ""}`;
    return /\b(btn|button|submit|login)\b|btn[-_]|button[-_]/i.test(clsId) && text.length > 0 && !/[?？؟]$/.test(text);
  }
  // Div/span styled as a submit button
  const cls = typeof el.className === "string" ? el.className : "";
  return /\b(submit|btn[-_]?primary|btn[-_]?login|login[-_]?btn)\b/i.test(cls) && text.length > 0 && text.length <= 32;
}

/**
 * Find the logical form or SPA pseudo-form container owning an input.
 */
export function findLogicalContainer(input: FormControl): Element {
  if (input.form) return input.form;

  let cur: Element | null = parentCrossingShadow(input);
  let best: Element = cur ?? input;
  let bestMulti: Element | null = null;
  let depth = 0;

  while (cur && depth < 14) {
    const tag = cur.tagName.toLowerCase();
    if (tag === "body" || tag === "html") break;
    const role = cur.getAttribute("role");

    if (tag === "form" || role === "form" || tag.endsWith("-form")) {
      return cur;
    }

    const visibleInputs = collectFieldsDeep(cur).filter(
      (el) =>
        el instanceof HTMLInputElement &&
        !["hidden", "checkbox", "radio", "submit", "button", "reset", "image"].includes(
          (el.getAttribute("type") ?? el.type ?? "text").toLowerCase(),
        ) &&
        isElementVisible(el),
    ).length;

    const actionEls = querySelectorAllDeep(
      cur,
      "button, input[type='submit'], input[type='button'], [role='button'], a[class*='btn'], a[class*='button'], a[id*='login' i], div.submit, div[class*='btn_primary'], div[class*='btn-primary']",
    );
    const hasAction = actionEls.some(isLikelyFormActionControl);

    if (role === "dialog" || tag === "dialog" || tag === "main") {
      return cur;
    }
    if ((tag === "section" || tag === "article") && (hasAction || visibleInputs >= 2)) {
      return cur;
    }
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

/**
 * Compute a stable CSS selector for per-field exclusion and custom field mapping.
 */
export function computeFieldSelector(el: Element): string {
  const id = el.getAttribute("id");
  if (id && /^[A-Za-z_][\w-]*$/.test(id)) {
    const escaped = typeof CSS !== "undefined" && typeof CSS.escape === "function" ? CSS.escape(id) : id;
    return `#${escaped}`;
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

  // Fallback: short structural path
  const segs: string[] = [];
  let cur: Element | null = el;
  for (let i = 0; i < 4 && cur && cur.tagName.toLowerCase() !== "body"; i++) {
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
