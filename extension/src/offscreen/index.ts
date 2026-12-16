// Chrome only: reports the browser's light/dark mode once for the toolbar icon, then the
// background closes this document (see `probeBrowserColorScheme`).
import { browserColorScheme, sendBg } from "../shared/browser-api";

void sendBg({ type: "color-scheme", scheme: browserColorScheme() }).catch(() => {});
