import { render } from "preact";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "preact/hooks";
import {
  type FieldRules, type GeneratorOptions, generatePassword, loadGeneratorOptions, saveGeneratorOptions,
} from "../../shared/generator";
import type { Capabilities, EntrySummary, IconBundle, IdentitySuggestion, PasskeyOffer } from "../../shared/types";
import { Countdown, EntryRow } from "../components/Entry";
import { GeneratedPreview, GeneratorOptionsForm } from "../components/Generator";
import {
  IconBan, IconChevronDown, IconCrosshair, IconFillArrow, IconMail, IconPasskey, IconSearch, IconSettings, IconSliders,
  IconUnlock, IconUser, IconX, KpzLogoMark,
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
      <div class="kpz-section-label"><span>Passkeys</span></div>
      {passkeys.map((p) => (
        <div class="kpz-entry-wrap" key={p.uuid}>
          <button class="kpz-entry-row" data-kpz-item onClick={() => postParent({ action: "use-passkey", uuid: p.uuid })}>
            <span class="kpz-passkey-icon"><IconPasskey size={17} /></span>
            <span class="kpz-grow">
              <span class="kpz-entry-title"><span class="kpz-ellipsis">{p.username || p.title}</span></span>
              <span class="kpz-entry-sub kpz-ellipsis">Passkey · {p.title || p.rpId}</span>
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
      <div class="kpz-section-label"><span>Sign up with</span></div>
      {identities.map((id) => (
        <div class="kpz-entry-wrap" key={id.value}>
          <button class="kpz-entry-row kpz-identity-row" data-kpz-item
            onClick={() => postParent({ action: "fill-identity", value: id.value })}>
            <span class="kpz-passkey-icon">{id.isEmail ? <IconMail size={16} /> : <IconUser size={16} />}</span>
            <span class="kpz-grow">
              <span class="kpz-entry-title"><span class="kpz-ellipsis">{id.value}</span></span>
              <span class="kpz-entry-sub">Used in {id.count} {id.count === 1 ? "item" : "items"}</span>
            </span>
          </button>
        </div>
      ))}
    </>
  );
}

function QuickMenu({ host, onBack }: { host: string; onBack: () => void }) {
  return (
    <div class="kpz-quick-menu">
      <header class="kpz-heading">
        <KpzLogoMark /> Autofill Settings
        <button class="kpz-icon-btn" onClick={onBack} title="Back"><IconX /></button>
      </header>
      <button onClick={() => postParent({ action: "exclude-host" })}>
        <IconBan /> Hide on {host || "this site"}
      </button>
      <button onClick={() => postParent({ action: "start-custom-picker" })}>
        <IconCrosshair /> Map Login Fields
      </button>
      <button onClick={() => postParent({ action: "open-options" })}>
        <IconSettings /> Extension Settings
      </button>
    </div>
  );
}

/** Suggested password for a new-password field, with the popup's options one click away. */
function SuggestedPassword({ rules, onUse }: { rules: FieldRules; onUse: (password: string) => void }) {
  const [options, setOptions] = useState<GeneratorOptions | null>(null);
  const [showOptions, setShowOptions] = useState(false);
  const [nonce, setNonce] = useState(0);
  useEffect(() => { void loadGeneratorOptions().then(setOptions); }, []);
  // Reopening posts equal rules in a new object; that alone must not change the password.
  const rulesKey = JSON.stringify(rules);
  const result = useMemo(() => options && generatePassword(options, rules), [options, rulesKey, nonce]);
  // Loading options and opening Options resize the card without re-rendering the menu.
  useLayoutEffect(reportHeight);
  if (!options || !result) return null;
  return (
    <div class="kpz-inline-body kpz-inline-generator">
      <header class="kpz-heading"><KpzLogoMark /> Suggested Password</header>
      <div>
        <GeneratedPreview result={result} onRefresh={() => setNonce(nonce + 1)} />
      </div>
      <button class="kpz-btn kpz-btn-primary" data-kpz-item onClick={() => onUse(result.password)}>
        <IconFillArrow /> Use Password
      </button>
      <button class="kpz-btn kpz-btn-ghost kpz-compact kpz-disclosure" aria-expanded={showOptions}
        onClick={() => setShowOptions(!showOptions)}>
        Options <IconChevronDown size={14} />
      </button>
      {showOptions && (
        <GeneratorOptionsForm options={options} onChange={(next) => {
          setOptions(next);
          void saveGeneratorOptions(next);
        }} />
      )}
    </div>
  );
}

function InlineMenuApp() {
  const [data, setData] = useState<Suggestions | null>(null);
  const [launching, setLaunching] = useState(false);
  const [quickMenu, setQuickMenu] = useState(false);
  const [query, setQuery] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const searching = query !== null;
  // Browser autofocus is blocked in cross-origin frames. Focus only after Search All.
  useLayoutEffect(() => {
    if (searching) searchRef.current?.focus();
  }, [searching, quickMenu]);
  const [results, setResults] = useState<EntrySummary[] | null>(null);
  const [dataVersion, setDataVersion] = useState(0);
  const moveHighlight = useKeyboardRows(`${dataVersion}:${quickMenu}:${query}:${results?.length}`);
  const dark = useOverlay((msg) => {
    if (msg.type === "kpz-menu-key" && typeof msg.key === "string") {
      moveHighlight(msg.key);
    } else if (msg.type === "kpz-menu-data") {
      setDataVersion((v) => v + 1);
      setData(msg as unknown as Suggestions);
      setLaunching(false);
      setQuickMenu(false);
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
    if (text !== null) postParent({ action: "search-all", query: text });
    else setResults(null);
  };
  const showEntries = !offline && !locked && !unpaired && mode !== "generate" && !totp;
  const passkeys = !searching ? data.passkeys ?? [] : [];
  const identities = !searching ? data.identities ?? [] : [];
  const empty = searching ? "No matching items"
    : mode === "card" ? "No saved cards. Add a Credit Card item in KeePassZ."
    : `No matching logins for ${host}.`;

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
      if (quickMenu) setQuickMenu(false);
      else if (searching) search(null);
      else postParent({ action: "close" });
    }}>
      {quickMenu ? <QuickMenu host={host} onBack={() => setQuickMenu(false)} />
        : offline || locked || unpaired ? (
          <div class="kpz-inline-body">
            <header class="kpz-heading">
              <KpzLogoMark /> {offline ? "KeePassZ is offline" : locked ? "KeePassZ is locked" : "Connect to KeePassZ"}
            </header>
            {unpaired ? (
              <p class="kpz-caption">Open KeePassZ from the browser toolbar to pair this browser.</p>
            ) : (
              <button class="kpz-btn kpz-btn-primary" disabled={launching} onClick={() => {
                if (offline) setLaunching(true);
                postParent({ action: offline ? "launch-app" : "request-unlock" });
              }}>
                {locked && <IconUnlock />}
                {launching ? "Opening KeePassZ…" : locked ? "Unlock KeePassZ" : "Open KeePassZ"}
              </button>
            )}
          </div>
        ) : mode === "generate" ? (
          <SuggestedPassword key={data.fieldId} rules={data.generatorRules ?? {}}
            onUse={(password) => postParent({ action: "fill-generated", password })} />
        ) : totp ? (
          <div class="kpz-inline-list">
            <button class="kpz-inline-code" data-kpz-item disabled={!remaining}
              onClick={() => postParent({ action: "fill-totp", code: totp.code })}>
              <span class="kpz-grow">
                <span class="kpz-field-label">One-Time Password · {totp.title}</span>
                <span class="kpz-code kpz-tabular">
                  {remaining ? `${totp.code.slice(0, totp.code.length / 2)} ${totp.code.slice(totp.code.length / 2)}` : "Expired"}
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
                <input ref={searchRef} placeholder="Search in All Items…" aria-label="Search items" value={query}
                  onInput={(event) => search(event.currentTarget.value)} />
                <button class="kpz-icon-btn" onClick={() => search(null)} title="Back to this site"><IconX /></button>
              </div>
            )}
            <div class="kpz-inline-list">
              {passkeys.length > 0 && <PasskeyRows passkeys={passkeys} />}
              {identities.length > 0 && <IdentityRows identities={identities} />}
              {(passkeys.length > 0 || identities.length > 0) && entries.length > 0 && (
                <div class="kpz-section-label"><span>{mode === "card" ? "Cards" : "Logins"}</span></div>
              )}
              {entries.length === 0 && !passkeys.length && !identities.length && <p class="kpz-empty">{empty}</p>}
              {entries.map((entry) => (
                <EntryRow key={entry.uuid} entry={entry} icons={icons} dark={dark}
                  onFill={() => postParent({ action: mode === "card" ? "fill-card" : "fill-entry", uuid: entry.uuid })} />
              ))}
            </div>
          </>
        )}
      {!quickMenu && (
        <footer class="kpz-inline-footer">
          {showEntries ? (
            <>
              <KpzLogoMark size={16} />
              <button class="kpz-btn kpz-btn-ghost kpz-compact" onClick={() => search(searching ? null : "")}>
                <IconSearch size={14} /> {searching ? "This Site" : "Search All"}
              </button>
            </>
          ) : null}
          <span class="kpz-grow kpz-ellipsis">{!showEntries && host}</span>
          <button class="kpz-btn kpz-btn-ghost kpz-compact" title={`Hide KeePassZ on ${host}`}
            onClick={() => postParent({ action: "exclude-host" })}><IconBan size={14} /> Hide Site</button>
          <button class="kpz-icon-btn" title="Autofill Settings" onClick={() => setQuickMenu(true)}><IconSliders /></button>
        </footer>
      )}
    </div>
  );
}

render(<InlineMenuApp />, document.getElementById("root")!);
