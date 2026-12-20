import { isLanguageSetting } from "./i18n";
import {
  type AssociationKey,
  type CustomFieldMapping,
  DEFAULT_SETTINGS,
  POPUP_ZOOM_STEPS,
  type ExtensionSettings,
} from "./types";

const KEY_ASSOCIATIONS = "kpz_associations";
const KEY_SETTINGS = "kpz_settings";
const KEY_POPUP_LAYOUT = "kpz_popup_layout";

export async function loadAssociations(): Promise<AssociationKey[]> {
  const data = await chrome.storage.local.get(KEY_ASSOCIATIONS);
  const list = data[KEY_ASSOCIATIONS];
  return Array.isArray(list) ? (list as AssociationKey[]) : [];
}

export async function saveAssociations(list: AssociationKey[]): Promise<void> {
  await chrome.storage.local.set({ [KEY_ASSOCIATIONS]: list });
}

export async function upsertAssociation(entry: AssociationKey): Promise<AssociationKey[]> {
  const list = await loadAssociations();
  const next = list.filter((x) => x.id !== entry.id);
  next.unshift(entry);
  await saveAssociations(next);
  return next;
}

export async function removeAssociation(id: string): Promise<AssociationKey[]> {
  const list = await loadAssociations();
  const next = list.filter((x) => x.id !== id);
  await saveAssociations(next);
  return next;
}

export async function loadSettings(): Promise<ExtensionSettings> {
  const data = await chrome.storage.local.get(KEY_SETTINGS);
  const stored = data[KEY_SETTINGS] as (Partial<ExtensionSettings> & { inlineIconMode?: string }) | undefined;
  const { inlineIconMode, ...raw } = stored ?? {};
  return {
    ...DEFAULT_SETTINGS,
    ...raw,
    // Was a "focus" | "always" | "off" select; "always" never differed from "focus".
    showInlineIcon: typeof raw.showInlineIcon === "boolean" ? raw.showInlineIcon : inlineIconMode !== "off",
    language: isLanguageSetting(raw.language) ? raw.language : DEFAULT_SETTINGS.language,
    popupZoom: POPUP_ZOOM_STEPS.find((zoom) => zoom === raw.popupZoom) ?? DEFAULT_SETTINGS.popupZoom,
    ignoredHosts: Array.isArray(raw.ignoredHosts) ? raw.ignoredHosts : [],
    customFields:
      raw.customFields && typeof raw.customFields === "object" ? raw.customFields : {},
  };
}

export async function saveSettings(patch: Partial<ExtensionSettings>): Promise<ExtensionSettings> {
  const current = await loadSettings();
  const next: ExtensionSettings = { ...current, ...patch };
  await chrome.storage.local.set({ [KEY_SETTINGS]: next });
  return next;
}

/** Item-list width the popup's divider was dragged to, in unzoomed popup pixels; null for the default split. */
export async function loadPopupListWidth(): Promise<number | null> {
  const data = await chrome.storage.local.get(KEY_POPUP_LAYOUT);
  const width = (data[KEY_POPUP_LAYOUT] as { listWidth?: unknown } | undefined)?.listWidth;
  return typeof width === "number" && Number.isFinite(width) && width > 0 ? width : null;
}

export async function savePopupListWidth(listWidth: number): Promise<void> {
  await chrome.storage.local.set({ [KEY_POPUP_LAYOUT]: { listWidth } });
}

export function normalizeHost(urlOrHost: string): string {
  try {
    const u = urlOrHost.includes("://") ? new URL(urlOrHost) : new URL(`https://${urlOrHost}`);
    return u.hostname.toLowerCase();
  } catch {
    return urlOrHost.trim().toLowerCase();
  }
}

export function isUrlExcluded(settings: ExtensionSettings, url: string): {
  excluded: boolean;
  rule?: string;
} {
  const host = normalizeHost(url);
  if (host && settings.ignoredHosts.includes(host)) {
    return { excluded: true, rule: host };
  }
  return { excluded: false };
}

export async function addIgnoredHost(urlOrHost: string): Promise<ExtensionSettings> {
  const host = normalizeHost(urlOrHost);
  const s = await loadSettings();
  if (!host || s.ignoredHosts.includes(host)) return s;
  return saveSettings({ ignoredHosts: [...s.ignoredHosts, host].sort() });
}

export async function removeIgnoredHost(host: string): Promise<ExtensionSettings> {
  const h = normalizeHost(host);
  const s = await loadSettings();
  return saveSettings({ ignoredHosts: s.ignoredHosts.filter((x) => x !== h) });
}

export async function saveCustomFieldMapping(
  mapping: CustomFieldMapping,
): Promise<ExtensionSettings> {
  const host = normalizeHost(mapping.host);
  const s = await loadSettings();
  const next = { ...s.customFields, [host]: { ...mapping, host } };
  return saveSettings({ customFields: next });
}

export async function removeCustomFieldMapping(host: string): Promise<ExtensionSettings> {
  const h = normalizeHost(host);
  const s = await loadSettings();
  const next = { ...s.customFields };
  delete next[h];
  return saveSettings({ customFields: next });
}
