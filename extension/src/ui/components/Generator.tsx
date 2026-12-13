import { type GeneratedPassword, type GeneratorOptions, LENGTH_RANGE, WORDS_RANGE, strengthFromBits } from "../../shared/generator";
import { strengthStyle } from "../popup/presentation";
import { ToggleSwitch } from "./Controls";
import { PasswordPreview } from "./Entry";

/** Generated password with its strength bar and any note about the site's requirements. */
export function GeneratedPreview({ result, onRefresh }: { result: GeneratedPassword; onRefresh: () => void }) {
  const rating = strengthFromBits(result.bits, result.password.length);
  const strength = strengthStyle[rating];
  return (
    <>
      <PasswordPreview value={result.password} onRefresh={onRefresh} />
      <div class="kpz-track kpz-gen-strength" title={`Strength: ${rating}`} role="meter" aria-label="Strength"
        aria-valuenow={strength.ratio} aria-valuetext={rating}>
        <span style={{ width: `${strength.ratio}%`, background: strength.color }} />
      </div>
      {result.adjusted && (
        <p class="kpz-caption kpz-gen-note">
          {result.fallback ? "A passphrase doesn’t fit this site’s requirements, so this is a random password."
            : "Adjusted to this site’s password requirements."}
        </p>
      )}
    </>
  );
}

const charsets = [
  ["upper", "A-Z", "Uppercase letters"],
  ["lower", "a-z", "Lowercase letters"],
  ["digits", "0-9", "Digits"],
  ["symbols", "!@#", "Symbols"],
] as const;

/** The desktop generator's options, shared by the popup and the field suggestion. */
export function GeneratorOptionsForm({ options, onChange }: {
  options: GeneratorOptions;
  onChange: (next: GeneratorOptions) => void;
}) {
  const phrase = options.mode === "passphrase";
  const range = phrase ? WORDS_RANGE : LENGTH_RANGE;
  const value = phrase ? options.words : options.length;
  const enabled = charsets.filter(([key]) => options[key]).length;
  const set = (patch: Partial<GeneratorOptions>) => onChange({ ...options, ...patch });
  return (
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
  );
}
