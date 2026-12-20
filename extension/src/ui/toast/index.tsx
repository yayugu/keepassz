import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import type { EntrySummary, PendingCredentialSave } from "../../shared/types";
import { EntryBadge } from "../components/EntryBadge";
import { IconCheck, IconEye, IconEyeOff, IconGlobe, IconPasskey, IconX, KpzLogoMark } from "../components/Icons";
import { postParent, useOverlay } from "../overlay";

type Toast =
  | { kind: "undo-hide"; rule: string }
  | { kind: "save-credential"; pending: PendingCredentialSave }
  | { kind: "passkey-register"; rpName: string; rpId: string; username: string; existingEntries: EntrySummary[] }
  | { kind: "add-url"; uuid: string; title: string; host: string; url: string };

function PasskeyDestination({ entries, target, onChange }: {
  entries: EntrySummary[];
  target: string;
  onChange: (uuid: string) => void;
}) {
  if (!entries.length) return null;
  return (
    <label>
      <span class="kpz-field-label">Save destination</span>
      <select class="kpz-select" value={target} onChange={(event) => onChange(event.currentTarget.value)}>
        <option value="">Create new passkey entry</option>
        {entries.map((entry) => (
          <option key={entry.uuid} value={entry.uuid}>
            Attach to: {entry.title} ({entry.username || "no user"})
          </option>
        ))}
      </select>
    </label>
  );
}

function Close({ action }: { action: string }) {
  return <button class="kpz-icon-btn" title="Close" onClick={() => postParent({ action })}><IconX /></button>;
}

type SaveState = "idle" | "busy" | "failed";

function Credential({ pending, dark, state, setState }: {
  pending: PendingCredentialSave;
  dark: boolean;
  state: SaveState;
  setState: (state: SaveState) => void;
}) {
  // Keep the suggested update visible beside “Save as new”, even in a long list.
  const [entries] = useState(() => [...(pending.existingEntries ?? [])].sort((a, b) =>
    Number(b.uuid === pending.existingUuid) - Number(a.uuid === pending.existingUuid)));
  const [target, setTarget] = useState(() => entries.find(e => e.uuid === pending.existingUuid)?.uuid ?? "");
  const [drafts, setDrafts] = useState(() => {
    const initial = new Map([["", { title: pending.title, username: pending.username }]]);
    for (const { uuid, title, username } of entries) initial.set(uuid, { title, username });
    return initial;
  });
  const { title, username } = drafts.get(target)!;
  const edit = (fields: { title?: string; username?: string }) =>
    setDrafts(prev => new Map(prev).set(target, { ...prev.get(target)!, ...fields }));
  const [password, setPassword] = useState(pending.password);
  const [showPw, setShowPw] = useState(false);
  const busy = state === "busy";
  const dismiss = () => postParent({ action: "dismiss-save" });
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing && !busy) dismiss();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy]);
  const badge = (name: string, size: number) => <EntryBadge title={name} size={size} dark={dark}
    iconId={pending.siteIcons?.siteIconId} icons={pending.siteIcons} />;
  return (
    <div class="kpz-toast-card kpz-save" inert={busy} aria-busy={busy}>
      <header class="kpz-heading">
        <KpzLogoMark size={20} /> KeePassZ
        <span class="kpz-grow kpz-caption kpz-ellipsis" title={pending.origin}>{new URL(pending.origin).host}</span>
      </header>
      {entries.length > 0 && (
        <div class="kpz-field-card kpz-destinations" role="radiogroup" aria-label="Save destination">
          <label>
            <input type="radio" name="destination" checked={!target} onChange={() => setTarget("")} />
            Save as new
          </label>
          <div class="kpz-update-list">
            {entries.map(entry => (
              <label key={entry.uuid}>
                <input type="radio" name="destination" checked={target === entry.uuid} onChange={() => setTarget(entry.uuid)} />
                {badge(entry.title, 28)}
                <span class="kpz-grow">
                  <span class="kpz-ellipsis" title={entry.title}>{entry.title || "Untitled"}</span>
                  <span class="kpz-caption kpz-ellipsis kpz-disambig" title={entry.username}>{entry.username || "No username"}</span>
                </span>
                <span class="kpz-caption">Update</span>
              </label>
            ))}
          </div>
        </div>
      )}
      <div class="kpz-field-card">
        <label class="kpz-edit-field">
          {!entries.length && badge(title, 36)}
          <span class="kpz-grow">
            <span class="kpz-field-label">Title</span>
            <input class="kpz-save-title" value={title} onInput={(event) => edit({ title: event.currentTarget.value })} />
          </span>
        </label>
        <label class="kpz-edit-field">
          <span class="kpz-grow">
            <span class="kpz-field-label">Username</span>
            <input class="kpz-disambig" autoComplete="off" spellcheck={false} value={username} onInput={(event) => edit({ username: event.currentTarget.value })} />
          </span>
        </label>
        <div class="kpz-edit-field">
          <label class="kpz-grow">
            <span class="kpz-field-label">{target ? "New password" : "Password"}</span>
            {/* Literal `type`s: Preact's input typings are a union keyed on it. Same tag and
                position, so Preact keeps the one DOM node (and its focus) across toggles. */}
            {showPw
              ? <input class="kpz-mono" type="text" autoComplete="off" spellcheck={false} value={password}
                  onInput={(event) => setPassword(event.currentTarget.value)} />
              : <input class="kpz-mono" type="password" autoComplete="new-password" value={password}
                  onInput={(event) => setPassword(event.currentTarget.value)} />}
          </label>
          <button class="kpz-icon-btn" onClick={() => setShowPw(!showPw)} title={showPw ? "Hide password" : "Reveal password"}>
            {showPw ? <IconEyeOff /> : <IconEye />}
          </button>
        </div>
      </div>
      {state === "failed" && <div role="alert">Couldn’t save. Check that KeePassZ is unlocked and try again.</div>}
      <div class="kpz-actions">
        <button class="kpz-btn kpz-btn-ghost" disabled={busy} onClick={dismiss}>Not now</button>
        <button class="kpz-btn kpz-btn-primary" disabled={busy || !title.trim() || !password} onClick={() => {
          setState("busy");
          postParent({ action: "save-entry", uuid: target || undefined, title, username, password, url: target ? "" : pending.url });
        }}>{target ? "Update login" : entries.length ? "Save as new" : "Save"}</button>
      </div>
    </div>
  );
}

function Passkey({ rpName, rpId, username, existingEntries = [] }: Extract<Toast, { kind: "passkey-register" }>) {
  const [target, setTarget] = useState(() => existingEntries.find((entry) =>
    username && entry.username.toLowerCase() === username.toLowerCase(),
  )?.uuid ?? "");
  return (
    <div class="kpz-toast-card">
      <header class="kpz-heading"><KpzLogoMark size={21} /> Save passkey to KeePassZ? <Close action="passkey-fallback" /></header>
      <div class="kpz-passkey">
        <span class="kpz-passkey-icon"><IconPasskey size={17} /></span>
        <div>
          <strong>{rpName}</strong>
          <div class="kpz-caption">{rpId}</div>
          <div class="kpz-disambig">{username}</div>
        </div>
      </div>
      <PasskeyDestination entries={existingEntries} target={target} onChange={setTarget} />
      <div class="kpz-actions">
        <button class="kpz-btn" onClick={() => postParent({ action: "passkey-fallback" })}>Use Browser</button>
        <button class="kpz-btn kpz-btn-primary" onClick={() => postParent({ action: "passkey-confirm", targetEntryUuid: target })}>
          Save Passkey
        </button>
      </div>
    </div>
  );
}

/** After filling a login on a site it is not saved for: remember the site in the entry. */
function AddUrl({ uuid, title, host, url, result }: Extract<Toast, { kind: "add-url" }> & { result: boolean | null }) {
  const [busy, setBusy] = useState(false);
  const done = result !== null;
  useEffect(() => {
    const timer = setTimeout(() => postParent({ action: "close" }), done ? 1800 : 12_000);
    return () => clearTimeout(timer);
  }, [done]);
  return (
    <div class="kpz-toast-card kpz-undo">
      <span class="kpz-passkey-icon">{done ? <IconCheck size={16} /> : <IconGlobe size={16} />}</span>
      <span class="kpz-grow">
        {done
          ? <>{result ? "Added" : "Already saved:"} <strong>{host}</strong> in “{title}”</>
          : <>Add <strong>{host}</strong> to “{title}”?</>}
      </span>
      {!done && (
        <button class="kpz-btn kpz-btn-primary kpz-compact" disabled={busy} onClick={() => {
          setBusy(true);
          postParent({ action: "add-url", uuid, url });
        }}>Add</button>
      )}
      <Close action="close" />
    </div>
  );
}

function ToastApp() {
  const [toast, setToast] = useState<Toast | null>(null);
  const [id, setId] = useState(0);
  const [addResult, setAddResult] = useState<boolean | null>(null);
  const [saveState, setSaveState] = useState<SaveState>("idle");
  const dark = useOverlay((msg) => {
    if (msg.type === "kpz-save-failed") {
      setSaveState("failed");
      return;
    }
    if (msg.type === "kpz-add-url-result") {
      setAddResult(Boolean(msg.added));
      return;
    }
    if (msg.type !== "kpz-toast-show") return;
    setId((prev) => prev + 1);
    setAddResult(null);
    setSaveState("idle");
    setToast(msg as unknown as Toast);
  });
  useEffect(() => {
    if (toast?.kind !== "undo-hide") return;
    const timer = setTimeout(() => postParent({ action: "close" }), 4500);
    return () => clearTimeout(timer);
  }, [toast]);

  switch (toast?.kind) {
    case "save-credential": return <Credential key={id} pending={toast.pending} dark={dark} state={saveState} setState={setSaveState} />;
    case "passkey-register": return <Passkey key={id} {...toast} />;
    case "add-url": return <AddUrl key={id} {...toast} result={addResult} />;
    case "undo-hide": return (
      <div class="kpz-toast-card kpz-undo">
        <KpzLogoMark />
        <span class="kpz-grow">Hidden on <strong>{toast.rule}</strong></span>
        <button class="kpz-btn kpz-compact" onClick={() => postParent({ action: "undo-hide", rule: toast.rule })}>Undo</button>
        <Close action="close" />
      </div>
    );
    default: return null;
  }
}

render(<ToastApp />, document.getElementById("root")!);
