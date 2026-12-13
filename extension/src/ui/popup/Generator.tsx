import { useEffect, useMemo, useState } from "preact/hooks";
import { sendBg } from "../../shared/browser-api";
import {
  type FieldRules, type GeneratorOptions, LENGTH_RANGE, WORDS_RANGE, generatePassword, strengthFromBits,
} from "../../shared/generator";
import type { GeneratedRecord } from "../../shared/types";
import { ToggleSwitch } from "../components/Controls";
import { PasswordPreview } from "../components/Entry";
import { IconArrowLeft, IconCheck, IconCopy, IconEye, IconEyeOff, IconFillArrow, IconX } from "../components/Icons";
import { splitGeneratedHistory, strengthStyle, usedAgo } from "./presentation";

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

const charsets = [
  ["upper", "A-Z", "Uppercase letters"],
  ["lower", "a-z", "Lowercase letters"],
  ["digits", "0-9", "Digits"],
  ["symbols", "!@#", "Symbols"],
] as const;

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
        <button class="kpz-icon-btn" title="Back" onClick={onBack} autoFocus><IconArrowLeft size={17} /></button>
        <h1 class="kpz-grow">Password Generator</h1>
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
  result: ReturnType<typeof generatePassword>;
  onOptions: (next: GeneratorOptions) => void;
  onRefresh: () => void;
  onCopy: () => void;
  onFill?: () => void;
}) {
  const { password } = result;
  const rating = strengthFromBits(result.bits, password.length);
  const strength = strengthStyle[rating];
  const phrase = options.mode === "passphrase";
  const range = phrase ? WORDS_RANGE : LENGTH_RANGE;
  const value = phrase ? options.words : options.length;
  const enabled = charsets.filter(([key]) => options[key]).length;
  const set = (patch: Partial<GeneratorOptions>) => onOptions({ ...options, ...patch });

  return (
    <section class="kpz-generator" aria-label="Generator">
      <PasswordPreview value={password} onRefresh={onRefresh} />
      <div class="kpz-track" title={`Strength: ${rating}`} role="meter" aria-label="Strength"
        aria-valuenow={strength.ratio} aria-valuetext={rating}>
        <span style={{ width: `${strength.ratio}%`, background: strength.color }} />
      </div>
      {result.adjusted && (
        <p class="kpz-caption kpz-gen-note">
          {result.fallback ? "A passphrase doesn’t fit this site’s requirements, so this is a random password."
            : "Adjusted to this site’s password requirements."}
        </p>
      )}
      <div class="kpz-actions">
        <button class={`kpz-btn ${onFill ? "" : "kpz-btn-primary"}`} disabled={!password} onClick={onCopy}>
          <IconCopy /> Copy
        </button>
        {onFill && (
          <button class="kpz-btn kpz-btn-primary" disabled={!password} onClick={onFill}>
            <IconFillArrow /> Autofill
          </button>
        )}
      </div>
      <div class="kpz-gen-options">
        <label>
          Pronounceable
          <ToggleSwitch checked={phrase} onChange={(checked) => set({ mode: checked ? "passphrase" : "random" })} />
        </label>
        <label>
          <span>{phrase ? "Words" : "Length"}</span>
          <input type="range" min={range.min} max={range.max} value={value}
            style={{ "--progress": `${100 * (value - range.min) / (range.max - range.min)}%` }}
            onInput={(e) => set({ [phrase ? "words" : "length"]: e.currentTarget.valueAsNumber })} />
          <output class="kpz-tabular">{value}</output>
        </label>
        {phrase ? (
          <>
            <label>
              Separator
              <select class="kpz-select" value={options.separator}
                onChange={(e) => set({ separator: e.currentTarget.value })}>
                <option value="-">Hyphen (-)</option>
                <option value="_">Underscore (_)</option>
                <option value=".">Period (.)</option>
                <option value=" ">Space</option>
              </select>
            </label>
            <label>
              Capitalize
              <ToggleSwitch checked={options.capitalize} onChange={(capitalize) => set({ capitalize })} />
            </label>
            <label>
              Include number
              <ToggleSwitch checked={options.wordNumber} onChange={(wordNumber) => set({ wordNumber })} />
            </label>
          </>
        ) : (
          <div>
            Characters
            <div class="kpz-charsets">
              {charsets.map(([key, label, title]) => (
                <button key={key} title={title} aria-pressed={options[key]}
                  disabled={options[key] && enabled === 1}
                  onClick={() => set({ [key]: !options[key] })}>
                  {label}
                </button>
              ))}
            </div>
          </div>
        )}
      </div>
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
  const { site, other } = splitGeneratedHistory(items, host);
  const rows = (list: GeneratedRecord[], label: string) => list.length > 0 && (
    <>
      <div class="kpz-section-label"><span>{label}</span><span>{list.length}</span></div>
      {list.map((r) => (
        <div key={r.password} class="kpz-gen-record">
          <div class="kpz-gen-record-head">
            <span class="kpz-ellipsis kpz-grow">{r.host || "No website"}</span>
            {r.savedUuid && <span class="kpz-saved-badge"><IconCheck size={12} /> Saved</span>}
            <span class="kpz-caption" title={new Date(r.usedAt).toLocaleString()}>
              {r.savedUuid ? usedAgo(r.usedAt) : `${r.filled ? "Filled" : "Copied"} · ${usedAgo(r.usedAt)}`}
            </span>
          </div>
          <div class="kpz-gen-record-foot">
            <span class="kpz-mono kpz-ellipsis kpz-grow">{reveal ? r.password : "•".repeat(12)}</span>
            <button class="kpz-icon-btn" title="Copy" onClick={() => onCopy(r.password)}><IconCopy size={14} /></button>
            {onFill && (
              <button class="kpz-icon-btn" title="Autofill" onClick={() => onFill(r.password)}>
                <IconFillArrow size={14} />
              </button>
            )}
            <button class="kpz-icon-btn" title="Remove" onClick={() => onRemove(r.password)}><IconX size={14} /></button>
          </div>
        </div>
      ))}
    </>
  );

  return (
    <aside class="kpz-gen-history" aria-label="Recently used">
      <header class="kpz-heading">
        <h2 class="kpz-grow">Recently Used</h2>
        {items.length > 0 && (
          <>
            <button class="kpz-icon-btn" title={reveal ? "Hide passwords" : "Show passwords"}
              aria-pressed={reveal} onClick={() => setReveal(!reveal)}>
              {reveal ? <IconEyeOff size={15} /> : <IconEye size={15} />}
            </button>
            <button class="kpz-btn kpz-btn-ghost kpz-compact" onClick={onClear}>Clear</button>
          </>
        )}
      </header>
      <div class="kpz-list-scroll">
        {items.length === 0 ? (
          <p class="kpz-empty">Passwords you copy or fill appear here until you quit the browser.</p>
        ) : (
          <>
            {rows(site, "This Site")}
            {rows(other, site.length ? "Other Sites" : "All")}
          </>
        )}
      </div>
    </aside>
  );
}
