import { type GeneratedPassword, type GeneratorOptions, LENGTH_RANGE, WORDS_RANGE, strengthFromBits } from "../../shared/generator";
import { strengthLabel, t } from "../../shared/i18n";
import { strengthStyle } from "../popup/presentation";
import { ToggleSwitch } from "./Controls";
import { PasswordPreview } from "./Entry";

export function StrengthBar({ result }: { result: GeneratedPassword }) {
  const rating = strengthFromBits(result.bits, result.password.length);
  const ratingText = strengthLabel(rating);
  const strength = strengthStyle[rating];
  return (
    <div class="kpz-track kpz-gen-strength" title={t("ext.generator.strength_tooltip", { strength: ratingText })} role="meter" aria-label={t("ext.generator.strength_label")}
      aria-valuenow={strength.ratio} aria-valuetext={ratingText}>
      <span style={{ width: `${strength.ratio}%`, background: strength.color }} />
    </div>
  );
}

/** Says when the site's requirements changed what the options asked for. */
export function AdjustedNote({ result }: { result: GeneratedPassword }) {
  if (!result.adjusted) return null;
  return (
    <p class="kpz-caption kpz-gen-note">
      {result.fallback ? t("ext.generator.adjusted_fallback") : t("ext.generator.adjusted_note")}
    </p>
  );
}

/** Generated password with its strength bar and any note about the site's requirements. */
export function GeneratedPreview({ result, onRefresh }: { result: GeneratedPassword; onRefresh: () => void }) {
  return (
    <>
      <PasswordPreview value={result.password} onRefresh={onRefresh} />
      <StrengthBar result={result} />
      <AdjustedNote result={result} />
    </>
  );
}

const charsets = [
  ["upper", "A-Z", "generator.charset_upper"],
  ["lower", "a-z", "generator.charset_lower"],
  ["digits", "0-9", "generator.charset_digits"],
  ["symbols", "!@#", "generator.charset_symbols"],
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
        {t("generator.pronounceable")}
        <ToggleSwitch checked={phrase} onChange={(checked) => set({ mode: checked ? "passphrase" : "random" })} />
      </label>
      <label>
        <span>{phrase ? t("generator.words") : t("generator.length")}</span>
        <input type="range" min={range.min} max={range.max} value={value}
          style={{ "--progress": `${100 * (value - range.min) / (range.max - range.min)}%` }}
          onInput={(e) => set({ [phrase ? "words" : "length"]: e.currentTarget.valueAsNumber })} />
        <output class="kpz-tabular">{value}</output>
      </label>
      {phrase ? (
        <>
          <label>
            {t("generator.separator")}
            <select class="kpz-select" value={options.separator}
              onChange={(e) => set({ separator: e.currentTarget.value })}>
              <option value="-">{t("generator.sep_hyphen")}</option>
              <option value="_">{t("generator.sep_underscore")}</option>
              <option value=".">{t("generator.sep_period")}</option>
              <option value=" ">{t("generator.sep_space")}</option>
            </select>
          </label>
          <label>
            {t("generator.capitalize")}
            <ToggleSwitch checked={options.capitalize} onChange={(capitalize) => set({ capitalize })} />
          </label>
          <label>
            {t("generator.include_number")}
            <ToggleSwitch checked={options.wordNumber} onChange={(wordNumber) => set({ wordNumber })} />
          </label>
        </>
      ) : (
        <div>
          {t("generator.characters")}
          <div class="kpz-charsets">
            {charsets.map(([key, label, titleKey]) => (
              <button key={key} title={t(titleKey)} aria-pressed={options[key]}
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
