import {
  addIgnoredField,
  addIgnoredHost,
  addIgnoredPath,
  disableBrowserBuiltInPasswordManager,
  isUrlExcluded,
  loadSettings,
  normalizeHost,
  removeCustomFieldMapping,
  removeIgnoredField,
  removeIgnoredHost,
  removeIgnoredPath,
  saveCustomFieldMapping,
  saveSettings,
} from "../shared/storage";
import {
  DEFAULT_GENERATOR_OPTIONS,
  type CustomFieldMapping,
  type ExtensionSettings,
  type GeneratorOptions,
  type MultiStepMemory,
  type PendingCredentialSave,
  type PopupTransientState,
} from "../shared/types";
import { NativeClient } from "./native-client";

const client = new NativeClient();
const multiStepByTab = new Map<number, MultiStepMemory>();
const pendingSaveByTab = new Map<number, PendingCredentialSave>();
const sessionHiddenTabs = new Set<number>();

let popupTransient: PopupTransientState | null = null;
const POPUP_STATE_TTL_MS = 30_000;
const MULTISTEP_TTL_MS = 120_000;

async function broadcastToTabs(message: Record<string, unknown>): Promise<void> {
  try {
    const tabs = await chrome.tabs.query({});
    for (const tab of tabs) {
      if (tab.id !== undefined) {
        chrome.tabs.sendMessage(tab.id, message).catch(() => {});
      }
    }
  } catch {
    // ignore
  }
}

client.onEvent((ev) => {
  if (ev === "locked") {
    popupTransient = null;
    multiStepByTab.clear();
    pendingSaveByTab.clear();
  }
  void broadcastToTabs({ type: "kpz-vault-event", event: ev });
  void refreshActiveBadge();
});

async function refreshBadgeForTab(tabId: number, url?: string): Promise<void> {
  try {
    const settings = await loadSettings();
    if (url && isUrlExcluded(settings, url).excluded) {
      await chrome.action.setBadgeText({ tabId, text: "off" });
      await chrome.action.setBadgeBackgroundColor({ tabId, color: "#64748b" });
      return;
    }
    const cap = await client.getCapabilities();
    if (!cap.connected) {
      await chrome.action.setBadgeText({ tabId, text: "!" });
      await chrome.action.setBadgeBackgroundColor({ tabId, color: "#ef4444" });
      return;
    }
    if (!cap.vaultUnlocked) {
      await chrome.action.setBadgeText({ tabId, text: "" });
      return;
    }
    if (!cap.associated || !url || !/^https?:\/\//.test(url)) {
      await chrome.action.setBadgeText({ tabId, text: "" });
      return;
    }
    const res = await client.searchEntries({ url, filter: "suggested", limit: 20 });
    await chrome.action.setBadgeText({
      tabId,
      text: res.matchedCount > 0 ? String(res.matchedCount) : "",
    });
    await chrome.action.setBadgeBackgroundColor({ tabId, color: "#2563eb" });
  } catch {
    // ignore badge errors on closed tabs
  }
}

async function refreshActiveBadge(): Promise<void> {
  try {
    const tabs = await chrome.tabs.query({ active: true });
    for (const t of tabs) {
      if (t.id !== undefined) {
        await refreshBadgeForTab(t.id, t.url);
      }
    }
  } catch {
    // ignore
  }
}

// Context menus
function setupContextMenus(): void {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: "kpz-autofill",
      title: "Autofill with KeePassZ",
      contexts: ["editable", "page"],
    });
    chrome.contextMenus.create({
      id: "kpz-generate",
      title: "Generate & fill password",
      contexts: ["editable"],
    });
    chrome.contextMenus.create({
      id: "kpz-hide-site",
      title: "Hide KeePassZ on this site",
      contexts: ["editable", "page"],
    });
    chrome.contextMenus.create({
      id: "kpz-custom-fields",
      title: "Choose custom login fields...",
      contexts: ["editable", "page"],
    });
  });
}

chrome.runtime.onInstalled.addListener(() => {
  setupContextMenus();
});

chrome.runtime.onStartup.addListener(() => {
  setupContextMenus();
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (!tab?.id) return;
  if (info.menuItemId === "kpz-autofill") {
    chrome.tabs.sendMessage(tab.id, { type: "kpz-command-autofill" }).catch(() => {});
  } else if (info.menuItemId === "kpz-generate") {
    const pw = await client.generatePassword(DEFAULT_GENERATOR_OPTIONS);
    chrome.tabs.sendMessage(tab.id, { type: "kpz-fill-generated", password: pw }).catch(() => {});
  } else if (info.menuItemId === "kpz-hide-site" && tab.url) {
    const next = await addIgnoredHost(tab.url);
    chrome.tabs
      .sendMessage(tab.id, { type: "kpz-settings-updated", settings: next })
      .catch(() => {});
    await refreshBadgeForTab(tab.id, tab.url);
  } else if (info.menuItemId === "kpz-custom-fields") {
    chrome.tabs.sendMessage(tab.id, { type: "kpz-start-custom-picker" }).catch(() => {});
  }
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command === "lock_vault") {
    await client.lockDatabase().catch(() => {});
    return;
  }
  if (command === "autofill") {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab?.id) {
      chrome.tabs.sendMessage(tab.id, { type: "kpz-command-autofill" }).catch(() => {});
    }
  }
});

chrome.tabs.onRemoved.addListener((tabId) => {
  multiStepByTab.delete(tabId);
  pendingSaveByTab.delete(tabId);
  sessionHiddenTabs.delete(tabId);
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.status === "complete" && tab.url) {
    void refreshBadgeForTab(tabId, tab.url);
    // If a save prompt was queued just before navigation, deliver it to the newly loaded page.
    const pending = pendingSaveByTab.get(tabId);
    if (pending && Date.now() - pending.createdAt < 15_000) {
      if (normalizeHost(tab.url) === normalizeHost(pending.url)) {
        setTimeout(() => {
          chrome.tabs.sendMessage(tabId, { type: "kpz-show-save-toast", pending }).catch(() => {});
        }, 350);
      }
    }
  }
});

chrome.tabs.onActivated.addListener(async ({ tabId }) => {
  try {
    const tab = await chrome.tabs.get(tabId);
    await refreshBadgeForTab(tabId, tab.url);
  } catch {
    // ignore
  }
});

// Message router
async function handleMessage(
  msg: Record<string, unknown>,
  sender: chrome.runtime.MessageSender,
): Promise<unknown> {
  const type = typeof msg.type === "string" ? msg.type : "";
  const tabId = (typeof msg.tabId === "number" ? msg.tabId : sender.tab?.id) ?? -1;

  switch (type) {
    case "get-status": {
      const [capabilities, settings] = await Promise.all([
        client.getCapabilities(),
        loadSettings(),
      ]);
      const url = typeof msg.url === "string" ? msg.url : sender.tab?.url ?? "";
      const exclusion = url ? isUrlExcluded(settings, url) : { excluded: false };
      return {
        capabilities,
        settings,
        exclusion,
        sessionHidden: tabId >= 0 ? sessionHiddenTabs.has(tabId) : false,
      };
    }

    case "associate": {
      const assoc = await client.associate();
      await refreshActiveBadge();
      return { ok: true, association: assoc };
    }

    case "launch-and-connect": {
      await client.launchAndConnect();
      const capabilities = await client.getCapabilities();
      await refreshActiveBadge();
      if (capabilities.connected) {
        void broadcastToTabs({
          type: "kpz-vault-event",
          event: capabilities.vaultUnlocked ? "unlocked" : "connected",
        });
      }
      return { ok: capabilities.connected, capabilities };
    }

    case "request-unlock": {
      const unlocked = await client.requestUnlock();
      await refreshActiveBadge();
      if (unlocked) {
        void broadcastToTabs({ type: "kpz-vault-event", event: "unlocked" });
      }
      return { unlocked };
    }

    case "lock-database": {
      await client.lockDatabase();
      return { ok: true };
    }

    case "search-entries": {
      const res = await client.searchEntries({
        query: typeof msg.query === "string" ? msg.query : "",
        filter: typeof msg.filter === "string" ? msg.filter : "suggested",
        url: typeof msg.url === "string" ? msg.url : "",
        limit: typeof msg.limit === "number" ? msg.limit : 100,
        offset: typeof msg.offset === "number" ? msg.offset : 0,
      });
      const iconIds = Array.from(
        new Set(res.entries.map((e) => e.iconId).filter((x): x is string => Boolean(x))),
      );
      const customIds = Array.from(
        new Set(res.entries.map((e) => e.customIconUuid).filter((x): x is string => Boolean(x))),
      );
      let icons = { builtin: {}, custom: {} };
      if (iconIds.length > 0 || customIds.length > 0) {
        icons = await client.getIcons(iconIds, customIds).catch(() => ({ builtin: {}, custom: {} }));
      }
      return { ...res, icons };
    }

    case "get-entry": {
      const uuid = String(msg.uuid ?? "");
      const includeSecret = Boolean(msg.includeSecret);
      const entry = await client.getEntry(uuid, includeSecret);
      const iconIds = entry.iconId ? [entry.iconId] : [];
      const customIds = entry.customIconUuid ? [entry.customIconUuid] : [];
      const icons =
        iconIds.length > 0 || customIds.length > 0
          ? await client.getIcons(iconIds, customIds).catch(() => ({ builtin: {}, custom: {} }))
          : { builtin: {}, custom: {} };
      return { entry, icons };
    }

    case "get-inline-candidates": {
      const url = typeof msg.url === "string" ? msg.url : sender.url ?? "";
      const settings = await loadSettings();
      const exclusion = isUrlExcluded(settings, url);
      if (exclusion.excluded || (tabId >= 0 && sessionHiddenTabs.has(tabId))) {
        return { excluded: true, exclusion, entries: [], icons: { builtin: {}, custom: {} } };
      }
      const cap = await client.getCapabilities();
      if (!cap.connected || !cap.vaultUnlocked || !cap.associated) {
        return {
          excluded: false,
          capabilities: cap,
          entries: [],
          icons: { builtin: {}, custom: {} },
        };
      }
      const res = await client.searchEntries({ url, filter: "suggested", limit: 12 });
      let matched = res.entries.filter((e) => e.matchedForUrl);

      // Promote multi-step selected entry to the top if on the same host within TTL.
      const mem = tabId >= 0 ? multiStepByTab.get(tabId) : undefined;
      if (
        mem &&
        Date.now() - mem.timestamp < MULTISTEP_TTL_MS &&
        mem.host === normalizeHost(url)
      ) {
        const idx = matched.findIndex((e) => e.uuid === mem.entryUuid);
        if (idx > 0) {
          const [picked] = matched.splice(idx, 1);
          matched.unshift(picked);
        }
      }

      const iconIds = Array.from(
        new Set(matched.map((e) => e.iconId).filter((x): x is string => Boolean(x))),
      );
      const customIds = Array.from(
        new Set(matched.map((e) => e.customIconUuid).filter((x): x is string => Boolean(x))),
      );
      const icons =
        iconIds.length > 0 || customIds.length > 0
          ? await client.getIcons(iconIds, customIds).catch(() => ({ builtin: {}, custom: {} }))
          : { builtin: {}, custom: {} };

      return {
        excluded: false,
        capabilities: cap,
        entries: matched,
        icons,
      };
    }

    case "fill-entry-on-tab": {
      const targetTabId = typeof msg.tabId === "number" ? msg.tabId : tabId;
      const uuid = String(msg.uuid ?? "");
      const entry = await client.getEntry(uuid, true);
      if (targetTabId >= 0) {
        const host = normalizeHost(typeof msg.url === "string" ? msg.url : entry.url);
        multiStepByTab.set(targetTabId, {
          host,
          entryUuid: entry.uuid,
          username: entry.username,
          timestamp: Date.now(),
        });
        await chrome.tabs.sendMessage(targetTabId, {
          type: "kpz-perform-fill",
          entry: {
            uuid: entry.uuid,
            username: entry.username,
            password: entry.password ?? "",
            totp: entry.totp?.code ?? "",
          },
        });
      }
      return { ok: true };
    }

    case "record-multistep": {
      if (tabId >= 0 && typeof msg.entryUuid === "string" && typeof msg.url === "string") {
        multiStepByTab.set(tabId, {
          host: normalizeHost(msg.url),
          entryUuid: msg.entryUuid,
          username: typeof msg.username === "string" ? msg.username : "",
          timestamp: Date.now(),
        });
      }
      return { ok: true };
    }

    case "get-totp": {
      const uuid = String(msg.uuid ?? "");
      const code = await client.getTotp(uuid);
      return { code };
    }

    case "save-entry": {
      const res = await client.saveEntry({
        uuid: typeof msg.uuid === "string" && msg.uuid ? msg.uuid : undefined,
        title: String(msg.title ?? ""),
        username: String(msg.username ?? ""),
        password: String(msg.password ?? ""),
        url: String(msg.url ?? ""),
        additionalUrls: Array.isArray(msg.additionalUrls) ? (msg.additionalUrls as string[]) : [],
        notes: typeof msg.notes === "string" ? msg.notes : "",
        groupUuid: typeof msg.groupUuid === "string" && msg.groupUuid ? msg.groupUuid : undefined,
        favorite: typeof msg.favorite === "boolean" ? msg.favorite : undefined,
      });
      if (tabId >= 0) pendingSaveByTab.delete(tabId);
      await refreshActiveBadge();
      return res;
    }

    case "open-entry": {
      await client.openEntry(String(msg.uuid ?? ""));
      return { ok: true };
    }

    case "generate-password": {
      const opts = (msg.options as GeneratorOptions | undefined) ?? DEFAULT_GENERATOR_OPTIONS;
      const password = await client.generatePassword(opts);
      return { password };
    }

    case "queue-credential-save": {
      const settings = await loadSettings();
      if (!settings.enableSavePrompt) return { show: false };
      const url = String(msg.url ?? sender.url ?? "");
      if (isUrlExcluded(settings, url).excluded) return { show: false };
      const mem = tabId >= 0 ? multiStepByTab.get(tabId) : undefined;
      const memValid =
        mem && Date.now() - mem.timestamp < MULTISTEP_TTL_MS && mem.host === normalizeHost(url);
      const rawUsername = String(msg.username ?? "").trim();
      const username = rawUsername || (memValid ? mem.username.trim() : "");
      const password = String(msg.password ?? "");
      if (!password) return { show: false };

      const cap = await client.getCapabilities();
      if (!cap.connected || !cap.vaultUnlocked || !cap.associated) {
        return { show: false };
      }

      // Check existing entries on this URL to distinguish New vs Update vs Unchanged.
      const existing = await client.getLogins(url).catch(() => []);
      const exactMatch =
        existing.find(
          (e) =>
            (username && e.login.toLowerCase() === username.toLowerCase()) ||
            (!username && existing.length === 1),
        ) ?? (memValid ? existing.find((e) => e.uuid === mem.entryUuid) : undefined);
      if (exactMatch && exactMatch.password === password) {
        return { show: false };
      }

      const pending: PendingCredentialSave = {
        tabId,
        origin: new URL(url).origin,
        url,
        title: String(msg.title ?? new URL(url).hostname),
        username: username || exactMatch?.login || "",
        password,
        existingUuid: exactMatch?.uuid,
        existingTitle: exactMatch?.name,
        existingEntries: existing.map((e) => ({
          uuid: e.uuid,
          title: e.name,
          username: e.login,
        })),
        createdAt: Date.now(),
      };
      if (tabId >= 0) pendingSaveByTab.set(tabId, pending);
      return { show: true, pending };
    }

    case "dismiss-pending-save": {
      if (tabId >= 0) pendingSaveByTab.delete(tabId);
      return { ok: true };
    }

    // Site exclusion (1-click Hide on this site / page / field / session)
    case "exclude-host": {
      const url = String(msg.url ?? sender.tab?.url ?? "");
      const settings = await addIgnoredHost(url);
      if (tabId >= 0) {
        chrome.tabs.sendMessage(tabId, { type: "kpz-settings-updated", settings }).catch(() => {});
        await refreshBadgeForTab(tabId, url);
      }
      return { ok: true, host: normalizeHost(url), settings };
    }

    case "exclude-path": {
      const url = String(msg.url ?? sender.tab?.url ?? "");
      const settings = await addIgnoredPath(url);
      if (tabId >= 0) {
        chrome.tabs.sendMessage(tabId, { type: "kpz-settings-updated", settings }).catch(() => {});
        await refreshBadgeForTab(tabId, url);
      }
      return { ok: true, settings };
    }

    case "exclude-field": {
      const url = String(msg.url ?? sender.tab?.url ?? "");
      const selector = String(msg.selector ?? "");
      const settings = await addIgnoredField(url, selector);
      if (tabId >= 0) {
        chrome.tabs.sendMessage(tabId, { type: "kpz-settings-updated", settings }).catch(() => {});
      }
      return { ok: true, settings };
    }

    case "hide-session": {
      if (tabId >= 0) {
        sessionHiddenTabs.add(tabId);
        chrome.tabs.sendMessage(tabId, { type: "kpz-session-hidden" }).catch(() => {});
      }
      return { ok: true };
    }

    case "restore-exclusion": {
      let settings: ExtensionSettings;
      if (msg.reason === "path" && typeof msg.rule === "string") {
        settings = await removeIgnoredPath(msg.rule);
      } else if (msg.reason === "field" && typeof msg.host === "string" && typeof msg.selector === "string") {
        settings = await removeIgnoredField(msg.host, msg.selector);
      } else {
        settings = await removeIgnoredHost(String(msg.rule ?? msg.url ?? ""));
      }
      if (tabId >= 0) {
        sessionHiddenTabs.delete(tabId);
        chrome.tabs.sendMessage(tabId, { type: "kpz-settings-updated", settings }).catch(() => {});
        await refreshBadgeForTab(tabId, typeof msg.url === "string" ? msg.url : sender.tab?.url);
      }
      return { ok: true, settings };
    }

    case "save-custom-fields": {
      const mapping = msg.mapping as CustomFieldMapping;
      const settings = await saveCustomFieldMapping(mapping);
      if (tabId >= 0) {
        chrome.tabs.sendMessage(tabId, { type: "kpz-settings-updated", settings }).catch(() => {});
      }
      return { ok: true, settings };
    }

    case "remove-custom-fields": {
      const settings = await removeCustomFieldMapping(String(msg.host ?? ""));
      void broadcastToTabs({ type: "kpz-settings-updated", settings });
      return { ok: true, settings };
    }

    case "get-settings": {
      return { settings: await loadSettings() };
    }

    case "update-settings": {
      const patch = (msg.patch ?? {}) as Partial<ExtensionSettings>;
      const settings = await saveSettings(patch);
      void broadcastToTabs({ type: "kpz-settings-updated", settings });
      await refreshActiveBadge();
      return { settings };
    }

    case "disable-browser-pm": {
      const ok = await disableBrowserBuiltInPasswordManager();
      return { ok, settings: await loadSettings() };
    }

    case "get-popup-state": {
      if (popupTransient && Date.now() - popupTransient.updatedAt < POPUP_STATE_TTL_MS) {
        return { state: popupTransient };
      }
      return { state: null };
    }

    case "set-popup-state": {
      popupTransient = {
        ...(msg.state as PopupTransientState),
        updatedAt: Date.now(),
      };
      return { ok: true };
    }

    case "open-options": {
      await chrome.runtime.openOptionsPage();
      return { ok: true };
    }

    case "open-popout": {
      const url = chrome.runtime.getURL(
        `popup.html?popout=1&sourceTabId=${encodeURIComponent(String(msg.sourceTabId ?? ""))}`,
      );
      await chrome.windows.create({
        url,
        type: "popup",
        width: 616,
        height: 492,
      });
      return { ok: true };
    }

    case "passkey-register": {
      const settings = await loadSettings();
      if (!settings.enablePasskeys) return { fallback: true };
      const response = await client.passkeyRegister({
        publicKey: msg.publicKey,
        origin: String(msg.origin ?? ""),
        relatedOrigins: Array.isArray(msg.relatedOrigins) ? (msg.relatedOrigins as string[]) : [],
        groupName: typeof msg.groupName === "string" ? msg.groupName : "",
        targetEntryUuid: typeof msg.targetEntryUuid === "string" ? msg.targetEntryUuid : undefined,
      });
      return { response };
    }

    case "passkey-get": {
      const settings = await loadSettings();
      if (!settings.enablePasskeys) return { fallback: true };
      const response = await client.passkeyGet({
        publicKey: msg.publicKey,
        origin: String(msg.origin ?? ""),
        relatedOrigins: Array.isArray(msg.relatedOrigins) ? (msg.relatedOrigins as string[]) : [],
      });
      return { response };
    }

    case "passkey-candidates": {
      const url = String(msg.origin ?? sender.url ?? "");
      const cap = await client.getCapabilities();
      if (!cap.connected || !cap.vaultUnlocked || !cap.associated) {
        return { capabilities: cap, entries: [] };
      }
      const res = await client.searchEntries({ url, filter: "suggested", limit: 15 });
      return {
        capabilities: cap,
        entries: res.entries.filter((e) => e.matchedForUrl),
      };
    }

    default:
      return { error: `Unknown message type: ${type}` };
  }
}

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!msg || typeof msg !== "object") return false;
  handleMessage(msg as Record<string, unknown>, sender)
    .then((res) => sendResponse(res))
    .catch((err) => {
      sendResponse({
        error: err instanceof Error ? err.message : String(err),
        errorCode: (err as { errorCode?: string })?.errorCode,
      });
    });
  return true;
});
