// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { iconSurface, isProbe, parseCssColor, schemeAt } from "../src/content/surface";

const RECT = { left: 0, top: 0, width: 300, height: 100 };

/** jsdom has no layout: hit-testing returns `stack` (topmost first), or `el` and its ancestors. */
function hits(el: Element, stack?: Element[]) {
  const chain: Element[] = [];
  for (let cur: Element | null = el; cur; cur = cur.parentElement ?? (cur.getRootNode() as ShadowRoot).host ?? null) chain.push(cur);
  const from = () => stack ?? chain;
  (document as unknown as Record<string, unknown>).elementsFromPoint = from;
  const root = el.getRootNode();
  if (root !== document) (root as unknown as Record<string, unknown>).elementsFromPoint = from;
}

function mount(html: string): HTMLInputElement {
  document.body.innerHTML = html;
  const input = document.querySelector("input")!;
  if (input) hits(input);
  return input;
}
const icon = (input: HTMLInputElement) => iconSurface(input, { x: 1, y: 1 });
const $ = (selector: string) => document.querySelector(selector)!;

beforeEach(() => {
  Element.prototype.getClientRects = () => [{}] as unknown as DOMRectList;
  vi.stubGlobal("matchMedia", () => ({ matches: false }));
});
afterEach(() => {
  document.body.innerHTML = "";
  vi.unstubAllGlobals();
});

it("parses legacy and space-separated rgb()", () => {
  expect(parseCssColor("rgb(30, 30, 30)")).toEqual([30, 30, 30, 1]);
  expect(parseCssColor("rgba(255, 255, 255, 0.1)")).toEqual([255, 255, 255, 0.1]);
  expect(parseCssColor("rgb(10 20 30 / 50%)")).toEqual([10, 20, 30, 0.5]);
});

describe("in-field icon", () => {
  it("uses the field's own colour", () => {
    expect(icon(mount(`<input style="background-color:#f1f3f4">`))).toEqual({ color: "rgb(241 243 244)", dark: false });
    expect(icon(mount(`<input style="background-color:#2b2b2b;color:#fff">`))).toEqual({ color: "rgb(43 43 43)", dark: true });
  });

  it("looks through transparent and translucent fields", () => {
    expect(icon(mount(`<div style="background-color:#1e1e1e;color:#fff"><input style="background:none;color:#fff"></div>`)).color)
      .toBe("rgb(30 30 30)");
    expect(icon(mount(`<div style="background-color:#000"><input style="background-color:rgba(255,255,255,0.1);color:#fff"></div>`)))
      .toEqual({ color: "rgb(26 26 26)", dark: true });
  });

  it("crosses shadow roots", () => {
    document.body.innerHTML = `<div style="background-color:#123"><span></span></div>`;
    const root = $("span").attachShadow({ mode: "open" });
    root.innerHTML = `<input style="background:none;color:#fff">`;
    const input = root.querySelector("input")!;
    hits(input);
    expect(icon(input).color).toBe("rgb(17 34 51)");
  });

  it("goes by the text colour over an image, even one with a colour behind it", () => {
    expect(icon(mount(`<div style="background:#fff url(x.png)"><input style="background:none;color:#fff"></div>`)))
      .toEqual({ color: null, dark: true });
  });

  it("keeps its neutral chip over a gradient", () => {
    const input = mount(`<div style="background-image:linear-gradient(rgb(10, 10, 30), rgb(30, 10, 60))"><input style="background:none;color:#fff"></div>`);
    expect(icon(input)).toEqual({ color: null, dark: true });
  });
});

describe("overlay scheme", () => {
  it("follows the colour it covers", () => {
    const input = mount(`<div style="background-color:#12141c"><input style="background:none;color:#eee"></div>`);
    expect(schemeAt(RECT, input)).toBe("dark");
    expect(schemeAt(RECT, mount(`<div style="background-color:#fff"><input></div>`))).toBe("light");
  });

  it("sees backdrops that are not ancestors", () => {
    document.body.innerHTML = `<div id="bg" style="background-color:#10131f"></div><p style="color:#fff">Hi</p>`;
    hits($("p"), [$("p"), $("#bg"), document.body]);
    expect(schemeAt(RECT)).toBe("dark");
  });

  it("does not believe a background the page's text would vanish on", () => {
    // The dark layer has `pointer-events: none`, so hit-testing misses it.
    document.body.innerHTML = `<main style="background-color:#fff"><p style="color:#fff">Hi</p></main>`;
    hits($("main"));
    expect(schemeAt(RECT)).toBe("dark");
  });

  it("goes by text drawn on an image, else by the colour behind it", () => {
    document.body.innerHTML = `<main style="background:#fff url(x.png)"><p style="color:#fff">Hi</p></main>`;
    hits($("main"));
    expect(schemeAt(RECT)).toBe("dark");
    // Discord: a textless wrapper inherits a dark `color`; the only text sits on an opaque card.
    document.body.innerHTML = `<div id="app" style="background-color:#111214;color:#111214"><div id="art"><img></div>
      <div id="card" style="background-color:#fff"><p style="color:#111">Welcome</p></div><div id="top"></div></div>`;
    hits($("#top"), [$("#top"), $("img"), $("#art"), $("#app"), document.body]);
    expect(schemeAt(RECT)).toBe("dark");
  });

  it("ignores KeePassZ's own overlays", () => {
    document.body.innerHTML = `<div id="page" style="background-color:#fff"></div>
      <div data-kpz-overlay="toast.html" style="background-color:#000"></div>`;
    hits($("#page"), [$("[data-kpz-overlay]"), $("#page")]);
    expect(schemeAt(RECT)).toBe("light");
  });

  it("adds nothing but its probe to the page", async () => {
    const nodes: Node[] = [];
    const mo = new MutationObserver((rs) => rs.forEach((r) => nodes.push(...r.addedNodes, ...r.removedNodes)));
    document.body.innerHTML = `<p>Hi</p>`;
    mo.observe(document.documentElement, { childList: true, subtree: true });
    hits($("p"));
    schemeAt(RECT);
    await Promise.resolve();
    mo.disconnect();
    expect(nodes.length).toBeGreaterThan(0);
    expect(nodes.every(isProbe)).toBe(true);
  });
});
