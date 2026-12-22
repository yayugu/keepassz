import { render } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import {
  getActiveTab, resolveEffectiveTheme, sendBg, subscribeEffectiveTheme, watchBrowserColorScheme,
} from "../../shared/browser-api";
import {
  type DefaultPmStatus, fetchDefaultPmStatus, resumePendingDefaultPm, setDefaultPmFromUserGesture,
} from "../../shared/default-pm";
import { loadPopupListWidth, loadSettings, normalizeHost, savePopupListWidth } from "../../shared/storage";
import {
  DEFAULT_GENERATOR_OPTIONS, type FieldRules, type GeneratorOptions, loadGeneratorOptions, saveGeneratorOptions,
} from "../../shared/generator";
import { t, useLocale } from "../../shared/i18n";
import {
  DEFAULT_SETTINGS, type Capabilities, type EntrySummary,
  type ExtensionSettings, type IconBundle, type PopupTransientState,
} from "../../shared/types";
import { EntryRow } from "../components/Entry";
import {
  IconBan, IconCheck, IconCrosshair, IconMoreVertical, IconSearch, IconSettings, IconSparkles, IconUnlock, IconX,
  KpzLogoMark,
} from "../components/Icons";
import { Detail } from "./Detail";
import { GeneratorView } from "./Generator";
import { clampListWidth, groupPopupEntries } from "./presentation";

interface Status {
  capabilities: Capabilities;
  settings: ExtensionSettings;
  siteDisabled: boolean;
}

/**
 * Firefox opens the permission doorhanger at the toolbar, underneath this still-open popup,
 * where it can't be clicked. Close the popup as soon as the doorhanger takes focus: the prompt
 * stays up, and the background worker applies the pending change from `permissions.onAdded`.
 * Chrome shows its prompt above the popup, so it keeps the popup open.
 */
function closeOnceDoorhangerTakesFocus() {
  if (__KPZ_TARGET__ !== "firefox") return;
  if (!document.hasFocus()) {
    window.close();
    return;
  }
  window.addEventListener("blur", () => window.close(), { once: true });
}

const initialState: PopupTransientState = {
  updatedAt: 0, query: "", selectedUuid: null, generatorOpen: false,
};

function PopupApp() {
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const panesRef = useRef<HTMLDivElement>(null);
  const listPaneRef = useRef<HTMLElement>(null);
  const generatorRef = useRef<HTMLButtonElement>(null);
  const menuBtnRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const [dark, setDark] = useState(() => resolveEffectiveTheme("system") === "dark");
  const [menuOpen, setMenuOpen] = useState(false);
  const [loading, setLoading] = useState(true);
  const [capabilities, setCapabilities] = useState<Capabilities | null>(null);
  const [settings, setSettings] = useState(DEFAULT_SETTINGS);
  const [defaultPm, setDefaultPm] = useState<DefaultPmStatus | null>(null);
  const [siteDisabled, setSiteDisabled] = useState(false);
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
  const [listWidth, setListWidth] = useState<number | null>(null);
  const [resize, setResize] = useState<"idle" | "pressed" | "dragging">("idle");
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
      return true;
    } catch {
      flash(t("ext.popup.copy_failed"));
      return false;
    }
  };

  // The worker retains the last popup state for 30 seconds.
  const update = (patch: Partial<PopupTransientState>) => setState((cur) => {
    const next = { ...cur, ...patch, updatedAt: Date.now() };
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
      setSiteDisabled(status.siteDisabled);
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
    void loadPopupListWidth().then(setListWidth);
    void refresh();
  }, []);
  useLocale(settings.language);
  useLayoutEffect(() => {
    document.body.style.setProperty("--popup-scale", String(settings.popupZoom / 100));
  }, [settings.popupZoom]);
  useLayoutEffect(() => subscribeEffectiveTheme(settings.theme, (theme) => setDark(theme === "dark")), [settings.theme]);
  useEffect(() => watchBrowserColorScheme(), []);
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
  // Drag the list/detail divider like the app's resizable panes. Pointer coordinates and rects are
  // both in zoomed viewport pixels; the width is kept in unzoomed popup pixels so it survives a
  // zoom change, and CSS clamps it again if the browser constrains the popup.
  const startResize = (event: PointerEvent) => {
    const handle = event.currentTarget as HTMLElement;
    const panes = panesRef.current?.getBoundingClientRect();
    const list = listPaneRef.current?.getBoundingClientRect();
    if (event.button !== 0 || !panes || !list) return;
    event.preventDefault();
    handle.setPointerCapture(event.pointerId);
    const scale = settings.popupZoom / 100;
    const startX = event.clientX;
    let width: number | null = null;
    const move = (e: PointerEvent) => {
      if (width === null && Math.abs(e.clientX - startX) < 1) return;
      width = clampListWidth((list.width + e.clientX - startX) / scale, panes.width / scale);
      setListWidth(width);
      setResize("dragging");
    };
    const end = () => {
      handle.removeEventListener("pointermove", move);
      setResize("idle");
      if (width !== null) void savePopupListWidth(width);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("lostpointercapture", end, { once: true });
    setResize("pressed");
  };

  const closeGenerator = () => {
    update({ generatorOpen: false });
    requestAnimationFrame(() => generatorRef.current?.focus());
  };

  useLayoutEffect(() => {
    if (!ready || loading) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (menuOpen) {
        if (event.key === "Escape") {
          event.preventDefault();
          setMenuOpen(false);
          menuBtnRef.current?.focus();
        } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          const items = Array.from(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? []);
          if (!items.length) return;
          const index = items.indexOf(document.activeElement as HTMLButtonElement);
          const delta = event.key === "ArrowDown" ? 1 : -1;
          items[(index + delta + items.length) % items.length]?.focus();
        }
        return;
      }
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
    const failedMessage = () => t(
      type === "launch-and-connect" ? "ext.popup.launch_failed"
        : type === "associate" ? "ext.popup.pair_failed"
        : "ext.popup.connect_failed",
    );
    setBusy(true);
    try {
      const res = await sendBg<{ error?: string; unlocked?: boolean }>({ type });
      if (res?.error) {
        console.warn("[KeePassZ]", res.error);
        flash(failedMessage());
      }
      if (type !== "request-unlock" || res.unlocked) await refresh();
    } catch (e) {
      console.warn("[KeePassZ]", e);
      flash(failedMessage());
    } finally {
      setBusy(false);
    }
  };

  const toggleSite = async () => {
    const res = await sendBg<{ host: string; settings: ExtensionSettings }>({
      type: siteDisabled ? "enable-site" : "disable-site",
      host, url: tabUrl, tabId,
    });
    if (res.settings) setSettings(res.settings);
    setSiteDisabled(!siteDisabled);
    flash(siteDisabled ? t("ext.popup.enabled_on_site") : t("ext.popup.disabled_on_host_toast", { host }));
  };

  const notification = toast && <div class="kpz-mini-toast" role="status">{toast}</div>;
  if (loading || !ready) {
    const offline = !capabilities?.connected;
    const locked = !offline && !capabilities?.vaultUnlocked;
    return (
      <div class="kpz-popup-root">
        <div class="kpz-center-view">
          <KpzLogoMark size={64} />
          {loading ? t("ext.popup.connecting") : (
            <>
              <h1>{offline ? t("ext.popup.offline_title") : locked ? t("ext.popup.locked_title") : t("ext.popup.pair")}</h1>
              <p class="kpz-muted">
                {offline ? t("ext.popup.offline_desc")
                  : locked ? t("ext.popup.locked_desc")
                  : t("ext.popup.pair_desc")}
              </p>
              <button class="kpz-btn kpz-btn-primary" disabled={busy}
                onClick={() => void connect(offline ? "launch-and-connect" : locked ? "request-unlock" : "associate")}>
                {locked && <IconUnlock />}
                {busy ? t("ext.popup.waiting") : offline ? t("ext.popup.launch_reconnect") : locked ? t("ext.popup.unlock") : t("ext.popup.pair")}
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
    <div class={`kpz-popup-root${resize === "idle" ? "" : " kpz-resizing"}`}>
      {generatorOpen ? (
        <GeneratorView options={generatorOptions} rules={generatorRules} host={host}
          onOptions={(next) => {
            setGeneratorOptions(next);
            void saveGeneratorOptions(next);
          }}
          onCopy={(pw) => copy(pw, t("ext.detail.password_copied"))}
          onBack={closeGenerator}
          onFill={tabId && generatorRules ? async (password) => {
            const res = await chrome.tabs.sendMessage(tabId, { type: "kpz-fill-generated", password })
              .catch(() => null) as { ok?: boolean } | null;
            if (!res?.ok) flash(t("ext.popup.no_password_field"));
            return Boolean(res?.ok);
          } : undefined} />
      ) : <main>
        <header class="kpz-topbar">
          <button ref={menuBtnRef} class="kpz-icon-btn" title={t("ext.popup.menu_tooltip")} aria-haspopup="menu" aria-expanded={menuOpen}
            onClick={() => setMenuOpen((open) => !open)}>
            <IconMoreVertical size={18} />
          </button>
          <div class="kpz-search">
            <IconSearch size={16} />
            <input ref={searchRef} aria-label={t("ext.popup.search_aria")} placeholder={t("ext.popup.search_placeholder")} value={query}
              onInput={(event) => update({ query: event.currentTarget.value, selectedUuid: null })} />
            {query && <button class="kpz-icon-btn" title={t("ext.popup.clear_search")} onClick={() => {
              update({ query: "", selectedUuid: null });
              searchRef.current?.focus();
            }}><IconX /></button>}
          </div>
          <button ref={generatorRef} class="kpz-icon-btn" title={t("generator.title")}
            onClick={() => update({ generatorOpen: true })}><IconSparkles size={17} /></button>
        </header>
        {!settings.defaultPmPromptDismissed && defaultPm?.canToggle && !defaultPm.enabled && (
          <div class="kpz-banner">
            <span class="kpz-grow">{t("ext.popup.default_pm_prompt")}</span>
            <button class="kpz-btn kpz-btn-primary kpz-compact" onClick={async () => {
              const res = await setDefaultPmFromUserGesture(true, defaultPm.hasPermission, {
                onPermissionPrompt: closeOnceDoorhangerTakesFocus,
              });
              setDefaultPm(res.status);
              if (res.status.enabled) flash(t("ext.popup.default_pm_set"));
              else if (res.denied) flash(t("ext.popup.permission_skipped"));
            }}>{t("ext.popup.set_as_default")}</button>
            <button class="kpz-icon-btn" title={t("ext.popup.dismiss")} onClick={async () => {
              const res = await sendBg<{ settings: ExtensionSettings }>({
                type: "update-settings", patch: { defaultPmPromptDismissed: true },
              });
              if (res.settings) setSettings(res.settings);
            }}><IconX /></button>
          </div>
        )}
        <div ref={panesRef} class="kpz-panes"
          style={listWidth ? { "--kpz-list-width": `${listWidth}px` } as Record<string, string> : undefined}>
          <aside ref={listPaneRef} class="kpz-list">
            <div ref={listRef} class="kpz-list-scroll">
              {rows(matches, sections ? t("ext.popup.section_this_site") : undefined)}
              {rows(favorites, t("workspace.sidebar.favorites"))}
              {rows(other, t("workspace.sidebar.all_items"))}
              {!ordered.length && !searching && (
                <p class="kpz-empty">{searchFailed ? t("ext.popup.load_failed") : t("ext.popup.no_matches")}</p>
              )}
            </div>
          </aside>
          <div class="kpz-pane-splitter" role="separator" aria-orientation="vertical" aria-label={t("ext.popup.resize_list_aria")}
            data-state={resize} onPointerDown={startResize} />
          {selectedUuid && ordered.some((entry) => entry.uuid === selectedUuid) ? (
            <Detail key={selectedUuid} uuid={selectedUuid} icons={icons} dark={dark} copy={copy}
              onFill={host && tabId ? () => void fill(selectedUuid) : undefined} />
          ) : !searching && <div class="kpz-center-view kpz-muted">{t("ext.popup.select_item")}</div>}
        </div>
        {host && tabId && siteDisabled && (
          <footer class="kpz-site-bar">
            <IconBan size={14} />
            <span class="kpz-grow kpz-ellipsis" title={host}>{t("ext.popup.disabled_on_host", { host })}</span>
            <button class="kpz-btn kpz-compact" onClick={() => void toggleSite()}>{t("ext.popup.enable_action")}</button>
          </footer>
        )}
      </main>}
      {menuOpen && (
        <div class="kpz-menu-backdrop" onMouseDown={() => setMenuOpen(false)}>
          <div ref={menuRef} class="kpz-menu" role="menu" onMouseDown={(event) => event.stopPropagation()}>
            {host && tabId && (
              <>
                <div class="kpz-menu-label kpz-ellipsis" title={host}>{host}</div>
                <button class="kpz-menu-item" role="menuitem" onClick={() => {
                  setMenuOpen(false);
                  void toggleSite();
                }}>
                  {siteDisabled ? <IconCheck size={16} /> : <IconBan size={16} />}
                  <span>{siteDisabled ? t("ext.popup.enable_on_site") : t("ext.popup.disable_on_site")}</span>
                </button>
                <button class="kpz-menu-item" role="menuitem" onClick={() => {
                  setMenuOpen(false);
                  chrome.tabs.sendMessage(tabId, { type: "kpz-start-custom-picker" }).catch(() => {});
                  window.close();
                }}>
                  <IconCrosshair size={16} />
                  <span>{t("ext.popup.map_login_fields")}</span>
                </button>
                <div class="kpz-menu-divider" role="separator" />
              </>
            )}
            <button class="kpz-menu-item" role="menuitem" onClick={() => {
              setMenuOpen(false);
              chrome.runtime.openOptionsPage();
            }}>
              <IconSettings size={16} />
              <span>{t("ext.popup.extension_settings")}</span>
            </button>
          </div>
        </div>
      )}
      {notification}
    </div>
  );
}

// Firefox clips the popup to its panel's corner radius and sets the same radius on <body>
// (24px, 18px with compact density, 0 where Linux can't draw rounded panels). Chrome popups
// are square, so this stays 0 there.
document.body.style.setProperty("--kpz-popup-corner",
  getComputedStyle(document.body).borderBottomLeftRadius || "0px");

render(<PopupApp />, document.getElementById("root")!);
