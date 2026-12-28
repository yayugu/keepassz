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

// Sidebar navigation structure. Items whose target page does not exist yet in a
// locale are automatically omitted so intermediate builds never render 404 links.
const SIDEBAR_GROUPS = [
  {
    label: "Docs",
    items: [
      { slug: "docs", title: "Getting Started" },
      { slug: "docs/import", title: "Import & Migration" },
      { slug: "docs/browser", title: "Browser Extension" },
      { slug: "docs/sync", title: "Cloud & WebDAV Sync" },
      { slug: "sync", title: "Cloud & WebDAV Sync", fallbackFor: "docs/sync" },
      { slug: "docs/biometrics", title: "Biometrics & Quick Unlock" },
      { slug: "docs/security", title: "Security" },
    ],
  },
  {
    label: "Project",
    items: [
      { slug: "faq", title: "FAQ" },
      { slug: "privacy", title: "Privacy Policy" },
      { slug: "terms", title: "Terms of Service" },
    ],
  },
];

function escapeHtml(str) {
  return String(str)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function stripTags(html) {
  return html
    .replace(/<[^>]+>/g, "")
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .trim();
}

function slugifyHeading(text, seen) {
  const base =
    text
      .toLowerCase()
      .replace(/[`'’"]/g, "")
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "") || "section";
  const count = seen.get(base) || 0;
  seen.set(base, count + 1);
  return count === 0 ? base : `${base}-${count + 1}`;
}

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

function fileToSlug(rel) {
  const normalized = rel.replace(/\\/g, "/").replace(/\.md$/, "");
  if (normalized === "index") return "";
  if (normalized.endsWith("/index")) {
    return normalized.slice(0, -"/index".length);
  }
  return normalized;
}

function urlFor(locale, slug) {
  const prefix = locale === DEFAULT_LOCALE ? "" : `/${locale}`;
  return slug ? `${prefix}/${slug}` : prefix || "/";
}

function renderMarkdownWithToc(markdown) {
  const toc = [];
  const seenIds = new Map();
  const renderer = new marked.Renderer();

  renderer.heading = function ({ tokens, depth }) {
    const innerHtml = this.parser.parseInline(tokens);
    const plain = stripTags(innerHtml);
    if (depth === 2 || depth === 3) {
      const id = slugifyHeading(plain, seenIds);
      if (depth === 2) {
        toc.push({ id, text: plain });
      }
      return `<h${depth} id="${escapeHtml(id)}"><a class="heading-anchor" href="#${escapeHtml(id)}">${innerHtml}</a></h${depth}>\n`;
    }
    return `<h${depth}>${innerHtml}</h${depth}>\n`;
  };

  const html = marked.parse(markdown, { gfm: true, breaks: false, renderer }).trim();
  return { html, toc };
}

function buildSidebarHtml(locale, currentSlug, existingSlugs) {
  const groupsHtml = [];
  const orderedItems = [];

  for (const group of SIDEBAR_GROUPS) {
    const links = [];
    for (const item of group.items) {
      if (item.fallbackFor && existingSlugs.has(item.fallbackFor)) continue;
      if (!existingSlugs.has(item.slug)) continue;
      const href = urlFor(locale, item.slug);
      const active = item.slug === currentSlug;
      orderedItems.push({ ...item, href, groupLabel: group.label });
      links.push(
        `<a class="side-link${active ? " active" : ""}" href="${escapeHtml(href)}"${
          active ? ' aria-current="page"' : ""
        }>${escapeHtml(item.title)}</a>`
      );
    }
    if (links.length > 0) {
      groupsHtml.push(
        `<div class="side-group"><div class="side-label">${escapeHtml(
          group.label
        )}</div>${links.join("")}</div>`
      );
    }
  }

  return { sidebarHtml: groupsHtml.join("\n"), orderedItems };
}

function buildPagerHtml(currentSlug, orderedItems) {
  // Only show sequential Prev/Next pager across Docs pages.
  const guideItems = orderedItems.filter((item) => item.groupLabel === "Docs");
  const idx = guideItems.findIndex((item) => item.slug === currentSlug);
  if (idx === -1 || guideItems.length < 2) return "";

  const prev = idx > 0 ? guideItems[idx - 1] : null;
  const next = idx < guideItems.length - 1 ? guideItems[idx + 1] : null;
  if (!prev && !next) return "";

  const prevHtml = prev
    ? `<a class="pager-card prev" href="${escapeHtml(prev.href)}"><span class="pager-dir">&larr; Previous</span><strong>${escapeHtml(prev.title)}</strong></a>`
    : `<span></span>`;
  const nextHtml = next
    ? `<a class="pager-card next" href="${escapeHtml(next.href)}"><span class="pager-dir">Next &rarr;</span><strong>${escapeHtml(next.title)}</strong></a>`
    : `<span></span>`;

  return `<nav class="doc-pager" aria-label="Guide pages">${prevHtml}${nextHtml}</nav>`;
}

function buildTocHtml(toc) {
  if (toc.length < 2) return "";
  const items = toc
    .map(
      (h) =>
        `<li><a href="#${escapeHtml(h.id)}">${escapeHtml(h.text)}</a></li>`
    )
    .join("");
  return `<aside class="doc-toc" aria-label="On this page"><div class="toc-inner"><div class="side-label">On this page</div><ul>${items}</ul></div></aside>`;
}

function parseFaqEntries(markdown) {
  const entries = new Map();
  const sections = markdown.split(/^##\s+/m).slice(1);
  for (const section of sections) {
    const newlineIdx = section.indexOf("\n");
    if (newlineIdx === -1) continue;
    const question = section.slice(0, newlineIdx).trim();
    const answerMd = section.slice(newlineIdx + 1).trim();
    const answerHtml = marked.parse(answerMd, { gfm: true, breaks: false }).trim();
    entries.set(question, answerHtml);
  }
  return entries;
}

function syncLandingFaq(indexPath, faqMarkdown) {
  const faqEntries = parseFaqEntries(faqMarkdown);
  const indexHtml = fs.readFileSync(indexPath, "utf8");
  const itemPattern =
    /(<details class="faq-item"[^>]*>\s*<summary>\s*<span>([^<]+)<\/span>[\s\S]*?<\/summary>\s*<div class="faq-answer">)([\s\S]*?)(<\/div>\s*<\/details>)/g;

  let syncedCount = 0;
  const updatedHtml = indexHtml.replace(
    itemPattern,
    (_, prefix, rawQuestion, _oldAnswer, suffix) => {
      const question = stripTags(rawQuestion);
      const answerHtml = faqEntries.get(question);
      if (!answerHtml) {
        throw new Error(
          `Landing page FAQ question "${question}" not found in content/${DEFAULT_LOCALE}/faq.md`
        );
      }
      syncedCount += 1;
      const indented = answerHtml
        .split("\n")
        .map((line) => `              ${line}`)
        .join("\n");
      return `${prefix}\n${indented}\n            ${suffix}`;
    }
  );

  fs.writeFileSync(indexPath, updatedHtml, "utf8");
  return syncedCount;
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
  const mdFiles = collectMarkdownFiles(localeDir);
  const pages = mdFiles.map((rel) => ({
    rel,
    slug: fileToSlug(rel),
    raw: fs.readFileSync(path.join(localeDir, rel), "utf8"),
  }));
  const existingSlugs = new Set(pages.map((p) => p.slug));

  const guideEntryHref = existingSlugs.has("docs")
    ? urlFor(locale, "docs")
    : urlFor(locale, "sync");

  for (const page of pages) {
    const { meta, body } = parseFrontmatter(page.raw);
    const { html: htmlBody, toc } = renderMarkdownWithToc(body);
    const urlPath = urlFor(locale, page.slug);
    const outPath =
      locale === DEFAULT_LOCALE
        ? path.join(distDir, page.slug, "index.html")
        : path.join(distDir, locale, page.slug, "index.html");

    const title = meta.title || page.slug;
    const description = meta.description || "";
    const eyebrow =
      meta.eyebrow ||
      (page.slug.startsWith("docs") || page.slug === "sync"
        ? "Docs"
        : page.slug === "faq"
          ? "FAQ"
          : "Legal");

    const isGuideNav = page.slug.startsWith("docs") || page.slug === "sync";
    const isFaqNav = page.slug === "faq";

    const { sidebarHtml, orderedItems } = buildSidebarHtml(
      locale,
      page.slug,
      existingSlugs
    );
    const pagerHtml = buildPagerHtml(page.slug, orderedItems);
    const tocHtml = buildTocHtml(toc);

    const rendered = docTemplate
      .replaceAll("{{lang}}", escapeHtml(locale))
      .replaceAll("{{title}}", escapeHtml(title))
      .replaceAll("{{description}}", escapeHtml(description))
      .replaceAll("{{canonical}}", `${SITE_ORIGIN}${urlPath}`)
      .replaceAll("{{eyebrow}}", escapeHtml(eyebrow))
      .replaceAll("{{guide_href}}", escapeHtml(guideEntryHref))
      .replaceAll("{{faq_href}}", escapeHtml(urlFor(locale, "faq")))
      .replaceAll("{{privacy_href}}", escapeHtml(urlFor(locale, "privacy")))
      .replaceAll("{{terms_href}}", escapeHtml(urlFor(locale, "terms")))
      .replaceAll(
        "{{nav_guide}}",
        isGuideNav ? ' aria-current="page"' : ""
      )
      .replaceAll("{{nav_faq}}", isFaqNav ? ' aria-current="page"' : "")
      .replace("{{sidebar}}", sidebarHtml)
      .replace("{{toc}}", tocHtml)
      .replace("{{layout_class}}", tocHtml ? "doc-grid has-toc" : "doc-grid")
      .replace("{{pager}}", pagerHtml)
      .replace("{{content}}", htmlBody);

    fs.mkdirSync(path.dirname(outPath), { recursive: true });
    fs.writeFileSync(outPath, rendered, "utf8");
    pageCount += 1;

    if (locale === DEFAULT_LOCALE && page.slug === "faq") {
      syncLandingFaq(path.join(distDir, "index.html"), body);
    }
  }

  // Keep /sync working as a clean redirect whenever /docs/sync supersedes it.
  if (existingSlugs.has("docs/sync") && !existingSlugs.has("sync")) {
    const targetUrl = urlFor(locale, "docs/sync");
    const redirectOut =
      locale === DEFAULT_LOCALE
        ? path.join(distDir, "sync", "index.html")
        : path.join(distDir, locale, "sync", "index.html");
    fs.mkdirSync(path.dirname(redirectOut), { recursive: true });
    fs.writeFileSync(
      redirectOut,
      `<!doctype html><html lang="${escapeHtml(locale)}"><head><meta charset="utf-8"><title>Redirecting…</title><link rel="canonical" href="${SITE_ORIGIN}${targetUrl}"><meta http-equiv="refresh" content="0; url=${escapeHtml(targetUrl)}"><script>location.replace(${JSON.stringify(targetUrl)});</script></head><body><p>Redirecting to <a href="${escapeHtml(targetUrl)}">${escapeHtml(targetUrl)}</a>…</p></body></html>\n`,
      "utf8"
    );
  }
}

console.log(`Built ${pageCount} Markdown page(s) into site/dist/`);
