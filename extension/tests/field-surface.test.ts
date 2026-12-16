// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { fieldSurface, parseCssColor } from "../src/content/field-surface";

function mount(html: string): HTMLInputElement {
  document.body.innerHTML = html;
  return document.querySelector("input")!;
}

describe("in-field icon surface", () => {
  afterEach(() => {
    document.body.innerHTML = "";
    document.body.removeAttribute("style");
  });

  it("parses legacy and space-separated rgb()", () => {
    expect(parseCssColor("rgb(30, 30, 30)")).toEqual([30, 30, 30, 1]);
    expect(parseCssColor("rgba(255, 255, 255, 0.1)")).toEqual([255, 255, 255, 0.1]);
    expect(parseCssColor("rgb(10 20 30 / 50%)")).toEqual([10, 20, 30, 0.5]);
  });

  it("uses the field's own colour", () => {
    expect(fieldSurface(mount(`<input style="background-color:#f1f3f4">`)))
      .toEqual({ color: "rgb(241 243 244)", dark: false });
    expect(fieldSurface(mount(`<input style="background-color:#2b2b2b">`)))
      .toEqual({ color: "rgb(43 43 43)", dark: true });
  });

  it("looks through transparent fields to their container, then the white canvas", () => {
    expect(fieldSurface(mount(`<div style="background-color:#1e1e1e"><input style="background:none"></div>`)).color).toBe("rgb(30 30 30)");
    expect(fieldSurface(mount(`<div><input style="background:none"></div>`))).toEqual({ color: "rgb(255 255 255)", dark: false });
  });

  it("composites translucent fields over what is behind them", () => {
    const input = mount(`<div style="background-color:#000"><input style="background-color:rgba(255,255,255,0.1)"></div>`);
    expect(fieldSurface(input)).toEqual({ color: "rgb(26 26 26)", dark: true });
  });

  it("crosses shadow roots", () => {
    document.body.innerHTML = `<div style="background-color:#123"><span></span></div>`;
    const root = document.querySelector("span")!.attachShadow({ mode: "open" });
    root.innerHTML = `<input style="background:none">`;
    expect(fieldSurface(root.querySelector("input")!).color).toBe("rgb(17 34 51)");
  });

  it("falls back to the text colour when an image shows through", () => {
    const input = mount(`<div style="background-image:linear-gradient(red, blue)"><input style="background:none;color:#fff"></div>`);
    expect(fieldSurface(input)).toEqual({ color: null, dark: true });
    const opaque = mount(`<div style="background-image:linear-gradient(red, blue)"><input style="background-color:#fff"></div>`);
    expect(fieldSurface(opaque).color).toBe("rgb(255 255 255)");
  });
});
