# KeePassZ Application Icons

KeePassZ uses the **B1 Emerald Teal** flat geometric padlock across Windows, Linux, and macOS.

## Color System

| Variant | Lock Body | Shackle | Keyhole | Plate (macOS only) |
| :--- | :--- | :--- | :--- | :--- |
| **Light** | `#34B5A2` | `#8595A4` | `#1C3030` | `#FFFFFF` → `#EBF0F4` |
| **Dark** | `#34B5A2` | `#CBD6E2` | Transparent cutout | `#2B303B` → `#191D24` |
| **macOS Tinted / Clear** | `#FFFFFF` (96%) | `#FFFFFF` (72%) | Transparent cutout | OS-tinted / `#313744` → `#1E222B` |

## Directory Layout

- `src/` — Canonical vector SVG sources:
  - `keepassz-light.svg` — Non-squircle Light icon (Windows Light / Linux `hicolor` canonical icon).
  - `keepassz-dark.svg` — Non-squircle Dark icon (Windows Dark taskbar icon).
  - `keepassz-macos-light.svg`, `keepassz-macos-dark.svg`, `keepassz-macos-tinted.svg` — macOS squircle composite previews & 1024px render sources.
  - `macos-layers/` — Unmasked 1024×1024 background (`bg-*.svg`) and foreground (`fg-*.svg`) layers ready for Apple **Icon Composer** (`.icon`) and macOS Tahoe Liquid Glass / Dark / Tinted / Clear appearances.
- `windows/` — Multi-resolution `.ico` bundles (`16, 24, 32, 48, 64, 128, 256px`) embedded into `keepassz.exe`:
  - Resource ID `1`: `keepassz-light.ico` (default executable & light taskbar icon).
  - Resource ID `2`: `keepassz-dark.ico` (dark taskbar runtime icon via `WM_SETICON`).
- `linux/hicolor/` — Freedesktop `hicolor` theme assets (`scalable/apps/org.keepassz.KeePassZ.svg` + `16×16` through `512×512` PNGs).
- `macos/` — High-resolution `1024×1024` PNG renders for Light, Dark, and Tinted variants.

## Regenerating Derived Assets

On Windows (requires Chrome or Edge):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\generate-icons.ps1
```
