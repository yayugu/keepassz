# Entry Icon Design & Sourcing Rules

Governs **Entry Icons** (`assets/entry-icons/`, `entry_icon.rs`) — distinct from `app_icon`, `brand_icon`, and Lucide `ExtraIcons`.

## Visual Rules

- **Goal**: recognizable at a glance. Use the current official logo, unless a rebrand made it harder to recognize; then keep the old one (`docker` and `reddit` are intentionally the old logos).
- **Strictly flat**: No gradients, drop shadows, 3D shading, or thin-stroke line art; bold filled shapes must stay legible at `28px`/`36px`.
- **Canvas & framing**: `viewBox="0 0 64 64"`, match the official icon's glyph size and position, then adjust by eye.
- **Color grammar**:
  - **Pastel** is reserved exclusively for unmatched monogram placeholders.
  - **`Vivid`** (default): saturated brand fill + `#FFFFFF` glyph.
  - **`WhiteBase`**: when a brand's multi-color palette is essential to recognition (e.g. Google, Microsoft, Slack, Mercari).
  - **`NeutralMonotone`**: for repeated icons where color clashes add noise (e.g. JCB).
- **Theme adaptation**: Store **transparent glyph-only SVGs**; tile background/border/squircle are applied dynamically. Ship `<id>-dark.svg` when dark ink loses contrast on dark tiles.

## Sourcing, Tracing & QA Pipeline

1. **Official website first**: Verify the current logo, `favicon`, and `apple-touch-icon` on the official site before choosing any asset. Prefer an official vector `.svg` when clean at `36px`.
2. **Third-party sources**: Use Simple Icons CC0, Wikimedia Commons, or App Store icons only after confirming they match the current official brand (avoid stale logos, brand collisions, or sub-app badges). Strip redundant outer frames since KeePassZ's squircle tile provides the container.
3. **Raster-to-vector tracing**:
   - `Unlimited-SVG` for simple flat emblems/symbols (strip backgrounds and `<g id="background">`).
   - Deterministic **`vtracer` (binary mode)** — never a generative AI tracer — for dense typography or Japanese kanji (e.g. `sbi-shinsei`).
4. **Adaptation = subtraction, framing, and stacking only**: Never invent decorative motifs (pediments, coin rings, chart bars). If a brand depends on gradients/shadows and doesn't flatten cleanly, omit it and let the placeholder handle it.
5. **Technical SVG constraints**:
   - No `<text>` (`resvg` runs with an empty font database — `<text>` renders blank).
   - No gradients, filters, `<image>`, or inline `style=` attributes; use explicit `fill`.
   - Scope `<clipPath>` / `<mask>` IDs as `kpz-<slug>-...` and strip unused `<g id="...">`.
6. **Visual QA**: Inspect new/changed icons enlarged and at `96px` + `36px` in Light and Dark mode before committing.

## Scope & Domain Bundling Policy

- **Login-only**: Include only services with independent login credentials. Exclude non-login sites, parent-SSO sub-services (e.g. YouTube → Google, Rakuten Card → Rakuten ID), and federated platforms (Mastodon). Never add an icon solely for the manual picker.
- **Conservative domain bundling**: Bundle multiple domains only when they share one account/SSO, domain renames (`twitter.com`/`x.com`), or regional storefronts (`amazon.*`). Keep distinct-account services separate (e.g. `amazon` ≠ `aws`, `smbc-bank` ≠ `smbc-card`, `au` ≠ `povo` ≠ `jibun-bank`, `rakuten` ≠ `rakuten-bank`/`rakuten-card`, `facebook` ≠ `instagram` ≠ `threads`).
