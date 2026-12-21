#!/usr/bin/env node
/**
 * Zero-dependency Chrome Web Store API v2 uploader & publisher.
 *
 * Environment variables:
 *   CWS_CLIENT_ID      - Google Cloud OAuth 2.0 client ID
 *   CWS_CLIENT_SECRET  - Google Cloud OAuth 2.0 client secret
 *   CWS_REFRESH_TOKEN  - OAuth 2.0 refresh token with `chromewebstore` scope
 *   CWS_PUBLISHER_ID   - Chrome Web Store developer Publisher ID
 *   CWS_ITEM_ID        - Optional; defaults to KeePassZ's production extension ID
 *   CWS_PUBLISH_TYPE   - Optional; DEFAULT_PUBLISH (default) or STAGED_PUBLISH
 *   CWS_ZIP_PATH       - Optional; can also be passed via `--zip <path>`
 *
 * Flags:
 *   --zip <path>       - Path to the Chrome extension store ZIP
 *   --upload-only      - Upload and wait for processing, but do not submit for review
 *   --dry-run          - Validate inputs and exit without calling Google APIs
 */

import fs from "node:fs";
import path from "node:path";

const DEFAULT_ITEM_ID = "lmadjbefhiocnmhpcjaboejkcdjcfmmh";
const OAUTH_TOKEN_URL = "https://oauth2.googleapis.com/token";
const CWS_API_ORIGIN = "https://chromewebstore.googleapis.com";
const POLL_INTERVAL_MS = 5_000;
const POLL_TIMEOUT_MS = 3 * 60_000;

function parseArgs(argv) {
  const opts = {
    zipPath: process.env.CWS_ZIP_PATH || "",
    uploadOnly: false,
    dryRun: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--zip") {
      opts.zipPath = argv[++i] || "";
    } else if (arg === "--upload-only") {
      opts.uploadOnly = true;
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

async function readJsonResponse(res, context) {
  const text = await res.text();
  let data = null;
  try {
    data = text ? JSON.parse(text) : {};
  } catch {
    // Non-JSON error body; keep raw text for diagnostics.
  }
  if (!res.ok) {
    const detail = data ? JSON.stringify(data, null, 2) : text;
    let hint = "";
    if (context === "OAuth token exchange" && data?.error === "invalid_grant") {
      hint =
        "\nHint: If your GCP OAuth consent screen is still in 'Testing' status, " +
        "refresh tokens expire after 7 days. Switch it to 'In production' and re-issue a token.";
    }
    throw new Error(`${context} failed (HTTP ${res.status}):\n${detail}${hint}`);
  }
  return data ?? {};
}

async function fetchAccessToken(clientId, clientSecret, refreshToken) {
  const body = new URLSearchParams({
    client_id: clientId,
    client_secret: clientSecret,
    refresh_token: refreshToken,
    grant_type: "refresh_token",
  });
  const res = await fetch(OAUTH_TOKEN_URL, {
    method: "POST",
    headers: { "Content-Type": "application/x-www-form-urlencoded" },
    body,
  });
  const data = await readJsonResponse(res, "OAuth token exchange");
  if (!data.access_token) {
    throw new Error("OAuth token response did not contain access_token");
  }
  return data.access_token;
}

async function uploadPackage(accessToken, publisherId, itemId, zipBuffer) {
  const url = `${CWS_API_ORIGIN}/upload/v2/publishers/${encodeURIComponent(publisherId)}/items/${encodeURIComponent(itemId)}:upload`;
  const res = await fetch(url, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${accessToken}`,
      "Content-Type": "application/zip",
    },
    body: zipBuffer,
  });
  return readJsonResponse(res, "CWS upload");
}

async function fetchStatus(accessToken, publisherId, itemId) {
  const url = `${CWS_API_ORIGIN}/v2/publishers/${encodeURIComponent(publisherId)}/items/${encodeURIComponent(itemId)}:fetchStatus`;
  const res = await fetch(url, {
    method: "GET",
    headers: { Authorization: `Bearer ${accessToken}` },
  });
  return readJsonResponse(res, "CWS fetchStatus");
}

async function waitForUpload(accessToken, publisherId, itemId, initialState) {
  let state = initialState;
  const deadline = Date.now() + POLL_TIMEOUT_MS;
  while (state === "IN_PROGRESS") {
    if (Date.now() >= deadline) {
      throw new Error("Timed out waiting for Chrome Web Store upload processing");
    }
    console.log("[cws] upload still processing; polling status...");
    await new Promise((r) => setTimeout(r, POLL_INTERVAL_MS));
    const status = await fetchStatus(accessToken, publisherId, itemId);
    state = status.lastAsyncUploadState || "UNKNOWN";
    if (state !== "IN_PROGRESS" && state !== "SUCCEEDED") {
      throw new Error(
        `Chrome Web Store async upload failed (state=${state}):\n${JSON.stringify(status, null, 2)}`,
      );
    }
  }
  if (state !== "SUCCEEDED") {
    throw new Error(`Unexpected Chrome Web Store uploadState: ${state}`);
  }
}

async function publishItem(accessToken, publisherId, itemId, publishType) {
  const url = `${CWS_API_ORIGIN}/v2/publishers/${encodeURIComponent(publisherId)}/items/${encodeURIComponent(itemId)}:publish`;
  const res = await fetch(url, {
    method: "POST",
    headers: {
      Authorization: `Bearer ${accessToken}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({ publishType }),
  });
  return readJsonResponse(res, "CWS publish");
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const zip = requireFile(opts.zipPath, "Chrome extension ZIP");
  const itemId = process.env.CWS_ITEM_ID?.trim() || DEFAULT_ITEM_ID;
  const publishType = process.env.CWS_PUBLISH_TYPE?.trim() || "DEFAULT_PUBLISH";
  if (publishType !== "DEFAULT_PUBLISH" && publishType !== "STAGED_PUBLISH") {
    throw new Error(`Unsupported CWS_PUBLISH_TYPE: ${publishType}`);
  }

  if (opts.dryRun) {
    console.log(`[cws] dry-run ok: zip=${zip.path} (${zip.size} bytes), item=${itemId}, publishType=${publishType}`);
    return;
  }

  const clientId = requireEnv("CWS_CLIENT_ID");
  const clientSecret = requireEnv("CWS_CLIENT_SECRET");
  const refreshToken = requireEnv("CWS_REFRESH_TOKEN");
  const publisherId = requireEnv("CWS_PUBLISHER_ID");

  console.log(`[cws] authenticating for item ${itemId}...`);
  const accessToken = await fetchAccessToken(clientId, clientSecret, refreshToken);

  console.log(`[cws] uploading ${path.basename(zip.path)} (${(zip.size / 1024).toFixed(1)} KB)...`);
  const uploadResult = await uploadPackage(accessToken, publisherId, itemId, fs.readFileSync(zip.path));
  console.log(`[cws] upload response: crxVersion=${uploadResult.crxVersion ?? "n/a"}, uploadState=${uploadResult.uploadState}`);

  await waitForUpload(accessToken, publisherId, itemId, uploadResult.uploadState);
  console.log("[cws] upload processed successfully.");

  if (opts.uploadOnly) {
    console.log("[cws] --upload-only set; skipping publish.");
    return;
  }

  console.log(`[cws] submitting for review (publishType=${publishType})...`);
  const publishResult = await publishItem(accessToken, publisherId, itemId, publishType);
  console.log(`[cws] submitted: state=${publishResult.state ?? "unknown"}`);
  console.log(JSON.stringify(publishResult, null, 2));
}

main().catch((err) => {
  console.error(`[cws] ERROR: ${err.message}`);
  process.exit(1);
});
