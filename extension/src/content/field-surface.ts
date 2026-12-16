/** What the in-field icon sits on: the colour behind the field, read once when it gains focus. */
export interface FieldSurface {
  /** Opaque `rgb()` of the field, or `null` when an image or gradient shows through. */
  color: string | null;
  /** Light icon artwork is needed (a dark field, or light text when `color` is unknown). */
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

/** WCAG relative luminance; 0.179 is where black and white text have equal contrast. */
function isDark([r, g, b]: Rgba): boolean {
  const lin = (c: number) => (c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b) < 0.179;
}

function canvasColor(): Rgba {
  const scheme = getComputedStyle(document.documentElement).colorScheme ?? "";
  const dark = scheme.includes("dark") && (!scheme.includes("light") || matchMedia("(prefers-color-scheme: dark)").matches);
  return dark ? [18, 18, 18, 1] : [255, 255, 255, 1];
}

/** Composites the field's and its ancestors' background colours down to the page canvas. */
export function fieldSurface(input: Element): FieldSurface {
  let r = 0, g = 0, b = 0, a = 0; // premultiplied, front to back
  for (let el: Element | null = input; el && a < 0.995;
    el = el.parentElement ?? ((el.getRootNode() as ShadowRoot).host ?? null)) {
    const style = getComputedStyle(el);
    const [cr, cg, cb, ca] = parseCssColor(style.backgroundColor) ?? [0, 0, 0, 0];
    if (ca < 0.995 && style.backgroundImage && style.backgroundImage !== "none") {
      const text = parseCssColor(getComputedStyle(input).color);
      return { color: null, dark: text ? !isDark(text) : false };
    }
    const w = (1 - a) * ca;
    r += cr * w; g += cg * w; b += cb * w; a += w;
  }
  if (a < 0.995) {
    const [cr, cg, cb] = canvasColor();
    const w = 1 - a;
    r += cr * w; g += cg * w; b += cb * w;
  }
  const rgb: Rgba = [Math.round(r), Math.round(g), Math.round(b), 1];
  return { color: `rgb(${rgb[0]} ${rgb[1]} ${rgb[2]})`, dark: isDark(rgb) };
}
