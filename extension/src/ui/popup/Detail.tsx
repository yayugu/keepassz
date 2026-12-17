import type { ComponentChildren } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { sendBg } from "../../shared/browser-api";
import type { EntryDetail, IconBundle } from "../../shared/types";
import { EntryBadge } from "../components/EntryBadge";
import { Countdown, Password } from "../components/Entry";
import { IconCopy, IconEye, IconEyeOff, IconPasskey, IconPopout } from "../components/Icons";
import { fieldTypography, strengthStyle } from "./presentation";

// The primary action floats over the value. A separate button keeps secondary
// actions keyboard accessible without nesting controls or reflowing long values.
function Field({ label, children, onClick, action = "Copy", idle, secondary, persistent, trailing }: {
  label: string;
  children: ComponentChildren;
  onClick?: () => void;
  action?: string;
  idle?: ComponentChildren;
  secondary?: ComponentChildren;
  persistent?: boolean;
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
          {idle}
          <span class="kpz-copy-hint">{action}</span>
        </button>
      ) : <div class="kpz-field">{content}</div>}
      {secondary && <div class={`kpz-field-secondary ${persistent ? "persistent" : ""}`}>{secondary}</div>}
      {trailing}
    </div>
  );
}

function Website({ url, index, onCopy }: { url: string; index: number; onCopy: () => void }) {
  const pos = url.indexOf("://");
  const split = pos >= 0 ? pos + 3 : 0;
  const target = split ? url : `https://${url}`;
  const open = /^https?:\/\//i.test(target) ? () => void chrome.tabs.create({ url: target }) : undefined;
  return (
    <Field label={index ? `Website ${index + 1}` : "Website"} action={open ? "Open" : "Copy"}
      onClick={open ?? onCopy}
      secondary={open && (
        <button class="kpz-icon-btn" title="Copy URL" onClick={onCopy}><IconCopy size={17} /></button>
      )}>
      <span class="kpz-ellipsis" title={url}>
        <span class="kpz-muted">{url.slice(0, split)}</span><span class="kpz-link">{url.slice(split)}</span>
      </span>
    </Field>
  );
}

function Note({ label, value, onCopy }: { label: string; value: string; onCopy: () => void }) {
  return (
    <div class="kpz-field-card kpz-notes">
      <div class="kpz-field-label">{label}</div>
      <button class="kpz-icon-btn" title={`Copy ${label}`} onClick={onCopy}><IconCopy size={17} /></button>
      <div>{value}</div>
    </div>
  );
}

/**
 * Keeps the title untruncated wherever possible: the header actions stay beside the title only
 * while it fits there in at most two lines without breaking a word; otherwise they move to a
 * right-aligned row below it, and the full-width title is clamped to two lines as a last resort.
 * CSS can't wrap a flex item on another item's line count, so the inline layout is measured
 * (forced synchronously, never painted) and the header is marked `data-stacked` when it overflows.
 */
function useStackedHeader(title: string | undefined, hasFill: boolean) {
  const headerRef = useRef<HTMLElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  useLayoutEffect(() => {
    const header = headerRef.current;
    const heading = titleRef.current;
    if (!header || !heading) return;
    const measure = () => {
      delete header.dataset.stacked;
      const overflows = heading.scrollHeight > heading.clientHeight + 1 || heading.scrollWidth > heading.clientWidth + 1;
      if (overflows) header.dataset.stacked = "";
    };
    measure();
    // The header's width doesn't depend on its contents, so re-measuring can't feed back into it.
    const observer = new ResizeObserver(measure);
    observer.observe(header);
    void document.fonts?.ready.then(measure);
    return () => observer.disconnect();
  }, [title, hasFill]);
  return { headerRef, titleRef };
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
  const { headerRef, titleRef } = useStackedHeader(entry?.title, Boolean(onFill));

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
          customTile: res.icons.customTile ?? icons.customTile,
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
  const { username, hasPassword, passwordStrength, totp, passkey, customFields } = entry;
  const rating = passwordStrength && strengthStyle[passwordStrength];
  const urls = [entry.url, ...(entry.additionalUrls ?? [])].filter(Boolean);
  const fields = customFields.filter((field) => field.protected || !field.value.includes("\n"));
  const notes = customFields.filter((field) => !field.protected && field.value.includes("\n"));
  return (
    <section class="kpz-detail">
      <header ref={headerRef} class="kpz-detail-header">
        <div class="kpz-entry-identity">
          <EntryBadge {...entry} dark={dark} icons={assets} size={48} />
          <h1 ref={titleRef} title={entry.groupName ? `${entry.title} · ${entry.groupName}` : entry.title}>{entry.title}</h1>
        </div>
        <div class="kpz-detail-actions">
          {onFill && <button class="kpz-btn kpz-btn-primary" onClick={onFill}>Autofill</button>}
          <button class="kpz-icon-btn" title="Open in KeePassZ" onClick={async () => {
            await sendBg({ type: "open-entry", uuid });
            window.close();
          }}>
            <IconPopout size={17} />
          </button>
        </div>
      </header>
      {(username || hasPassword || totp) && (
        <div class="kpz-field-card">
          {username && (
            <Field label="Username" onClick={() => copy(username, "Username copied")}>
              <span class="kpz-disambig kpz-ellipsis" title={username}>{username}</span>
            </Field>
          )}
          {hasPassword && (
            <Field
              label="Password"
              onClick={() => void withPassword((pw) => copy(pw, "Password copied"))}
              idle={revealed === null && rating && (
                <span class="kpz-strength kpz-caption">
                  {passwordStrength}<span style={{ borderColor: rating.color }} />
                </span>
              )}
              persistent={revealed !== null || !rating}
              secondary={
                <button class="kpz-icon-btn" title={revealed === null ? "Reveal password" : "Hide password"}
                  onClick={() => revealed === null ? void withPassword(setRevealed) : setRevealed(null)}>
                  {revealed === null ? <IconEye size={18} /> : <IconEyeOff size={18} />}
                </button>
              }
            >
              {revealed === null ? "••••••••••" : <Password value={revealed} />}
            </Field>
          )}
          {totp && (
            <Field label="One-Time Password" onClick={() => copy(totp.code, "One-time password copied")}
              trailing={<Countdown remaining={totp.remainingSecs} period={totp.periodSecs} />}>
              <span class="kpz-code kpz-tabular">{totp.formatted}</span>
            </Field>
          )}
        </div>
      )}
      {fields.length > 0 && (
        <div class="kpz-field-card">
          {fields.map((field, i) => (
            <Field key={i} label={field.name} onClick={!field.protected && field.value
              ? () => copy(field.value, `${field.name} copied`) : undefined}>
              <span class={fieldTypography(field)}>{field.protected ? "••••••••••" : field.value || "—"}</span>
            </Field>
          ))}
        </div>
      )}
      {urls.length > 0 && (
        <div class="kpz-websites">
          {urls.map((url, index) => (
            <Website key={index} url={url} index={index} onCopy={() => copy(url, "URL copied")} />
          ))}
        </div>
      )}
      {passkey && (
        <div class="kpz-passkey">
          <span class="kpz-passkey-icon"><IconPasskey size={16} /></span>
          <div class="kpz-grow">
            <span class="kpz-field-label">Passkey</span>
            <span class="kpz-ellipsis">{passkey.username || "Passkey"}</span>
            <div class="kpz-caption kpz-ellipsis">{passkey.rpId}</div>
          </div>
        </div>
      )}
      {notes.map(({ name, value }, i) => (
        <Note key={i} label={name} value={value} onCopy={() => copy(value, `${name} copied`)} />
      ))}
      {entry.notes && <Note label="Notes" value={entry.notes} onCopy={() => copy(entry.notes, "Notes copied")} />}
    </section>
  );
}
