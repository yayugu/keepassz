import {
  applyDefaultPmSetting,
  getDefaultPmStatus,
  resumePendingDefaultPm,
} from "../shared/default-pm";
import { applyLocale, tFor } from "../shared/i18n";
import { normalizeLoginUrl, suggestSiteTitle } from "../shared/site-title";
import {
  disableSite,
  enableSite,
  isSiteDisabled,
  loadSettings,
  normalizeHost,
  removeCustomFieldMapping,
  saveCustomFieldMapping,
  saveSettings,
} from "../shared/storage";
import {
  type Capabilities,
  type ColorScheme,
  type CustomFieldMapping,
  type EntryDetail,
  type ExtensionSettings,
  type IdentitySuggestion,
  type MultiStepMemory,
  type PendingCredentialSave,
  type PopupTransientState,
} from "../shared/types";
import { resolveToolbarActionState, schemeAfterDeviceProbe, toolbarIconPaths, type ToolbarActionState } from "./action-state";
import {
  cardFrames, collectClaims, loginFrames, originOf, recordClaim, sameOrigin, senderFrameUrl,
} from "./frames";
import { finishHttpAuthNavigation, handleHttpAuthMessage, installHttpAuth } from "./http-auth";
import { NativeClient } from "./native-client";
import { saveTarget } from "./save-target";

import {
  clearGenerated, loadGeneratedHistory, markGeneratedSaved, recordGenerated, removeGenerated,
} from "./generated-history";

const client = new NativeClient();
installHttpAuth(client);
const multiStepByTab = new Map<number, MultiStepMemory>();
const pendingSaveByTab = new Map<number, PendingCredentialSave>();
/** Credentials captured as the user pressed submit, until the page navigates or reports it. */
const armedSaveByTab = new Map<number, { creds: SubmittedCredentials; at: number }>();
const ARMED_SAVE_TTL_MS = 10_000;
const PENDING_SAVE_TTL_MS = 15_000;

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
  if (ev === "status") {
    // Whatever changed it (an app broadcast, a request that found the app started or gone),
    // the toolbar button and any open field menu follow.
    void broadcastToTabs({ type: "kpz-vault-event", event: "status" });
    scheduleActionRepaint();
    return;
  }
  if (ev === "locked") {
    identityCache = null;
    popupTransient = null;
    multiStepByTab.clear();
    pendingSaveByTab.clear();
    armedSaveByTab.clear();
    void broadcastToTabs({ type: "kpz-vault-event", event: ev });
  }
  // Re-query: a different answer raises `status`.
  void client.getCapabilities();
});

// Chrome's light/dark mode as last reported by a page, and the device's mode as last measured
// off screen. Both are kept across browser restarts.
const KEY_TOOLBAR_SCHEME = "kpz_toolbar_scheme";
const KEY_DEVICE_SCHEME = "kpz_device_scheme";
const OFFSCREEN_URL = "offscreen.html";
let toolbarScheme: ColorScheme | undefined;

async function currentToolbarScheme(): Promise<ColorScheme> {
  if (__KPZ_TARGET__ !== "chrome") return "light"; // Firefox's SVG icons theme themselves.
  if (!toolbarScheme) {
    const stored = (await chrome.storage.local.get(KEY_TOOLBAR_SCHEME))[KEY_TOOLBAR_SCHEME];
    toolbarScheme ??= stored === "dark" ? "dark" : "light";
  }
  return toolbarScheme;
}

async function noteBrowserColorScheme(scheme: unknown): Promise<void> {
  if (__KPZ_TARGET__ !== "chrome" || (scheme !== "light" && scheme !== "dark")) return;
  const changed = (await currentToolbarScheme()) !== scheme;
  toolbarScheme = scheme;
  await chrome.storage.local.set({ [KEY_TOOLBAR_SCHEME]: scheme });
  if (changed) await refreshActionStates();
}

async function noteDeviceColorScheme(device: unknown): Promise<void> {
  if (device !== "light" && device !== "dark") return;
  const stored = await chrome.storage.local.get([KEY_TOOLBAR_SCHEME, KEY_DEVICE_SCHEME]);
  await chrome.storage.local.set({ [KEY_DEVICE_SCHEME]: device });
  const known = stored[KEY_TOOLBAR_SCHEME] as ColorScheme | undefined;
  const scheme = schemeAfterDeviceProbe(known, stored[KEY_DEVICE_SCHEME] as ColorScheme | undefined, device);
  if (scheme !== known) await noteBrowserColorScheme(scheme); // A page may have reported meanwhile.
}

/**
 * Measures the device's mode once, without waiting for a page: it may have changed while the
 * browser was closed, and a new install has no stored value. The offscreen document reports
 * with a `color-scheme` message and is closed then. (It is never drawn, so it would not see
 * later changes; open pages report those.)
 */
async function probeBrowserColorScheme(): Promise<void> {
  if (__KPZ_TARGET__ !== "chrome" || !chrome.offscreen) return;
  await chrome.offscreen
    .createDocument({
      url: OFFSCREEN_URL,
      reasons: [chrome.offscreen.Reason.MATCH_MEDIA],
      justification: "Match the toolbar icon to the browser's light or dark mode.",
    })
    .catch(() => {}); // Already open: it reports anyway.
}

async function applyActionState(state: ToolbarActionState, tabId?: number): Promise<void> {
  const target = tabId !== undefined ? { tabId } : {};
  // Incognito windows are always dark, and their pages report the device's mode.
  const incognito = __KPZ_TARGET__ === "chrome" && tabId !== undefined
    && (await chrome.tabs.get(tabId).catch(() => null))?.incognito;
  const scheme = incognito ? "dark" : await currentToolbarScheme();
  await Promise.all([
    chrome.action.setIcon({ ...target, path: toolbarIconPaths(state.icon, scheme) }),
    chrome.action.setTitle({ ...target, title: state.title }),
  ]);
}

async function refreshActionStateForTab(tabId: number, url?: string): Promise<void> {
  try {
    const [settings, cap] = await Promise.all([loadSettings(), client.getCapabilities()]);
    const locale = applyLocale(settings.language);
    const disabledOnSite = Boolean(url && isSiteDisabled(settings, url));
    await applyActionState(resolveToolbarActionState(cap, disabledOnSite, locale), tabId);
  } catch {
    // ignore action errors on closed tabs
  }
}

async function refreshActionStates(): Promise<void> {
  await paintActionStates(await client.getCapabilities());
}

/** Applies `cap` to the default button and every tab's. */
async function paintActionStates(cap: Capabilities): Promise<void> {
  try {
    const [settings, tabs] = await Promise.all([loadSettings(), chrome.tabs.query({})]);
    const locale = applyLocale(settings.language);
    await applyActionState(resolveToolbarActionState(cap, false, locale));
    await Promise.all(
      tabs.map((t) => {
        if (t.id === undefined) return Promise.resolve();
        const disabledOnSite = Boolean(t.url && isSiteDisabled(settings, t.url));
        return applyActionState(resolveToolbarActionState(cap, disabledOnSite, locale), t.id).catch(() => {});
      }),
    );
  } catch {
    // ignore
  }
}

let actionRepaint: Promise<void> | null = null;
let actionRepaintAgain = false;

/** Repaints every button with the newest known status, without asking the app again. */
function scheduleActionRepaint(): void {
  if (actionRepaint) {
    actionRepaintAgain = true;
    return;
  }
  actionRepaint = (async () => {
    do {
      actionRepaintAgain = false;
      const cap = client.latestCapabilities;
      if (cap) await paintActionStates(cap);
    } while (actionRepaintAgain);
  })().finally(() => {
    actionRepaint = null;
  });
}

// Context menus — focused on editable fields as a fallback when inline UI is absent or disabled
async function syncContextMenus(): Promise<void> {
  const settings = await loadSettings();
  const locale = applyLocale(settings.language);
  chrome.contextMenus.removeAll(() => {
    if (!settings.showContextMenu) return;
    chrome.contextMenus.create({
      id: "kpz-autofill",
      title: tFor(locale, "ext.context_menu.autofill"),
      contexts: ["editable"],
    });
    chrome.contextMenus.create({
      id: "kpz-generate",
      title: tFor(locale, "ext.context_menu.generate"),
      contexts: ["editable"],
    });
    chrome.contextMenus.create({
      id: "kpz-custom-fields",
      title: tFor(locale, "ext.context_menu.custom_fields"),
      contexts: ["editable"],
    });
  });
}

chrome.runtime.onInstalled.addListener(() => {
  void syncContextMenus();
  void refreshActionStates();
  void probeBrowserColorScheme();
});

chrome.runtime.onStartup.addListener(() => {
  void syncContextMenus();
  void refreshActionStates();
  void probeBrowserColorScheme();
});

if (chrome.permissions?.onAdded) {
  chrome.permissions.onAdded.addListener((perms) => {
    if (perms.permissions?.includes("privacy")) {
      void resumePendingDefaultPm();
    }
  });
}

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (!tab?.id) return;
  const sendOpts =
    typeof info.frameId === "number" ? { frameId: info.frameId } : undefined;
  const sendToTarget = (payload: Record<string, unknown>) => {
    const p = sendOpts
      ? chrome.tabs.sendMessage(tab.id!, payload, sendOpts)
      : chrome.tabs.sendMessage(tab.id!, payload);
    p.catch(() => {});
  };

  if (info.menuItemId === "kpz-autofill") {
    sendToTarget({ type: "kpz-command-autofill", fromContext: true });
  } else if (info.menuItemId === "kpz-generate") {
    sendToTarget({ type: "kpz-fill-generated", fromContext: true });
  } else if (info.menuItemId === "kpz-custom-fields") {
    sendToTarget({ type: "kpz-start-custom-picker" });
  }
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command === "autofill") {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab?.id === undefined) return;
    // The frame the user is typing in, else the page itself, else a frame with a form.
    const claims = await collectClaims(tab.id, "autofill");
    const target = claims.find((c) => c.focused) ?? claims.find((c) => c.frameId === 0) ?? claims[0];
    if (target) {
      chrome.tabs.sendMessage(tab.id, { type: "kpz-command-autofill" }, { frameId: target.frameId })
        .catch(() => {});
    }
  }
});

function isCardEntry(entry: EntryDetail): boolean {
  return entry.category === "credit_card" || Boolean(entry.card?.number && !entry.password);
}

/** Login fields only (card numbers and CVVs stay out of login forms). */
function loginPayload(entry: EntryDetail): Record<string, unknown> {
  return {
    uuid: entry.uuid,
    username: entry.username,
    password: entry.password ?? "",
    totp: entry.totp?.code ?? "",
    customFields: entry.customFields.map((f) => ({ name: f.name, value: f.value })),
  };
}

async function sendToFrame(tabId: number, frameId: number, message: Record<string, unknown>): Promise<boolean> {
  const res = await chrome.tabs.sendMessage(tabId, message, { frameId }).catch(() => null) as { ok?: boolean } | null;
  return Boolean(res?.ok);
}

/**
 * Fills an entry into a tab from outside the page (popup, shortcut): every frame that may have
 * it, so sign-in and payment iframes work, and no other.
 */
async function fillEntryOnTab(
  tabId: number,
  uuid: string,
  initiator?: { frameId: number; url: string },
): Promise<{ ok: boolean; filled: number }> {
  const tab = await chrome.tabs.get(tabId);
  const topUrl = tab.url ?? "";
  const entry = await client.getEntry(uuid, true, topUrl);
  if (isCardEntry(entry)) {
    if (!entry.card) return { ok: false, filled: 0 };
    const claims = await collectClaims(tabId, "card");
    const frames = cardFrames(claims, topUrl, initiator);
    const results = await Promise.all(frames.map((c) =>
      sendToFrame(tabId, c.frameId, { type: "kpz-perform-card-fill", card: entry.card })));
    const filled = results.filter(Boolean).length;
    return { ok: filled > 0, filled };
  }

  const claims = await collectClaims(tabId, "login");
  const { frames, matched } = await loginFrames(claims, topUrl, async (url) =>
    sameOrigin(url, topUrl) ? entry.matchesUrl === true : Boolean((await client.getEntry(uuid, false, url)).matchesUrl));
  const results = await Promise.all(frames.map(async (c) =>
    ({ claim: c, ok: await sendToFrame(tabId, c.frameId, { type: "kpz-perform-fill", entry: loginPayload(entry) }) })));
  const done = results.filter((r) => r.ok).map((r) => r.claim);
  if (done.length) {
    multiStepByTab.set(tabId, {
      host: normalizeHost(topUrl || entry.url),
      entryUuid: entry.uuid,
      username: entry.username,
      timestamp: Date.now(),
    });
    // Picked by hand for a site it is not saved for: offer to remember the site.
    if (!matched) offerAddUrl(tabId, entry, topUrl);
  }
  return { ok: done.length > 0, filled: done.length };
}

function offerAddUrl(tabId: number, entry: Pick<EntryDetail, "uuid" | "title">, url: string): void {
  if (!/^https?:\/\//i.test(url)) return;
  chrome.tabs.sendMessage(tabId, {
    type: "kpz-offer-add-url",
    uuid: entry.uuid,
    title: entry.title,
    url: new URL(url).origin,
    host: new URL(url).host,
  }, { frameId: 0 }).catch(() => {});
}

/** Usernames and emails for sign-up forms, kept briefly: every field focus asks. */
let identityCache: { at: number; items: IdentitySuggestion[] } | null = null;
const IDENTITY_TTL_MS = 60_000;

async function identitySuggestions(): Promise<IdentitySuggestion[]> {
  if (identityCache && Date.now() - identityCache.at < IDENTITY_TTL_MS) return identityCache.items;
  const items = await client.identitySuggestions(6).catch(() => []);
  identityCache = { at: Date.now(), items };
  return items;
}

interface SubmittedCredentials {
  url: string;
  title: string;
  ogSiteName?: string;
  applicationName?: string;
  appleAppTitle?: string;
  username: string;
  password: string;
}

/** Decides whether a submitted login is new, changed or already saved, and queues the prompt. */
async function prepareCredentialSave(
  tabId: number,
  creds: SubmittedCredentials,
): Promise<{ show: boolean; pending?: PendingCredentialSave }> {
  const settings = await loadSettings();
  if (!settings.enableSavePrompt) return { show: false };
  const { url, password } = creds;
  if (!/^https?:/i.test(url) || isSiteDisabled(settings, url)) return { show: false };
  const mem = tabId >= 0 ? multiStepByTab.get(tabId) : undefined;
  const memValid =
    mem && Date.now() - mem.timestamp < MULTISTEP_TTL_MS && mem.host === normalizeHost(url);
  const rawUsername = creds.username.trim();
  const username = rawUsername || (memValid ? mem.username.trim() : "");
  if (!password) return { show: false };

  // The same submit can arrive twice: from the page and from the navigation it started.
  const queued = tabId >= 0 ? pendingSaveByTab.get(tabId) : undefined;
  if (queued && queued.password === password && Date.now() - queued.createdAt < PENDING_SAVE_TTL_MS
    && (!username || queued.username === username)) {
    return { show: true, pending: queued };
  }

  const cap = await client.getCapabilities();
  if (!cap.connected || !cap.vaultUnlocked || !cap.associated) {
    return { show: false };
  }

  // Check existing entries on this URL to distinguish New vs Update vs Unchanged.
  const existing = await client.getLogins(url).catch(() => []);
  const { target, unchanged } = saveTarget(existing, username, password, memValid ? mem.entryUuid : undefined);
  if (unchanged) {
    await markGeneratedSaved(password, unchanged.uuid);
    return { show: false };
  }

  const saveUrl = normalizeLoginUrl(url);
  const suggestedTitle = suggestSiteTitle({
    url,
    title: creds.title,
    ogSiteName: creds.ogSiteName,
    applicationName: creds.applicationName,
    appleAppTitle: creds.appleAppTitle,
  });

  const pending: PendingCredentialSave = {
    tabId,
    origin: new URL(url).origin,
    url: saveUrl,
    submittedUrl: url,
    title: suggestedTitle,
    username: username || target?.login || "",
    password,
    existingUuid: target?.uuid,
    siteIcons: await client.getSiteIcons(saveUrl).catch(() => undefined),
    existingEntries: existing.map((e) => ({
      uuid: e.uuid,
      title: e.name,
      username: e.login,
    })),
    createdAt: Date.now(),
  };
  if (tabId >= 0) {
    pendingSaveByTab.set(tabId, pending);
    // KeePassZ may answer after the next page has finished loading.
    void deliverPendingSave(tabId, { navigatedOnly: true });
  }
  return { show: true, pending };
}

/** Shows the queued save prompt on the tab's current page if it is a later page of the site. */
async function deliverPendingSave(tabId: number, opts: { navigatedOnly?: boolean } = {}): Promise<void> {
  const pending = pendingSaveByTab.get(tabId);
  if (!pending || Date.now() - pending.createdAt >= PENDING_SAVE_TTL_MS) return;
  const tab = await chrome.tabs.get(tabId).catch(() => null);
  if (tab?.status !== "complete" || !tab.url) return;
  if (normalizeHost(tab.url) !== normalizeHost(pending.url)) return;
  // The submitting page shows the prompt itself while it is still there.
  if (opts.navigatedOnly && tab.url === (pending.submittedUrl ?? pending.url)) return;
  setTimeout(() => {
    chrome.tabs.sendMessage(tabId, { type: "kpz-show-save-toast", pending }).catch(() => {});
  }, 350);
}

chrome.tabs.onRemoved.addListener((tabId) => {
  multiStepByTab.delete(tabId);
  pendingSaveByTab.delete(tabId);
  armedSaveByTab.delete(tabId);
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo, tab) => {
  if (changeInfo.status === "loading") {
    // A submit that navigates can unload the page before its own message gets out. The
    // snapshot taken as the user pressed submit stands in for it.
    const armed = armedSaveByTab.get(tabId);
    armedSaveByTab.delete(tabId);
    if (armed && Date.now() - armed.at < ARMED_SAVE_TTL_MS) {
      void prepareCredentialSave(tabId, armed.creds);
    }
  }
  if (changeInfo.status === "complete" && tab.url) {
    void refreshActionStateForTab(tabId, tab.url);
    // Deliver a save prompt queued just before navigation to the newly loaded page.
    void deliverPendingSave(tabId);
  }
});

chrome.tabs.onActivated.addListener(async ({ tabId }) => {
  try {
    const tab = await chrome.tabs.get(tabId);
    await refreshActionStateForTab(tabId, tab.url);
  } catch {
    // ignore
  }
});

// Coming back to the browser, e.g. after starting or locking the app: a changed answer raises
// `status`, which repaints the buttons. (The app cannot reach a browser that is not connected.)
chrome.windows?.onFocusChanged?.addListener((windowId) => {
  if (windowId === chrome.windows.WINDOW_ID_NONE) return;
  void client.getCapabilities();
});

/**
 * The origin a passkey request is for. Content scripts send their frame's; the browser's
 * record of the sender wins where it has one.
 */
function passkeyOrigin(msg: Record<string, unknown>, sender: chrome.runtime.MessageSender): string {
  const claimed = String(msg.origin ?? "");
  if (!sender.tab) return claimed;
  const actual = originOf(senderFrameUrl(sender, claimed));
  return actual && (!claimed || originOf(claimed) === actual) ? actual : "";
}

// Message router
async function handleMessage(
  msg: Record<string, unknown>,
  sender: chrome.runtime.MessageSender,
): Promise<unknown> {
  const type = typeof msg.type === "string" ? msg.type : "";
  const tabId = (typeof msg.tabId === "number" ? msg.tabId : sender.tab?.id) ?? -1;

  switch (type) {
    case "get-status": {
      // A top-level content script starts only once a real document replaces the auth prompt.
      if (sender.frameId === 0 && sender.tab?.id !== undefined) finishHttpAuthNavigation(sender.tab.id);
      // Content scripts' first message carries the mode, from top frames only (see `browserColorScheme`).
      if (!sender.tab || (sender.frameId === 0 && !sender.tab.incognito)) void noteBrowserColorScheme(msg.colorScheme);
      const [capabilities, settings] = await Promise.all([
        client.getCapabilities(),
        loadSettings(),
      ]);
      const url = typeof msg.url === "string" ? msg.url : sender.tab?.url ?? "";
      const siteDisabled = Boolean(url && isSiteDisabled(settings, url));
      return {
        capabilities,
        settings,
        siteDisabled,
      };
    }

    case "color-scheme": {
      if (sender.tab && (sender.frameId !== 0 || sender.tab.incognito)) return { ok: false };
      if (sender.url === chrome.runtime.getURL(OFFSCREEN_URL)) {
        await noteDeviceColorScheme(msg.scheme);
        await chrome.offscreen.closeDocument().catch(() => {});
      } else {
        await noteBrowserColorScheme(msg.scheme);
      }
      return { ok: true };
    }

    case "associate": {
      const assoc = await client.associate();
      await refreshActionStates();
      return { ok: true, association: assoc };
    }

    case "launch-and-connect": {
      await client.launchAndConnect();
      // Tabs and buttons hear of the new state through `status`.
      const capabilities = await client.getCapabilities();
      return { ok: capabilities.connected, capabilities };
    }

    case "request-unlock": {
      const unlocked = await client.requestUnlock();
      await client.getCapabilities();
      return { unlocked };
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
      const matchUrl = typeof msg.matchUrl === "string" ? msg.matchUrl : "";
      const entry = await client.getEntry(uuid, includeSecret, matchUrl);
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
      const force = Boolean(msg.force);
      const settings = await loadSettings();
      const disabledOnSite = isSiteDisabled(settings, url);
      if (!force && disabledOnSite) {
        return { disabledOnSite: true, entries: [], icons: { builtin: {}, custom: {} } };
      }
      const cap = await client.getCapabilities();
      if (!cap.connected || !cap.vaultUnlocked || !cap.associated) {
        return {
          disabledOnSite: false,
          capabilities: cap,
          entries: [],
          icons: { builtin: {}, custom: {} },
        };
      }
      const cards = msg.kind === "card";
      const res = await client.searchEntries({ url, filter: cards ? "cards" : "suggested", limit: 12 });
      const matched = cards ? res.entries : res.entries.filter((e) => e.matchedForUrl);

      // On the password page of a multi-step login, the account from the first page goes first.
      const mem = tabId >= 0 ? multiStepByTab.get(tabId) : undefined;
      if (
        !cards &&
        mem &&
        Date.now() - mem.timestamp < MULTISTEP_TTL_MS &&
        mem.host === normalizeHost(url)
      ) {
        const typed = mem.username.trim().toLowerCase();
        const idx = matched.findIndex((e) =>
          mem.entryUuid ? e.uuid === mem.entryUuid : Boolean(typed) && e.username.toLowerCase() === typed);
        if (idx > 0) {
          const [picked] = matched.splice(idx, 1);
          matched.unshift(picked);
        }
      }
      const identities = msg.identities ? await identitySuggestions() : [];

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
        identities,
        icons,
      };
    }

    case "fill-entry-on-tab": {
      const targetTabId = typeof msg.tabId === "number" ? msg.tabId : tabId;
      if (targetTabId < 0) return { ok: false, filled: 0 };
      return fillEntryOnTab(targetTabId, String(msg.uuid ?? ""));
    }

    case "kpz-claim-fill":
      return { ok: recordClaim(msg, sender) };

    // A card picked in a page's field menu: that frame and the payment frames next to it.
    case "fill-card": {
      if (tabId < 0 || typeof sender.frameId !== "number") return { ok: false };
      return fillEntryOnTab(tabId, String(msg.uuid ?? ""), {
        frameId: sender.frameId,
        url: senderFrameUrl(sender, typeof msg.url === "string" ? msg.url : ""),
      });
    }

    case "offer-add-url": {
      if (tabId < 0) return { ok: false };
      const url = senderFrameUrl(sender, typeof msg.url === "string" ? msg.url : "");
      offerAddUrl(tabId, { uuid: String(msg.uuid ?? ""), title: String(msg.title ?? "") }, url);
      return { ok: true };
    }

    case "add-entry-url": {
      const added = await client.addEntryUrl(String(msg.uuid ?? ""), String(msg.url ?? ""));
      return { ok: true, added };
    }

    case "record-multistep-username": {
      const username = typeof msg.username === "string" ? msg.username.trim() : "";
      const url = typeof msg.url === "string" ? msg.url : "";
      if (tabId < 0 || !username || !url) return { ok: false };
      const host = normalizeHost(url);
      const prev = multiStepByTab.get(tabId);
      // Keep the entry the username was filled from.
      const sameAccount = prev && prev.host === host && prev.username.trim().toLowerCase() === username.toLowerCase();
      multiStepByTab.set(tabId, {
        host,
        entryUuid: sameAccount ? prev.entryUuid : "",
        username,
        timestamp: Date.now(),
      });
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
        notes: typeof msg.notes === "string" ? msg.notes : undefined,
        groupUuid: typeof msg.groupUuid === "string" && msg.groupUuid ? msg.groupUuid : undefined,
        favorite: typeof msg.favorite === "boolean" ? msg.favorite : undefined,
      });
      if (tabId >= 0) pendingSaveByTab.delete(tabId);
      if (res.saved && res.uuid) await markGeneratedSaved(String(msg.password ?? ""), res.uuid);
      return res;
    }

    case "record-generated": {
      const password = String(msg.password ?? "");
      if (!password) return { ok: false };
      await recordGenerated(password, String(msg.url ?? sender.url ?? ""), msg.action === "filled" ? "filled" : "copied");
      return { ok: true };
    }

    case "get-generated-history":
      return { items: await loadGeneratedHistory() };

    case "remove-generated":
      return { items: await removeGenerated(String(msg.password ?? "")) };

    case "clear-generated":
      return { items: await clearGenerated() };

    case "open-entry": {
      await client.openEntry(String(msg.uuid ?? ""));
      return { ok: true };
    }

    case "queue-credential-save": {
      armedSaveByTab.delete(tabId);
      const url = String(msg.url ?? sender.url ?? "");
      const rawTitle = String(msg.title ?? "");
      const fallbackTitle = !rawTitle && sender.tab?.url && sameOrigin(url, sender.tab.url)
        ? (sender.tab.title ?? "")
        : "";
      const res = await prepareCredentialSave(tabId, {
        url,
        title: rawTitle || fallbackTitle,
        ogSiteName: typeof msg.ogSiteName === "string" ? msg.ogSiteName : undefined,
        applicationName: typeof msg.applicationName === "string" ? msg.applicationName : undefined,
        appleAppTitle: typeof msg.appleAppTitle === "string" ? msg.appleAppTitle : undefined,
        username: String(msg.username ?? ""),
        password: String(msg.password ?? ""),
      });
      // A sign-in iframe can be too small for the prompt: the page shows it.
      if (res.show && res.pending && tabId >= 0 && sender.frameId) {
        chrome.tabs.sendMessage(tabId, { type: "kpz-show-save-toast", pending: res.pending }, { frameId: 0 })
          .catch(() => {});
        return { show: false };
      }
      return res;
    }

    case "arm-credential-save": {
      const password = String(msg.password ?? "");
      if (tabId < 0 || !password) return { ok: false };
      const url = String(msg.url ?? sender.url ?? "");
      const rawTitle = String(msg.title ?? "");
      const fallbackTitle = !rawTitle && sender.tab?.url && sameOrigin(url, sender.tab.url)
        ? (sender.tab.title ?? "")
        : "";
      armedSaveByTab.set(tabId, {
        creds: {
          url,
          title: rawTitle || fallbackTitle,
          ogSiteName: typeof msg.ogSiteName === "string" ? msg.ogSiteName : undefined,
          applicationName: typeof msg.applicationName === "string" ? msg.applicationName : undefined,
          appleAppTitle: typeof msg.appleAppTitle === "string" ? msg.appleAppTitle : undefined,
          username: String(msg.username ?? ""),
          password,
        },
        at: Date.now(),
      });
      return { ok: true };
    }

    case "dismiss-pending-save": {
      if (tabId >= 0) pendingSaveByTab.delete(tabId);
      return { ok: true };
    }

    // Per-site disable / enable
    case "disable-site": {
      const url = String(msg.url ?? sender.tab?.url ?? "");
      const settings = await disableSite(url);
      void broadcastToTabs({ type: "kpz-settings-updated", settings });
      await refreshActionStates();
      return { ok: true, host: normalizeHost(url), settings };
    }

    case "enable-site": {
      const target = String(msg.host ?? msg.url ?? sender.tab?.url ?? "");
      const settings = await enableSite(target);
      void broadcastToTabs({ type: "kpz-settings-updated", settings });
      await refreshActionStates();
      return { ok: true, host: normalizeHost(target), settings };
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
      applyLocale(settings.language);
      if (typeof patch.showContextMenu === "boolean" || patch.language !== undefined) {
        await syncContextMenus();
      }
      void broadcastToTabs({ type: "kpz-settings-updated", settings });
      await refreshActionStates();
      return { settings };
    }

    case "get-default-pm-status": {
      const status = await getDefaultPmStatus();
      return { status };
    }

    case "apply-default-pm": {
      const status = await applyDefaultPmSetting(Boolean(msg.enabled));
      return { status, settings: await loadSettings() };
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

    case "passkey-register": {
      const settings = await loadSettings();
      if (!settings.enablePasskeys) return { fallback: true };
      const origin = passkeyOrigin(msg, sender);
      if (!origin) return { fallback: true };
      const response = await client.passkeyRegister({
        publicKey: msg.publicKey,
        origin,
        relatedOrigins: Array.isArray(msg.relatedOrigins) ? (msg.relatedOrigins as string[]) : [],
        groupName: typeof msg.groupName === "string" ? msg.groupName : "",
        targetEntryUuid: typeof msg.targetEntryUuid === "string" ? msg.targetEntryUuid : undefined,
      });
      return { response };
    }

    case "passkey-get": {
      const settings = await loadSettings();
      if (!settings.enablePasskeys) return { fallback: true };
      const origin = passkeyOrigin(msg, sender);
      if (!origin) return { fallback: true };
      const response = await client.passkeyGet({
        publicKey: msg.publicKey,
        origin,
        relatedOrigins: Array.isArray(msg.relatedOrigins) ? (msg.relatedOrigins as string[]) : [],
        entryUuid: typeof msg.entryUuid === "string" ? msg.entryUuid : undefined,
      });
      return { response };
    }

    // Passkeys for a page waiting with `mediation: "conditional"` (offered in its field menu).
    case "passkey-conditional": {
      const settings = await loadSettings();
      if (!settings.enablePasskeys) return { accounts: [] };
      const cap = await client.getCapabilities();
      if (!cap.connected || !cap.vaultUnlocked || !cap.associated) return { accounts: [] };
      const origin = passkeyOrigin(msg, sender);
      if (!origin) return { accounts: [] };
      return client.passkeyCandidates({
        publicKey: msg.publicKey,
        origin,
        relatedOrigins: Array.isArray(msg.relatedOrigins) ? (msg.relatedOrigins as string[]) : [],
      }).catch(() => ({ accounts: [] }));
    }

    case "http-auth-get":
    case "http-auth-choose":
    case "http-auth-dismiss":
    case "http-auth-ping": {
      return handleHttpAuthMessage(client, msg, sender);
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
