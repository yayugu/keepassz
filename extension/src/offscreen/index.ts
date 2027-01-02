// Chrome only: reports the browser's light/dark mode once for the toolbar icon, then the
// background closes this document (see `probeBrowserColorScheme`).
import { browserColorScheme, sendBackgroundMessage } from "../shared/browser-api";

void sendBackgroundMessage({ type: "color-scheme", scheme: browserColorScheme() }).catch(() => {});
