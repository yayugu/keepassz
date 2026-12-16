import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import type { EntrySummary, PendingCredentialSave } from "../../shared/types";
import { IconCheck, IconEye, IconEyeOff, IconGlobe, IconPasskey, IconX, KpzLogoMark } from "../components/Icons";
import { postParent, useOverlay } from "../overlay";

type Toast =
  | { kind: "undo-hide"; rule: string }
  | { kind: "save-credential"; pending: PendingCredentialSave }
  | { kind: "passkey-register"; rpName: string; rpId: string; username: string; existingEntries: EntrySummary[] }
  | { kind: "add-url"; uuid: string; title: string; host: string; url: string };

function Destination({ entries, target, onChange, passkey = false }: {
  entries: Pick<EntrySummary, "uuid" | "title" | "username">[];
  target: string;
  onChange: (uuid: string) => void;
  passkey?: boolean;
}) {
  if (!entries.length) return null;
  return (
    <label>
      <span class="kpz-field-label">Save destination</span>
      <select class="kpz-select" value={target} onChange={(event) => onChange(event.currentTarget.value)}>
        <option value="">{passkey ? "Create new passkey entry" : "Save as new login"}</option>
        {entries.map((entry) => (
          <option key={entry.uuid} value={entry.uuid}>
            {passkey ? "Attach to" : "Update"}: {entry.title} ({entry.username || "no user"})
          </option>
        ))}
      </select>
    </label>
  );
}

function Close({ action }: { action: string }) {
  return <button class="kpz-icon-btn" title="Close" onClick={() => postParent({ action })}><IconX /></button>;
}

function Credential({ pending }: { pending: PendingCredentialSave }) {
  const [title, setTitle] = useState(pending.existingTitle || pending.title);
  const [username, setUsername] = useState(pending.username);
  const [password, setPassword] = useState(pending.password);
  const [target, setTarget] = useState(pending.existingUuid ?? "");
  const [showPw, setShowPw] = useState(false);
  const entries = pending.existingEntries ?? [];
  return (
    <div class="kpz-toast-card">
      <header class="kpz-heading">
        <KpzLogoMark size={21} /> {target ? "Update password in KeePassZ?" : "Save login to KeePassZ?"}
        <Close action="dismiss-save" />
      </header>
      <Destination entries={entries} target={target} onChange={(uuid) => {
        setTarget(uuid);
        setTitle(entries.find((entry) => entry.uuid === uuid)?.title ?? pending.title);
      }} />
      <div class="kpz-field-card">
        <label class="kpz-edit-field">
          <span class="kpz-grow">
            <span class="kpz-field-label">Title</span>
            <input value={title} onInput={(event) => setTitle(event.currentTarget.value)} />
          </span>
        </label>
        <label class="kpz-edit-field">
          <span class="kpz-grow">
            <span class="kpz-field-label">Username</span>
            <input class="kpz-disambig" value={username} onInput={(event) => setUsername(event.currentTarget.value)} />
          </span>
        </label>
        <div class="kpz-edit-field">
          <label class="kpz-grow">
            <span class="kpz-field-label">Password</span>
            {/* Literal `type`s: Preact's input typings are a union keyed on it. Same tag and
                position, so Preact keeps the one DOM node (and its focus) across toggles. */}
            {showPw
              ? <input class="kpz-mono" type="text" value={password}
                  onInput={(event) => setPassword(event.currentTarget.value)} />
              : <input class="kpz-mono" type="password" value={password}
                  onInput={(event) => setPassword(event.currentTarget.value)} />}
          </label>
          <button class="kpz-icon-btn" onClick={() => setShowPw(!showPw)} title={showPw ? "Hide password" : "Reveal password"}>
            {showPw ? <IconEyeOff /> : <IconEye />}
          </button>
        </div>
      </div>
      <div class="kpz-actions">
        <button class="kpz-btn kpz-btn-ghost" onClick={() => postParent({ action: "never-site" })}>Never on This Site</button>
        <button class="kpz-btn kpz-btn-primary" onClick={() => postParent({
          action: "save-entry", uuid: target || undefined, title, username, password, url: pending.url,
        })}>{target ? "Update" : "Save"}</button>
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
      <Destination entries={existingEntries} target={target} onChange={setTarget} passkey />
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
  useOverlay((msg) => {
    if (msg.type === "kpz-add-url-result") {
      setAddResult(Boolean(msg.added));
      return;
    }
    if (msg.type !== "kpz-toast-show") return;
    setId((prev) => prev + 1);
    setAddResult(null);
    setToast(msg as unknown as Toast);
  });
  useEffect(() => {
    if (toast?.kind !== "undo-hide") return;
    const timer = setTimeout(() => postParent({ action: "close" }), 4500);
    return () => clearTimeout(timer);
  }, [toast]);

  switch (toast?.kind) {
    case "save-credential": return <Credential key={id} pending={toast.pending} />;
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
