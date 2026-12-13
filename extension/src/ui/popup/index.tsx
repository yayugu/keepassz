import { render } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { getActiveTab, resolveEffectiveTheme, sendBg, subscribeEffectiveTheme } from "../../shared/browser-api";
import {
  type DefaultPmStatus, fetchDefaultPmStatus, resumePendingDefaultPm, setDefaultPmFromUserGesture,
} from "../../shared/default-pm";
import { loadSettings, normalizeHost } from "../../shared/storage";
import {
  DEFAULT_GENERATOR_OPTIONS, type FieldRules, type GeneratorOptions, loadGeneratorOptions, saveGeneratorOptions,
} from "../../shared/generator";
import {
  DEFAULT_SETTINGS, type Capabilities, type EntrySummary,
  type ExtensionSettings, type IconBundle, type PopupTransientState,
} from "../../shared/types";
import { EntryRow } from "../components/Entry";
import {
  IconBan, IconCrosshair, IconSearch, IconSettings, IconSparkles, IconUnlock, IconX, KpzLogoMark,
} from "../components/Icons";
import { Detail } from "./Detail";
import { Generator } from "./Generator";
import { groupPopupEntries } from "./presentation";

interface Status {
  capabilities: Capabilities;
  settings: ExtensionSettings;
  exclusion: { excluded: boolean; rule?: string };
}

const initialState: PopupTransientState = {
  updatedAt: 0, query: "", selectedUuid: null, generatorOpen: false, generatedHistory: [],
};

function SettingsButton() {
  return (
    <button class="kpz-icon-btn" title="Extension Settings" onClick={() => chrome.runtime.openOptionsPage()}>
      <IconSettings size={17} />
    </button>
  );
}

function PopupApp() {
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const generatorRef = useRef<HTMLButtonElement>(null);
  const [dark, setDark] = useState(() => resolveEffectiveTheme("system") === "dark");
  const [loading, setLoading] = useState(true);
  const [capabilities, setCapabilities] = useState<Capabilities | null>(null);
  const [settings, setSettings] = useState(DEFAULT_SETTINGS);
  const [defaultPm, setDefaultPm] = useState<DefaultPmStatus | null>(null);
  const [exclusion, setExclusion] = useState<Status["exclusion"]>({ excluded: false });
  const [tabId, setTabId] = useState<number | null>(null);
  const [tabUrl, setTabUrl] = useState("");
  const [pageHasForm, setPageHasForm] = useState(false);
  const [generatorOptions, setGeneratorOptions] = useState<GeneratorOptions>(DEFAULT_GENERATOR_OPTIONS);
  const [generatorRules, setGeneratorRules] = useState<FieldRules | null>(null);
  const [entries, setEntries] = useState<EntrySummary[]>([]);
  const [searching, setSearching] = useState(true);
  const [searchFailed, setSearchFailed] = useState(false);
  const [icons, setIcons] = useState<IconBundle>({ builtin: {}, custom: {} });
  const [state, setState] = useState(initialState);
  const { query, selectedUuid, generatorOpen } = state;
  const [toast, setToast] = useState("");
  const [busy, setBusy] = useState(false);
  const host = /^https?:\/\//.test(tabUrl) ? normalizeHost(tabUrl) : "";
  const ready = capabilities?.connected && capabilities.vaultUnlocked && capabilities.associated;

  const flash = (msg: string) => {
    setToast(msg);
    setTimeout(() => setToast((cur) => cur === msg ? "" : cur), 2000);
  };

  const copy = async (text: string, message: string) => {
    try {
      await navigator.clipboard.writeText(text);
      flash(message);
    } catch {
      flash("Copy failed");
    }
  };

  // The worker retains the last popup state for 30 seconds.
  const update = (patch: Partial<PopupTransientState>) => setState((cur) => {
    const next = { ...cur, ...patch, updatedAt: Date.now() };
    void sendBg({ type: "set-popup-state", state: next });
    return next;
  });

  // Only passwords that left the generator (copied or filled) are worth keeping.
  const rememberGenerated = (password: string) => setState((cur) => {
    const generatedHistory = [password, ...cur.generatedHistory.filter((pw) => pw !== password)].slice(0, 20);
    const next = { ...cur, generatedHistory, updatedAt: Date.now() };
    void sendBg({ type: "set-popup-state", state: next });
    return next;
  });

  const refresh = async () => {
    setLoading(true);
    try {
      const tab = await getActiveTab();
      const id = tab?.id ?? null;
      const url = tab?.url ?? "";
      setTabId(id);
      setTabUrl(url);
      if (id && /^https?:\/\//.test(url)) {
        chrome.tabs.sendMessage(id, { type: "kpz-page-form-info" })
          .then((info) => setPageHasForm(Boolean(info?.hasForm)))
          .catch(() => setPageHasForm(false));
        // Answered only by a frame with a field to put a new password in.
        chrome.tabs.sendMessage(id, { type: "kpz-generator-target" })
          .then((res) => setGeneratorRules((res?.rules as FieldRules | undefined) ?? null))
          .catch(() => setGeneratorRules(null));
      }
      const [status, saved, pm] = await Promise.all([
        sendBg<Status>({ type: "get-status", url, tabId: id }),
        sendBg<{ state: PopupTransientState | null }>({ type: "get-popup-state" }),
        resumePendingDefaultPm().then((result) => result ?? fetchDefaultPmStatus()),
      ]);
      setCapabilities(status.capabilities);
      setSettings(status.settings);
      setExclusion(status.exclusion);
      setDefaultPm(pm);
      setState(saved.state ?? initialState);
    } catch {
      setCapabilities(null);
    } finally {
      setLoading(false);
    }
  };

  useLayoutEffect(() => {
    // Size the popup before waiting for the native app to respond.
    void loadSettings().then(setSettings);
    void loadGeneratorOptions().then(setGeneratorOptions);
    void refresh();
  }, []);
  useLayoutEffect(() => {
    document.body.style.setProperty("--popup-scale", String(settings.popupZoom / 100));
  }, [settings.popupZoom]);
  useLayoutEffect(() => subscribeEffectiveTheme(settings.theme, (theme) => setDark(theme === "dark")), [settings.theme]);
  useEffect(() => {
    if (ready && !loading && !generatorOpen) searchRef.current?.focus();
  }, [ready, loading]);

  useEffect(() => {
    if (!ready || loading) return;
    let cancelled = false;
    setSearchFailed(false);
    setSearching(true);
    void sendBg<{ entries: EntrySummary[]; icons: IconBundle; error?: string }>({
      type: "search-entries", query, filter: "suggested", url: tabUrl, limit: 120,
    }).then((res) => {
      if (cancelled) return;
      if (res.error) throw new Error(res.error);
      const grouped = groupPopupEntries(res.entries, query);
      setEntries(res.entries);
      setIcons(res.icons);
      setState((cur) => ({
        ...cur,
        selectedUuid: grouped.ordered.some((e) => e.uuid === cur.selectedUuid)
          ? cur.selectedUuid : grouped.ordered[0]?.uuid ?? null,
      }));
    }).catch(() => {
      if (cancelled) return;
      setEntries([]);
      setSearchFailed(true);
    }).finally(() => {
      if (!cancelled) setSearching(false);
    });
    return () => { cancelled = true; };
  }, [ready, loading, query, tabUrl]);

  const grouped = groupPopupEntries(entries, query);
  const { sections, matches, favorites, other, ordered } = grouped;

  useLayoutEffect(() => {
    listRef.current?.querySelector('[aria-pressed="true"]')?.scrollIntoView({ block: "nearest" });
  }, [selectedUuid, entries]);

  const fill = async (uuid: string) => {
    if (!tabId || !host) return;
    await sendBg({ type: "fill-entry-on-tab", tabId, uuid, url: tabUrl });
    window.close();
  };
  const closeGenerator = () => {
    update({ generatorOpen: false });
    requestAnimationFrame(() => generatorRef.current?.focus());
  };

  useLayoutEffect(() => {
    if (!ready || loading) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (event.key === "Escape" && (generatorOpen || query)) {
        event.preventDefault();
        if (generatorOpen) closeGenerator();
        else update({ query: "", selectedUuid: null });
        return;
      }
      if (generatorOpen || !ordered.length) return;
      if (event.key === "ArrowDown" || event.key === "ArrowUp") {
        event.preventDefault();
        const index = ordered.findIndex((e) => e.uuid === selectedUuid);
        const delta = event.key === "ArrowDown" ? 1 : -1;
        const next = ordered[(index + delta + ordered.length) % ordered.length];
        update({ selectedUuid: next.uuid });
        searchRef.current?.focus();
      } else if (event.key === "Enter" && selectedUuid && event.target === searchRef.current) {
        event.preventDefault();
        void fill(selectedUuid);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  const connect = async (type: "launch-and-connect" | "associate" | "request-unlock") => {
    setBusy(true);
    try {
      const res = await sendBg<{ error?: string; unlocked?: boolean }>({ type });
      if (res?.error) flash(res.error);
      if (type !== "request-unlock" || res.unlocked) await refresh();
    } catch (e) {
      flash(e instanceof Error ? e.message : "Connection failed");
    } finally {
      setBusy(false);
    }
  };

  const toggleSite = async () => {
    const res = await sendBg<{ host: string; settings: ExtensionSettings }>({
      type: exclusion.excluded ? "restore-exclusion" : "exclude-host",
      rule: exclusion.rule, url: tabUrl, tabId,
    });
    if (res.settings) setSettings(res.settings);
    setExclusion({ excluded: !exclusion.excluded, rule: res.host });
    flash(exclusion.excluded ? "Enabled on this site" : `Hidden on ${host}`);
  };

  const notification = toast && <div class="kpz-mini-toast" role="status">{toast}</div>;
  if (loading || !ready) {
    const offline = !capabilities?.connected;
    const locked = !offline && !capabilities?.vaultUnlocked;
    return (
      <div class="kpz-popup-root">
        <div class="kpz-status-settings"><SettingsButton /></div>
        <div class="kpz-center-view">
          <KpzLogoMark size={64} />
          {loading ? "Connecting to KeePassZ…" : (
            <>
              <h1>{offline ? "KeePassZ is offline" : locked ? "KeePassZ is locked" : "Connect to KeePassZ"}</h1>
              <p class="kpz-muted">
                {offline ? "Open the desktop app and enable Browser Integration in Settings → Browser."
                  : locked ? "Unlock your vault in the desktop app to browse and autofill items."
                  : "Approve this browser in the desktop app to connect."}
              </p>
              <button class="kpz-btn kpz-btn-primary" disabled={busy}
                onClick={() => void connect(offline ? "launch-and-connect" : locked ? "request-unlock" : "associate")}>
                {locked && <IconUnlock />}
                {busy ? "Waiting for KeePassZ…" : offline ? "Launch & Reconnect" : locked ? "Unlock KeePassZ" : "Connect to KeePassZ"}
              </button>
            </>
          )}
        </div>
        {notification}
      </div>
    );
  }

  const rows = (items: EntrySummary[], label?: string) => items.length > 0 && (
    <>
      {label && <div class="kpz-section-label"><span>{label}</span><span>{items.length}</span></div>}
      {items.map((entry) => (
        <EntryRow key={entry.uuid} entry={entry} icons={icons} dark={dark} selected={selectedUuid === entry.uuid}
          onSelect={() => update({ selectedUuid: entry.uuid })} onFill={() => void fill(entry.uuid)}
          quickFill={entry.matchedForUrl && pageHasForm} />
      ))}
    </>
  );

  return (
    <div class="kpz-popup-root">
      <main inert={generatorOpen}>
        <header class="kpz-topbar">
          <div class="kpz-search">
            <IconSearch size={16} />
            <input ref={searchRef} aria-label="Search items" placeholder="Search…" value={query}
              onInput={(event) => update({ query: event.currentTarget.value, selectedUuid: null })} />
            {query && <button class="kpz-icon-btn" title="Clear search" onClick={() => {
              update({ query: "", selectedUuid: null });
              searchRef.current?.focus();
            }}><IconX /></button>}
          </div>
          <button ref={generatorRef} class="kpz-icon-btn" title="Password Generator"
            onClick={() => update({ generatorOpen: true })}><IconSparkles size={17} /></button>
          <SettingsButton />
        </header>
        {!settings.defaultPmPromptDismissed && defaultPm?.canToggle && !defaultPm.enabled && (
          <div class="kpz-banner">
            <span class="kpz-grow">Make KeePassZ your default password manager?</span>
            <button class="kpz-btn kpz-btn-primary kpz-compact" onClick={async () => {
              const res = await setDefaultPmFromUserGesture(true, defaultPm.hasPermission);
              setDefaultPm(res.status);
              if (res.status.enabled) flash("KeePassZ set as default");
              else if (res.denied) flash("Permission skipped");
            }}>Set as Default</button>
            <button class="kpz-icon-btn" title="Dismiss" onClick={async () => {
              const res = await sendBg<{ settings: ExtensionSettings }>({
                type: "update-settings", patch: { defaultPmPromptDismissed: true },
              });
              if (res.settings) setSettings(res.settings);
            }}><IconX /></button>
          </div>
        )}
        <div class="kpz-panes">
          <aside class="kpz-list">
            <div ref={listRef} class="kpz-list-scroll">
              {rows(matches, sections ? "This Site" : undefined)}
              {rows(favorites, "Favorites")}
              {rows(other, "All Items")}
              {!ordered.length && !searching && (
                <p class="kpz-empty">{searchFailed ? "Couldn’t load items" : "No matching items"}</p>
              )}
            </div>
          </aside>
          {selectedUuid && ordered.some((entry) => entry.uuid === selectedUuid) ? (
            <Detail key={selectedUuid} uuid={selectedUuid} icons={icons} dark={dark} copy={copy}
              onFill={host && tabId ? () => void fill(selectedUuid) : undefined} />
          ) : !searching && <div class="kpz-center-view kpz-muted">Select an item to view details.</div>}
        </div>
        {host && tabId && (
          <footer class="kpz-site-bar">
            {exclusion.excluded && <IconBan size={14} />}
            <span class="kpz-ellipsis" title={host}>{exclusion.excluded ? `Hidden on ${host}` : host}</span>
            <button class="kpz-btn kpz-compact" onClick={() => void toggleSite()}>
              {exclusion.excluded ? "Enable" : "Hide on This Site"}
            </button>
            <button class="kpz-btn kpz-btn-ghost kpz-compact" onClick={() => {
              chrome.tabs.sendMessage(tabId, { type: "kpz-start-custom-picker" }).catch(() => {});
              window.close();
            }}><IconCrosshair size={14} /> Map Login Fields</button>
          </footer>
        )}
      </main>
      {generatorOpen && (
        <Generator options={generatorOptions} rules={generatorRules} history={state.generatedHistory}
          onOptions={(next) => {
            setGeneratorOptions(next);
            void saveGeneratorOptions(next);
          }}
          onCopy={(pw) => {
            rememberGenerated(pw);
            void copy(pw, "Password copied");
          }}
          onClose={closeGenerator}
          onAutofill={tabId && generatorRules ? async (password) => {
            const res = await chrome.tabs.sendMessage(tabId, { type: "kpz-fill-generated", password })
              .catch(() => null) as { ok?: boolean } | null;
            if (!res?.ok) {
              flash("No password field to fill on this page");
              return;
            }
            rememberGenerated(password);
            window.close();
          } : undefined} />
      )}
      {notification}
    </div>
  );
}

render(<PopupApp />, document.getElementById("root")!);
