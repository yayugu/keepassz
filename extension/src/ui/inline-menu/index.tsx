import { render } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import {
  type FieldRules, type GeneratorOptions, generatePassword, loadGeneratorOptions, saveGeneratorOptions,
} from "../../shared/generator";
import { t } from "../../shared/i18n";
import type { Capabilities, EntrySummary, IconBundle, IdentitySuggestion, PasskeyOffer } from "../../shared/types";
import { Countdown, EntryRow, Password } from "../components/Entry";
import { AdjustedNote, GeneratorOptionsForm, StrengthBar } from "../components/Generator";
import {
  IconBan, IconChevronDown, IconMail, IconPasskey, IconRefresh, IconSearch, IconUnlock, IconUser, IconX, KpzLogoMark,
} from "../components/Icons";
import { postParent, reportHeight, useOverlay } from "../overlay";

interface Suggestions {
  mode: "login" | "generate" | "totp" | "card";
  host: string;
  capabilities?: Capabilities;
  entries: EntrySummary[];
  icons: IconBundle;
  /** Requirements of the new-password field, in "generate" mode. */
  generatorRules: FieldRules | null;
  /** Same id for the same page field (its new-password field), so reopening keeps the card. */
  fieldId: number;
  totpInfo: { title: string; code: string; remainingSecs: number; periodSecs: number } | null;
  /** Passkeys the page is waiting for (conditional mediation). */
  passkeys?: PasskeyOffer[];
  /** Usernames and emails from the vault, for a sign-up form. */
  identities?: IdentitySuggestion[];
}

/**
 * Arrow keys typed in the page field move a highlight over the menu's rows; Enter picks it.
 * The field keeps focus (the menu is a cross-origin frame that cannot take it uninvited).
 */
function useKeyboardRows(resetKey: unknown) {
  const active = useRef(-1);
  const rows = () => Array.from(document.querySelectorAll<HTMLButtonElement>("[data-kpz-item]"))
    .filter((el) => !el.disabled);
  const paint = (index: number) => {
    active.current = index;
    rows().forEach((el, i) => el.classList.toggle("kpz-kbd-active", i === index));
    rows()[index]?.scrollIntoView({ block: "nearest" });
    postParent({ type: "kpz-menu-active", active: index >= 0 });
  };
  useLayoutEffect(() => {
    if (active.current >= 0) paint(-1);
  }, [resetKey]);
  return (key: string) => {
    const count = rows().length;
    if (!count) return;
    if (key === "ArrowDown") paint(active.current + 1 >= count ? 0 : active.current + 1);
    else if (key === "ArrowUp") paint(active.current <= 0 ? count - 1 : active.current - 1);
    else if (key === "Enter" && active.current >= 0) rows()[active.current]?.click();
  };
}

function PasskeyRows({ passkeys }: { passkeys: PasskeyOffer[] }) {
  return (
    <>
      <div class="kpz-section-label"><span>{t("ext.inline.passkeys_section")}</span></div>
      {passkeys.map((p) => (
        <div class="kpz-entry-wrap" key={p.uuid}>
          <button class="kpz-entry-row" data-kpz-item onClick={() => postParent({ action: "use-passkey", uuid: p.uuid })}>
            <span class="kpz-passkey-icon"><IconPasskey size={17} /></span>
            <span class="kpz-grow">
              <span class="kpz-entry-title"><span class="kpz-ellipsis">{p.username || p.title}</span></span>
              <span class="kpz-entry-sub kpz-ellipsis">{t("ext.inline.passkey_subtitle", { label: p.title || p.rpId })}</span>
            </span>
          </button>
        </div>
      ))}
    </>
  );
}

function IdentityRows({ identities }: { identities: IdentitySuggestion[] }) {
  return (
    <>
      <div class="kpz-section-label"><span>{t("ext.inline.signup_section")}</span></div>
      {identities.map((id) => (
        <div class="kpz-entry-wrap" key={id.value}>
          <button class="kpz-entry-row kpz-identity-row" data-kpz-item
            onClick={() => postParent({ action: "fill-identity", value: id.value })}>
            <span class="kpz-passkey-icon">{id.isEmail ? <IconMail size={16} /> : <IconUser size={16} />}</span>
            <span class="kpz-grow">
              <span class="kpz-entry-title"><span class="kpz-ellipsis">{id.value}</span></span>
              <span class="kpz-entry-sub">
                {id.count === 1 ? t("ext.inline.used_in_one") : t("ext.inline.used_in_other", { count: id.count })}
              </span>
            </span>
          </button>
        </div>
      ))}
    </>
  );
}

/** Suggested password for a new-password field: a row to click, like the one-time code. */
function SuggestedPassword({ rules, showOptions, onUse }: {
  rules: FieldRules;
  showOptions: boolean;
  onUse: (password: string) => void;
}) {
  const [options, setOptions] = useState<GeneratorOptions | null>(null);
  const [nonce, setNonce] = useState(0);
  useEffect(() => { void loadGeneratorOptions().then(setOptions); }, []);
  // Reopening posts equal rules in a new object; that alone must not change the password.
  const rulesKey = JSON.stringify(rules);
  const result = useMemo(() => options && generatePassword(options, rules), [options, rulesKey, nonce]);
  // Loading and changing options resize the card without re-rendering the menu.
  useLayoutEffect(reportHeight);
  if (!options || !result) return null;
  return (
    <div class="kpz-inline-generator">
      <div class="kpz-inline-suggestion">
        <button class="kpz-inline-code" data-kpz-item title={t("generator.use_password")}
          onClick={() => onUse(result.password)}>
          <span class="kpz-grow">
            <span class="kpz-field-label">{t("ext.inline.suggested_password")}</span>
            <Password value={result.password} />
          </span>
        </button>
        <button class="kpz-icon-btn" title={t("ext.entry.generate_another")} onClick={() => setNonce(nonce + 1)}>
          <IconRefresh />
        </button>
      </div>
      <AdjustedNote result={result} />
      {showOptions && (
        <>
          <StrengthBar result={result} />
          <GeneratorOptionsForm options={options} onChange={(next) => {
            setOptions(next);
            void saveGeneratorOptions(next);
          }} />
        </>
      )}
    </div>
  );
}

function InlineMenuApp() {
  const [data, setData] = useState<Suggestions | null>(null);
  const [launching, setLaunching] = useState(false);
  /** The field whose generator options are open; another field starts with them closed. */
  const [optionsField, setOptionsField] = useState<number | null>(null);
  const [query, setQuery] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const searching = query !== null;
  // Browser autofocus is blocked in cross-origin frames. Focus only after Search All.
  useLayoutEffect(() => {
    if (searching) searchRef.current?.focus();
  }, [searching]);
  const [results, setResults] = useState<EntrySummary[] | null>(null);
  const [dataVersion, setDataVersion] = useState(0);
  const moveHighlight = useKeyboardRows(`${dataVersion}:${query}:${results?.length}`);
  const dark = useOverlay((msg) => {
    if (msg.type === "kpz-menu-key" && typeof msg.key === "string") {
      moveHighlight(msg.key);
    } else if (msg.type === "kpz-menu-data") {
      setDataVersion((v) => v + 1);
      setData(msg as unknown as Suggestions);
      setLaunching(false);
      setQuery(null);
      setResults(null);
    } else if (msg.type === "kpz-launch-failed") {
      setLaunching(false);
    } else if (msg.type === "kpz-search-results") {
      setResults(Array.isArray(msg.entries) ? msg.entries : []);
      const icons = msg.icons as IconBundle | undefined;
      if (icons) setData((prev) => prev && {
        ...prev,
        icons: {
          builtin: { ...prev.icons.builtin, ...icons.builtin },
          custom: { ...prev.icons.custom, ...icons.custom },
          customTile: icons.customTile ?? prev.icons.customTile,
        },
      });
    }
  });

  const [remaining, setRemaining] = useState(0);
  const totp = data?.totpInfo;
  useEffect(() => {
    if (!totp) return;
    setRemaining(totp.remainingSecs);
    const timer = setInterval(() => setRemaining((seconds) => Math.max(0, seconds - 1)), 1000);
    return () => clearInterval(timer);
  }, [totp]);

  if (!data) return null;
  const { mode, capabilities, host, icons } = data;
  const offline = capabilities && !capabilities.connected;
  const locked = capabilities?.connected && !capabilities.vaultUnlocked;
  const unpaired = capabilities?.connected && capabilities.vaultUnlocked && !capabilities.associated;
  const entries = searching ? (results ?? []) : data.entries;
  const search = (text: string | null) => {
    setQuery(text);
    if (text !== null) postParent({ action: "search-vault", query: text });
    else setResults(null);
  };
  const ready = !offline && !locked && !unpaired;
  const generating = ready && mode === "generate";
  const showOptions = optionsField === data.fieldId;
  const showEntries = ready && mode !== "generate" && !totp;
  const passkeys = !searching ? data.passkeys ?? [] : [];
  const identities = !searching ? data.identities ?? [] : [];
  const empty = searching ? t("ext.popup.no_matches")
    : mode === "card" ? t("ext.inline.no_cards")
    : t("ext.inline.no_items_for_host", { host });

  return (
    <div class="kpz-inline-card" onKeyDown={(event) => {
      // In Search All the menu has focus itself.
      const inSearch = event.target === searchRef.current;
      if (event.key === "ArrowDown" || event.key === "ArrowUp" || (event.key === "Enter" && inSearch)) {
        event.preventDefault();
        moveHighlight(event.key);
        return;
      }
      if (event.key !== "Escape") return;
      if (searching) search(null);
      else postParent({ action: "close" });
    }}>
      {!ready ? (
          <div class="kpz-inline-body">
            <header class="kpz-heading">
              <KpzLogoMark /> {offline ? t("ext.popup.offline_title") : locked ? t("ext.popup.locked_title") : t("ext.popup.pair")}
            </header>
            {unpaired ? (
              <p class="kpz-caption">{t("ext.inline.unpaired_hint")}</p>
            ) : (
              <button class="kpz-btn kpz-btn-primary" disabled={launching} onClick={() => {
                if (offline) setLaunching(true);
                postParent({ action: offline ? "launch-app" : "request-unlock" });
              }}>
                {locked && <IconUnlock />}
                {launching ? t("ext.inline.opening_app") : locked ? t("ext.popup.unlock") : t("ext.inline.open_app")}
              </button>
            )}
          </div>
        ) : generating ? (
          <>
            <SuggestedPassword key={data.fieldId} rules={data.generatorRules ?? {}} showOptions={showOptions}
              onUse={(password) => postParent({ action: "fill-generated", password })} />
            {entries.length > 0 && (
              <div class="kpz-inline-list">
                <div class="kpz-section-label"><span>{t("ext.inline.section_logins")}</span></div>
                {entries.map((entry) => (
                  <EntryRow key={entry.uuid} entry={entry} icons={icons} dark={dark}
                    onFill={() => postParent({ action: "fill-entry", uuid: entry.uuid })} />
                ))}
              </div>
            )}
          </>
        ) : totp ? (
          <div class="kpz-inline-list">
            <button class="kpz-inline-code" data-kpz-item disabled={!remaining}
              onClick={() => postParent({ action: "fill-totp", code: totp.code })}>
              <span class="kpz-grow">
                <span class="kpz-field-label">{t("ext.inline.otp_heading", { title: totp.title })}</span>
                <span class="kpz-code kpz-tabular">
                  {remaining ? `${totp.code.slice(0, totp.code.length / 2)} ${totp.code.slice(totp.code.length / 2)}` : t("ext.inline.otp_expired")}
                </span>
              </span>
              <Countdown remaining={remaining} period={totp.periodSecs} />
            </button>
          </div>
        ) : (
          <>
            {searching && (
              <div class="kpz-search">
                <IconSearch />
                <input ref={searchRef} placeholder={t("ext.inline.search_vault_placeholder")} aria-label={t("ext.popup.search_aria")} value={query}
                  onInput={(event) => search(event.currentTarget.value)} />
                <button class="kpz-icon-btn" onClick={() => search(null)} title={t("ext.inline.back_to_site")}><IconX /></button>
              </div>
            )}
            <div class="kpz-inline-list">
              {passkeys.length > 0 && <PasskeyRows passkeys={passkeys} />}
              {identities.length > 0 && <IdentityRows identities={identities} />}
              {(passkeys.length > 0 || identities.length > 0) && entries.length > 0 && (
                <div class="kpz-section-label"><span>{mode === "card" ? t("ext.inline.section_cards") : t("ext.inline.section_logins")}</span></div>
              )}
              {entries.length === 0 && !passkeys.length && !identities.length && <p class="kpz-empty">{empty}</p>}
              {entries.map((entry) => (
                <EntryRow key={entry.uuid} entry={entry} icons={icons} dark={dark}
                  onFill={() => postParent({ action: mode === "card" ? "fill-card" : "fill-entry", uuid: entry.uuid })} />
              ))}
            </div>
          </>
        )}
      <footer class="kpz-inline-footer">
        {showEntries && (
          <button class="kpz-btn kpz-btn-ghost kpz-compact" onClick={() => search(searching ? null : "")}>
            <IconSearch size={14} /> {searching ? t("ext.popup.section_this_site") : t("ext.inline.search_vault")}
          </button>
        )}
        {generating && (
          <button class="kpz-btn kpz-btn-ghost kpz-compact kpz-disclosure" aria-expanded={showOptions}
            onClick={() => setOptionsField(showOptions ? null : data.fieldId)}>
            {t("ext.inline.options")} <IconChevronDown size={14} />
          </button>
        )}
        <span class="kpz-grow kpz-ellipsis">{!showEntries && !generating && host}</span>
        <button class="kpz-btn kpz-btn-ghost kpz-compact" title={t("ext.inline.disable_on_site_tooltip", { host })}
          onClick={() => postParent({ action: "disable-site" })}><IconBan size={14} /> {t("ext.inline.disable_on_site")}</button>
      </footer>
    </div>
  );
}

render(<InlineMenuApp />, document.getElementById("root")!);
