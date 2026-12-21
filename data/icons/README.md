# KeePassZ Application Icons

The unplated padlock occupies 236 × 247 units on a 256 × 256 canvas. Keep the `body` group in both canonical SVGs: the unlock animation renders it separately from the swinging shackle, with the same origin as the closed mark.

## Color System

| Variant | Lock Body | Shackle | Keyhole | Plate (macOS only) |
| :--- | :--- | :--- | :--- | :--- |
| **Light** | `#43C5AD` → `#24AA95` | `#91A3B1` → `#778D9C` | `#0F2328` → `#1A363A` | `#FFFFFF` → `#EBF0F4` |
| **Dark** | `#38BFA8` → `#148C81` | `#B5C6D2` → `#8FA6B5` | `#0C191E` → `#14252B` | `#2E3440` → `#171A21` |
| **macOS Tinted / Clear** | `#FFFFFF` (96%) | `#FFFFFF` (72%) | Transparent cutout | OS-tinted / `#313744` → `#1E222B` |

## Sizing and variants

- **Up to 32 logical pixels** (except Windows `ICON_BIG`) use `keepassz-small-{light,dark}.svg`: the original flat palette (`#34B5A2` body, `#8595A4` / `#CBD6E2` shackle) widened to 118/128. The dark keyhole is transparent. Above 32 use the detailed mark. Choose the artwork before applying device scale, not by bitmap width.
- Tray/menu bar, extension toolbar and favicon slots are always small, including their high-density variants. Extension UI logos use CSS size. Keep the toolbar state glyphs in `extension/public/icons/toolbar-*.svg` aligned with the flat silhouette.
- macOS keeps the 824 × 824 plate centered on the 1024 × 1024 canvas. Use `translate(189.44 185.4) scale(2.52)` for the foreground in both the composites and Icon Composer layers. This retains the original ~624px lock height and optical center while widening the body to ~595px. The website landing page also uses the plated Light icon.

## Directory Layout

- `src/` — Canonical vector SVG sources:
  - `keepassz-light.svg` — Non-squircle Light icon (Windows Light / Linux `hicolor` canonical icon).
  - `keepassz-dark.svg` — Non-squircle Dark icon (Windows Dark taskbar icon).
  - `keepassz-macos-light.svg`, `keepassz-macos-dark.svg`, `keepassz-macos-tinted.svg` — macOS squircle composite previews & 1024px render sources.
  - `macos-layers/` — Unmasked 1024×1024 background (`bg-*.svg`) and foreground (`fg-*.svg`) layers ready for Apple **Icon Composer** (`.icon`) and macOS Tahoe Liquid Glass / Dark / Tinted / Clear appearances.
- `windows/` — Multi-resolution `.ico` bundles embedded into `keepassz.exe`. The taskbar and Alt+Tab (`ICON_BIG`) use the detailed mark even at 32px. The default groups include flat 16/24px shell fallbacks.
  - Resource ID `1`: `keepassz-light.ico` (default executable & light taskbar icon).
  - Resource ID `2`: `keepassz-dark.ico` (dark taskbar runtime icon via `WM_SETICON`).
  - Resource IDs `3` and `4`: `keepassz-small-{light,dark}.ico` for the color tray and title bar (`ICON_SMALL`) at every DPI.
- `linux/hicolor/` — Scalable SVG and 16–512px PNGs. `16x16@2`, `24x24@2` and `32x32@2` use flat art. `48x48` and `64x64` at 1x still use the detailed mark.
- `macos/` — 1024px Light, Dark and Tinted renders plus 64px compact Light/Dark plates from `src/keepassz-macos-small-*.svg`. `scripts/build-macos-app.sh` uses these plates for 16pt and 32pt slots at 1x/2x in `KeePassZ.icns` (Light) and `Assets.car` (Light/Dark). The menu bar uses the unplated tray mark, not these files. Keep the Tinted shackle behind the rounded shoulders; apply the body's opacity to the group so the overlap doesn't show.

## Regenerating Derived Assets

On Windows, regenerate the desktop assets, website and extension SVG copies, and extension manifest PNGs from the SVG sources (requires Chrome or Edge):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\generate-icons.ps1
```

The plated website image and browser toolbar states have separate render steps (ImageMagick and `rsvg-convert`, respectively):

```sh
magick data/icons/macos/keepassz-light-1024.png -resize 256 -define webp:lossless=true website/public/assets/appicon-light.webp
magick data/icons/macos/keepassz-small-light-64.png -define webp:lossless=true website/public/assets/appicon-small.webp
node extension/scripts/toolbar-icons.mjs
```
