import { useMemo, useState } from "preact/hooks";
import {
  type FieldRules, type GeneratorOptions, LENGTH_RANGE, WORDS_RANGE, generatePassword, strengthFromBits,
} from "../../shared/generator";
import { ToggleSwitch } from "../components/Controls";
import { PasswordPreview } from "../components/Entry";
import { IconCopy, IconFillArrow, IconX } from "../components/Icons";
import { strengthStyle } from "./presentation";

interface Props {
  options: GeneratorOptions;
  /** Requirements of the page's new-password field; `null` when there is nothing to fill. */
  rules: FieldRules | null;
  history: string[];
  onOptions: (next: GeneratorOptions) => void;
  onCopy: (password: string) => void;
  onAutofill?: (password: string) => void;
  onClose: () => void;
}

const charsets = [
  ["upper", "A-Z", "Uppercase letters"],
  ["lower", "a-z", "Lowercase letters"],
  ["digits", "0-9", "Digits"],
  ["symbols", "!@#", "Symbols"],
] as const;

export function Generator({ options, rules, history, onOptions, onCopy, onAutofill, onClose }: Props) {
  const [nonce, setNonce] = useState(0);
  const [showHistory, setShowHistory] = useState(false);
  // A new password for every option change or refresh; nothing is kept until it is used.
  const result = useMemo(() => generatePassword(options, rules ?? {}), [options, rules, nonce]);
  const password = result.password;
  const rating = strengthFromBits(result.bits, password.length);
  const strength = strengthStyle[rating];
  const phrase = options.mode === "passphrase";
  const range = phrase ? WORDS_RANGE : LENGTH_RANGE;
  const value = phrase ? options.words : options.length;
  const enabled = charsets.filter(([key]) => options[key]).length;
  const set = (patch: Partial<GeneratorOptions>) => onOptions({ ...options, ...patch });

  return (
    <div class="kpz-backdrop" onClick={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}>
      <section class="kpz-generator" role="dialog" aria-modal="true" aria-labelledby="generator-title">
        <header class="kpz-heading">
          <h2 id="generator-title">Password Generator</h2>
          <button class="kpz-icon-btn" onClick={onClose} title="Close" autoFocus><IconX /></button>
        </header>
        <PasswordPreview value={password} onRefresh={() => setNonce(nonce + 1)} />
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
        <div class="kpz-actions">
          <button class={`kpz-btn ${onAutofill ? "" : "kpz-btn-primary"}`} disabled={!password}
            onClick={() => onCopy(password)}>
            <IconCopy /> Copy Password
          </button>
          {onAutofill && (
            <button class="kpz-btn kpz-btn-primary" disabled={!password} onClick={() => onAutofill(password)}>
              <IconFillArrow /> Autofill
            </button>
          )}
        </div>
        {history.length > 0 && (
          <div class="kpz-history">
            <button class="kpz-btn kpz-btn-ghost kpz-compact" aria-expanded={showHistory}
              onClick={() => setShowHistory(!showHistory)}>
              {showHistory ? "Hide" : "Show"} recent passwords ({history.length})
            </button>
            {showHistory && history.map((pw, i) => (
              <button key={i} class="kpz-history-row" onClick={() => onCopy(pw)}>
                <span class="kpz-mono kpz-ellipsis">{pw}</span> <IconCopy />
              </button>
            ))}
          </div>
        )}
      </section>
    </div>
  );
}
