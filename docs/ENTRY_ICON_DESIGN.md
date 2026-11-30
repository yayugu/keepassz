# KeePassZ Entry Icon Design & Architecture Specification

## Icon Scope & Domain Terminology

KeePassZ strictly separates four icon domains so visual rules, asset pipelines, and code modules never collide:

| Domain Term | Module / Location | Scope |
| :--- | :--- | :--- |
| **App Icon** | `app_icon.rs`, `data/icons/` | OS window icon, desktop launcher, installers |
| **Brand Icon** | `brand_icon.rs` | KeePassZ's own padlock mark (lock screen, sidebar) |
| **UI Chrome Icons** | `ExtraIcons` (`gpui_kit::assets::IconName`) | Lucide 2px-stroke interface controls (Edit, Copy, Search, Star…) |
| **Entry Icon** (`EntryIcon`) | `entry_icon.rs`, `assets/entry-icons/` | **Password entry visual badges** — curated **Service Icons**, **Category Icons**, user **Custom Icons** (KDBX4), and pastel **Placeholder** monograms |

This specification governs **Entry Icons (`EntryIcon`)** only.

---

## 1. Visual Design Principles

Entry Icons are designed for **password manager lists (`28px` / `36px`) and detail heroes (`48px`)**, prioritizing instant glanceability, faithful brand recognition, and visual comfort across Light and Dark themes.

### Core Rules
1. **Strictly Flat**: No drop shadows, no gradients, no 3D shading, and no thin-stroke line art. Bold filled shapes stay legible at `28px`.
2. **Unified Geometry**:
   - Logical canvas: `64×64` (`viewBox="0 0 64 64"`, declared `width="128" height="128"`).
   - Corner silhouette: Apple continuous-corner squircle (`CALayerCornerCurve.continuous` G2 cubic Bézier curve, corner radius ratio `23.5%`, extent `1.5287r`), unified across built-in icons, KDBX4 custom icons, placeholder monograms, and KDBX4 PNG exports.
   - Optical glyph box: Centered within ~`36–46px` (`56%–72%` of the tile, wider only for horizontal wordmarks), balanced visually across circular, square, and rectangular marks.
3. **Color Grammar (Context-Driven Comfort)**:
   - **Pastel tones** are reserved exclusively for unmatched monogram **Placeholder** avatars (`ui_helpers.rs`).
   - **Single-occurrence Service Icons** use vivid, saturated brand fills + `#FFFFFF` glyph by default so entries pop at a glance.
   - **Multi-color brand exceptions**: When a brand's multi-color palette is core to recognition (e.g., Google, Microsoft, Slack, eBay, Mercari, 価格.com, bitFlyer, Tokyo Gas), use flat brand colors on a `WhiteBase` tile (still zero gradients/shadows).
   - **Repeated Category / Card Icons**: Rules serve visual comfort—icons that appear repeatedly in the same group (such as credit cards) should avoid noisy color clashes (e.g., calm `NeutralMonotone` for JCB, clean translucent Venn blend for Mastercard, crisp white `V` for Visa, faithful Blue Box for Amex).
4. **Dynamic Theme Adaptation**:
   - Built-in Entry Icons store **only transparent glyph SVGs**; tile background, border, and corner radius are applied dynamically per theme and selection state.
   - When a `WhiteBase` or `NeutralMonotone` glyph contains dark ink that loses contrast on dark tiles, ship an optional `<id>-dark.svg` override (`dark_svg` in `ENTRY_ICON_CATALOG`).

| Tile Tone (`TileTone`) | Light Mode (`#ffffff`) | Dark Mode (`#1e1f22`) | Selected Row |
| :--- | :--- | :--- | :--- |
| **`Vivid`** (Amazon, Rakuten, Dropbox, Visa…) | Solid vivid brand hex (no border) | Vivid hex (slightly calmer where needed) + `rgba(255,255,255,0.12)` 1px border | Same + `rgba(255,255,255,0.28)` 1px ring |
| **`DarkBrand`** (GitHub, X, Apple, Notion, Uber…) | Rich charcoal/black (e.g. `#1F2328`) | Lifted charcoal `#2E323B` + `rgba(255,255,255,0.16)` 1px border | Same + `rgba(255,255,255,0.28)` 1px ring |
| **`WhiteBase`** (Google, Microsoft, Slack, Mercari, 価格.com…) | `#FFFFFF` + `rgba(15,23,42,0.10)` 1px border | Elevated charcoal `#2C2F38` + `rgba(255,255,255,0.14)` 1px border | Same + `rgba(255,255,255,0.28)` 1px ring |
| **`NeutralMonotone`** (JCB…) | `#EEF1F5` + `rgba(15,23,42,0.09)` 1px border | `#2B2E36` + `rgba(255,255,255,0.14)` 1px border | Same + `rgba(255,255,255,0.28)` 1px ring |

---

## 2. Asset Sourcing & SVG Authoring Pipeline

### Authenticity First (Never Hand-Draw Brand Lettering)
Human perception of typography is unforgiving—approximate hand-coded letter paths always look counterfeit. Every built-in Service Icon **must** come from an authentic source in strict priority order:

1. **Simple Icons CC0** verbatim vector paths — strip redundant outer circle/square frames (e.g., `hatenabookmark`, `pixiv`, `telegram`, `linkedin`, `canva`, `booking`, `facebook`) and skip overly wide wordmarks when a compact official app mark exists (e.g., `zoom`, `nintendo`).
2. **Official Brand SVGs / Wikimedia Commons `.svg`** verbatim paths — flatten any gradients to solid brand colors; prefer extracting exact letter/symbol subpaths over clipping boxes, and verify zero edge slicing.
3. **High-Resolution Official App Icons (`1024×1024` PNG) → `potrace` Vector Trace** — for services whose square app mark has no public SVG (common for Japanese services like `e+`, `l-tike`, `yodobashi`, `biccamera`, `radiko`, `kakaku`). For multi-color logos (`価格.com`), trace each color layer on a shared coordinate canvas so layers align sub-pixel-exact.

### Technical SVG Constraints
- **No `<text>` elements**: `resvg` runs with an empty font database (`usvg::Options::default()`), so `<text>` silently renders blank. Every glyph must be pure `<path>` / geometric primitives.
- **Unique `<clipPath>` / `<mask>` IDs**: Always scope IDs per icon (`kpz-<slug>-...`) so multiple SVGs never collide when combined into QA sheets or KDBX PNG exports.
- **Skip overly intricate emblems**: If a service's only mark is a dense crest or illustration that turns muddy at `36px`, omit it rather than forcing a noisy icon—let KeePassZ's pastel Placeholder handle it cleanly.
- **Visual QA Gate**: Always inspect new/modified icons on a HiDPI Light + Dark contact sheet before committing, verifying no clipped strokes, no box-in-box redundancy, and clean dark-mode contrast.

### 1:1 Device-Pixel Rendering & Continuous Squircle Masking (GPUI)
- GPUI's sprite atlas samples with bilinear filtering and **no mipmaps**; passing raw SVGs or oversized PNGs into `gpui::img()` causes severe downscaling aliasing, and stacking `.bg().rounded()` + `img().rounded()` + `.border_1().rounded()` hardens corner antialiasing into visible jaggies.
- Built-in Entry Icons are therefore rasterized via `resvg` + `tiny-skia` onto their opaque tile background at exact `device_px = (size_px * window.scale_factor()).round()`, stroked along the outer Apple squircle path for inset hairlines/selection rings, and masked in a single pass with a cached 4×4-supersampled Apple continuous-corner alpha mask (leaving edge RGB filled with the tile/border color to prevent subpixel dark halos). Cached as `Arc<RenderImage>` keyed by `(id, dark, selected, device_px, scale_tenths)`.
- KDBX4 custom PNGs/SVGs pass through the same Lanczos3 / `resvg` + inset border + Apple squircle mask pipeline, and placeholder avatars (`ui_helpers::avatar_badge`) paint the exact same Apple squircle path via GPUI's vector path renderer (`window.paint_path`).
- KDBX4 PNG export (`rasterize_builtin_to_png`) uses the same Apple squircle mask and inset border so full-bleed designs (`card-amex`, `ana`) export cleanly.

---

## 3. Scope & Domain-Matching Policy

### Login-Only Scope
- Include only services where users **actually store login credentials** (exclude non-login sites, programming languages, and standalone icons for sub-services that strictly share a parent SSO like YouTube → Google).
- Exclude federated / arbitrary multi-instance platforms (e.g., Mastodon) so instances remain distinguishable via their placeholder monograms.

### Conservative Domain Bundling
Bundle multiple domains under one Service Icon **only** when they share the exact same account/SSO identity (or regional storefronts of one brand):

- **Allowed bundling**:
  - Regional storefronts: `amazon.co.jp`, `amazon.com`, `amazon.co.uk`, `amazon.de`… → `amazon`
  - Unified SSOs: Google/Gmail/YouTube (`google`), Apple/iCloud (`apple`), Microsoft/Live/Outlook/Office (`microsoft`), `docomo.ne.jp` + `ahamo.com` (`docomo`), `nulab.com` + `backlog.*` + `cacoo.com` (`nulab`), JR East online services (`jr-east`)
  - Domain renames: `twitter.com` / `x.com` → `x`, `discord.com` / `discordapp.com` → `discord`
- **Explicitly kept separate** (distinct accounts users must tell apart at a glance):
  - `amazon.*` (`amazon`) ≠ `*.aws.amazon.com` / `*.amazonaws.com` / `*.awsapps.com` (`aws`)
  - `smbc.co.jp` (`smbc-bank`) ≠ `smbc-card.com` (`smbc-card`)
  - `auone.jp` / `au.com` (`au`) ≠ `povo.jp` / `povo-order.au.com` (`povo`)
  - `softbank.jp` (`softbank`) ≠ `linemo.jp` (`linemo`)
  - `netbk.co.jp` (`sbi-netbank`) ≠ `sbisec.co.jp` (`sbi-sec`)
  - `jp-bank.japanpost.jp` (`jp-bank`) ≠ `japanpost.jp` (`japanpost`)
  - `rakuten.co.jp` (`rakuten`) — never bundled with `rakuten-bank.co.jp` or `rakuten-card.co.jp`
  - `facebook.com` ≠ `instagram.com` ≠ `threads.net`

Matching evaluates explicit host/subdomain overrides first (e.g., `*.aws.amazon.com`, `jp-bank.japanpost.jp`, `povo-order.au.com`), then exact registrable domain (`eTLD+1` via `psl`).

---

## 4. Resolution Priority & Auto-Category Detection

For any vault entry, `EntryIcon` resolves in strict priority order:

1. **Explicit Built-in Override (`entry.custom_data["keepassz.icon"]`)** — user-selected built-in icon (dynamic Light/Dark rendering).
2. **KDBX4 Custom Icon (`entry.custom_icon()`)** — user-uploaded image or existing KDBX4 icon (KeePassXC / KeePassium).
3. **Automatic Service Icon Match** — conservatively matched from the entry's URL host.
4. **Automatic Category Icon** — applied *only* to non-standard-login items (normal unmatched websites always fall through to step 5):
   - **Credit Card Brands** (`card-visa`, `card-mastercard`, `card-jcb`, `card-amex`, fallback `card`): inferred from BIN prefix on card-number custom fields.
   - **Wi-Fi / Router** (`wifi`): local router domains or no public URL with `Wi-Fi` / `SSID` in title or fields.
   - **Server / SSH** (`server`): non-HTTP remote/DB URL schemes (`ssh://`, `rdp://`, `postgres://`…) or bare IP hosts.
   - **Secure Note** (`note`): no URL, no username, no password, no card number.
   - **Password Only** (`password`): has password, no URL, no username.
5. **Pastel Monogram Placeholder** — deterministic initials avatar (`ui_helpers.rs`).

---

## 5. Vault (`.kdbx`) Storage Model

| EntryIcon Source | Saved in `.kdbx`? | Details |
| :--- | :---: | :--- |
| **Auto-matched Service / Category** | **No** | Resolved dynamically at snapshot time. Zero vault bloat, zero sync churn, automatic Dark Mode & icon updates. |
| **User local image upload** | **Yes** (`KDBX4 CustomIcons`) | Normalized to `128×128` PNG, SHA-256 deduplicated in `Meta/CustomIcons`. Syncs cleanly with KeePassium, KeePassDX, and KeePassXC. |
| **User manually picks a built-in EntryIcon** | **Yes** (dual metadata) | Embeds a `128×128` rounded PNG in `KDBX4 CustomIcons` (cross-client parity) **and** stores `custom_data["keepassz.icon"] = "<id>"` so KeePassZ renders dynamically for Light/Dark. |
| **Reset to Automatic** | Clears both | Removes `keepassz.icon` and `CustomIcon` reference; unreferenced orphan icons are pruned safely (preserving history references). |
