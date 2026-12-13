# KeePassZ Browser Extension

Browser extension for [KeePassZ](../README.md) targeting Chromium-based browsers and Firefox.

## Development

```bash
cd extension
npm install
npm run typecheck
npm run build        # outputs dist/chrome (~227 KB) and dist/firefox (~227 KB)
npm test             # runs Vitest unit tests (detector + crypto)
```

### Loading Unpacked

1. Start KeePassZ desktop (Browser Integration is enabled by default and installs the `org.keepassz.keepassz_browser` native-messaging manifest automatically).
2. **Chrome / Chromium / Brave / Edge**: Open `chrome://extensions`, enable **Developer mode**, and click **Load unpacked** → select `extension/dist/chrome`.
3. **Firefox**: Open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…** → select `extension/dist/firefox/manifest.json`.
