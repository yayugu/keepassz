/** HTTP authentication pauses navigation until the user signs in, cancels or hands off. */
import { isUrlExcluded, loadSettings } from "../shared/storage";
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

const pending = new Map<string, PendingAuth>();
// A second challenge for a request we already answered must not open another dialog.
const answered = new Set<string>();
// Manual sign-in belongs to the browser until it loads a document. Chrome can finish the
// original 401 request before showing its dialog, then reload to display the 401 body.
const manual = new Map<number, Pick<AuthDetails, "url" | "scheme" | "realm">>();

export function finishHttpAuthNavigation(tabId: number): void {
  manual.delete(tabId);
}

const USE_BROWSER: Response = {};
const CANCEL: Response = { cancel: true };

function pickerUrl(id: string): string {
  return chrome.runtime.getURL(`http-auth.html?id=${encodeURIComponent(id)}`);
}

async function candidates(client: NativeClient, url: string): Promise<EntrySummary[]> {
  const settings = await loadSettings();
  if (!settings.fillHttpAuth || isUrlExcluded(settings, url).excluded) return [];
  const { entries } = await client.searchEntries({ url, filter: "http-auth", limit: 200 });
  return entries.filter((e) => e.matchedForUrl);
}

async function decide(client: NativeClient, details: AuthDetails): Promise<Response> {
  const { requestId, tabId, scheme, url } = details;
  if (details.isProxy || details.type !== "main_frame" || tabId < 0
    || !/^(basic|digest)$/i.test(scheme)) return USE_BROWSER;
  if (answered.has(requestId)) return CANCEL;
  const handoff = manual.get(tabId);
  if (handoff && handoff.url === url && handoff.scheme === scheme && handoff.realm === details.realm) {
    return USE_BROWSER;
  }
  manual.delete(tabId);

  const entries = await candidates(client, url);
  if (!entries.length) return USE_BROWSER;
  const tab = await chrome.tabs.get(tabId);
  if (!tab.active) return USE_BROWSER;
  const win = await chrome.windows.get(tab.windowId);
  if (!win.focused) return USE_BROWSER;

  return new Promise((resolve) => {
    const id = crypto.randomUUID();
    const timeout = setTimeout(() => entry.respond(CANCEL), 90_000);
    const entry: PendingAuth = {
      details, entries,
      respond: (response) => {
        if (!pending.delete(id)) return;
        clearTimeout(timeout);
        if (response.authCredentials || response.cancel) answered.add(requestId);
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
  const width = 380;
  // Approximate browser decorations; the picker adjusts to its actual content after layout.
  const height = 220 + Math.min(count - 1, 4) * 60;
  const left = win.left !== undefined && win.width !== undefined
    ? Math.round(win.left + (win.width - width) / 2) : undefined;
  const top = win.top !== undefined ? win.top + 80 : undefined;
  const popup = await chrome.windows.create({ url: pickerUrl(id), type: "popup", width, height, left, top, focused: true });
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
    answered.delete(requestId);
    if (statusCode !== 401) manual.delete(tabId);
  };
  chrome.webRequest.onCompleted.addListener(done, filter);
  chrome.webRequest.onErrorOccurred.addListener(done, filter);
  chrome.tabs.onRemoved.addListener((tabId) => {
    manual.delete(tabId);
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
        // Recheck site permissions and HTTP eligibility before fetching just the chosen password.
        const current = await candidates(client, url);
        if (!pending.has(id) || !current.some((e) => e.uuid === selected.uuid && e.username === selected.username)) {
          return { ok: false };
        }
        const entry = await client.getEntry(selected.uuid, true, url);
        if (!entry.matchesUrl || entry.username !== selected.username || typeof entry.password !== "string") {
          return { ok: false };
        }
        response = { authCredentials: { username: entry.username, password: entry.password } };
        return { ok: true };
      } finally {
        // No-op if the user canceled or the vault locked during either lookup.
        p.respond(response);
      }
    }
    case "http-auth-dismiss":
      if (msg.cancel === false) {
        manual.set(p.details.tabId, { url, scheme, realm: p.details.realm });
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
