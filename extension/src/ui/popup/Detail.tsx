import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { sendBg } from "../../shared/browser-api";
import type { EntryDetail, IconBundle } from "../../shared/types";
import { EntryBadge } from "../components/EntryBadge";
import { Countdown, Password } from "../components/Entry";
import { IconEye, IconEyeOff, IconFingerprint, IconPopout } from "../components/Icons";

function Field({ label, children, onClick, action = "Copy", trailing }: {
  label: string;
  children: ComponentChildren;
  onClick?: () => void;
  action?: string;
  trailing?: ComponentChildren;
}) {
  const content = (
    <span class="kpz-grow">
      <span class="kpz-field-label">{label}</span>
      <span class="kpz-field-value">{children}</span>
    </span>
  );
  return (
    <div class="kpz-field-row">
      {onClick ? (
        <button class="kpz-field" title={`${action} ${label}`} onClick={onClick}>
          {content}
          <span class="kpz-copy-hint">{action}</span>
        </button>
      ) : <div class="kpz-field">{content}</div>}
      {trailing}
    </div>
  );
}

function Website({ url }: { url: string }) {
  const pos = url.indexOf("://");
  const split = pos >= 0 ? pos + 3 : 0;
  return (
    <Field label="Website" action="Open" onClick={() => void chrome.tabs.create({ url })}>
      <span class="kpz-muted">{url.slice(0, split)}</span><span class="kpz-link">{url.slice(split)}</span>
    </Field>
  );
}

// Keyed by UUID so changing selection resets scroll, reveal state and in-flight requests.
export function Detail({ uuid, icons, dark, onFill, copy }: {
  uuid: string;
  icons: IconBundle;
  dark: boolean;
  onFill?: () => void;
  copy: (text: string, message: string) => void;
}) {
  const [entry, setEntry] = useState<EntryDetail | null>(null);
  const [assets, setAssets] = useState<IconBundle>(icons);
  const [revealed, setRevealed] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    let timer: ReturnType<typeof setInterval> | undefined;
    const refresh = async () => {
      const res = await sendBg<{ entry: EntryDetail; icons?: IconBundle }>({
        type: "get-entry", uuid, includeSecret: false,
      });
      if (cancelled || !res.entry) return;
      setEntry(res.entry);
      if (res.icons) {
        setAssets({
          builtin: { ...icons.builtin, ...res.icons.builtin },
          custom: { ...icons.custom, ...res.icons.custom },
        });
      }
      if (!res.entry.totp) return;
      const expires = Date.now() + res.entry.totp.remainingSecs * 1000;
      timer = setInterval(() => {
        const remainingSecs = Math.ceil((expires - Date.now()) / 1000);
        if (remainingSecs <= 0) {
          clearInterval(timer);
          void refresh().catch(() => setEntry(null));
          return;
        }
        setEntry((prev) => prev?.totp ? { ...prev, totp: { ...prev.totp, remainingSecs } } : prev);
      }, 1000);
    };
    void refresh().catch(() => setEntry(null));
    return () => {
      cancelled = true;
      clearInterval(timer);
    };
  }, [uuid]);

  const withPassword = async (action: (password: string) => void) => {
    const res = await sendBg<{ entry: EntryDetail }>({ type: "get-entry", uuid, includeSecret: true });
    if (res.entry?.password) action(res.entry.password);
  };

  if (!entry) return null;
  const { username, hasPassword, totp, passkey, customFields } = entry;
  return (
    <section class="kpz-detail">
      <header class="kpz-detail-header">
        <EntryBadge {...entry} dark={dark} icons={assets} size={48} />
        <div class="kpz-grow">
          <h1 class="kpz-ellipsis" title={entry.title}>{entry.title}</h1>
          {entry.groupName && <div class="kpz-caption kpz-ellipsis">{entry.groupName}</div>}
        </div>
        {onFill && <button class="kpz-btn kpz-btn-primary" onClick={onFill}>Autofill</button>}
        <button
          class="kpz-icon-btn"
          title="Open in KeePassZ"
          onClick={async () => {
            await sendBg({ type: "open-entry", uuid });
            window.close();
          }}
        >
          <IconPopout size={16} />
        </button>
      </header>
      {(username || hasPassword || totp) && (
        <div class="kpz-field-card">
          {username && (
            <Field label="Username" onClick={() => copy(username, "Username copied")}>
              <span class="kpz-disambig">{username}</span>
            </Field>
          )}
          {hasPassword && (
            <Field
              label="Password"
              onClick={() => void withPassword((pw) => copy(pw, "Password copied"))}
              trailing={
                <button
                  class="kpz-icon-btn"
                  title={revealed === null ? "Reveal password" : "Hide password"}
                  onClick={() => revealed === null ? void withPassword(setRevealed) : setRevealed(null)}
                >
                  {revealed === null ? <IconEye /> : <IconEyeOff />}
                </button>
              }
            >
              {revealed === null ? "••••••••••" : <Password value={revealed} />}
            </Field>
          )}
          {totp && (
            <Field
              label="One-Time Password"
              onClick={() => copy(totp.code, "One-time password copied")}
              trailing={<Countdown remaining={totp.remainingSecs} period={totp.periodSecs} />}
            >
              <span class="kpz-code kpz-tabular">{totp.formatted}</span>
            </Field>
          )}
        </div>
      )}
      {entry.url && <Website url={entry.url} />}
      {passkey && (
        <div class="kpz-passkey">
          <span class="kpz-passkey-icon"><IconFingerprint size={17} /></span>
          <div>
            <span class="kpz-field-label">Passkey</span>
            <span class="kpz-disambig">{passkey.username || passkey.rpId}</span>
            {passkey.username && <div class="kpz-caption">{passkey.rpId}</div>}
          </div>
        </div>
      )}
      {customFields.length > 0 && (
        <div class="kpz-field-card">
          {customFields.map(({ name, value, protected: hidden }, i) => (
            <Field key={i} label={name} onClick={!hidden && value ? () => copy(value, `${name} copied`) : undefined}>
              <span class="kpz-disambig">{hidden ? "••••••••••" : value}</span>
            </Field>
          ))}
        </div>
      )}
      {entry.notes && (
        <div class="kpz-field-card kpz-notes">
          <Field label="Notes">{entry.notes}</Field>
        </div>
      )}
    </section>
  );
}
