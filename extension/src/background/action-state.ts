import { TOOLBAR_BADGE_HEX } from "../shared/palette";
import type { Capabilities, ColorScheme } from "../shared/types";

export interface ToolbarActionState {
  icon: "active" | "muted";
  badgeText: string;
  badgeColor: string;
  title: string;
}

/**
 * Toolbar icon files for `action.setIcon`.
 *
 * Firefox gets one SVG per state: its `prefers-color-scheme` follows the toolbar theme (built-in,
 * system, or a custom theme's toolbar colour), so the browser picks the variant itself.
 * `action.setIcon` replaces `theme_icons`, so that manifest key would not survive state changes.
 *
 * Chrome takes no SVG action icons and shows no toolbar colours to extensions (`icon_variants`
 * is still behind a flag), so it gets PNGs for the light/dark mode that pages report
 * (`browserColorScheme`).
 */
export function toolbarIconPaths(
  icon: ToolbarActionState["icon"],
  scheme: ColorScheme,
  target: typeof __KPZ_TARGET__ = __KPZ_TARGET__,
): Record<16 | 32, string> {
  if (target === "firefox") {
    const svg = `icons/toolbar-${icon}.svg`;
    return { 16: svg, 32: svg };
  }
  return {
    16: `icons/toolbar-${icon}-${scheme}-16.png`,
    32: `icons/toolbar-${icon}-${scheme}-32.png`,
  };
}

export function resolveToolbarActionState(
  cap: Pick<Capabilities, "connected" | "vaultUnlocked" | "associated">,
  excluded: boolean,
): ToolbarActionState {
  if (!cap.connected) {
    return {
      icon: "muted",
      badgeText: "!",
      badgeColor: TOOLBAR_BADGE_HEX.offline,
      title: "KeePassZ — Offline",
    };
  }
  if (!cap.vaultUnlocked) {
    return {
      icon: "muted",
      badgeText: "",
      badgeColor: TOOLBAR_BADGE_HEX.muted,
      title: "KeePassZ — Locked",
    };
  }
  if (!cap.associated) {
    return {
      icon: "muted",
      badgeText: "!",
      badgeColor: TOOLBAR_BADGE_HEX.attention,
      title: "KeePassZ — Connect to KeePassZ",
    };
  }
  if (excluded) {
    return {
      icon: "muted",
      badgeText: "off",
      badgeColor: TOOLBAR_BADGE_HEX.muted,
      title: "KeePassZ — Hidden on this site",
    };
  }
  return {
    icon: "active",
    badgeText: "",
    badgeColor: TOOLBAR_BADGE_HEX.muted,
    title: "KeePassZ",
  };
}
