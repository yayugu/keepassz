#!/usr/bin/env node
/**
 * Zero-dependency Mozilla Add-ons (AMO) API v5 uploader & listed version creator.
 *
 * Environment variables:
 *   AMO_JWT_ISSUER      - AMO API key (JWT issuer, e.g. `user:12345678:987`)
 *   AMO_JWT_SECRET      - AMO API secret (JWT secret)
 *   AMO_ADDON_ID        - Optional; defaults to `keepassz-browser@keepassz.org`
 *   AMO_ZIP_PATH        - Optional; can also be passed via `--zip <path>`
 *   AMO_SOURCE_ZIP_PATH - Optional; can also be passed via `--source <path>`
 *   BUN_VERSION         - Optional; Bun version recorded in reviewer build instructions
 *
 * Flags:
 *   --zip <path>        - Path to the built Firefox extension ZIP
 *   --source <path>     - Path to the repository source archive ZIP for AMO reviewers
 *   --dry-run           - Validate inputs, print approval notes, and exit without calling AMO
 */

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const DEFAULT_ADDON_ID = "keepassz-browser@keepassz.org";
const DEFAULT_BUN_VERSION = "1.5.0";
const AMO_API_ORIGIN = "https://addons.mozilla.org/api/v5";
const POLL_INTERVAL_MS = 5_000;
const POLL_TIMEOUT_MS = 5 * 60_000;

function parseArgs(argv) {
  const opts = {
    zipPath: process.env.AMO_ZIP_PATH || "",
    sourcePath: process.env.AMO_SOURCE_ZIP_PATH || "",
    dryRun: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--zip") {
      opts.zipPath = argv[++i] || "";
    } else if (arg === "--source") {
      opts.sourcePath = argv[++i] || "";
    } else if (arg === "--dry-run") {
      opts.dryRun = true;
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return opts;
}

function requireEnv(name) {
  const val = process.env[name]?.trim();
  if (!val) {
    throw new Error(`Missing required environment variable: ${name}`);
  }
  return val;
}

function requireFile(filePath, label) {
  if (!filePath) throw new Error(`Missing ${label} path`);
  const resolved = path.resolve(filePath);
  const stat = fs.statSync(resolved);
  if (!stat.isFile() || stat.size === 0) {
    throw new Error(`${label} must be a non-empty file: ${resolved}`);
  }
  return { path: resolved, size: stat.size };
}

function base64Url(input) {
  return Buffer.from(input)
    .toString("base64")
    .replace(/=/g, "")
    .replace(/\+/g, "-")
    .replace(/\//g, "_");
}

function createAmoJwt(issuer, secret) {
  const now = Math.floor(Date.now() / 1000);
  const header = base64Url(JSON.stringify({ alg: "HS256", typ: "JWT" }));
  const payload = base64Url(
    JSON.stringify({
      iss: issuer,
      jti: crypto.randomUUID(),
      iat: now,
      exp: now + 60,
    }),
  );
  const signingInput = `${header}.${payload}`;
  const signature = crypto
    .createHmac("sha256", secret)
    .update(signingInput)
    .digest("base64")
    .replace(/=/g, "")
    .replace(/\+/g, "-")
    .replace(/\//g, "_");
  return `${signingInput}.${signature}`;
}

function buildApprovalNotes(bunVersion) {
  return `## Build Instructions

Build environment:
- OS: Linux (also works on macOS/Windows)
- Bun: v${bunVersion} (\`curl -fsSL https://bun.sh/install | bash -s "bun-v${bunVersion}"\`)

Steps:
1. Extract the source archive and move into \`extension/\`:
   cd extension
2. Install dependencies:
   bun install --frozen-lockfile
3. Build the Firefox extension:
   bun scripts/build.mjs firefox
4. The output in \`extension/dist/firefox/\` matches the submitted package byte-for-byte.

## Testing Notes

This extension pairs with the open-source KeePassZ desktop app:
- Homepage: https://keepassz.yayugu.net/
- Releases (macOS, Windows, Linux): https://github.com/yayugu/keepassz/releases
- Source: https://github.com/yayugu/keepassz

How to test:
1. Launch the KeePassZ desktop app and create/unlock a local \`.kdbx\` vault (browser integration is enabled by default and installs the Native Messaging manifest automatically).
2. Click the KeePassZ toolbar icon in Firefox to pair with the desktop app, then test autofill, credential saving, password generation, TOTP, HTTP auth, or passkeys.

All communication stays strictly local over encrypted Native Messaging; the extension makes no external network requests.
`;
}

async function readJsonResponse(res, context) {
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : {};
  } catch {
    // Keep raw text for error diagnostics.
  }
  if (!res.ok) {
    const detail = data ? JSON.stringify(data, null, 2) : text;
    throw new Error(`${context} failed (HTTP ${res.status}):\n${detail}`);
  }
  return data ?? {};
}

async function uploadAddon(issuer, secret, zipFile) {
  const form = new FormData();
  form.append(
    "upload",
    new Blob([fs.readFileSync(zipFile.path)], { type: "application/zip" }),
    path.basename(zipFile.path),
  );
  form.append("channel", "listed");

  const res = await fetch(`${AMO_API_ORIGIN}/addons/upload/`, {
    method: "POST",
    headers: { Authorization: `JWT ${createAmoJwt(issuer, secret)}` },
    body: form,
  });
  return readJsonResponse(res, "AMO upload");
}

async function waitForValidation(issuer, secret, uuid) {
  const deadline = Date.now() + POLL_TIMEOUT_MS;
  while (true) {
    const res = await fetch(`${AMO_API_ORIGIN}/addons/upload/${encodeURIComponent(uuid)}/`, {
      method: "GET",
      headers: { Authorization: `JWT ${createAmoJwt(issuer, secret)}` },
    });
    const status = await readJsonResponse(res, "AMO upload status");
    if (status.processed) {
      if (!status.valid) {
        throw new Error(
          `AMO validation failed for upload ${uuid}:\n${JSON.stringify(status.validation ?? status, null, 2)}`,
        );
      }
      return status;
    }
    if (Date.now() >= deadline) {
      throw new Error(`Timed out waiting for AMO validation (upload ${uuid})`);
    }
    console.log("[amo] validation in progress; polling...");
    await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS));
  }
}

async function createVersion(issuer, secret, addonId, uploadUuid, sourceFile, approvalNotes) {
  const form = new FormData();
  form.append("upload", uploadUuid);
  form.append(
    "source",
    new Blob([fs.readFileSync(sourceFile.path)], { type: "application/zip" }),
    path.basename(sourceFile.path),
  );
  form.append("approval_notes", approvalNotes);

  const res = await fetch(
    `${AMO_API_ORIGIN}/addons/addon/${encodeURIComponent(addonId)}/versions/`,
    {
      method: "POST",
      headers: { Authorization: `JWT ${createAmoJwt(issuer, secret)}` },
      body: form,
    },
  );
  return readJsonResponse(res, "AMO create version");
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const zip = requireFile(opts.zipPath, "Firefox extension ZIP");
  const source = requireFile(opts.sourcePath, "Source archive ZIP");
  const addonId = process.env.AMO_ADDON_ID?.trim() || DEFAULT_ADDON_ID;
  const bunVersion = process.env.BUN_VERSION?.trim() || DEFAULT_BUN_VERSION;
  const approvalNotes = buildApprovalNotes(bunVersion);

  if (opts.dryRun) {
    const sampleJwt = createAmoJwt("user:dry-run:0", "dry-run-secret");
    if (sampleJwt.split(".").length !== 3) {
      throw new Error("JWT self-check failed");
    }
    console.log(
      `[amo] dry-run ok: zip=${zip.path} (${zip.size} bytes), source=${source.path} (${source.size} bytes), addon=${addonId}, bun=${bunVersion}`,
    );
    return;
  }

  const issuer = requireEnv("AMO_JWT_ISSUER");
  const secret = requireEnv("AMO_JWT_SECRET");

  console.log(`[amo] uploading ${path.basename(zip.path)} (${(zip.size / 1024).toFixed(1)} KB)...`);
  const upload = await uploadAddon(issuer, secret, zip);
  console.log(`[amo] upload accepted: uuid=${upload.uuid}`);

  await waitForValidation(issuer, secret, upload.uuid);
  console.log("[amo] validation passed.");

  console.log(
    `[amo] creating listed version for ${addonId} with source ${path.basename(source.path)} (${(source.size / 1024).toFixed(1)} KB)...`,
  );
  const version = await createVersion(issuer, secret, addonId, upload.uuid, source, approvalNotes);
  console.log(`[amo] submitted: version=${version.version ?? "unknown"}, id=${version.id ?? "n/a"}`);
  if (version.edit_url) {
    console.log(`[amo] edit URL: ${version.edit_url}`);
  }
}

main().catch((err) => {
  console.error(`[amo] ERROR: ${err.message}`);
  process.exit(1);
});
