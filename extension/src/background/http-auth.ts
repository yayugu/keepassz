/**
 * HTTP Basic/Digest sign-in (the browser's own username/password dialog).
 *
 * `webRequest.onAuthRequired` lets the extension answer the challenge before the dialog shows.
 * With one matching login the answer is immediate; with several, a small KeePassZ window lets
 * the user pick. Anything else (no match, locked vault, a hidden site) leaves the browser's
 * dialog in place.
 *
 * Safety: a page must not get the browser to sign in elsewhere (an intranet box, a router) with
 * saved passwords. Requests a site makes to another origin are left alone, and a navigation
 * another site started needs a click in the KeePassZ window even with a single match.
 */
import { isUrlExcluded, loadSettings } from "../shared/storage";
import type { EntrySummary, IconBundle } from "../shared/types";
import { originOf } from "./frames";
import type { NativeClient } from "./native-client";

interface Login {
  uuid: string;
  name: string;
  login: string;
  password: string;
}

interface PendingAuth {
  url: string;
  host: string;
  realm: string;
  logins: Login[];
  respond: (response: chrome.webRequest.BlockingResponse) => void;
  windowId?: number;
}

type AuthDetails = chrome.webRequest.OnAuthRequiredDetails & {
  /** Firefox: the document that started the request. */
  originUrl?: string;
};

const pending = new Map<string, PendingAuth>();
/** Requests already answered once: a second challenge means the login was wrong. */
const answered = new Map<string, number>();
const ANSWERED_TTL_MS = 10 * 60_000;
const NO_ANSWER: chrome.webRequest.BlockingResponse = {};

function prune(): void {
  const cutoff = Date.now() - ANSWERED_TTL_MS;
  for (const [id, at] of answered) if (at < cutoff) answered.delete(id);
}

function supply(requestId: string, login: Login): chrome.webRequest.BlockingResponse {
  answered.set(requestId, Date.now());
  return { authCredentials: { username: login.login, password: login.password } };
}

async function decide(client: NativeClient, details: AuthDetails): Promise<chrome.webRequest.BlockingResponse> {
  prune();
  if (details.isProxy || answered.has(details.requestId)) return NO_ANSWER;
  const url = details.url;
  const origin = originOf(url);
  if (!origin) return NO_ANSWER;

  const settings = await loadSettings();
  if (!settings.fillHttpAuth || isUrlExcluded(settings, url).excluded) return NO_ANSWER;

  // Chrome gives the initiating origin, Firefox the initiating document's URL. Neither is set
  // for what the user typed or bookmarked.
  const initiator = details.initiator ?? details.originUrl;
  const sameSite = !initiator || originOf(initiator) === origin;
  if (details.type !== "main_frame" && !sameSite) return NO_ANSWER;

  const cap = await client.getCapabilities();
  if (!cap.connected || !cap.vaultUnlocked || !cap.associated) return NO_ANSWER;
  const logins = (await client.getLogins(url, "", true).catch(() => [])) as Login[];
  if (logins.length === 0) return NO_ANSWER;
  if (logins.length === 1 && sameSite) return supply(details.requestId, logins[0]);
  return choose(details, logins);
}

/** Opens the picker and waits for it. Closing it hands the sign-in back to the browser. */
function choose(details: AuthDetails, logins: Login[]): Promise<chrome.webRequest.BlockingResponse> {
  return new Promise((resolve) => {
    const id = crypto.randomUUID();
    const entry: PendingAuth = {
      url: details.url,
      host: new URL(details.url).host,
      realm: details.realm ?? "",
      logins,
      respond: (response) => {
        pending.delete(id);
        if (response.authCredentials) answered.set(details.requestId, Date.now());
        resolve(response);
        if (entry.windowId !== undefined) chrome.windows.remove(entry.windowId).catch(() => {});
      },
    };
    pending.set(id, entry);
    void openPicker(id, details.tabId).then((windowId) => {
      if (windowId === undefined) entry.respond(NO_ANSWER);
      else if (pending.has(id)) entry.windowId = windowId;
      else chrome.windows.remove(windowId).catch(() => {});
    });
  });
}

const PICKER_WIDTH = 380;
const PICKER_HEIGHT = 440;

async function openPicker(id: string, tabId: number): Promise<number | undefined> {
  let left: number | undefined;
  let top: number | undefined;
  if (tabId >= 0) {
    const tab = await chrome.tabs.get(tabId).catch(() => null);
    const win = tab ? await chrome.windows.get(tab.windowId).catch(() => null) : null;
    if (win?.left !== undefined && win.width !== undefined && win.top !== undefined) {
      left = Math.round(win.left + (win.width - PICKER_WIDTH) / 2);
      top = win.top + 80;
    }
  }
  const win = await chrome.windows.create({
    url: chrome.runtime.getURL(`http-auth.html?id=${encodeURIComponent(id)}`),
    type: "popup",
    width: PICKER_WIDTH,
    height: PICKER_HEIGHT,
    left,
    top,
    focused: true,
  }).catch(() => null);
  return win?.id;
}

export function installHttpAuth(client: NativeClient): void {
  const event = chrome.webRequest?.onAuthRequired;
  if (!event) return;
  const filter = { urls: ["http://*/*", "https://*/*"] };
  const answer = (details: AuthDetails) =>
    decide(client, details).catch(() => NO_ANSWER);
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
  chrome.windows.onRemoved.addListener((windowId) => {
    for (const p of pending.values()) {
      if (p.windowId === windowId) {
        p.windowId = undefined;
        p.respond(NO_ANSWER);
      }
    }
  });
}

/** Messages from the picker page (`http-auth.html`). */
export async function handleHttpAuthMessage(
  client: NativeClient,
  msg: Record<string, unknown>,
): Promise<unknown> {
  const p = pending.get(String(msg.id ?? ""));
  if (!p) return { gone: true };
  switch (msg.type) {
    case "http-auth-get": {
      // Rows like the popup's: icons and subtitles from the regular search.
      const res = await client.searchEntries({ url: p.url, filter: "suggested", limit: 100 })
        .catch(() => ({ entries: [] as EntrySummary[] }));
      const byId = new Map(res.entries.map((e) => [e.uuid, e]));
      const entries: EntrySummary[] = p.logins.map((l) => byId.get(l.uuid) ?? {
        uuid: l.uuid, title: l.name, username: l.login, subtitle: "", url: p.url, groupName: "",
        groupUuid: "", favorite: false, hasTotp: false, hasPasskey: false, iconId: null,
        customIconUuid: null, matchedForUrl: true,
      });
      const iconIds = [...new Set(entries.map((e) => e.iconId).filter((x): x is string => Boolean(x)))];
      const customIds = [...new Set(entries.map((e) => e.customIconUuid).filter((x): x is string => Boolean(x)))];
      const icons: IconBundle = await client.getIcons(iconIds, customIds)
        .catch(() => ({ builtin: {}, custom: {} }));
      return { host: p.host, realm: p.realm, entries, icons };
    }
    case "http-auth-choose": {
      const login = p.logins.find((l) => l.uuid === msg.uuid);
      if (!login) return { ok: false };
      p.respond({ authCredentials: { username: login.login, password: login.password } });
      return { ok: true };
    }
    case "http-auth-dismiss":
      p.respond(msg.cancel ? { cancel: true } : NO_ANSWER);
      return { ok: true };
    case "http-auth-ping":
      return { ok: true };
    default:
      return { error: "unknown" };
  }
}
