import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { sendBg } from "../../shared/browser-api";
import { customFieldDisplayLabel, strengthLabel, t } from "../../shared/i18n";
import type { EntryDetail, IconBundle } from "../../shared/types";
import { EntryBadge } from "../components/EntryBadge";
import { Countdown, Password } from "../components/Entry";
import { IconCopy, IconEye, IconEyeOff, IconPasskey } from "../components/Icons";
import { fieldTypography, strengthStyle } from "./presentation";

// The primary action floats over the value. A separate button keeps secondary
// actions keyboard accessible without nesting controls or reflowing long values.
function Field({ label, children, onClick, action, actionTitle, idle, secondary, persistent, trailing }: {
  label: string;
  children: ComponentChildren;
  onClick?: () => void;
  action?: string;
  actionTitle?: string;
  idle?: ComponentChildren;
  secondary?: ComponentChildren;
  persistent?: boolean;
  trailing?: ComponentChildren;
}) {
  const actionLabel = action ?? t("common.copy");
  const title = actionTitle ?? t("ext.detail.copy_field_tooltip", { label });
  const content = (
    <span class="kpz-grow">
      <span class="kpz-field-label">{label}</span>
      <span class="kpz-field-value">{children}</span>
    </span>
  );
  return (
    <div class="kpz-field-row">
      {onClick ? (
        <button class="kpz-field" title={title} onClick={onClick}>
          {content}
          {idle}
          <span class="kpz-copy-hint">{actionLabel}</span>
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
  const label = index ? t("ext.detail.website_numbered", { index: index + 1 }) : t("field.website");
  return (
    <Field label={label} action={open ? t("common.open") : t("common.copy")}
      actionTitle={open ? t("ext.detail.open_field_tooltip", { label }) : t("ext.detail.copy_field_tooltip", { label })}
      onClick={open ?? onCopy}
      secondary={open && (
        <button class="kpz-icon-btn" title={t("ext.detail.copy_url")} onClick={onCopy}><IconCopy size={17} /></button>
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
      <button class="kpz-icon-btn" title={t("ext.detail.copy_field_tooltip", { label })} onClick={onCopy}><IconCopy size={17} /></button>
      <div>{value}</div>
    </div>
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
      <div class="kpz-detail-toolbar">
        <button class="kpz-btn kpz-compact" title={t("ext.detail.open_in_app_tooltip")} onClick={async () => {
          await sendBg({ type: "open-entry", uuid });
          window.close();
        }}>{t("ext.detail.open_in_app")}</button>
        {onFill && <button class="kpz-btn kpz-btn-accent kpz-compact" onClick={onFill}>{t("ext.detail.autofill")}</button>}
      </div>
      <header class="kpz-entry-identity">
        <EntryBadge {...entry} dark={dark} icons={assets} size={48} />
        <h1 title={entry.groupName ? `${entry.title} · ${entry.groupName}` : entry.title}>{entry.title}</h1>
      </header>
      {(username || hasPassword || totp) && (
        <div class="kpz-field-card">
          {username && (
            <Field label={t("field.username")} onClick={() => copy(username, t("ext.detail.username_copied"))}>
              <span class="kpz-disambig kpz-ellipsis" title={username}>{username}</span>
            </Field>
          )}
          {hasPassword && (
            <Field
              label={t("field.password")}
              onClick={() => void withPassword((pw) => copy(pw, t("ext.detail.password_copied")))}
              idle={revealed === null && rating && passwordStrength && (
                <span class="kpz-strength kpz-caption">
                  {strengthLabel(passwordStrength)}<span style={{ borderColor: rating.color }} />
                </span>
              )}
              persistent={revealed !== null || !rating}
              secondary={
                <button class="kpz-icon-btn" title={revealed === null ? t("ext.detail.reveal_password") : t("ext.detail.hide_password")}
                  onClick={() => revealed === null ? void withPassword(setRevealed) : setRevealed(null)}>
                  {revealed === null ? <IconEye size={18} /> : <IconEyeOff size={18} />}
                </button>
              }
            >
              {revealed === null ? "••••••••••" : <Password value={revealed} />}
            </Field>
          )}
          {totp && (
            <Field label={t("field.otp")} onClick={() => copy(totp.code, t("ext.detail.otp_copied"))}
              trailing={<Countdown remaining={totp.remainingSecs} period={totp.periodSecs} />}>
              <span class="kpz-code kpz-tabular">{totp.formatted}</span>
            </Field>
          )}
        </div>
      )}
      {fields.length > 0 && (
        <div class="kpz-field-card">
          {fields.map((field, i) => {
            const displayLabel = customFieldDisplayLabel(field.name);
            return (
              <Field key={i} label={displayLabel} onClick={!field.protected && field.value
                ? () => copy(field.value, t("workspace.toast.copied", { label: displayLabel })) : undefined}>
                <span class={fieldTypography(field)}>{field.protected ? "••••••••••" : field.value || "—"}</span>
              </Field>
            );
          })}
        </div>
      )}
      {urls.length > 0 && (
        <div class="kpz-websites">
          {urls.map((url, index) => (
            <Website key={index} url={url} index={index} onCopy={() => copy(url, t("ext.detail.url_copied"))} />
          ))}
        </div>
      )}
      {passkey && (
        <div class="kpz-passkey">
          <span class="kpz-passkey-icon"><IconPasskey size={16} /></span>
          <div class="kpz-grow">
            <span class="kpz-field-label">{t("field.passkey")}</span>
            <span class="kpz-ellipsis">{passkey.username || t("field.passkey")}</span>
            <div class="kpz-caption kpz-ellipsis">{passkey.rpId}</div>
          </div>
        </div>
      )}
      {notes.map(({ name, value }, i) => {
        const displayLabel = customFieldDisplayLabel(name);
        return (
          <Note key={i} label={displayLabel} value={value} onCopy={() => copy(value, t("workspace.toast.copied", { label: displayLabel }))} />
        );
      })}
      {entry.notes && <Note label={t("field.notes")} value={entry.notes} onCopy={() => copy(entry.notes, t("ext.detail.notes_copied"))} />}
    </section>
  );
}
