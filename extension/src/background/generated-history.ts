import { normalizeHost } from "../shared/storage";
import type { GeneratedRecord } from "../shared/types";

/**
 * Generated passwords that left the generator (copied or filled), kept only until they are
 * saved to an entry or the browser quits: `storage.session` lives in memory, survives
 * service-worker restarts, is cleared on browser exit and is not exposed to content scripts.
 */

const KEY = "kpz_generated_history";
const MAX_RECORDS = 50;

let queue: Promise<unknown> = Promise.resolve();

/** Serializes read-modify-write cycles from concurrent messages. */
function mutate(fn: (list: GeneratedRecord[]) => GeneratedRecord[]): Promise<GeneratedRecord[]> {
  const run = queue.then(async () => {
    const next = fn(await loadGeneratedHistory()).slice(0, MAX_RECORDS);
    await chrome.storage.session.set({ [KEY]: next });
    return next;
  });
  queue = run.catch(() => {});
  return run;
}

export async function loadGeneratedHistory(): Promise<GeneratedRecord[]> {
  const data = await chrome.storage.session.get(KEY);
  const list = data[KEY];
  return Array.isArray(list) ? (list as GeneratedRecord[]) : [];
}

/** Records a use. A password used again keeps the site it was first used on. */
export function recordGenerated(password: string, url: string, action: "copied" | "filled") {
  const now = Date.now();
  return mutate((list) => {
    const prev = list.find((r) => r.password === password);
    const host = /^https?:/i.test(url) ? normalizeHost(url) : "";
    const record: GeneratedRecord = prev
      ? { ...prev, host: prev.host || host, usedAt: now, filled: prev.filled || action === "filled" }
      : { password, host, createdAt: now, usedAt: now, filled: action === "filled" };
    return [record, ...list.filter((r) => r !== prev)];
  });
}

/** Marks a password as saved once an entry holds it. */
export async function markGeneratedSaved(password: string, entryUuid: string): Promise<void> {
  if (!password) return;
  const list = await loadGeneratedHistory();
  if (!list.some((r) => r.password === password && r.savedUuid !== entryUuid)) return;
  await mutate((cur) => cur.map((r) => (r.password === password ? { ...r, savedUuid: entryUuid } : r)));
}

export function removeGenerated(password: string) {
  return mutate((list) => list.filter((r) => r.password !== password));
}

export function clearGenerated() {
  return mutate(() => []);
}
