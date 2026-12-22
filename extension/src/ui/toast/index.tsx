import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { type PasskeyFallbackEnv, passkeyFallbackEnv } from "../../shared/browser-api";
import { t, tParts } from "../../shared/i18n";
import type { EntrySummary, PendingCredentialSave } from "../../shared/types";
import { EntryBadge } from "../components/EntryBadge";
import { IconCheck, IconEye, IconEyeOff, IconGlobe, IconPasskey, IconX, KpzLogoMark } from "../components/Icons";
import { postParent, useOverlay } from "../overlay";

type Toast =
  | { kind: "site-disabled"; host: string }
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
      <span class="kpz-field-label">{t("ext.toast.save_destination")}</span>
      <select class="kpz-select" value={target} onChange={(event) => onChange(event.currentTarget.value)}>
        <option value="">{t("ext.toast.create_new_passkey")}</option>
        {entries.map((entry) => (
          <option key={entry.uuid} value={entry.uuid}>
            {t("ext.toast.attach_passkey_to", {
              title: entry.title,
              username: entry.username || t("ext.toast.no_username"),
            })}
          </option>
        ))}
      </select>
    </label>
  );
}

function Close({ action }: { action: string }) {
  return <button class="kpz-icon-btn" title={t("common.close")} onClick={() => postParent({ action })}><IconX /></button>;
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
        <div class="kpz-field-card kpz-destinations" role="radiogroup" aria-label={t("ext.toast.save_destination")}>
          <label>
            <input type="radio" name="destination" checked={!target} onChange={() => setTarget("")} />
            {t("ext.toast.save_as_new")}
          </label>
          <div class="kpz-update-list">
            {entries.map(entry => (
              <label key={entry.uuid}>
                <input type="radio" name="destination" checked={target === entry.uuid} onChange={() => setTarget(entry.uuid)} />
                {badge(entry.title, 28)}
                <span class="kpz-grow">
                  <span class="kpz-ellipsis" title={entry.title}>{entry.title || t("common.untitled")}</span>
                  <span class="kpz-caption kpz-ellipsis kpz-disambig" title={entry.username}>{entry.username || t("ext.toast.no_username")}</span>
                </span>
                <span class="kpz-caption">{t("ext.toast.update")}</span>
              </label>
            ))}
          </div>
        </div>
      )}
      <div class="kpz-field-card">
        <label class="kpz-edit-field">
          {!entries.length && badge(title, 36)}
          <span class="kpz-grow">
            <span class="kpz-field-label">{t("field.title")}</span>
            <input class="kpz-save-title" value={title} onInput={(event) => edit({ title: event.currentTarget.value })} />
          </span>
        </label>
        <label class="kpz-edit-field">
          <span class="kpz-grow">
            <span class="kpz-field-label">{t("field.username")}</span>
            <input class="kpz-disambig" autoComplete="off" spellcheck={false} value={username} onInput={(event) => edit({ username: event.currentTarget.value })} />
          </span>
        </label>
        <div class="kpz-edit-field">
          <label class="kpz-grow">
            <span class="kpz-field-label">{target ? t("ext.toast.new_password") : t("field.password")}</span>
            {/* Literal `type`s: Preact's input typings are a union keyed on it. Same tag and
                position, so Preact keeps the one DOM node (and its focus) across toggles. */}
            {showPw
              ? <input class="kpz-mono" type="text" autoComplete="off" spellcheck={false} value={password}
                  onInput={(event) => setPassword(event.currentTarget.value)} />
              : <input class="kpz-mono" type="password" autoComplete="new-password" value={password}
                  onInput={(event) => setPassword(event.currentTarget.value)} />}
          </label>
          <button class="kpz-icon-btn" onClick={() => setShowPw(!showPw)} title={showPw ? t("ext.detail.hide_password") : t("ext.detail.reveal_password")}>
            {showPw ? <IconEyeOff /> : <IconEye />}
          </button>
        </div>
      </div>
      {state === "failed" && <div role="alert">{t("ext.toast.save_failed")}</div>}
      <div class="kpz-actions">
        <button class="kpz-btn kpz-btn-ghost" disabled={busy} onClick={dismiss}>{t("ext.toast.not_now")}</button>
        <button class="kpz-btn kpz-btn-primary" disabled={busy || !title.trim() || !password} onClick={() => {
          setState("busy");
          postParent({ action: "save-entry", uuid: target || undefined, title, username, password, url: target ? "" : pending.url });
        }}>{target ? t("ext.toast.update_item") : entries.length ? t("ext.toast.save_as_new") : t("common.save")}</button>
      </div>
    </div>
  );
}

const PASSKEY_FALLBACK_KEY = {
  windows: "ext.toast.save_elsewhere_windows",
  macos: "ext.toast.save_elsewhere_macos",
  "linux-browser": "ext.toast.save_elsewhere_browser",
  "linux-security-key": "ext.toast.save_elsewhere_security_key",
} as const satisfies Record<PasskeyFallbackEnv, string>;

function Passkey({ rpName, rpId, username, existingEntries = [] }: Extract<Toast, { kind: "passkey-register" }>) {
  const [target, setTarget] = useState(() => existingEntries.find((entry) =>
    username && entry.username.toLowerCase() === username.toLowerCase(),
  )?.uuid ?? "");
  const cancel = () => postParent({ action: "passkey-cancel" });
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing) cancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return (
    <div class="kpz-toast-card">
      <header class="kpz-heading"><KpzLogoMark size={21} /> {t("ext.toast.save_passkey_title")} <Close action="passkey-cancel" /></header>
      <div class="kpz-passkey">
        <span class="kpz-passkey-icon"><IconPasskey size={17} /></span>
        <div>
          <strong>{rpName}</strong>
          <div class="kpz-caption">{rpId}</div>
          <div class="kpz-disambig">{username}</div>
        </div>
      </div>
      <PasskeyDestination entries={existingEntries} target={target} onChange={setTarget} />
      <p class="kpz-passkey-fallback">
        <button class="kpz-inline-link" onClick={() => postParent({ action: "passkey-fallback" })}>
          {t(PASSKEY_FALLBACK_KEY[passkeyFallbackEnv()])}
        </button>
      </p>
      <div class="kpz-actions">
        <button class="kpz-btn" onClick={cancel}>{t("common.cancel")}</button>
        <button class="kpz-btn kpz-btn-primary" onClick={() => postParent({ action: "passkey-confirm", targetEntryUuid: target })}>
          {t("ext.toast.save_passkey")}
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
  const messageKey = done
    ? (result ? "ext.toast.add_url_added" : "ext.toast.add_url_exists")
    : "ext.toast.add_url_prompt";
  return (
    <div class="kpz-toast-card kpz-undo">
      <span class="kpz-passkey-icon">{done ? <IconCheck size={16} /> : <IconGlobe size={16} />}</span>
      <span class="kpz-grow">
        {tParts(messageKey, { host: <strong>{host}</strong>, title })}
      </span>
      {!done && (
        <button class="kpz-btn kpz-btn-primary kpz-compact" disabled={busy} onClick={() => {
          setBusy(true);
          postParent({ action: "add-url", uuid, url });
        }}>{t("common.add")}</button>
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
    if (toast?.kind !== "site-disabled") return;
    const timer = setTimeout(() => postParent({ action: "close" }), 4500);
    return () => clearTimeout(timer);
  }, [toast]);

  switch (toast?.kind) {
    case "save-credential": return <Credential key={id} pending={toast.pending} dark={dark} state={saveState} setState={setSaveState} />;
    case "passkey-register": return <Passkey key={id} {...toast} />;
    case "add-url": return <AddUrl key={id} {...toast} result={addResult} />;
    case "site-disabled": return (
      <div class="kpz-toast-card kpz-undo">
        <KpzLogoMark />
        <span class="kpz-grow">{tParts("ext.popup.disabled_on_host_toast", { host: <strong>{toast.host}</strong> })}</span>
        <button class="kpz-btn kpz-compact" onClick={() => postParent({ action: "undo-disable-site", host: toast.host })}>{t("ext.toast.undo")}</button>
        <Close action="close" />
      </div>
    );
    default: return null;
  }
}

render(<ToastApp />, document.getElementById("root")!);
