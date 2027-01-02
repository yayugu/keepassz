import { activeLocale, tFor, type Locale } from "../shared/i18n";
import type { Capabilities, ColorScheme } from "../shared/types";

export interface ToolbarActionState {
  icon: "active" | "muted" | "connect" | "off";
  title: string;
}

// Firefox SVGs follow the toolbar theme via prefers-color-scheme (setIcon replaces manifest theme_icons).
// Chrome rejects SVG action icons and exposes no toolbar colors, so it uses light/dark PNGs.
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

// Offscreen matchMedia sees OS mode, not Chrome's theme override; only apply it if Chrome followed the OS.
export function schemeAfterDeviceProbe(
  known: ColorScheme | undefined,
  previousDevice: ColorScheme | undefined,
  device: ColorScheme,
): ColorScheme {
  if (!known) return device;
  const wasFollowingDevice = previousDevice !== undefined && known === previousDevice;
  const deviceChanged = previousDevice !== device;
  return wasFollowingDevice && deviceChanged ? device : known;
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
