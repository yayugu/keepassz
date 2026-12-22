import { activeLocale, tFor, type Locale } from "../shared/i18n";
import type { Capabilities, ColorScheme } from "../shared/types";

/**
 * The state lives in the icon itself (no `action` badge): `active` = ready (teal),
 * `muted` = unavailable, i.e. offline or locked (grey), `connect` = needs pairing (amber, "!"),
 * `off` = disabled on this site (grey, "−"). The title tells offline and locked apart.
 */
export interface ToolbarActionState {
  icon: "active" | "muted" | "connect" | "off";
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

/**
 * Chrome's mode after its offscreen document measured `device`. That document sees the device's
 * mode, not a Light / Dark picked in Chrome, so it only counts when no page has reported yet, or
 * when the device changed and Chrome followed it before.
 */
export function schemeAfterDeviceProbe(
  known: ColorScheme | undefined,
  previousDevice: ColorScheme | undefined,
  device: ColorScheme,
): ColorScheme {
  if (!known) return device;
  return previousDevice && previousDevice !== device && known === previousDevice ? device : known;
}

export function resolveToolbarActionState(
  cap: Pick<Capabilities, "connected" | "vaultUnlocked" | "associated">,
  disabledOnSite: boolean,
  locale: Locale = activeLocale(),
): ToolbarActionState {
  if (!cap.connected) {
    return {
      icon: "muted",
      title: tFor(locale, "ext.toolbar.offline"),
    };
  }
  if (!cap.vaultUnlocked) {
    return {
      icon: "muted",
      title: tFor(locale, "ext.toolbar.locked"),
    };
  }
  if (!cap.associated) {
    return {
      icon: "connect",
      title: tFor(locale, "ext.toolbar.unpaired"),
    };
  }
  if (disabledOnSite) {
    return {
      icon: "off",
      title: tFor(locale, "ext.toolbar.disabled_on_site"),
    };
  }
  return {
    icon: "active",
    title: "KeePassZ",
  };
}
