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
- Field icons, suggestions, the field picker and save prompts follow the website’s zoom. Placement uses measured sizes in page CSS pixels. The settings tab uses ordinary browser zoom. Neither inherits desktop zoom.

### Loading Unpacked

1. Start KeePassZ desktop (Browser Integration is enabled by default and installs the `org.keepassz.keepassz_browser` native-messaging manifest automatically).
2. **Chrome / Chromium / Brave / Edge**: Open `chrome://extensions`, enable **Developer mode**, and click **Load unpacked** → select `extension/dist/chrome`.
3. **Firefox**: Open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…** → select `extension/dist/firefox/manifest.json`.
