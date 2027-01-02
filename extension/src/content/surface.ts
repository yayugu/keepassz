type Rgb = [number, number, number];
type Rgba = [number, number, number, number];
type Rect = Pick<DOMRect, "left" | "top" | "width" | "height">;

export type Scheme = "light" | "dark";

export interface IconSurface {
  color: string | null;
  dark: boolean;
}

const WCAG_CONTRAST_MIDPOINT_LUMINANCE = 0.179;
const OPAQUE_ALPHA_THRESHOLD = 0.995;
const MIN_VISIBLE_TEXT_CONTRAST = 1.25;
const MIN_TEXT_ALPHA = 0.3;
const OPAQUE_LAYER_ALPHA = 0.5;
const MAX_TEXT_SEARCH_NODES = 400;
const SAMPLE_GRID_X = [0.08, 0.5, 0.92] as const;
const SAMPLE_GRID_Y = [0.1, 0.5, 0.9] as const;

const RGBA_RE = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)\s*(?:[,/]\s*([\d.]+)(%?)\s*)?\)$/;
const CSS_COLOR_STOP_RE = /(?:rgba?|hsla?|oklch|oklab|lch|lab|color)\([^()]*\)/g;
const REPLACED_ELEMENT_RE = /^(IMG|VIDEO|CANVAS|IFRAME|OBJECT|EMBED|PICTURE)$/i;
const NON_TEXT_TAG_RE = /^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|TITLE)$/;

let colorCanvas: CanvasRenderingContext2D | null | undefined;
let canvasColorProbe: HTMLElement | undefined;
let textOnMemo = new Map<Element, number | null>();

// Modern CSS color syntaxes (oklch, color(), etc.) stay uncomputed; convert them via a 1x1 canvas.
export function parseCssColor(value: string): Rgba | null {
  const m = RGBA_RE.exec(value);
  if (m) return [+m[1], +m[2], +m[3], m[4] === undefined ? 1 : +m[4] / (m[5] ? 100 : 1)];
  if (!value) return null;
  colorCanvas ??= document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  if (!colorCanvas) return null;
  colorCanvas.clearRect(0, 0, 1, 1);
  colorCanvas.fillStyle = "#0000";
  colorCanvas.fillStyle = value;
  colorCanvas.fillRect(0, 0, 1, 1);
  const [r, g, b, a] = colorCanvas.getImageData(0, 0, 1, 1).data;
  return [r, g, b, a / 255];
}

const linearizeChannel = (c: number) =>
  ((c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);

const relativeLuminance = ([r, g, b]: Rgb) =>
  0.2126 * linearizeChannel(r) + 0.7152 * linearizeChannel(g) + 0.0722 * linearizeChannel(b);

const contrastRatio = (a: number, b: number) =>
  (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);

export const isCanvasColorProbe = (node: Node): boolean => node === canvasColorProbe;

// Subframes may show the embedder through; the CSS Canvas keyword reflects <meta name="color-scheme">.
function canvasColor(): Rgb | null {
  if (window.top !== window) return null;
  if (!canvasColorProbe) {
    canvasColorProbe = document.createElement("div");
    canvasColorProbe.style.cssText = "all:initial;display:none;color-scheme:inherit;background-color:Canvas";
  }
  document.documentElement.appendChild(canvasColorProbe);
  const c = parseCssColor(getComputedStyle(canvasColorProbe).backgroundColor);
  canvasColorProbe.remove();
  return c && c[3] > 0 ? [c[0], c[1], c[2]] : [255, 255, 255];
}

function averageGradientColor(backgroundImage: string): Rgba | null {
  if (backgroundImage.includes("url(") || !backgroundImage.includes("gradient(")) return null;
  const stops = (backgroundImage.match(CSS_COLOR_STOP_RE) ?? [])
    .map(parseCssColor)
    .filter((c): c is Rgba => c !== null);
  if (!stops.length) return null;
  const totalAlpha = stops.reduce((sum, c) => sum + c[3], 0);
  if (!totalAlpha) return [0, 0, 0, 0];
  const weightedMean = (channel: 0 | 1 | 2) =>
    stops.reduce((sum, c) => sum + c[channel] * c[3], 0) / totalAlpha;
  return [weightedMean(0), weightedMean(1), weightedMean(2), totalAlpha / stops.length];
}

function colorAt(
  x: number,
  y: number,
  root: DocumentOrShadowRoot,
  getCanvas: () => Rgb | null,
): { color: Rgb | null; top?: Element; image?: Element } {
  let r = 0;
  let g = 0;
  let b = 0;
  let a = 0;
  const composite = (c: readonly number[], alpha: number) => {
    const weight = (1 - a) * alpha;
    r += c[0] * weight;
    g += c[1] * weight;
    b += c[2] * weight;
    a += weight;
  };
  const stack = root
    .elementsFromPoint(x, y)
    .filter((el) => !el.closest("[data-kpz-overlay], [data-kpz-custom-picker]"));
  const top = stack[0];
  let image: Element | undefined;
  for (const el of stack) {
    if (a > OPAQUE_ALPHA_THRESHOLD) break;
    if (REPLACED_ELEMENT_RE.test(el.tagName)) image ??= el.parentElement ?? el;
    const style = getComputedStyle(el);
    if (style.backgroundImage && style.backgroundImage !== "none") {
      const grad = averageGradientColor(style.backgroundImage);
      if (grad) composite(grad, grad[3]);
      else image ??= el;
    }
    const bg = parseCssColor(style.backgroundColor);
    if (bg) composite(bg, bg[3]);
  }
  if (a <= OPAQUE_ALPHA_THRESHOLD) {
    const base = getCanvas();
    if (!base) return { color: null, top, image };
    composite(base, 1);
  }
  return { color: [r, g, b], top, image };
}

const hasOwnText = (el: Element | undefined): boolean =>
  Boolean(
    el &&
      (el instanceof HTMLInputElement ||
        [...el.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && Boolean(n.textContent?.trim()))),
  );

function textLuminance(el: Element | null | undefined): number | null {
  const c = el && parseCssColor(getComputedStyle(el).color);
  return c && c[3] > MIN_TEXT_ALPHA ? relativeLuminance([c[0], c[1], c[2]]) : null;
}

function findDirectTextLuminance(backdrop: Element): number | null {
  let seen = 0;
  for (const el of backdrop.querySelectorAll("*")) {
    if (++seen > MAX_TEXT_SEARCH_NODES) break;
    if (!hasOwnText(el) || NON_TEXT_TAG_RE.test(el.tagName) || !el.getClientRects().length) continue;
    let unobstructed = true;
    for (let up: Element | null = el; up && up !== backdrop; up = up.parentElement) {
      const bg = parseCssColor(getComputedStyle(up).backgroundColor);
      if (bg && bg[3] > OPAQUE_LAYER_ALPHA) {
        unobstructed = false;
        break;
      }
    }
    if (unobstructed) return textLuminance(el);
  }
  return null;
}

function textLuminanceOn(backdrop: Element): number | null {
  const cached = textOnMemo.get(backdrop);
  if (cached !== undefined) return cached;
  const lum = findDirectTextLuminance(backdrop);
  textOnMemo.set(backdrop, lum);
  return lum;
}

// elementsFromPoint misses pointer-events:none layers and can't read image pixels; use visible text luminance to disambiguate.
function luminanceAt(
  x: number,
  y: number,
  root: DocumentOrShadowRoot,
  getCanvas: () => Rgb | null,
  anchor?: Element | null,
): number | null {
  const { color, top, image } = colorAt(x, y, root, getCanvas);
  const textLum = image
    ? textLuminanceOn(image)
    : hasOwnText(top)
      ? textLuminance(top)
      : (top ? textLuminanceOn(top) : null) ?? textLuminance(anchor);
  const inferredFromText = textLum === null ? null : textLum > WCAG_CONTRAST_MIDPOINT_LUMINANCE ? 0 : 1;
  if (image && inferredFromText !== null) return inferredFromText;
  if (!color) return inferredFromText;
  const bgLum = relativeLuminance(color);
  return textLum !== null && contrastRatio(bgLum, textLum) < MIN_VISIBLE_TEXT_CONTRAST
    ? inferredFromText
    : bgLum;
}

function hasBackgroundImageBehind(input: Element): boolean {
  for (
    let el: Element | null = input;
    el;
    el = el.parentElement ?? ((el.getRootNode() as ShadowRoot).host ?? null)
  ) {
    const style = getComputedStyle(el);
    if (style.backgroundImage && style.backgroundImage !== "none") return true;
    if ((parseCssColor(style.backgroundColor)?.[3] ?? 0) > OPAQUE_ALPHA_THRESHOLD) return false;
  }
  return false;
}

export function iconSurface(input: HTMLElement, at: { x: number; y: number }): IconSurface {
  textOnMemo = new Map();
  const root = input.getRootNode() as unknown as DocumentOrShadowRoot;
  const { color, image } = colorAt(at.x, at.y, root, canvasColor);
  const textLum = textLuminance(input);
  const bgLum = color && !image ? relativeLuminance(color) : null;
  if (bgLum === null || (textLum !== null && contrastRatio(bgLum, textLum) < MIN_VISIBLE_TEXT_CONTRAST)) {
    return { color: null, dark: textLum !== null && textLum > WCAG_CONTRAST_MIDPOINT_LUMINANCE };
  }
  const flatBackground = !hasBackgroundImageBehind(input);
  const [r, g, b] = color!.map(Math.round);
  return {
    color: flatBackground ? `rgb(${r} ${g} ${b})` : null,
    dark: bgLum < WCAG_CONTRAST_MIDPOINT_LUMINANCE,
  };
}

export function schemeAt(rect: Rect, anchor?: Element | null): Scheme {
  textOnMemo = new Map();
  let cachedCanvas: Rgb | null | undefined;
  const getCanvas = () => (cachedCanvas === undefined ? (cachedCanvas = canvasColor()) : cachedCanvas);
  const root = (anchor?.getRootNode() as unknown as DocumentOrShadowRoot | undefined) ?? document;
  let darkSamples = 0;
  let lightSamples = 0;
  for (const fy of SAMPLE_GRID_Y) {
    for (const fx of SAMPLE_GRID_X) {
      const x = rect.left + rect.width * fx;
      const y = rect.top + rect.height * fy;
      if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
      const lum = luminanceAt(x, y, root, getCanvas, anchor);
      if (lum === null) continue;
      if (lum < WCAG_CONTRAST_MIDPOINT_LUMINANCE) darkSamples++;
      else lightSamples++;
    }
  }
  if (darkSamples !== lightSamples) return darkSamples > lightSamples ? "dark" : "light";
  const anchorTextLum = textLuminance(anchor);
  if (anchorTextLum !== null) return anchorTextLum > WCAG_CONTRAST_MIDPOINT_LUMINANCE ? "dark" : "light";
  return matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}
