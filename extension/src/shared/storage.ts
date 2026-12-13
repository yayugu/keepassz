import {
  type AssociationKey,
  type CustomFieldMapping,
  DEFAULT_SETTINGS,
  type ExtensionSettings,
} from "./types";

const KEY_ASSOCIATIONS = "kpz_associations";
const KEY_SETTINGS = "kpz_settings";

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
  const raw = data[KEY_SETTINGS] as Partial<ExtensionSettings> | undefined;
  return {
    ...DEFAULT_SETTINGS,
    ...(raw ?? {}),
    ignoredHosts: Array.isArray(raw?.ignoredHosts) ? raw.ignoredHosts : [],
    ignoredPaths: Array.isArray(raw?.ignoredPaths) ? raw.ignoredPaths : [],
    ignoredFields: Array.isArray(raw?.ignoredFields) ? raw.ignoredFields : [],
    customFields:
      raw?.customFields && typeof raw.customFields === "object" ? raw.customFields : {},
  };
}

export async function saveSettings(patch: Partial<ExtensionSettings>): Promise<ExtensionSettings> {
  const current = await loadSettings();
  const next: ExtensionSettings = { ...current, ...patch };
  await chrome.storage.local.set({ [KEY_SETTINGS]: next });
  return next;
}

export function normalizeHost(urlOrHost: string): string {
  try {
    const u = urlOrHost.includes("://") ? new URL(urlOrHost) : new URL(`https://${urlOrHost}`);
    return u.hostname.toLowerCase();
  } catch {
    return urlOrHost.trim().toLowerCase();
  }
}

export function normalizePagePath(url: string): string {
  try {
    const u = new URL(url);
    return `${u.hostname.toLowerCase()}${u.pathname}`;
  } catch {
    return url.trim().toLowerCase();
  }
}

export function isUrlExcluded(settings: ExtensionSettings, url: string): {
  excluded: boolean;
  reason?: "host" | "path";
  rule?: string;
} {
  const host = normalizeHost(url);
  if (host && settings.ignoredHosts.includes(host)) {
    return { excluded: true, reason: "host", rule: host };
  }
  const pagePath = normalizePagePath(url);
  if (pagePath && settings.ignoredPaths.includes(pagePath)) {
    return { excluded: true, reason: "path", rule: pagePath };
  }
  return { excluded: false };
}

export function isFieldExcluded(
  settings: ExtensionSettings,
  url: string,
  selector: string,
): boolean {
  const host = normalizeHost(url);
  return settings.ignoredFields.some((r) => r.host === host && r.selector === selector);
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

export async function addIgnoredPath(url: string): Promise<ExtensionSettings> {
  const p = normalizePagePath(url);
  const s = await loadSettings();
  if (!p || s.ignoredPaths.includes(p)) return s;
  return saveSettings({ ignoredPaths: [...s.ignoredPaths, p].sort() });
}

export async function removeIgnoredPath(pagePath: string): Promise<ExtensionSettings> {
  const s = await loadSettings();
  return saveSettings({ ignoredPaths: s.ignoredPaths.filter((x) => x !== pagePath) });
}

export async function addIgnoredField(url: string, selector: string): Promise<ExtensionSettings> {
  const host = normalizeHost(url);
  const s = await loadSettings();
  if (!host || !selector) return s;
  if (s.ignoredFields.some((r) => r.host === host && r.selector === selector)) return s;
  return saveSettings({ ignoredFields: [...s.ignoredFields, { host, selector }] });
}

export async function removeIgnoredField(
  host: string,
  selector: string,
): Promise<ExtensionSettings> {
  const s = await loadSettings();
  return saveSettings({
    ignoredFields: s.ignoredFields.filter((r) => !(r.host === host && r.selector === selector)),
  });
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

export async function disableBrowserBuiltInPasswordManager(): Promise<boolean> {
  try {
    const granted = await chrome.permissions.request({ permissions: ["privacy"] });
    if (!granted) return false;
    const services = chrome.privacy?.services as
      | {
          passwordSavingEnabled?: { set: (d: { value: boolean }) => Promise<void> };
          autofillEnabled?: { set: (d: { value: boolean }) => Promise<void> };
        }
      | undefined;
    if (services?.passwordSavingEnabled) {
      await services.passwordSavingEnabled.set({ value: false });
    }
    if (services?.autofillEnabled) {
      await services.autofillEnabled.set({ value: false });
    }
    await saveSettings({ defaultPmPromptDismissed: true });
    return true;
  } catch {
    return false;
  }
}
