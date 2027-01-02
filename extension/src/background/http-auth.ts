import { isSiteDisabled, loadSettings } from "../shared/storage";
import type { EntrySummary } from "../shared/types";
import type { NativeClient } from "./native-client";

type AuthDetails = chrome.webRequest.OnAuthRequiredDetails;
type Response = chrome.webRequest.BlockingResponse;
interface PendingAuth {
  details: AuthDetails;
  entries: EntrySummary[];
  respond: (response: Response) => void;
  windowId?: number;
  submitting?: boolean;
}

const AUTH_PICKER_TIMEOUT_MS = 90_000;
const PICKER_WIDTH = 380;
const PICKER_BASE_HEIGHT = 220;
const PICKER_ROW_HEIGHT = 60;
const PICKER_MAX_EXTRA_ROWS = 4;
const PICKER_TOP_OFFSET = 80;

const pending = new Map<string, PendingAuth>();
const answeredRequestIds = new Set<string>();
// Chrome can finish the 401 before showing its own dialog and reload, so track handoff per tab until navigation completes.
const manualHandoffByTab = new Map<number, Pick<AuthDetails, "url" | "scheme" | "realm">>();

export function finishHttpAuthNavigation(tabId: number): void {
  manualHandoffByTab.delete(tabId);
}

const USE_BROWSER: Response = {};
const CANCEL: Response = { cancel: true };

function pickerUrl(id: string): string {
  return chrome.runtime.getURL(`http-auth.html?id=${encodeURIComponent(id)}`);
}

async function candidates(client: NativeClient, url: string): Promise<EntrySummary[]> {
  const settings = await loadSettings();
  if (!settings.fillHttpAuth || isSiteDisabled(settings, url)) return [];
  const { entries } = await client.searchEntries({ url, filter: "http-auth", limit: 200 });
  return entries.filter((e) => e.matchedForUrl);
}

async function decide(client: NativeClient, details: AuthDetails): Promise<Response> {
  const { requestId, tabId, scheme, url } = details;
  if (details.isProxy || details.type !== "main_frame" || tabId < 0
    || !/^(basic|digest)$/i.test(scheme)) return USE_BROWSER;
  if (answeredRequestIds.has(requestId)) return CANCEL;
  const handoff = manualHandoffByTab.get(tabId);
  if (handoff && handoff.url === url && handoff.scheme === scheme && handoff.realm === details.realm) {
    return USE_BROWSER;
  }
  manualHandoffByTab.delete(tabId);

  const entries = await candidates(client, url);
  if (!entries.length) return USE_BROWSER;
  const tab = await chrome.tabs.get(tabId);
  if (!tab.active) return USE_BROWSER;
  const win = await chrome.windows.get(tab.windowId);
  if (!win.focused) return USE_BROWSER;

  return new Promise((resolve) => {
    const id = crypto.randomUUID();
    const timeout = setTimeout(() => entry.respond(CANCEL), AUTH_PICKER_TIMEOUT_MS);
    const entry: PendingAuth = {
      details, entries,
      respond: (response) => {
        if (!pending.delete(id)) return;
        clearTimeout(timeout);
        if (response.authCredentials || response.cancel) answeredRequestIds.add(requestId);
        resolve(response);
        if (entry.windowId !== undefined) chrome.windows.remove(entry.windowId).catch(() => {});
      },
    };
    pending.set(id, entry);
    void openPicker(id, win, entries.length).then((windowId) => {
      if (windowId === undefined) entry.respond(USE_BROWSER);
      else if (pending.has(id)) entry.windowId = windowId;
      else chrome.windows.remove(windowId).catch(() => {});
    }).catch(() => entry.respond(USE_BROWSER));
  });
}

async function openPicker(id: string, win: chrome.windows.Window, count: number): Promise<number | undefined> {
  const height = PICKER_BASE_HEIGHT + Math.min(count - 1, PICKER_MAX_EXTRA_ROWS) * PICKER_ROW_HEIGHT;
  const left = win.left !== undefined && win.width !== undefined
    ? Math.round(win.left + (win.width - PICKER_WIDTH) / 2) : undefined;
  const top = win.top !== undefined ? win.top + PICKER_TOP_OFFSET : undefined;
  const popup = await chrome.windows.create({
    url: pickerUrl(id), type: "popup", width: PICKER_WIDTH, height, left, top, focused: true,
  });
  return popup?.id;
}

export function installHttpAuth(client: NativeClient): void {
  const event = chrome.webRequest?.onAuthRequired;
  if (!event) return;
  const filter = { urls: ["http://*/*", "https://*/*"], types: ["main_frame" as const] };
  const answer = (details: AuthDetails) => decide(client, details).catch(() => USE_BROWSER);
  try {
    event.addListener(
      (details, callback) => {
        void answer(details).then((response) => callback?.(response));
      },
      filter,
      ["asyncBlocking"],
    );
  } catch {
    // Firefox before asyncBlocking: a blocking listener may return a promise.
    event.addListener(
      ((details: AuthDetails) => answer(details)) as unknown as Parameters<typeof event.addListener>[0],
      filter,
      ["blocking"],
    );
  }
  const done = ({ requestId, tabId, statusCode }: { requestId: string; tabId: number; statusCode?: number }) => {
    for (const p of pending.values()) if (p.details.requestId === requestId) p.respond(CANCEL);
    answeredRequestIds.delete(requestId);
    if (statusCode !== 401) manualHandoffByTab.delete(tabId);
  };
  chrome.webRequest.onCompleted.addListener(done, filter);
  chrome.webRequest.onErrorOccurred.addListener(done, filter);
  chrome.tabs.onRemoved.addListener((tabId) => {
    manualHandoffByTab.delete(tabId);
    for (const p of pending.values()) if (p.details.tabId === tabId) p.respond(CANCEL);
  });
  chrome.windows.onRemoved.addListener((windowId) => {
    for (const p of pending.values()) {
      if (p.windowId === windowId) {
        p.windowId = undefined;
        p.respond(CANCEL);
      }
    }
  });
  client.onEvent((event) => {
    if (event === "locked" || event === "disconnected") {
      for (const p of pending.values()) p.respond(CANCEL);
    }
  });
}

export async function handleHttpAuthMessage(
  client: NativeClient,
  msg: Record<string, unknown>,
  sender: chrome.runtime.MessageSender,
): Promise<unknown> {
  const id = String(msg.id ?? "");
  const p = pending.get(id);
  if (!p || sender.url !== pickerUrl(id) || (p.windowId !== undefined && sender.tab?.windowId !== p.windowId)) {
    return { gone: true };
  }
  const { url, scheme } = p.details;
  switch (msg.type) {
    case "http-auth-get": {
      const entries = p.entries;
      const iconIds = [...new Set(entries.map((e) => e.iconId).filter((x): x is string => Boolean(x)))];
      const customIds = [...new Set(entries.map((e) => e.customIconUuid).filter((x): x is string => Boolean(x)))];
      const icons = await client.getIcons(iconIds, customIds).catch(() => ({ builtin: {}, custom: {} }));
      return { host: new URL(url).host, scheme: scheme.toLowerCase(), entries, icons };
    }
    case "http-auth-choose": {
      const selected = p.entries.find((e) => e.uuid === msg.uuid);
      if (!selected || p.submitting) return { ok: false };
      p.submitting = true;
      let response = CANCEL;
      try {
        const eligibleEntries = await candidates(client, url);
        const stillEligible = eligibleEntries.some((e) => e.uuid === selected.uuid && e.username === selected.username);
        if (!pending.has(id) || !stillEligible) {
          return { ok: false };
        }
        const entry = await client.getEntry(selected.uuid, true, url);
        if (!entry.matchesUrl || entry.username !== selected.username || typeof entry.password !== "string") {
          return { ok: false };
        }
        response = { authCredentials: { username: entry.username, password: entry.password } };
        return { ok: true };
      } finally {
        p.respond(response);
      }
    }
    case "http-auth-dismiss":
      if (msg.cancel === false) {
        manualHandoffByTab.set(p.details.tabId, { url, scheme, realm: p.details.realm });
        p.respond(USE_BROWSER);
      } else {
        p.respond(CANCEL);
      }
      return { ok: true };
    case "http-auth-ping":
      return { ok: true };
    default:
      return { error: "unknown" };
  }
}
