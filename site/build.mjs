import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { marked } from "marked";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SITE_ORIGIN = "https://keepassz.yayugu.net";
const DEFAULT_LOCALE = "en";

const publicDir = path.join(__dirname, "public");
const contentDir = path.join(__dirname, "content");
const distDir = path.join(__dirname, "dist");
const docTemplate = fs.readFileSync(
  path.join(__dirname, "templates", "doc.html"),
  "utf8"
);

marked.setOptions({ gfm: true, breaks: false });

function parseFrontmatter(raw) {
  const match = raw.match(/^---\r?\n([\s\S]*?)\r?\n---\r?\n([\s\S]*)$/);
  if (!match) return { meta: {}, body: raw };
  const meta = {};
  for (const line of match[1].split(/\r?\n/)) {
    const idx = line.indexOf(":");
    if (idx === -1) continue;
    const key = line.slice(0, idx).trim();
    const val = line.slice(idx + 1).trim().replace(/^["']|["']$/g, "");
    meta[key] = val;
  }
  return { meta, body: match[2] };
}

function escapeHtml(str) {
  return String(str)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function collectMarkdownFiles(dir, base = dir) {
  const files = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      files.push(...collectMarkdownFiles(full, base));
    } else if (entry.isFile() && entry.name.endsWith(".md")) {
      files.push(path.relative(base, full));
    }
  }
  return files;
}

// 1. Clean dist and copy static public assets (LP + images)
fs.rmSync(distDir, { recursive: true, force: true });
fs.cpSync(publicDir, distDir, { recursive: true });

// 2. Render Markdown pages per locale
const locales = fs
  .readdirSync(contentDir, { withFileTypes: true })
  .filter((d) => d.isDirectory())
  .map((d) => d.name);

let pageCount = 0;

for (const locale of locales) {
  const localeDir = path.join(contentDir, locale);
  for (const rel of collectMarkdownFiles(localeDir)) {
    const slug = rel.replace(/\.md$/, "").replace(/\\/g, "/");
    const raw = fs.readFileSync(path.join(localeDir, rel), "utf8");
    const { meta, body } = parseFrontmatter(raw);
    const htmlBody = marked.parse(body).trim();

    const urlPath =
      locale === DEFAULT_LOCALE ? `/${slug}` : `/${locale}/${slug}`;
    const outPath =
      locale === DEFAULT_LOCALE
        ? path.join(distDir, slug, "index.html")
        : path.join(distDir, locale, slug, "index.html");

    const title = meta.title || slug;
    const description = meta.description || "";
    const navKey = meta.nav || slug;

    const rendered = docTemplate
      .replaceAll("{{lang}}", escapeHtml(locale))
      .replaceAll("{{title}}", escapeHtml(title))
      .replaceAll("{{description}}", escapeHtml(description))
      .replaceAll("{{canonical}}", `${SITE_ORIGIN}${urlPath}`)
      .replaceAll(
        "{{nav_sync}}",
        navKey === "sync" ? ' aria-current="page"' : ""
      )
      .replaceAll(
        "{{nav_privacy}}",
        navKey === "privacy" ? ' aria-current="page"' : ""
      )
      .replaceAll(
        "{{nav_terms}}",
        navKey === "terms" ? ' aria-current="page"' : ""
      )
      .replace("{{content}}", htmlBody);

    fs.mkdirSync(path.dirname(outPath), { recursive: true });
    fs.writeFileSync(outPath, rendered, "utf8");
    pageCount += 1;
  }
}

console.log(`Built ${pageCount} Markdown page(s) into site/dist/`);
