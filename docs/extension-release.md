# Browser Extension Release & Store Automation

KeePassZ's browser extension shares its version with the desktop app (root `Cargo.toml` `[workspace.package].version`) and publishes automatically to the **Chrome Web Store** and **Firefox Add-ons (AMO)** via [`.github/workflows/extension.yml`](../.github/workflows/extension.yml).

- Chrome Web Store ID: `lmadjbefhiocnmhpcjaboejkcdjcfmmh`
- Firefox AMO ID: `keepassz-browser@keepassz.org`

---

## How Releases Work

1. Bump `version` once in the root [`Cargo.toml`](../Cargo.toml) (`[workspace.package]`).
2. Tag and push a stable release (e.g. `v0.3.0`).
3. `.github/workflows/extension.yml` runs automatically:
   - Installs the pinned `BUN_VERSION`, runs `typecheck` and `test`, and builds both store packages plus the full-repo source ZIP (`git archive HEAD`) for AMO reviewers.
   - Checks whether anything under `extension/`, `crates/keepassz/locales/`, or `crates/keepassz/assets/fonts/` changed since the previous stable `v*` tag.
   - If changed (and the tag is not a prerelease containing `-`), runs `publish-chrome` and `publish-firefox` in parallel inside the `extension-store-publish` GitHub Environment.
   - If unchanged, builds and verifies the extension but skips store submission so desktop-only hotfixes don't churn store reviews.
4. **Manual submission / retry**: Open **Actions → Extension → Run workflow**, select the release tag (or `main`), and tick `publish_chrome` and/or `publish_firefox`.

---

## One-Time Credential Setup

Store credentials live in a dedicated GitHub Environment (`extension-store-publish`), never in repository-wide secrets.

### 1. Firefox Add-ons (AMO) Credentials (~1 minute)

1. Sign in to [addons.mozilla.org](https://addons.mozilla.org/) with the developer account that owns `keepassz-browser@keepassz.org`.
2. Open the API key management page:
   `https://addons.mozilla.org/developers/addon/api/key/`
3. Click **Generate new credentials**.
4. Save the two values shown:
   - **JWT issuer** (e.g. `user:12345678:987`) → `AMO_JWT_ISSUER`
   - **JWT secret** (64-character hex string, shown only once) → `AMO_JWT_SECRET`

---

### 2. Chrome Web Store API v2 Credentials (~5 minutes)

#### Step A: Copy your Publisher ID
1. Open the [Chrome Web Store Developer Dashboard](https://chrome.google.com/webstore/devconsole).
2. In the left sidebar, open **Account**.
3. Copy your **Publisher ID** (UUID format) → `CWS_PUBLISHER_ID`.

#### Step B: Create a Google Cloud project & enable the API
1. Open the [Google Cloud Console](https://console.cloud.google.com/).
2. Create a new project (e.g. `keepassz-cws`) or select an existing one.
3. Go to **APIs & Services → Library**, search for **Chrome Web Store API**, and click **Enable**.

#### Step C: Configure the OAuth consent screen (important: avoid 7-day token expiry)
1. Go to **Google Auth Platform → Overview** (or **APIs & Services → OAuth consent screen**).
2. Click **Get Started** / **Create**:
   - App name: e.g. `KeePassZ CWS Publisher`
   - User support email: your Google account email
   - Audience / User Type: **External**
   - Contact information: your email
3. Open **Audience** (or **OAuth consent screen**) and click **Publish App** to move the publishing status from **Testing** to **In production**.
   - **Do not skip this step**: Google automatically expires refresh tokens after **7 days** while an app is in *Testing* status.
   - Because only you authorize this client, you do **not** need to submit the app for Google verification.

#### Step D: Create an OAuth Client ID
1. Go to **Google Auth Platform → Clients** (or **APIs & Services → Credentials → Create Credentials → OAuth client ID**).
2. Application type: **Web application**.
3. Name: e.g. `KeePassZ GitHub Actions`.
4. Under **Authorized redirect URIs**, add:
   `https://developers.google.com/oauthplayground`
5. Click **Create** and save:
   - **Client ID** → `CWS_CLIENT_ID`
   - **Client secret** → `CWS_CLIENT_SECRET`

#### Step E: Issue a Refresh Token with OAuth 2.0 Playground
1. Open [OAuth 2.0 Playground](https://developers.google.com/oauthplayground/).
2. Click the gear icon (**⚙️ OAuth 2.0 configuration**) in the top-right corner:
   - Check **Use your own OAuth credentials**.
   - Paste your **OAuth Client ID** and **OAuth Client secret** from Step D, then close the panel.
3. In **Step 1 Select & authorize APIs** on the left, paste this scope into *Input your own scopes*:
   `https://www.googleapis.com/auth/chromewebstore`
4. Click **Authorize APIs** and sign in with the Google account that owns your Chrome Web Store developer profile.
   - When Google shows *"Google hasn't verified this app"*, click **Advanced → Go to KeePassZ CWS Publisher (unsafe)** and allow access (this is your own private OAuth client).
5. In **Step 2 Exchange authorization code for tokens**, click **Exchange authorization code for tokens**.
6. Copy the **Refresh token** → `CWS_REFRESH_TOKEN`.

---

### 3. Configure the GitHub Environment & Secrets

1. In your GitHub repository, go to **Settings → Environments → New environment** and name it **`extension-store-publish`**.
2. Under **Deployment branches and tags**, choose **Selected branches and tags** and add deployment branch/tag rules:
   - Tag pattern: `v*`
   - *(Optional)* Branch: `main` (only if you want to trigger manual publishes from `main`)
3. Under **Environment secrets**, add these 6 secrets:

| Secret | Source |
|---|---|
| `CWS_PUBLISHER_ID` | Chrome Web Store Developer Dashboard → Account |
| `CWS_CLIENT_ID` | Google Cloud Console OAuth Client ID |
| `CWS_CLIENT_SECRET` | Google Cloud Console OAuth Client Secret |
| `CWS_REFRESH_TOKEN` | OAuth 2.0 Playground refresh token |
| `AMO_JWT_ISSUER` | `addons.mozilla.org/developers/addon/api/key/` |
| `AMO_JWT_SECRET` | `addons.mozilla.org/developers/addon/api/key/` |

---

## Troubleshooting

- **Chrome `invalid_grant` on OAuth token exchange**: Your OAuth consent screen was still in *Testing* when the token was issued (7-day expiry) or the token went unused for >6 months. Ensure the consent screen is **In production** and re-run Step E.
- **Chrome upload fails while a previous submission is still `PENDING_REVIEW`**: Wait for the current review to finish (or cancel it in the Developer Dashboard), then re-run only the `publish-chrome` job in GitHub Actions.
- **AMO rejects duplicate version**: Each AMO submission requires a strictly newer version string. Bump `Cargo.toml` and tag a new release.
- **Local dry-run check**:
  ```bash
  node scripts/publish-chrome.mjs --zip path/to/chrome.zip --dry-run
  node scripts/publish-firefox.mjs --zip path/to/firefox.zip --source path/to/source.zip --dry-run
  ```
