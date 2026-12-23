# KeePassZ Browser Extension

Browser extension for KeePassZ targeting Chromium-based browsers and Firefox.

## Install

- **Chrome / Edge / Brave / Vivaldi / Chromium**: [Chrome Web Store](https://chromewebstore.google.com/detail/keepassz-password-manager/lmadjbefhiocnmhpcjaboejkcdjcfmmh)
- **Firefox / LibreWolf**: [Firefox Add-ons](https://addons.mozilla.org/firefox/addon/keepassz-password-manager/)

## Development

```bash
cd extension
npm install
npm run typecheck
npm run build        # outputs dist/chrome and dist/firefox
npm test             # runs Vitest unit tests
```

### Loading Unpacked

1. Start KeePassZ desktop (Browser Integration is enabled by default and installs the `org.keepassz.keepassz_browser` native-messaging manifest automatically).
2. **Chrome / Chromium / Brave / Edge**: Open `chrome://extensions`, enable **Developer mode**, and click **Load unpacked** → select `extension/dist/chrome`.
3. **Firefox**: Open `about:debugging#/runtime/this-firefox`, click **Load Temporary Add-on…** → select `extension/dist/firefox/manifest.json`.
