import * as esbuild from "esbuild";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { LOCALES_DIR, writeGeneratedI18n, writeManifestLocales } from "./i18n.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(__dirname, "..");

const CHROME_DEV_KEY =
  "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAmmHElusDQufDEUNPudpCsGnKqByHTlpl2j8v3W7XNL8hW1lQnu5N2kYb3i94697HKRfNvHlMVS7uB1cfaB88qNkmE4FBooTUHncd5ehIZUVNDl2v461lctRtpGgwt1SDj8buWVCvO4AyE31+kJYZG6D65YMcNJ0goTwDshPNF/a7LbUgrGJy6hICzEWDpbBeABnfv++xmRJfbvB1Vf8psTKONH0XL3ONfun1ippRBO029SVmvqPJqW1egOusOCX9fO8qktLuWwX+7Mst6XAgh1vZGT0touDEqWBP0hv1fYzLHb4D4kTtHITlh9BtThJ4BFvLTtQHYFcweBxEBEeHMQIDAQAB";

const WORKSPACE_CARGO_TOML = path.resolve(root, "../Cargo.toml");

/**
 * Single source of truth for the extension version: root `Cargo.toml`
 * `[workspace.package].version`, overridable via `KEEPASSZ_VERSION`.
 */
function readWorkspaceVersion() {
  const override = process.env.KEEPASSZ_VERSION?.trim();
  if (override) return override.replace(/^v/, "");

  const toml = fs.readFileSync(WORKSPACE_CARGO_TOML, "utf8");
  let inWorkspacePkg = false;
  for (const rawLine of toml.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line.startsWith("[")) {
      inWorkspacePkg = line === "[workspace.package]";
      continue;
    }
    if (inWorkspacePkg) {
      const m = line.match(/^version\s*=\s*"([^"]+)"/);
      if (m) return m[1];
    }
  }
  throw new Error(`Could not find [workspace.package].version in ${WORKSPACE_CARGO_TOML}`);
}

function resolveVersions(rawVersion, store) {
  const numericPart = rawVersion.split("-", 1)[0];
  const isStrictNumeric = /^\d+(\.\d+){0,3}$/.test(rawVersion);
  if (store && !isStrictNumeric) {
    throw new Error(
      `Store builds require a numeric version (1-4 dot-separated integers); got "${rawVersion}"`,
    );
  }
  if (!/^\d+(\.\d+){0,3}$/.test(numericPart)) {
    throw new Error(`Invalid manifest version derived from "${rawVersion}"`);
  }
  for (const seg of numericPart.split(".")) {
    const n = Number(seg);
    if (!Number.isInteger(n) || n < 0 || n > 65535) {
      throw new Error(`Version segment out of range (0..65535): "${rawVersion}"`);
    }
  }
  return {
    manifestVersion: store ? rawVersion : numericPart,
    displayVersion: rawVersion,
  };
}

function makeManifest(target, store, manifestVersion) {
  const base = {
    manifest_version: 3,
    default_locale: "en",
    name: "__MSG_extName__",
    short_name: "__MSG_extShortName__",
    version: manifestVersion,
    description: "__MSG_extDescription__",
    icons: {
      "16": "icons/icon-16.png",
      "32": "icons/icon-32.png",
      "48": "icons/icon-48.png",
      "128": "icons/icon-128.png",
    },
    action: {
      default_title: "KeePassZ",
      default_popup: "popup.html",
      // Firefox themes the SVG itself; Chrome starts light (see `toolbarIconPaths`).
      default_icon:
        target === "firefox"
          ? { "16": "icons/toolbar-active.svg", "32": "icons/toolbar-active.svg" }
          : { "16": "icons/toolbar-active-light-16.png", "32": "icons/toolbar-active-light-32.png" },
    },
    options_ui: {
      page: "options.html",
      open_in_tab: true,
    },
    permissions: [
      "storage",
      "tabs",
      "contextMenus",
      "nativeMessaging",
      // HTTP Basic/Digest sign-in. No extra install warning: host access covers it.
      "webRequest",
      "webRequestAuthProvider",
    ],
    optional_permissions: ["privacy"],
    host_permissions: ["http://*/*", "https://*/*"],
    content_scripts: [
      // Frames without a URL of their own (about:blank, srcdoc, blob:) get the scripts of
      // the page that made them: sign-in and payment forms are often built in one.
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["main-world.js"],
        run_at: "document_start",
        all_frames: true,
        match_about_blank: true,
        match_origin_as_fallback: true,
        world: "MAIN",
      },
      {
        matches: ["http://*/*", "https://*/*"],
        js: ["content.js"],
        run_at: "document_idle",
        all_frames: true,
        match_about_blank: true,
        match_origin_as_fallback: true,
      },
    ],
    web_accessible_resources: [
      {
        resources: [
          "inline-button.html",
          "inline-button.js",
          "inline-menu.html",
          "inline-menu.js",
          "toast.html",
          "toast.js",
          "theme.css",
          "icons/*",
        ],
        matches: ["http://*/*", "https://*/*"],
      },
    ],
    commands: {
      _execute_action: {
        suggested_key: {
          default: "Ctrl+Shift+L",
          mac: "Command+Shift+L",
        },
        description: "__MSG_cmdOpenPopup__",
      },
      autofill: {
        suggested_key: {
          default: "Alt+Shift+U",
          mac: "Alt+Shift+U",
        },
        description: "__MSG_cmdAutofill__",
      },
    },
  };

  if (target === "firefox") {
    base.background = {
      scripts: ["background.js"],
    };
    base.browser_specific_settings = {
      gecko: {
        id: "keepassz-browser@keepassz.org",
        strict_min_version: "128.0",
        data_collection_permissions: {
          required: ["none"],
        },
      },
    };
  } else {
    if (!store) {
      base.key = CHROME_DEV_KEY;
    }
    // One-shot `prefers-color-scheme` check for the toolbar icon (no install warning).
    base.permissions.push("offscreen");
    base.background = {
      service_worker: "background.js",
    };
  }
  return base;
}

function htmlPage(title, scriptName, bodyClass = "") {
  return `<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width,initial-scale=1" />
  <title>${title}</title>
  <link rel="stylesheet" href="theme.css" />
</head>
<body class="${bodyClass}">
  <div id="root"></div>
  <script src="${scriptName}"></script>
</body>
</html>
`;
}

function copyDir(src, dst) {
  if (!fs.existsSync(src)) return;
  fs.mkdirSync(dst, { recursive: true });
  for (const ent of fs.readdirSync(src, { withFileTypes: true })) {
    const s = path.join(src, ent.name);
    const d = path.join(dst, ent.name);
    if (ent.isDirectory()) copyDir(s, d);
    else fs.copyFileSync(s, d);
  }
}

async function buildTarget(target, watch, store, catalogs, versions) {
  const outdir = path.join(root, "dist", target);
  fs.rmSync(outdir, { recursive: true, force: true });
  fs.mkdirSync(outdir, { recursive: true });

  // Static assets, CSS, HTML pages, manifest, and WebExtension `_locales`
  copyDir(path.join(root, "public"), outdir);
  writeManifestLocales(outdir, catalogs);
  // Package the desktop typefaces and their licenses, without a network dependency.
  copyDir(path.join(root, "../crates/keepassz/assets/fonts"), path.join(outdir, "fonts"));
  fs.copyFileSync(path.join(root, "node_modules/lucide-preact/LICENSE"), path.join(outdir, "LICENSE-Lucide.txt"));
  const styles = ["controls.css", "theme.css"].map((name) =>
    fs.readFileSync(path.join(root, "src/ui", name), "utf8"),
  );
  fs.writeFileSync(path.join(outdir, "theme.css"), styles.join("\n"));
  fs.writeFileSync(
    path.join(outdir, "popup.html"),
    htmlPage("KeePassZ", "popup.js", "kpz-popup-body"),
  );
  fs.writeFileSync(
    path.join(outdir, "options.html"),
    htmlPage("KeePassZ Settings", "options.js", "kpz-options-body"),
  );
  fs.writeFileSync(
    path.join(outdir, "inline-button.html"),
    htmlPage("KeePassZ Button", "inline-button.js", "kpz-iframe-body"),
  );
  fs.writeFileSync(
    path.join(outdir, "inline-menu.html"),
    htmlPage("KeePassZ Autofill", "inline-menu.js", "kpz-iframe-body"),
  );
  fs.writeFileSync(
    path.join(outdir, "toast.html"),
    htmlPage("KeePassZ Notification", "toast.js", "kpz-iframe-body"),
  );
  fs.writeFileSync(
    path.join(outdir, "http-auth.html"),
    htmlPage("Sign in with KeePassZ", "http-auth.js", "kpz-http-auth-body"),
  );
  fs.writeFileSync(
    path.join(outdir, "manifest.json"),
    JSON.stringify(makeManifest(target, store, versions.manifestVersion), null, 2) + "\n",
  );

  const entryPoints = {
    background: path.join(root, "src/background/index.ts"),
    content: path.join(root, "src/content/index.ts"),
    "main-world": path.join(root, "src/main-world/index.ts"),
    popup: path.join(root, "src/ui/popup/index.tsx"),
    options: path.join(root, "src/ui/options/index.tsx"),
    "inline-button": path.join(root, "src/ui/inline-button/index.tsx"),
    "inline-menu": path.join(root, "src/ui/inline-menu/index.tsx"),
    toast: path.join(root, "src/ui/toast/index.tsx"),
    "http-auth": path.join(root, "src/ui/http-auth/index.tsx"),
  };
  if (target === "chrome") {
    entryPoints.offscreen = path.join(root, "src/offscreen/index.ts");
    fs.writeFileSync(
      path.join(outdir, "offscreen.html"),
      '<!doctype html>\n<meta charset="utf-8" />\n<script src="offscreen.js"></script>\n',
    );
  }

  const ctx = await esbuild.context({
    entryPoints,
    outdir,
    bundle: true,
    loader: { ".css": "text" }, // Shared controls in the field picker's shadow root.
    format: "iife",
    target: ["chrome120", "firefox128"],
    jsx: "automatic",
    jsxImportSource: "preact",
    minify: !watch,
    sourcemap: watch ? "inline" : false,
    define: {
      __KPZ_TARGET__: JSON.stringify(target),
      __KPZ_VERSION__: JSON.stringify(versions.displayVersion),
    },
    logLevel: "info",
  });

  if (watch) {
    await ctx.watch();
    console.log(`[${target}] watching...`);
  } else {
    await ctx.rebuild();
    await ctx.dispose();
    const totalBytes = fs
      .readdirSync(outdir, { recursive: true })
      .filter((f) => fs.statSync(path.join(outdir, f)).isFile())
      .reduce((sum, f) => sum + fs.statSync(path.join(outdir, f)).size, 0);
    console.log(`[${target}] built -> ${outdir} (${(totalBytes / 1024).toFixed(1)} KB)`);
  }
}

const args = process.argv.slice(2);
const watch = args.includes("--watch");
const store = args.includes("--store");
const targets = args.filter((a) => a === "chrome" || a === "firefox");
const toBuild = targets.length > 0 ? targets : ["chrome", "firefox"];
const versions = resolveVersions(readWorkspaceVersion(), store);

const catalogs = writeGeneratedI18n();
await Promise.all(toBuild.map((t) => buildTarget(t, watch, store, catalogs, versions)));

if (watch && fs.existsSync(LOCALES_DIR)) {
  let timer;
  fs.watch(LOCALES_DIR, (_event, filename) => {
    if (filename && !filename.endsWith(".yml")) return;
    clearTimeout(timer);
    timer = setTimeout(() => {
      try {
        const next = writeGeneratedI18n();
        for (const t of toBuild) {
          writeManifestLocales(path.join(root, "dist", t), next);
        }
        console.log("[i18n] updated translations");
      } catch (err) {
        console.error("[i18n] failed to regenerate:", err);
      }
    }, 80);
  });
}
