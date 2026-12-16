/** Form controls KeePassZ fills: inputs, plus selects for card expiry and type. */
export type FormControl = HTMLInputElement | HTMLSelectElement;

export function isElementVisible(el: HTMLElement): boolean {
  if (!el.isConnected) return false;
  if (el instanceof HTMLInputElement) {
    if (el.type === "hidden" || el.disabled || el.readOnly) return false;
  }
  if (el instanceof HTMLSelectElement && el.disabled) return false;
  if (el.getAttribute("aria-hidden") === "true") return false;
  if (el.hasAttribute("hidden")) return false;

  const style = window.getComputedStyle(el);
  if (style.display === "none" || style.visibility === "hidden") return false;
  const opacity = Number.parseFloat(style.opacity || "1");
  if (!Number.isNaN(opacity) && opacity === 0) return false;

  // In jsdom getBoundingClientRect returns all zeros; only enforce geometry checks when layout exists.
  const rect = el.getBoundingClientRect();
  const hasLayout =
    rect.width > 0 || rect.height > 0 || el.offsetWidth > 0 || el.offsetHeight > 0;
  if (hasLayout) {
    if (rect.width <= 2 || rect.height <= 2) return false;
    // Common off-screen honeypot pattern
    if (rect.right < -50 || rect.bottom < -50) return false;
  }
  return true;
}

/**
 * Traverse Document and Open Shadow DOMs to collect input elements.
 */
export function collectInputsDeep(root: Document | ShadowRoot | Element): HTMLInputElement[] {
  return collectFieldsDeep(root).filter((el): el is HTMLInputElement => el instanceof HTMLInputElement);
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

export function getContainerContextText(container: Element): {
  headings: string;
  firstHeading: string;
  buttons: string;
} {
  const headings: string[] = [];
  const buttons: string[] = [];

  container.querySelectorAll("h1, h2, h3, h4, legend, [role='heading']").forEach((el) => {
    const t = el.textContent?.trim();
    if (t && t.length <= 120) headings.push(t);
  });

  // Also peek at document H1/H2 when container itself has no heading
  if (headings.length === 0 && container.ownerDocument) {
    container.ownerDocument.querySelectorAll("h1, h2").forEach((el) => {
      const t = el.textContent?.trim();
      if (t && t.length <= 120) headings.push(t);
    });
  }

  container
    .querySelectorAll("button, input[type='submit'], input[type='button'], [role='button']")
    .forEach((el) => {
      const t =
        el instanceof HTMLInputElement ? el.value?.trim() : el.textContent?.trim();
      if (t && t.length <= 60) buttons.push(t);
    });

  return {
    headings: headings.join(" ").toLowerCase(),
    firstHeading: (headings[0] ?? "").toLowerCase(),
    buttons: buttons.join(" ").toLowerCase(),
  };
}

/**
 * Find the logical form or SPA pseudo-form container owning an input.
 */
export function findLogicalContainer(input: FormControl): Element {
  if (input.form) return input.form;

  let cur: Element | null = input.parentElement;
  let best: Element = input.parentElement ?? input;
  let depth = 0;
  while (cur && depth < 6) {
    const tag = cur.tagName.toLowerCase();
    if (tag === "body" || tag === "html") break;
    const role = cur.getAttribute("role");
    const hasSubmit = Boolean(
      cur.querySelector("button[type='submit'], button, input[type='submit'], [role='button']"),
    );
    const inputCount = cur.querySelectorAll("input").length;
    if (role === "dialog" || tag === "dialog" || tag === "main" || tag === "section") {
      return cur;
    }
    if (hasSubmit && inputCount >= 1 && inputCount <= 12) {
      best = cur;
      if (inputCount >= 2) return cur;
    }
    cur = cur.parentElement;
    depth++;
  }
  return best;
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
