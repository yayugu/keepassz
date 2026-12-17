/**
 * Colors applied directly to host-page DOM elements (outside the extension's stylesheet)
 * and browser toolbar badge hexes required by the WebExtension `action` API.
 *
 * Extension document & shadow-root UI colors live in `src/ui/controls.css`.
 */

export const PAGE_COLORS = {
  // Custom field picker outlines on host page elements
  pickerHoverOutline: "oklch(0.700 0.113 180.8)",
  pickerPickedOutline: "oklch(0.631 0.106 181.0)",

  // Fallback surface & hairline for the inline autofill button on gradient/image inputs
  inlineFallbackBgLight: "oklch(1.000 0.000 0.0)",
  inlineFallbackBgDark: "oklch(0.273 0.012 271.0)",
  inlineFallbackRingLight: "oklch(0.208 0.040 265.8 / 12%)",
  inlineFallbackRingDark: "oklch(1.000 0.000 0.0 / 14%)",

  // Drop shadow on floating inline menu / toast iframes
  overlayShadow:
    "0 10px 28px oklch(0.208 0.040 265.8 / 20%), 0 2px 6px oklch(0.208 0.040 265.8 / 10%)",

  // Fallback dark background for icon tiles without metadata
  tileDarkFallback: "oklch(0.305 0.015 269.0)",
  tileLightFallback: "oklch(1.000 0.000 0.0)",
} as const;

/**
 * Hex colors for `chrome.action.setBadgeBackgroundColor` (API requires `#rrggbb` or RGBA tuple,
 * not CSS `oklch()`).
 */
export const TOOLBAR_BADGE_HEX = {
  offline: "#ef4444", // oklch(0.637 0.208 25.3)
  attention: "#f59e0b", // oklch(0.769 0.165 70.1)
  muted: "#64748b", // oklch(0.554 0.041 257.4)
} as const;
