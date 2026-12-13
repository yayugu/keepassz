import type { Capabilities } from "../shared/types";

export interface ToolbarActionState {
  icon: "active" | "muted";
  badgeText: string;
  badgeColor: string;
  title: string;
}

export const TOOLBAR_ICON_PATHS = {
  active: { 16: "icons/icon-16.png", 32: "icons/icon-32.png" },
  muted: { 16: "icons/icon-muted-16.png", 32: "icons/icon-muted-32.png" },
} as const;

export function resolveToolbarActionState(
  cap: Pick<Capabilities, "connected" | "vaultUnlocked" | "associated">,
  excluded: boolean,
): ToolbarActionState {
  if (!cap.connected) {
    return {
      icon: "muted",
      badgeText: "!",
      badgeColor: "#ef4444",
      title: "KeePassZ — Offline",
    };
  }
  if (!cap.vaultUnlocked) {
    return {
      icon: "muted",
      badgeText: "",
      badgeColor: "#64748b",
      title: "KeePassZ — Locked",
    };
  }
  if (!cap.associated) {
    return {
      icon: "muted",
      badgeText: "!",
      badgeColor: "#f59e0b",
      title: "KeePassZ — Connect to KeePassZ",
    };
  }
  if (excluded) {
    return {
      icon: "muted",
      badgeText: "off",
      badgeColor: "#64748b",
      title: "KeePassZ — Hidden on this site",
    };
  }
  return {
    icon: "active",
    badgeText: "",
    badgeColor: "#64748b",
    title: "KeePassZ",
  };
}
