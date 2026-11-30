# KeePassZ Entry Icon Design & Architecture Specification

## Icon Scope & Domain Terminology

KeePassZ strictly separates four distinct icon domains so visual rules, asset pipelines, and code modules never collide:

| Domain Term | Module / Location | Scope |
| :--- | :--- | :--- |
| **App Icon** | `app_icon.rs`, `data/icons/` | OS window icon, desktop launcher, installers |
| **Brand Icon** | `brand_icon.rs` | KeePassZ's own padlock mark (lock screen, sidebar) |
| **UI Chrome Icons** | `ExtraIcons` (`gpui_kit::assets::IconName`) | Lucide 2px-stroke interface controls (Edit, Copy, Search, Star…) |
| **Entry Icon** (`EntryIcon`) | `entry_icon.rs`, `assets/entry-icons/` | **Password entry visual badges** — curated **Service Icons**, **Category Icons**, user **Custom Icons** (KDBX4), and pastel **Placeholder** monograms |

This specification governs **Entry Icons (`EntryIcon`)** only.

---

## 1. Visual Design Principles

Entry Icons are purpose-built for **password manager lists (`28px` / `36px`) and detail heroes (`48px`)**, prioritizing instant glanceability and visual cohesion across Light and Dark themes.

### Core Rules
1. **Strictly Flat**: No drop shadows, no gradients, no 3D/isometric shading, and no thin-stroke line art. Use bold filled silhouettes so icons remain unmistakable at `28px`.
2. **Unified Geometry**:
   - Logical canvas: `64×64` (`viewBox="0 0 64 64"`, declared `width="128" height="128"` for crisp 2× HiDPI rasterization).
   - Corner radius: `24%` of rendered size (`(size * 0.24).clamp(6.0, 12.0)` — `15.36` in `64×64` space), matching KeePassZ's placeholder monograms.
   - Optical glyph box: Centered within ~`54%–62%` of the tile (`34–40px` in `64×64` space), leaving ~`19%–23%` margin on each side. Visually balance circular, square, and tall shapes so all icons share the same perceived weight when stacked in a list.
3. **Color Grammar (Vivid Entry Icons vs. Pastel Placeholders)**:
   - **Pastel tones** are reserved exclusively for unmatched monogram/initials **Placeholder** avatars (`ui_helpers.rs`).
   - **Built-in Service & Category Entry Icons** use **vivid, saturated backgrounds** so items stand out at a glance.
   - **Default pattern**: Solid brand/category background + bold `#FFFFFF` filled glyph.
   - **Pragmatic multi-color exceptions**: When a brand's multi-color mark is essential for instant recognition (e.g., Google, Microsoft, Slack, PayPal, Figma), use flat 2–4 brand colors on a neutral tile (still zero gradients/shadows).
4. **Wordmark & Complex Logo Simplification**:
   - Never cram wide horizontal wordmarks or intricate illustrations into a square tile.
   - Extract the brand's compact square symbol, or abstract it into a bold monogram + iconic signature accent (e.g., Amazon → `a` + smile curve; Rakuten → `R` + tapered underline wedge).
5. **Dynamic Theme & Selection Adaptation**:
   - Each built-in Entry Icon stores **only its transparent glyph SVG**; the tile container (`background`, `border`, `corner radius`) is rendered dynamically by GPUI so every icon adapts cleanly to Light, Dark, and selected-row states with zero SVG duplication.

| Tile Type | Light Mode (`#ffffff`) | Dark Mode (`#1e1f22`) | Selected Teal Row |
| :--- | :--- | :--- | :--- |
| **Vivid Service / Category**<br>(Amazon, Rakuten, Dropbox, Card…) | Solid vivid hex (no border) | Vivid hex (~3–5% calmer where needed) + `rgba(255,255,255,0.12)` 1px inner border | Same tile + `rgba(255,255,255,0.28)` 1px inner ring |
| **Dark / Black Service**<br>(GitHub, X, Apple, Notion, Uber…) | Rich charcoal-black (e.g. `#1F2328`) | Lifted charcoal `#2E323B` + `rgba(255,255,255,0.16)` 1px inner border | Same tile + `rgba(255,255,255,0.28)` 1px inner ring |
| **White-Base Multi-Color**<br>(Google, Microsoft, Slack, Figma…) | `#FFFFFF` + `rgba(15,23,42,0.10)` 1px inner border | **Elevated charcoal `#2C2F38`** + `rgba(255,255,255,0.14)` 1px inner border | Same tile + `rgba(255,255,255,0.28)` 1px inner ring |

6. **Visual QA Gate**:
   - Every batch of new Entry Icons must be inspected on a HiDPI Light + Dark contact sheet at `48px`, `36px`, and `28px` alongside a teal selected row and pastel placeholder before merging.

---

## 2. Scope & Domain-Matching Policy

### Login-Only Scope
- Include only services where users **actually store login credentials** (exclude non-login reference sites, programming languages, and standalone icons for sub-services that strictly reuse a parent SSO like YouTube → Google).
- Exclude federated / arbitrary multi-instance platforms (e.g., Mastodon, self-hosted Fediverse instances) so distinct instances remain visually distinguishable via their placeholder monograms.

### Conservative Domain Bundling
Only map multiple domains to the same Service Icon when they represent **the exact same account / SSO identity** (or regional storefronts of one brand where separate visual icons add no clarity):

- **Allowed bundling**:
  - Regional storefronts of one brand: `amazon.co.jp`, `amazon.com`, `amazon.co.uk`, `amazon.de` → `amazon`
  - Unified SSO platforms:
    - `google.com`, `accounts.google.com`, `mail.google.com`, `drive.google.com`, `youtube.com` → `google`
    - `apple.com`, `appleid.apple.com`, `icloud.com` → `apple`
    - `microsoft.com`, `microsoftonline.com`, `live.com`, `outlook.com` → `microsoft`
    - `docomo.ne.jp`, `ahamo.com` → `docomo` (dアカウント unified SSO)
  - Brand/domain renames: `twitter.com` / `x.com` → `x`, `discord.com` / `discordapp.com` → `discord`
- **Explicitly kept separate** (users frequently hold distinct accounts and need to tell them apart at a glance):
  - `amazon.*` (`amazon`) ≠ `*.aws.amazon.com` / `*.amazonaws.com` / `*.awsapps.com` (`aws`)
  - `smbc.co.jp` (`smbc-bank`, 三井住友銀行) ≠ `smbc-card.com` (`smbc-card`, 三井住友カード / Vpass)
  - `auone.jp` (`au`) ≠ `povo.jp` / `povo-order.au.com` (`povo`)
  - `softbank.jp` (`softbank`) ≠ `linemo.jp` (`linemo`)
  - `sbisec.co.jp` (`sbi-sec`, SBI証券) ≠ `netbk.co.jp` (`sbi-netbank`, 住信SBIネット銀行)
  - `rakuten.co.jp` (`rakuten`) — never silently bundled with `rakuten-bank.co.jp` or `rakuten-sec.co.jp`
  - `facebook.com` ≠ `instagram.com` ≠ `threads.net`

Matching evaluates explicit host/subdomain rules first (e.g., `*.aws.amazon.com` before `amazon.com`), then exact registrable domain (`eTLD+1` via `psl`).

---

## 3. Resolution Priority & Auto-Category Detection

For any vault entry, `EntryIcon` resolves in strict priority order:

1. **Explicit Built-in Override (`entry.custom_data["keepassz.icon"]`)** — user explicitly chose a built-in Service or Category icon in KeePassZ (rendered dynamically with Light/Dark support).
2. **KDBX4 Custom Icon (`entry.custom_icon()`)** — user-uploaded local image or existing KDBX4 custom icon (e.g., from KeePassXC / KeePassium).
3. **Automatic Service Icon Match** — matched conservatively from the entry's URL host(s).
4. **Automatic Category Icon** — applied *only* for non-standard-login items (regular unmatched website logins always fall through to step 5):
   - **Credit Card Brands** (`card-visa`, `card-mastercard`, `card-jcb`, `card-amex`, fallback `card`): entry contains a card number field; brand inferred from BIN prefix (`4`, `51–55`/`2221–2720`, `3528–3589`, `34`/`37`).
   - **Wi-Fi / Router** (`wifi`): local router URL (`tplinkwifi.net`, `speedwifi.home`, RFC1918 router host) or no public web URL with `Wi-Fi` / `SSID` in title or field names.
   - **Server / SSH** (`server`): `ssh://`, `sftp://`, `rdp://`, `postgres://`, `mysql://`, `ftp://` scheme or bare IP host.
   - **Secure Note** (`note`): no URL, no username, no password, no card number.
   - **Password Only** (`password`): has password, no URL, no username.
5. **Pastel Monogram Placeholder** — deterministic initials avatar (`ui_helpers.rs`).

---

## 4. Vault (`.kdbx`) Storage Model

| EntryIcon Source | Saved in `.kdbx`? | Details |
| :--- | :---: | :--- |
| **Auto-matched Service / Category** | **No** | Resolved dynamically at snapshot time. Zero vault bloat, zero sync churn, automatic Dark Mode & icon updates. |
| **User local image upload** | **Yes** (`KDBX4 CustomIcons`) | Center-cropped/resized to `128×128` PNG, deduplicated by SHA-256 content hash against `db.custom_icons`. Syncs cleanly with KeePassium, KeePassDX, and KeePassXC. |
| **User manually picks a built-in EntryIcon** | **Yes** (dual metadata) | Saves a lightweight `128×128` PNG into `KDBX4 CustomIcons` (for mobile/KeePassXC parity) **and** stores `custom_data["keepassz.icon"] = "<id>"` so KeePassZ renders the crisp Light/Dark-adaptive tile. |
| **Reset to Automatic** | Clears both | Removes `keepassz.icon` and entry's `CustomIcon` reference; unreferenced orphan icons are pruned safely (preserving history references). |
