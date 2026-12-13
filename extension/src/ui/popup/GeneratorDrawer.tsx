import { useEffect, useState } from "preact/hooks";
import { formatPasswordColored, sendBg } from "../../shared/browser-api";
import type { GeneratorOptions } from "../../shared/types";
import { IconCopy, IconFillArrow, IconRefresh, IconX } from "../components/Icons";

interface Props {
  options: GeneratorOptions;
  history: string[];
  canAutofill: boolean;
  onChangeOptions: (next: GeneratorOptions) => void;
  onGenerated: (pw: string) => void;
  onCopy: (pw: string) => void;
  onAutofill: (pw: string) => void;
  onClose: () => void;
}

function estimateStrength(pw: string): { label: string; ratio: number; color: string } {
  if (!pw) return { label: "Empty", ratio: 0, color: "var(--kpz-text-muted)" };
  let pool = 0;
  if (/[a-z]/.test(pw)) pool += 26;
  if (/[A-Z]/.test(pw)) pool += 26;
  if (/[0-9]/.test(pw)) pool += 10;
  if (/[^a-zA-Z0-9]/.test(pw)) pool += 32;
  const bits = pw.length * Math.log2(Math.max(2, pool));
  if (bits < 36) return { label: "Weak", ratio: 24, color: "hsl(0, 78%, 55%)" };
  if (bits < 55) return { label: "Fair", ratio: 46, color: "hsl(29, 85%, 52%)" };
  if (bits < 75) return { label: "Good", ratio: 68, color: "hsl(86, 62%, 46%)" };
  if (bits < 100) return { label: "Strong", ratio: 86, color: "hsl(140, 65%, 44%)" };
  return { label: "Fantastic", ratio: 100, color: "hsl(152, 72%, 44%)" };
}

export function GeneratorDrawer({
  options,
  history,
  canAutofill,
  onChangeOptions,
  onGenerated,
  onCopy,
  onAutofill,
  onClose,
}: Props) {
  const [password, setPassword] = useState(history[0] ?? "");
  const [showHistory, setShowHistory] = useState(false);

  const regenerate = async (opts: GeneratorOptions) => {
    const res = await sendBg<{ password: string }>({
      type: "generate-password",
      options: opts,
    });
    if (res.password) {
      setPassword(res.password);
      onGenerated(res.password);
    }
  };

  useEffect(() => {
    if (!password) {
      void regenerate(options);
    }
  }, []);

  const update = (patch: Partial<GeneratorOptions>) => {
    const next = { ...options, ...patch };
    onChangeOptions(next);
    void regenerate(next);
  };

  const toggleCharset = (key: "upper" | "lower" | "digits" | "symbols") => {
    const enabledCount = [options.upper, options.lower, options.digits, options.symbols].filter(Boolean).length;
    if (options[key] && enabledCount <= 1) return;
    update({ [key]: !options[key] });
  };

  const strength = estimateStrength(password);

  return (
    <div
      class="kpz-drawer-backdrop"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div class="kpz-drawer">
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
          <span style={{ fontWeight: 600, fontSize: "14px" }}>Password Generator</span>
          <button type="button" class="kpz-icon-btn" onClick={onClose} title="Close">
            <IconX size={15} />
          </button>
        </div>

        <div class="kpz-seg-tabs">
          {(["random", "passphrase", "pin"] as const).map((m) => (
            <button
              key={m}
              type="button"
              class={`kpz-seg-btn ${options.mode === m ? "active" : ""}`}
              onClick={() =>
                update({
                  mode: m,
                  length: m === "pin" ? 6 : m === "random" ? Math.max(12, options.length) : options.length,
                })
              }
            >
              {m === "random" ? "Random" : m === "passphrase" ? "Passphrase" : "PIN"}
            </button>
          ))}
        </div>

        {/* Preview + KeePassZ 3px strength bar */}
        <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
          <div class="kpz-gen-preview kpz-mono">
            {formatPasswordColored(password).map((t, i) => (
              <span key={i} class={t.cls}>
                {t.ch}
              </span>
            ))}
          </div>
          <div class="kpz-strength-track">
            <div
              class="kpz-strength-fill"
              style={{ width: `${strength.ratio}%`, background: strength.color }}
            />
          </div>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              fontSize: "11px",
              color: "var(--kpz-text-muted)",
            }}
          >
            <span>Strength</span>
            <span style={{ color: strength.color, fontWeight: 600 }}>{strength.label}</span>
          </div>
        </div>

        <div style={{ display: "flex", gap: "6px" }}>
          <button
            type="button"
            class="kpz-btn"
            style={{ flex: 1 }}
            onClick={() => onCopy(password)}
          >
            <IconCopy size={13} />
            <span>Copy</span>
          </button>
          <button
            type="button"
            class="kpz-btn"
            style={{ padding: "6px 10px" }}
            onClick={() => void regenerate(options)}
            title="Regenerate"
          >
            <IconRefresh size={14} />
          </button>
          {canAutofill && (
            <button
              type="button"
              class="kpz-btn kpz-btn-primary"
              style={{ flex: 1 }}
              onClick={() => onAutofill(password)}
            >
              <IconFillArrow size={14} />
              <span>Autofill</span>
            </button>
          )}
        </div>

        {options.mode === "random" && (
          <div class="kpz-field-card" style={{ marginBottom: 0 }}>
            <div class="kpz-field-row static" style={{ flexDirection: "column", alignItems: "stretch", gap: "6px" }}>
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: "12px" }}>
                <span style={{ color: "var(--kpz-text-muted)" }}>Length</span>
                <strong class="kpz-tabular">{options.length}</strong>
              </div>
              <input
                type="range"
                class="kpz-range"
                min={8}
                max={64}
                value={options.length}
                onInput={(e) => update({ length: Number((e.target as HTMLInputElement).value) })}
              />
            </div>

            {/* Mirrors KeePassZ desktop's 4-segment charset toggle bar */}
            <div class="kpz-field-row static" style={{ flexDirection: "column", alignItems: "stretch", gap: "6px" }}>
              <span style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>Characters</span>
              <div class="kpz-charset-bar">
                {(
                  [
                    ["upper", "A-Z", "Uppercase letters"],
                    ["lower", "a-z", "Lowercase letters"],
                    ["digits", "0-9", "Digits"],
                    ["symbols", "!@#", "Symbols"],
                  ] as const
                ).map(([key, label, title]) => (
                  <button
                    key={key}
                    type="button"
                    class={`kpz-charset-seg ${options[key] ? "on" : ""}`}
                    title={title}
                    onClick={() => toggleCharset(key)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>
          </div>
        )}

        {options.mode === "passphrase" && (
          <div class="kpz-field-card" style={{ marginBottom: 0 }}>
            <div class="kpz-field-row static" style={{ flexDirection: "column", alignItems: "stretch", gap: "6px" }}>
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: "12px" }}>
                <span style={{ color: "var(--kpz-text-muted)" }}>Words</span>
                <strong class="kpz-tabular">{options.words}</strong>
              </div>
              <input
                type="range"
                class="kpz-range"
                min={3}
                max={10}
                value={options.words}
                onInput={(e) => update({ words: Number((e.target as HTMLInputElement).value) })}
              />
            </div>
            <label class="kpz-field-row static">
              <span style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>Separator</span>
              <select
                class="kpz-select"
                style={{ width: "110px", padding: "4px 8px" }}
                value={options.separator}
                onChange={(e) => update({ separator: (e.target as HTMLSelectElement).value })}
              >
                <option value="-">Hyphen (-)</option>
                <option value="_">Underscore (_)</option>
                <option value=".">Period (.)</option>
                <option value=" ">Space</option>
              </select>
            </label>
            <label class="kpz-field-row static" style={{ cursor: "pointer" }}>
              <span style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>Include number</span>
              <input
                type="checkbox"
                checked={options.digits}
                style={{ accentColor: "var(--kpz-accent)" }}
                onChange={(e) => update({ digits: (e.target as HTMLInputElement).checked })}
              />
            </label>
          </div>
        )}

        {options.mode === "pin" && (
          <div class="kpz-field-card" style={{ marginBottom: 0 }}>
            <div class="kpz-field-row static" style={{ flexDirection: "column", alignItems: "stretch", gap: "6px" }}>
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: "12px" }}>
                <span style={{ color: "var(--kpz-text-muted)" }}>Digits</span>
                <strong class="kpz-tabular">{options.length}</strong>
              </div>
              <input
                type="range"
                class="kpz-range"
                min={4}
                max={12}
                value={Math.min(12, Math.max(4, options.length))}
                onInput={(e) => update({ length: Number((e.target as HTMLInputElement).value) })}
              />
            </div>
          </div>
        )}

        {history.length > 1 && (
          <div>
            <button
              type="button"
              class="kpz-btn kpz-btn-ghost"
              style={{ width: "100%", justifyContent: "space-between", padding: "5px 6px", fontSize: "11.5px" }}
              onClick={() => setShowHistory((v) => !v)}
            >
              <span>Recent generated ({history.length})</span>
              <span>{showHistory ? "Hide" : "Show"}</span>
            </button>
            {showHistory && (
              <div class="kpz-field-card" style={{ marginTop: "4px", marginBottom: 0 }}>
                {history.slice(0, 8).map((pw, idx) => (
                  <div key={idx} class="kpz-field-row" onClick={() => onCopy(pw)}>
                    <span
                      class="kpz-mono"
                      style={{
                        fontSize: "11.5px",
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                      }}
                    >
                      {pw}
                    </span>
                    <span class="kpz-copy-hint">Copy</span>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
