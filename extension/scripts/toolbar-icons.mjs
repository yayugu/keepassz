// Renders the Chrome toolbar PNGs from the adaptive SVGs in public/icons (Firefox uses the SVGs
// directly). librsvg ignores @media, so the dark variant is forced with a user stylesheet.
// usage: node scripts/toolbar-icons.mjs   (needs rsvg-convert)
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const icons = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../public/icons");
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "kpz-toolbar-"));
const css = {
  light: path.join(tmp, "light.css"),
  dark: path.join(tmp, "dark.css"),
};
fs.writeFileSync(css.light, ".on-light { display: inline !important } .on-dark { display: none !important }\n");
fs.writeFileSync(css.dark, ".on-light { display: none !important } .on-dark { display: inline !important }\n");
try {
  for (const icon of ["active", "muted", "connect", "off"]) {
    for (const scheme of ["light", "dark"]) {
      for (const size of [16, 32]) {
        const out = path.join(icons, `toolbar-${icon}-${scheme}-${size}.png`);
        execFileSync("rsvg-convert", ["-w", String(size), "-h", String(size), "-s", css[scheme],
          "-o", out, path.join(icons, `toolbar-${icon}.svg`)]);
        console.log(path.relative(process.cwd(), out));
      }
    }
  }
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
