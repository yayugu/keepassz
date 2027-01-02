import { normalizeHost } from "../shared/storage";
import type { GeneratedRecord } from "../shared/types";

const KEY = "kpz_generated_history";
const MAX_RECORDS = 50;

let writeQueue: Promise<unknown> = Promise.resolve();

function updateHistorySerialized(
  updater: (list: GeneratedRecord[]) => GeneratedRecord[],
): Promise<GeneratedRecord[]> {
  const run = writeQueue.then(async () => {
    const next = updater(await loadGeneratedHistory()).slice(0, MAX_RECORDS);
    await chrome.storage.session.set({ [KEY]: next });
    return next;
  });
  writeQueue = run.catch(() => {});
  return run;
}

export async function loadGeneratedHistory(): Promise<GeneratedRecord[]> {
  const data = await chrome.storage.session.get(KEY);
  const list = data[KEY];
  return Array.isArray(list) ? (list as GeneratedRecord[]) : [];
}

export function recordGenerated(password: string, url: string, action: "copied" | "filled") {
  const now = Date.now();
  return updateHistorySerialized((list) => {
    const prev = list.find((r) => r.password === password);
    const host = /^https?:/i.test(url) ? normalizeHost(url) : "";
    const firstUsedHost = prev?.host || host;
    const record: GeneratedRecord = prev
      ? { ...prev, host: firstUsedHost, usedAt: now, filled: prev.filled || action === "filled" }
      : { password, host, createdAt: now, usedAt: now, filled: action === "filled" };
    return [record, ...list.filter((r) => r !== prev)];
  });
}

export async function markGeneratedSaved(password: string, entryUuid: string): Promise<void> {
  if (!password) return;
  const list = await loadGeneratedHistory();
  if (!list.some((r) => r.password === password && r.savedUuid !== entryUuid)) return;
  await updateHistorySerialized((cur) =>
    cur.map((r) => (r.password === password ? { ...r, savedUuid: entryUuid } : r)),
  );
}

export function removeGenerated(password: string) {
  return updateHistorySerialized((list) => list.filter((r) => r.password !== password));
}

export function clearGenerated() {
  return updateHistorySerialized(() => []);
}
