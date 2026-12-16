# KeePassZ Browser Extension

Browser extension for [KeePassZ](../README.md) targeting Chromium-based browsers and Firefox.

## Development

```bash
cd extension
npm install
npm run typecheck
npm run build        # outputs dist/chrome and dist/firefox
npm test             # runs Vitest unit tests
```

### Appearance and sizing

The build packages the desktop app’s Inter and Cascadia Mono fonts and their licenses from `crates/keepassz/assets/fonts`. `src/ui/controls.css` is shared with the field picker; `src/ui/theme.css` styles extension documents.

- **Settings → Appearance → Popup zoom** controls the toolbar popup only. Its 640 × 480 layout scales to 90%, 100% (default), 110% or 125%, staying within 800 × 600. The list and details scroll independently.
- Inline `style` lengths need units (`` `${size}px` ``): Preact 11 no longer appends `px` to numbers, and the browser drops unitless lengths.
- Field icons take the colour of the field they sit in (read once on focus), not the extension theme. If a gradient or image shows through the field, they become a neutral chip that matches the field's text colour.
- The toolbar icon has light- and dark-toolbar variants. `public/icons/toolbar-{active,muted}.svg` are the sources; run `node scripts/toolbar-icons.mjs` (needs `rsvg-convert`) after editing them to regenerate the Chrome PNGs.
  - **Firefox** loads the SVGs directly. Their `prefers-color-scheme` follows the toolbar theme (built-in, system, or a custom theme's toolbar colour), so no script is involved. The `theme_icons` key would not work here: `action.setIcon` replaces it, and the icon changes with state.
  - **Chrome** has no toolbar-colour API, accepts no SVG action icons, and keeps `icon_variants` behind a flag. Top-level pages therefore report Chrome's Light / Dark / Device mode instead: the content script, the popup, the settings page, plus a one-off offscreen document at install and browser start. The background stores the result and swaps the PNGs. A theme colour that makes the toolbar dark while the mode stays Light (a Web Store theme, or a `BrowserThemeColor` policy) can't be detected, so the icon uses the light variant there. DevTools `prefers-color-scheme` emulation is also reported.
- Field icons, suggestions, the field picker and save prompts follow the website’s zoom. Placement uses measured sizes in page CSS pixels. The settings tab uses ordinary browser zoom. Neither inherits desktop zoom.

### Loading Unpacked

1. Start KeePassZ desktop (Browser Integration is enabled by default and installs the `org.keepassz.keepassz_browser` native-messaging manifest automatically).
2. **Chrome / Chromium / Brave / Edge**: Open `chrome://extensions`, enable **Developer mode**, and click **Load unpacked** → select `extension/dist/chrome`.
3. **Firefox**: Open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…** → select `extension/dist/firefox/manifest.json`.
