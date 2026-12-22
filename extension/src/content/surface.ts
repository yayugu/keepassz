/** Reads how dark the page is where KeePassZ draws on it. */

type Rgb = [number, number, number];
type Rect = Pick<DOMRect, "left" | "top" | "width" | "height">;
export type Scheme = "light" | "dark";

/** What the in-field icon sits on, read when the field gains focus. */
export interface IconSurface {
  /** Opaque `rgb()` behind the icon, or `null` when an image or gradient shows through. */
  color: string | null;
  /** Light icon artwork is needed. */
  dark: boolean;
}

type Rgba = [number, number, number, number];

let canvas: CanvasRenderingContext2D | null | undefined;

/** Computed colours are `rgb()`/`rgba()`, except modern syntaxes (`oklch()`, `color()` …),
 * which stay as authored; a 1×1 canvas converts those to sRGB. */
export function parseCssColor(value: string): Rgba | null {
  const m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)\s*(?:[,/]\s*([\d.]+)(%?)\s*)?\)$/.exec(value);
  if (m) return [+m[1], +m[2], +m[3], m[4] === undefined ? 1 : +m[4] / (m[5] ? 100 : 1)];
  if (!value) return null;
  canvas ??= document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  if (!canvas) return null;
  canvas.clearRect(0, 0, 1, 1);
  canvas.fillStyle = "#0000";
  canvas.fillStyle = value;
  canvas.fillRect(0, 0, 1, 1);
  const [r, g, b, a] = canvas.getImageData(0, 0, 1, 1).data;
  return [r, g, b, a / 255];
}

const lin = (c: number) => ((c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const luminance = ([r, g, b]: Rgb) => 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
/** Where black and white text have equal contrast. */
const MID = 0.179;

let probe: HTMLElement | undefined;

/** The element `canvasColor` adds for a moment: not a change of the page. */
export const isProbe = (node: Node): boolean => node === probe;

/** The canvas behind the page: `Canvas` knows about `<meta name=color-scheme>` too. */
function canvasColor(): Rgb | null {
  if (window.top !== window) return null; // May show the embedder through.
  if (!probe) {
    probe = document.createElement("div");
    probe.style.cssText = "all:initial;display:none;color-scheme:inherit;background-color:Canvas";
  }
  document.documentElement.appendChild(probe);
  const c = parseCssColor(getComputedStyle(probe).backgroundColor);
  probe.remove();
  return c && c[3] > 0 ? [c[0], c[1], c[2]] : [255, 255, 255];
}

/** Average of a gradient's colour stops; `null` for images. */
function gradientColor(image: string): [number, number, number, number] | null {
  if (image.includes("url(") || !image.includes("gradient(")) return null;
  const stops = (image.match(/(?:rgba?|hsla?|oklch|oklab|lch|lab|color)\([^()]*\)/g) ?? [])
    .map(parseCssColor).filter((c) => c !== null);
  if (!stops.length) return null;
  const a = stops.reduce((s, c) => s + c[3], 0);
  if (!a) return [0, 0, 0, 0];
  const mean = (i: 0 | 1 | 2) => stops.reduce((s, c) => s + c[i] * c[3], 0) / a;
  return [mean(0), mean(1), mean(2), a / stops.length];
}

const REPLACED = /^(IMG|VIDEO|CANVAS|IFRAME|OBJECT|EMBED|PICTURE)$/i;

/** Colour painted at a viewport point (siblings included), or `null` when it cannot be told. */
function colorAt(x: number, y: number, root: DocumentOrShadowRoot, canvas: () => Rgb | null): {
  color: Rgb | null;
  top?: Element;
  /** Holds an image whose pixels cannot be read; `color` is then what lies behind it. */
  image?: Element;
} {
  let r = 0, g = 0, b = 0, a = 0;
  const add = (c: readonly number[], alpha: number) => {
    const w = (1 - a) * alpha;
    r += c[0] * w; g += c[1] * w; b += c[2] * w; a += w;
  };
  const stack = root.elementsFromPoint(x, y)
    .filter((el) => !el.closest("[data-kpz-overlay], [data-kpz-custom-picker]"));
  const top = stack[0];
  let image: Element | undefined;
  for (const el of stack) {
    if (a > 0.995) break;
    if (REPLACED.test(el.tagName)) image ??= el.parentElement ?? el;
    const style = getComputedStyle(el);
    if (style.backgroundImage && style.backgroundImage !== "none") {
      const grad = gradientColor(style.backgroundImage);
      if (grad) add(grad, grad[3]);
      else image ??= el;
    }
    const c = parseCssColor(style.backgroundColor);
    if (c) add(c, c[3]);
  }
  if (a <= 0.995) {
    const c = canvas();
    if (!c) return { color: null, top, image };
    add(c, 1);
  }
  return { color: [r, g, b], top, image };
}

/**
 * Luminance at a viewport point, or `null` when nothing tells. Real text rules out a background it
 * would vanish on (`elementsFromPoint` misses layers with `pointer-events: none`), and tells the
 * shade of an image under it. An inherited `color` that no text uses says nothing.
 */
function luminanceAt(
  x: number, y: number, root: DocumentOrShadowRoot, canvas: () => Rgb | null, anchor?: Element | null,
): number | null {
  const { color, top, image } = colorAt(x, y, root, canvas);
  const text = image ? textOn(image) : hasText(top) ? textColor(top) : (top ? textOn(top) : null) ?? textColor(anchor);
  const byText = text === null ? null : text > MID ? 0 : 1;
  if (image && byText !== null) return byText;
  if (!color) return byText;
  const l = luminance(color);
  return text !== null && contrast(l, text) < 1.25 ? byText : l;
}

const hasText = (el: Element | undefined): boolean =>
  !!el && (el instanceof HTMLInputElement
    || [...el.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && !!n.textContent?.trim()));

/** Luminance of text drawn straight on `backdrop`, i.e. with no opaque layer in between. */
function textOn(backdrop: Element): number | null {
  const known = textOnMemo.get(backdrop);
  if (known !== undefined) return known;
  const text = findTextOn(backdrop);
  textOnMemo.set(backdrop, text);
  return text;
}

/** Valid for one measurement; the grid mostly hits the same few elements. */
let textOnMemo = new Map<Element, number | null>();

function findTextOn(backdrop: Element): number | null {
  let seen = 0;
  for (const el of backdrop.querySelectorAll("*")) {
    if (++seen > 400) break;
    if (!hasText(el) || /^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|TITLE)$/.test(el.tagName) || !el.getClientRects().length) continue;
    let clear = true;
    for (let up: Element | null = el; up && up !== backdrop; up = up.parentElement) {
      const c = parseCssColor(getComputedStyle(up).backgroundColor);
      if (c && c[3] > 0.5) { clear = false; break; }
    }
    if (clear) return textColor(el);
  }
  return null;
}

const contrast = (a: number, b: number) => (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);

function textColor(el: Element | null | undefined): number | null {
  const c = el && parseCssColor(getComputedStyle(el).color);
  return c && c[3] > 0.3 ? luminance([c[0], c[1], c[2]]) : null;
}

/** The surface under the in-field icon. `color: null` = only light/dark is known. */
export function iconSurface(input: HTMLElement, at: { x: number; y: number }): IconSurface {
  textOnMemo = new Map();
  const root = input.getRootNode() as unknown as DocumentOrShadowRoot;
  const { color, image } = colorAt(at.x, at.y, root, canvasColor);
  const text = textColor(input);
  const l = color && !image ? luminance(color) : null;
  if (l === null || (text !== null && contrast(l, text) < 1.25)) return { color: null, dark: text !== null && text > MID };
  const flat = !hasGradientBehind(input);
  const [r, g, b] = color!.map(Math.round);
  return { color: flat ? `rgb(${r} ${g} ${b})` : null, dark: l < MID };
}

function hasGradientBehind(input: Element): boolean {
  for (let el: Element | null = input; el; el = el.parentElement ?? ((el.getRootNode() as ShadowRoot).host ?? null)) {
    const style = getComputedStyle(el);
    if (style.backgroundImage && style.backgroundImage !== "none") return true;
    if ((parseCssColor(style.backgroundColor)?.[3] ?? 0) > 0.995) return false;
  }
  return false;
}

/** The scheme that suits `rect`: the majority of a grid of points, then `anchor`'s text colour. */
export function schemeAt(rect: Rect, anchor?: Element | null): Scheme {
  textOnMemo = new Map();
  let memo: Rgb | null | undefined;
  const canvas = () => (memo === undefined ? (memo = canvasColor()) : memo);
  const root = (anchor?.getRootNode() as unknown as DocumentOrShadowRoot | undefined) ?? document;
  let dark = 0, light = 0;
  for (const fy of [0.1, 0.5, 0.9]) for (const fx of [0.08, 0.5, 0.92]) {
    const x = rect.left + rect.width * fx, y = rect.top + rect.height * fy;
    if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
    const l = luminanceAt(x, y, root, canvas, anchor);
    if (l === null) continue;
    if (l < MID) dark++; else light++;
  }
  if (dark !== light) return dark > light ? "dark" : "light";
  const text = textColor(anchor);
  if (text !== null) return text > MID ? "dark" : "light";
  return matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}
