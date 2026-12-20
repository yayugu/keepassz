import { useEffect, useMemo, useState } from "preact/hooks";
import { sendBg } from "../../shared/browser-api";
import { type FieldRules, type GeneratedPassword, type GeneratorOptions, generatePassword } from "../../shared/generator";
import { activeLocale, t } from "../../shared/i18n";
import type { GeneratedRecord } from "../../shared/types";
import { GeneratedPreview, GeneratorOptionsForm } from "../components/Generator";
import { IconArrowLeft, IconCheck, IconCopy, IconEye, IconEyeOff, IconFillArrow, IconX } from "../components/Icons";
import { splitGeneratedHistory, usedAgo } from "./presentation";

interface Props {
  options: GeneratorOptions;
  /** Requirements of the page's new-password field; `null` when there is nothing to fill. */
  rules: FieldRules | null;
  host: string;
  onOptions: (next: GeneratorOptions) => void;
  /** Copies to the clipboard; resolves `false` when that failed. The view records the use. */
  onCopy: (password: string) => Promise<boolean>;
  /** Fills the page; resolves `false` when nothing was filled. */
  onFill?: (password: string) => Promise<boolean>;
  onBack: () => void;
}

export function GeneratorView({ options, rules, host, onOptions, onCopy, onFill, onBack }: Props) {
  const [nonce, setNonce] = useState(0);
  const [history, setHistory] = useState<GeneratedRecord[]>([]);
  // A new password for every option change or refresh; it is recorded only once used.
  const result = useMemo(() => generatePassword(options, rules ?? {}), [options, rules, nonce]);

  const reload = () => sendBg<{ items: GeneratedRecord[] }>({ type: "get-generated-history" })
    .then((res) => setHistory(res.items ?? []))
    .catch(() => {});
  useEffect(() => { void reload(); }, []);

  const use = async (password: string, action: "copied" | "filled") => {
    const done = action === "filled" ? await onFill?.(password) : await onCopy(password);
    if (!done) return;
    await sendBg({ type: "record-generated", password, url: host ? `https://${host}/` : "", action }).catch(() => {});
    if (action === "filled") window.close();
    else await reload();
  };

  return (
    <main class="kpz-gen-view">
      <header class="kpz-topbar">
        <button class="kpz-icon-btn" title={t("common.back")} onClick={onBack} autoFocus><IconArrowLeft size={17} /></button>
        <h1 class="kpz-grow">{t("generator.title")}</h1>
      </header>
      <div class="kpz-panes">
        <GeneratorPane options={options} result={result} onOptions={onOptions}
          onRefresh={() => setNonce(nonce + 1)}
          onCopy={() => void use(result.password, "copied")}
          onFill={onFill ? () => void use(result.password, "filled") : undefined} />
        <HistoryPane items={history} host={host}
          onCopy={(pw) => void use(pw, "copied")}
          onFill={onFill ? (pw) => void use(pw, "filled") : undefined}
          onRemove={(pw) => void sendBg<{ items: GeneratedRecord[] }>({ type: "remove-generated", password: pw })
            .then((res) => setHistory(res.items ?? []))}
          onClear={() => void sendBg<{ items: GeneratedRecord[] }>({ type: "clear-generated" })
            .then((res) => setHistory(res.items ?? []))} />
      </div>
    </main>
  );
}

function GeneratorPane({ options, result, onOptions, onRefresh, onCopy, onFill }: {
  options: GeneratorOptions;
  result: GeneratedPassword;
  onOptions: (next: GeneratorOptions) => void;
  onRefresh: () => void;
  onCopy: () => void;
  onFill?: () => void;
}) {
  return (
    <section class="kpz-generator" aria-label={t("ext.generator.pane_aria")}>
      <GeneratedPreview result={result} onRefresh={onRefresh} />
      <div class="kpz-actions">
        <button class={`kpz-btn ${onFill ? "" : "kpz-btn-primary"}`} disabled={!result.password} onClick={onCopy}>
          <IconCopy /> {t("common.copy")}
        </button>
        {onFill && (
          <button class="kpz-btn kpz-btn-primary" disabled={!result.password} onClick={onFill}>
            <IconFillArrow /> {t("ext.detail.autofill")}
          </button>
        )}
      </div>
      <GeneratorOptionsForm options={options} onChange={onOptions} />
    </section>
  );
}

function HistoryPane({ items, host, onCopy, onFill, onRemove, onClear }: {
  items: GeneratedRecord[];
  host: string;
  onCopy: (password: string) => void;
  onFill?: (password: string) => void;
  onRemove: (password: string) => void;
  onClear: () => void;
}) {
  const [reveal, setReveal] = useState(false);
  const locale = activeLocale();
  const { site, other } = splitGeneratedHistory(items, host);
  const rows = (list: GeneratedRecord[], label: string) => list.length > 0 && (
    <>
      <div class="kpz-section-label"><span>{label}</span><span>{list.length}</span></div>
      {list.map((r) => (
        <div key={r.password} class="kpz-gen-record">
          <div class="kpz-gen-record-head">
            <span class="kpz-ellipsis kpz-grow">{r.host || t("ext.generator.no_website")}</span>
            {r.savedUuid && <span class="kpz-saved-badge"><IconCheck size={12} /> {t("ext.generator.saved")}</span>}
            <span class="kpz-caption" title={new Date(r.usedAt).toLocaleString(locale)}>
              {r.savedUuid
                ? usedAgo(r.usedAt)
                : t("ext.generator.used_status", {
                    action: r.filled ? t("ext.generator.filled") : t("ext.generator.copied"),
                    time: usedAgo(r.usedAt),
                  })}
            </span>
          </div>
          <div class="kpz-gen-record-foot">
            <span class="kpz-mono kpz-ellipsis kpz-grow">{reveal ? r.password : "•".repeat(12)}</span>
            <button class="kpz-icon-btn" title={t("common.copy")} onClick={() => onCopy(r.password)}><IconCopy size={14} /></button>
            {onFill && (
              <button class="kpz-icon-btn" title={t("ext.detail.autofill")} onClick={() => onFill(r.password)}>
                <IconFillArrow size={14} />
              </button>
            )}
            <button class="kpz-icon-btn" title={t("common.remove")} onClick={() => onRemove(r.password)}><IconX size={14} /></button>
          </div>
        </div>
      ))}
    </>
  );

  return (
    <aside class="kpz-gen-history" aria-label={t("ext.generator.history_aria")}>
      <header class="kpz-heading">
        <h2 class="kpz-grow">{t("ext.generator.history_title")}</h2>
        {items.length > 0 && (
          <>
            <button class="kpz-icon-btn" title={reveal ? t("ext.generator.hide_passwords") : t("ext.generator.show_passwords")}
              aria-pressed={reveal} onClick={() => setReveal(!reveal)}>
              {reveal ? <IconEyeOff size={15} /> : <IconEye size={15} />}
            </button>
            <button class="kpz-btn kpz-btn-ghost kpz-compact" onClick={onClear}>{t("ext.generator.clear")}</button>
          </>
        )}
      </header>
      <div class="kpz-list-scroll">
        {items.length === 0 ? (
          <p class="kpz-empty">{t("ext.generator.history_empty")}</p>
        ) : (
          <>
            {rows(site, t("ext.popup.section_this_site"))}
            {rows(other, site.length ? t("ext.generator.other_sites") : t("ext.generator.all"))}
          </>
        )}
      </div>
    </aside>
  );
}
