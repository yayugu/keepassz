import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { sendBg } from "../../shared/browser-api";
import type { GeneratorOptions } from "../../shared/types";
import { ToggleSwitch } from "../components/Controls";
import { PasswordPreview } from "../components/Entry";
import { IconCopy, IconFillArrow, IconX } from "../components/Icons";
import { estimateStrength, strengthStyle } from "./presentation";

interface Props {
  options: GeneratorOptions;
  history: string[];
  onChange: (next: GeneratorOptions, history: string[]) => void;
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

export function Generator({ options, history, onChange, onCopy, onAutofill, onClose }: Props) {
  const request = useRef(0);
  const [pending, setPending] = useState(false);
  const [failed, setFailed] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const password = history[0] ?? "";
  const rating = estimateStrength(password);
  const strength = strengthStyle[rating];
  const phrase = options.mode === "passphrase";
  const value = phrase ? options.words : options.length;
  const min = phrase ? 3 : 8;
  const max = phrase ? 10 : 64;
  const enabled = charsets.filter(([key]) => options[key]).length;

  const regenerate = async (patch: Partial<GeneratorOptions> = {}) => {
    const id = ++request.current;
    const next = { ...options, ...patch };
    onChange(next, history);
    setPending(true);
    const res = await sendBg<{ password: string }>({ type: "generate-password", options: next })
      .catch(() => null);
    if (id !== request.current) return;
    setPending(false);
    setFailed(!res?.password);
    if (res?.password) {
      onChange(next, [res.password, ...history.filter((pw) => pw !== res.password)].slice(0, 20));
    }
  };

  useLayoutEffect(() => {
    if (!password) void regenerate();
    return () => { request.current++; };
  }, []);

  return (
    <div class="kpz-backdrop" onClick={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}>
      <section class="kpz-generator" role="dialog" aria-modal="true" aria-labelledby="generator-title">
        <header class="kpz-heading">
          <h2 id="generator-title">Password Generator</h2>
          <button class="kpz-icon-btn" onClick={onClose} title="Close" autoFocus><IconX /></button>
        </header>
        <PasswordPreview value={password} onRefresh={() => void regenerate()} />
        <div class="kpz-track" title={`Strength: ${rating}`} role="meter" aria-label="Strength"
          aria-valuenow={strength.ratio} aria-valuetext={rating}>
          <span style={{ width: `${strength.ratio}%`, background: strength.color }} />
        </div>
        {failed && <p role="alert">Couldn’t generate a password. Try again.</p>}
        <div class="kpz-gen-options">
          <label>
            Pronounceable
            <ToggleSwitch checked={phrase} onChange={(checked) => void regenerate({
              mode: checked ? "passphrase" : "random",
              // A phrase without a number may have turned off the last random charset.
              ...(!checked && !enabled ? { lower: true } : {}),
            })} />
          </label>
          <label>
            <span>{phrase ? "Words" : "Length"}</span>
            <input type="range" min={min} max={max} value={value}
              style={{ "--progress": `${100 * (value - min) / (max - min)}%` }}
              onInput={(e) => void regenerate({ [phrase ? "words" : "length"]: e.currentTarget.valueAsNumber })} />
            <output class="kpz-tabular">{value}</output>
          </label>
          {phrase ? (
            <>
              <label>
                Separator
                <select class="kpz-select" value={options.separator}
                  onChange={(e) => void regenerate({ separator: e.currentTarget.value })}>
                  <option value="-">Hyphen (-)</option>
                  <option value="_">Underscore (_)</option>
                  <option value=".">Period (.)</option>
                  <option value=" ">Space</option>
                </select>
              </label>
              <label>
                Include number
                <ToggleSwitch checked={options.digits} onChange={(digits) => void regenerate({ digits })} />
              </label>
            </>
          ) : (
            <div>
              Characters
              <div class="kpz-charsets">
                {charsets.map(([key, label, title]) => (
                  <button key={key} title={title} aria-pressed={options[key]}
                    disabled={options[key] && enabled === 1}
                    onClick={() => void regenerate({ [key]: !options[key] })}>
                    {label}
                  </button>
                ))}
              </div>
            </div>
          )}
        </div>
        <div class="kpz-actions">
          <button class={`kpz-btn ${onAutofill ? "" : "kpz-btn-primary"}`} disabled={!password || pending || failed}
            onClick={() => onCopy(password)}>
            <IconCopy /> Copy Password
          </button>
          {onAutofill && (
            <button class="kpz-btn kpz-btn-primary" disabled={!password || pending || failed} onClick={() => onAutofill(password)}>
              <IconFillArrow /> Autofill
            </button>
          )}
        </div>
        {history.length > 1 && (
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
