import { render } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import {
  applyThemeAttribute,
  formatPasswordColored,
  getActiveTab,
  resolveEffectiveTheme,
  sendBg,
} from "../../shared/browser-api";
import { normalizeHost } from "../../shared/storage";
import {
  DEFAULT_GENERATOR_OPTIONS,
  DEFAULT_SETTINGS,
  type Capabilities,
  type EntryDetail,
  type EntrySummary,
  type ExtensionSettings,
  type GeneratorOptions,
  type GroupNode,
  type IconBundle,
  type PopupTransientState,
} from "../../shared/types";
import { EntryBadge, TotpRing } from "../components/EntryBadge";
import {
  IconBan,
  IconClock,
  IconCrosshair,
  IconEye,
  IconEyeOff,
  IconFillArrow,
  IconFingerprint,
  IconKey,
  IconLock,
  IconPencil,
  IconPlus,
  IconPopout,
  IconSearch,
  IconSettings,
  IconStar,
  IconTrash,
  IconUnlock,
  IconX,
  KpzLogoMark,
} from "../components/Icons";
import { EntryForm } from "./EntryForm";
import { GeneratorDrawer } from "./GeneratorDrawer";

const urlParams = new URLSearchParams(window.location.search);
const isPopout = urlParams.get("popout") === "1";
const popoutSourceTabId = urlParams.get("sourceTabId")
  ? Number(urlParams.get("sourceTabId"))
  : null;

/** Matches crates/keepassz/src/ui_helpers.rs::split_url_scheme */
function splitUrlScheme(url: string): [string, string] {
  const pos = url.indexOf("://");
  if (pos >= 0) {
    return [url.slice(0, pos + 3), url.slice(pos + 3)];
  }
  return ["", url];
}

function PopupApp() {
  const searchRef = useRef<HTMLInputElement>(null);
  const [dark, setDark] = useState(true);
  const [loading, setLoading] = useState(true);
  const [capabilities, setCapabilities] = useState<Capabilities | null>(null);
  const [settings, setSettings] = useState<ExtensionSettings>(DEFAULT_SETTINGS);
  const [exclusion, setExclusion] = useState<{ excluded: boolean; reason?: string; rule?: string }>({
    excluded: false,
  });

  const [tabId, setTabId] = useState<number | null>(popoutSourceTabId);
  const [tabUrl, setTabUrl] = useState("");
  const [tabTitle, setTabTitle] = useState("");
  const [pageHasForm, setPageHasForm] = useState(false);

  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState("suggested");
  const [entries, setEntries] = useState<EntrySummary[]>([]);
  const [icons, setIcons] = useState<IconBundle>({ builtin: {}, custom: {} });
  const [groups, setGroups] = useState<GroupNode[]>([]);

  const [selectedUuid, setSelectedUuid] = useState<string | null>(null);
  const [detail, setDetail] = useState<EntryDetail | null>(null);
  const [revealedPassword, setRevealedPassword] = useState<string | null>(null);
  const [editMode, setEditMode] = useState<"none" | "new" | "edit">("none");

  const [generatorOpen, setGeneratorOpen] = useState(false);
  const [genOptions, setGenOptions] = useState<GeneratorOptions>(DEFAULT_GENERATOR_OPTIONS);
  const [genHistory, setGenHistory] = useState<string[]>([]);

  const [toast, setToast] = useState<string | null>(null);
  const [busyAction, setBusyAction] = useState(false);

  const flashToast = (msg: string) => {
    setToast(msg);
    setTimeout(() => setToast((cur) => (cur === msg ? null : cur)), 2000);
  };

  // Persist transient state for 30s (reopen continuity)
  const saveTransient = (patch: Partial<PopupTransientState> = {}) => {
    const state: PopupTransientState = {
      updatedAt: Date.now(),
      query: patch.query ?? query,
      filter: patch.filter ?? filter,
      selectedUuid: patch.selectedUuid !== undefined ? patch.selectedUuid : selectedUuid,
      generatorOpen: patch.generatorOpen ?? generatorOpen,
      generatorOptions: patch.generatorOptions ?? genOptions,
      generatedHistory: patch.generatedHistory ?? genHistory,
    };
    void sendBg({ type: "set-popup-state", state });
  };

  const loadEntries = async (q: string, f: string, url: string, preferUuid?: string | null) => {
    const res = await sendBg<{
      entries: EntrySummary[];
      icons: IconBundle;
      error?: string;
    }>({
      type: "search-entries",
      query: q,
      filter: f,
      url,
      limit: 120,
    });
    if (res.error) return;
    setEntries(res.entries);
    setIcons((prev) => ({
      builtin: { ...prev.builtin, ...res.icons.builtin },
      custom: { ...prev.custom, ...res.icons.custom },
    }));
    const nextSel =
      preferUuid && res.entries.some((e) => e.uuid === preferUuid)
        ? preferUuid
        : res.entries[0]?.uuid ?? null;
    setSelectedUuid(nextSel);
  };

  const refreshStatusAndLoad = async () => {
    setLoading(true);
    try {
      let activeTab: chrome.tabs.Tab | null = null;
      if (popoutSourceTabId) {
        activeTab = await chrome.tabs.get(popoutSourceTabId).catch(() => null);
      }
      if (!activeTab) {
        activeTab = await getActiveTab();
      }
      const curTabId = activeTab?.id ?? null;
      const curUrl = activeTab?.url ?? "";
      setTabId(curTabId);
      setTabUrl(curUrl);
      setTabTitle(activeTab?.title ?? "");

      if (curTabId && /^https?:\/\//.test(curUrl)) {
        chrome.tabs
          .sendMessage(curTabId, { type: "kpz-page-form-info" })
          .then((info: { hasForm?: boolean } | undefined) => {
            setPageHasForm(Boolean(info?.hasForm));
          })
          .catch(() => setPageHasForm(false));
      }

      const [status, transientRes] = await Promise.all([
        sendBg<{
          capabilities: Capabilities;
          settings: ExtensionSettings;
          exclusion: { excluded: boolean; reason?: string; rule?: string };
        }>({ type: "get-status", url: curUrl, tabId: curTabId }),
        sendBg<{ state: PopupTransientState | null }>({ type: "get-popup-state" }),
      ]);

      setCapabilities(status.capabilities);
      setSettings(status.settings);
      setExclusion(status.exclusion);

      const effTheme = resolveEffectiveTheme(status.settings.theme, status.capabilities.theme);
      applyThemeAttribute(effTheme);
      setDark(effTheme === "dark");

      const tr = transientRes.state;
      const initQuery = tr?.query ?? "";
      const initFilter = tr?.filter ?? "suggested";
      if (tr) {
        setQuery(initQuery);
        setFilter(initFilter);
        setGeneratorOpen(tr.generatorOpen);
        setGenOptions(tr.generatorOptions);
        setGenHistory(tr.generatedHistory);
      }

      if (
        status.capabilities.connected &&
        status.capabilities.vaultUnlocked &&
        status.capabilities.associated
      ) {
        await loadEntries(initQuery, initFilter, curUrl, tr?.selectedUuid ?? null);
        const grpRes = await sendBg<{ groups: GroupNode[] }>({ type: "get-groups" }).catch(() => ({
          groups: [],
        }));
        setGroups(grpRes.groups);
      }
    } finally {
      setLoading(false);
      setTimeout(() => searchRef.current?.focus(), 40);
    }
  };

  useEffect(() => {
    void refreshStatusAndLoad();
  }, []);

  // Load selected entry details
  useEffect(() => {
    if (!selectedUuid || !capabilities?.vaultUnlocked || !capabilities.associated) {
      setDetail(null);
      setRevealedPassword(null);
      return;
    }
    setRevealedPassword(null);
    let cancelled = false;
    void sendBg<{ entry: EntryDetail; icons: IconBundle }>({
      type: "get-entry",
      uuid: selectedUuid,
      includeSecret: false,
    })
      .then((res) => {
        if (cancelled || !res.entry) return;
        setDetail(res.entry);
        if (res.icons) {
          setIcons((prev) => ({
            builtin: { ...prev.builtin, ...res.icons.builtin },
            custom: { ...prev.custom, ...res.icons.custom },
          }));
        }
      })
      .catch(() => {
        if (!cancelled) setDetail(null);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedUuid, capabilities?.vaultUnlocked, capabilities?.associated]);

  // Live TOTP countdown & rollover refresh
  useEffect(() => {
    if (!detail?.totp || !selectedUuid) return;
    const id = setInterval(() => {
      setDetail((prev) => {
        if (!prev?.totp) return prev;
        if (prev.totp.remainingSecs <= 1) {
          void sendBg<{ entry: EntryDetail }>({
            type: "get-entry",
            uuid: selectedUuid,
            includeSecret: false,
          }).then((r) => {
            if (r.entry) setDetail(r.entry);
          });
          return prev;
        }
        return {
          ...prev,
          totp: { ...prev.totp, remainingSecs: prev.totp.remainingSecs - 1 },
        };
      });
    }, 1000);
    return () => clearInterval(id);
  }, [Boolean(detail?.totp), selectedUuid]);

  // Keyboard navigation
  useEffect(() => {
    const onKeyDown = (ev: KeyboardEvent) => {
      if (editMode !== "none") return;
      if (ev.key === "Escape") {
        if (generatorOpen) {
          ev.preventDefault();
          setGeneratorOpen(false);
          saveTransient({ generatorOpen: false });
        } else if (query) {
          ev.preventDefault();
          setQuery("");
          void loadEntries("", filter, tabUrl);
        }
        return;
      }
      if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
        if (entries.length === 0) return;
        ev.preventDefault();
        const curIdx = entries.findIndex((e) => e.uuid === selectedUuid);
        const delta = ev.key === "ArrowDown" ? 1 : -1;
        const nextIdx =
          curIdx === -1 ? 0 : (curIdx + delta + entries.length) % entries.length;
        const nextUuid = entries[nextIdx].uuid;
        setSelectedUuid(nextUuid);
        saveTransient({ selectedUuid: nextUuid });
        return;
      }
      if (ev.key === "Enter" && selectedUuid && !generatorOpen) {
        const activeTag = document.activeElement?.tagName.toLowerCase();
        if (activeTag === "button" || activeTag === "select") return;
        ev.preventDefault();
        void handleAutofill(selectedUuid);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [entries, selectedUuid, generatorOpen, query, filter, tabUrl, editMode]);

  const copyText = async (text: string, label = "Copied") => {
    try {
      await navigator.clipboard.writeText(text);
      flashToast(label);
    } catch {
      flashToast("Copy failed");
    }
  };

  const copySecretPassword = async (uuid: string) => {
    const res = await sendBg<{ entry: EntryDetail }>({
      type: "get-entry",
      uuid,
      includeSecret: true,
    });
    if (res.entry?.password) {
      await copyText(res.entry.password, "Password copied");
    }
  };

  const toggleRevealPassword = async () => {
    if (!detail) return;
    if (revealedPassword !== null) {
      setRevealedPassword(null);
      return;
    }
    const res = await sendBg<{ entry: EntryDetail }>({
      type: "get-entry",
      uuid: detail.uuid,
      includeSecret: true,
    });
    setRevealedPassword(res.entry?.password ?? "");
  };

  const handleAutofill = async (uuid: string) => {
    if (!tabId) return;
    await sendBg({ type: "fill-entry-on-tab", tabId, uuid, url: tabUrl });
    if (!isPopout) window.close();
  };

  const handleAutofillGenerated = async (pw: string) => {
    if (!tabId) return;
    await chrome.tabs.sendMessage(tabId, { type: "kpz-fill-generated", password: pw }).catch(() => {});
    if (!isPopout) window.close();
  };

  const handleAssociate = async () => {
    setBusyAction(true);
    try {
      await sendBg({ type: "associate" });
      await refreshStatusAndLoad();
    } catch (e) {
      flashToast(e instanceof Error ? e.message : "Pairing failed");
    } finally {
      setBusyAction(false);
    }
  };

  const handleUnlock = async () => {
    setBusyAction(true);
    try {
      const res = await sendBg<{ unlocked: boolean }>({ type: "request-unlock" });
      if (res.unlocked) {
        await refreshStatusAndLoad();
      }
    } finally {
      setBusyAction(false);
    }
  };

  const handleLock = async () => {
    await sendBg({ type: "lock-database" });
    await refreshStatusAndLoad();
  };

  const handleToggleSiteExclusion = async () => {
    if (!tabUrl || !/^https?:\/\//.test(tabUrl)) return;
    if (exclusion.excluded) {
      const res = await sendBg<{ settings: ExtensionSettings }>({
        type: "restore-exclusion",
        reason: exclusion.reason,
        rule: exclusion.rule,
        url: tabUrl,
        tabId,
      });
      if (res.settings) setSettings(res.settings);
      setExclusion({ excluded: false });
      flashToast("Enabled on this site");
    } else {
      const res = await sendBg<{ host: string; settings: ExtensionSettings }>({
        type: "exclude-host",
        url: tabUrl,
        tabId,
      });
      if (res.settings) setSettings(res.settings);
      setExclusion({ excluded: true, reason: "host", rule: res.host });
      flashToast(`Hidden on ${res.host}`);
    }
  };

  const host = tabUrl && /^https?:\/\//.test(tabUrl) ? normalizeHost(tabUrl) : "";

  if (loading) {
    return (
      <div class="kpz-popup-root">
        <div class="kpz-center-view" style={{ color: "var(--kpz-text-muted)" }}>
          <KpzLogoMark size={32} />
          <span>Connecting to KeePassZ…</span>
        </div>
      </div>
    );
  }

  if (!capabilities?.connected) {
    return (
      <div class="kpz-popup-root">
        <div class="kpz-topbar">
          <div class="kpz-brand-chip">
            <KpzLogoMark size={18} />
            <strong style={{ fontSize: "13px" }}>KeePassZ</strong>
          </div>
          <div style={{ flex: 1 }} />
          <button
            type="button"
            class="kpz-icon-btn"
            onClick={() => chrome.runtime.openOptionsPage()}
            title="Settings"
          >
            <IconSettings size={15} />
          </button>
        </div>
        <div class="kpz-center-view">
          <KpzLogoMark size={44} />
          <div style={{ fontWeight: 600, fontSize: "15.5px" }}>KeePassZ Desktop Not Connected</div>
          <div style={{ fontSize: "12.5px", color: "var(--kpz-text-muted)", maxWidth: "380px" }}>
            Open KeePassZ desktop and verify Browser Integration is enabled in Settings → Browser.
          </div>
          <button
            type="button"
            class="kpz-btn kpz-btn-primary"
            onClick={() => void refreshStatusAndLoad()}
          >
            Reconnect
          </button>
        </div>
      </div>
    );
  }

  if (!capabilities.vaultUnlocked) {
    return (
      <div class="kpz-popup-root">
        <div class="kpz-topbar">
          <div class="kpz-brand-chip">
            <KpzLogoMark size={18} />
            <strong style={{ fontSize: "13px" }}>KeePassZ</strong>
          </div>
          <div style={{ flex: 1 }} />
          <button
            type="button"
            class="kpz-icon-btn"
            onClick={() => chrome.runtime.openOptionsPage()}
            title="Settings"
          >
            <IconSettings size={15} />
          </button>
        </div>
        <div class="kpz-center-view">
          <KpzLogoMark size={44} />
          <div style={{ fontWeight: 600, fontSize: "15.5px" }}>KeePassZ is Locked</div>
          <div style={{ fontSize: "12.5px", color: "var(--kpz-text-muted)" }}>
            Unlock your vault in KeePassZ desktop to browse and autofill items.
          </div>
          <button
            type="button"
            class="kpz-btn kpz-btn-primary"
            disabled={busyAction}
            onClick={() => void handleUnlock()}
          >
            <IconUnlock size={14} />
            <span>{busyAction ? "Waiting for unlock…" : "Unlock KeePassZ"}</span>
          </button>
        </div>
      </div>
    );
  }

  if (!capabilities.associated) {
    return (
      <div class="kpz-popup-root">
        <div class="kpz-topbar">
          <div class="kpz-brand-chip">
            <KpzLogoMark size={18} />
            <strong style={{ fontSize: "13px" }}>KeePassZ</strong>
          </div>
        </div>
        <div class="kpz-center-view">
          <KpzLogoMark size={44} />
          <div style={{ fontWeight: 600, fontSize: "15.5px" }}>Connect Browser to KeePassZ</div>
          <div style={{ fontSize: "12.5px", color: "var(--kpz-text-muted)", maxWidth: "400px" }}>
            Pair this browser with <strong>{capabilities.vaultName || "your vault"}</strong> using
            an encrypted local NaCl session.
          </div>
          <button
            type="button"
            class="kpz-btn kpz-btn-primary"
            disabled={busyAction}
            onClick={() => void handleAssociate()}
          >
            {busyAction ? "Approve in KeePassZ…" : "Connect to KeePassZ"}
          </button>
        </div>
      </div>
    );
  }

  const showSections = filter === "suggested" && !query.trim();
  const matchedEntries = showSections ? entries.filter((e) => e.matchedForUrl) : entries;
  const recentEntries = showSections ? entries.filter((e) => !e.matchedForUrl) : [];

  const renderEntryRow = (entry: EntrySummary, showQuickFill: boolean) => {
    const isSel = selectedUuid === entry.uuid;
    return (
      <button
        key={entry.uuid}
        type="button"
        class={`kpz-entry-row ${isSel ? "selected" : ""}`}
        onClick={() => {
          setEditMode("none");
          setSelectedUuid(entry.uuid);
          saveTransient({ selectedUuid: entry.uuid });
        }}
        onDblClick={() => void handleAutofill(entry.uuid)}
      >
        <EntryBadge
          title={entry.title}
          iconId={entry.iconId}
          customIconUuid={entry.customIconUuid}
          icons={icons}
          dark={dark}
          selected={isSel}
          size={30}
        />
        <div class="kpz-entry-meta">
          <div class="kpz-entry-title">{entry.title}</div>
          <div class="kpz-entry-sub kpz-disambig">{entry.username || entry.subtitle}</div>
        </div>
        {entry.hasTotp && (
          <span class="kpz-entry-meta-icon" title="Has 2FA">
            <IconClock size={13} />
          </span>
        )}
        {entry.hasPasskey && (
          <span class="kpz-entry-meta-icon" title="Has Passkey">
            <IconFingerprint size={13} />
          </span>
        )}
        {showQuickFill && pageHasForm && (
          <span
            class="kpz-row-fill-btn"
            onClick={(e) => {
              e.stopPropagation();
              void handleAutofill(entry.uuid);
            }}
          >
            Fill
          </span>
        )}
      </button>
    );
  };

  return (
    <div class="kpz-popup-root">
      {/* Top Bar — mirrors KeePassZ Desktop's Search + "+ New" + Utility icons */}
      <div class="kpz-topbar">
        <button
          type="button"
          class="kpz-icon-btn"
          title={`Connected: ${capabilities.vaultName || "KeePassZ"} — Click to Lock`}
          onClick={() => void handleLock()}
        >
          <KpzLogoMark size={19} />
        </button>

        <div class="kpz-search-wrap">
          <span class="kpz-search-icon">
            <IconSearch size={14} />
          </span>
          <input
            ref={searchRef}
            type="text"
            class="kpz-search-input"
            placeholder="Search all items…"
            value={query}
            onInput={(e) => {
              const q = (e.target as HTMLInputElement).value;
              setQuery(q);
              saveTransient({ query: q });
              void loadEntries(q, filter, tabUrl);
            }}
          />
          {query && (
            <button
              type="button"
              class="kpz-search-clear"
              onClick={() => {
                setQuery("");
                saveTransient({ query: "" });
                void loadEntries("", filter, tabUrl);
                searchRef.current?.focus();
              }}
            >
              <IconX size={13} />
            </button>
          )}
        </div>

        <button
          type="button"
          class="kpz-new-btn"
          title="Add new item"
          onClick={() => {
            setGeneratorOpen(false);
            setEditMode("new");
          }}
        >
          <IconPlus size={14} strokeWidth={2.2} />
          <span>New</span>
        </button>

        <button
          type="button"
          class={`kpz-icon-btn ${generatorOpen ? "active" : ""}`}
          title="Password Generator"
          onClick={() => {
            const next = !generatorOpen;
            setGeneratorOpen(next);
            saveTransient({ generatorOpen: next });
          }}
        >
          <IconKey size={15} />
        </button>

        {!isPopout && (
          <button
            type="button"
            class="kpz-icon-btn"
            title="Pop out window"
            onClick={() => {
              void sendBg({ type: "open-popout", sourceTabId: tabId });
              window.close();
            }}
          >
            <IconPopout size={14} />
          </button>
        )}

        <button
          type="button"
          class="kpz-icon-btn"
          title="Extension Settings"
          onClick={() => chrome.runtime.openOptionsPage()}
        >
          <IconSettings size={15} />
        </button>
      </div>

      {/* One-time prompt to disable conflicting built-in browser password manager */}
      {!settings.defaultPmPromptDismissed && (
        <div class="kpz-banner">
          <span>Disable browser&apos;s built-in password manager to avoid duplicate prompts?</span>
          <div style={{ display: "flex", gap: "4px", flexShrink: 0, alignItems: "center" }}>
            <button
              type="button"
              class="kpz-btn kpz-btn-primary"
              style={{ padding: "3px 8px", fontSize: "11px" }}
              onClick={async () => {
                const res = await sendBg<{ ok: boolean; settings: ExtensionSettings }>({
                  type: "disable-browser-pm",
                });
                if (res.settings) setSettings(res.settings);
                flashToast(res.ok ? "Built-in manager disabled" : "Permission skipped");
              }}
            >
              Turn Off
            </button>
            <button
              type="button"
              class="kpz-icon-btn"
              style={{ width: "22px", height: "22px" }}
              title="Dismiss"
              onClick={async () => {
                const res = await sendBg<{ settings: ExtensionSettings }>({
                  type: "update-settings",
                  patch: { defaultPmPromptDismissed: true },
                });
                if (res.settings) setSettings(res.settings);
              }}
            >
              <IconX size={13} />
            </button>
          </div>
        </div>
      )}

      {/* Two-Pane Workspace */}
      <div class="kpz-panes">
        {/* Left Column: Filter Tabs + Entry List + Site Hide Footer */}
        <div class="kpz-left-pane">
          <div class="kpz-filter-bar">
            {(
              [
                ["suggested", "Suggested"],
                ["all", "All"],
                ["favorites", "Favorites"],
                ["totp", "OTP"],
              ] as const
            ).map(([id, label]) => (
              <button
                key={id}
                type="button"
                class={`kpz-filter-tab ${filter === id ? "active" : ""}`}
                onClick={() => {
                  setFilter(id);
                  saveTransient({ filter: id });
                  void loadEntries(query, id, tabUrl);
                }}
              >
                {label}
              </button>
            ))}
          </div>

          <div class="kpz-list-scroll">
            {showSections && matchedEntries.length > 0 && (
              <div class="kpz-section-label">
                <span>{host || "This Site"}</span>
                <span>{matchedEntries.length}</span>
              </div>
            )}
            {matchedEntries.map((entry) => renderEntryRow(entry, Boolean(entry.matchedForUrl)))}

            {showSections && recentEntries.length > 0 && (
              <>
                <div class="kpz-section-label">
                  <span>All Items</span>
                  <span>{recentEntries.length}</span>
                </div>
                {recentEntries.map((entry) => renderEntryRow(entry, false))}
              </>
            )}

            {entries.length === 0 && (
              <div
                style={{
                  padding: "28px 12px",
                  textAlign: "center",
                  color: "var(--kpz-text-muted)",
                  fontSize: "12px",
                }}
              >
                No matching items
              </div>
            )}
          </div>

          {/* Left Footer: Current vault / site 1-click Hide toggle */}
          <div class="kpz-left-footer">
            {host ? (
              <>
                <span
                  style={{
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                    whiteSpace: "nowrap",
                    display: "inline-flex",
                    alignItems: "center",
                    gap: "5px",
                    color: exclusion.excluded ? "var(--kpz-warning)" : "var(--kpz-text-muted)",
                  }}
                  title={host}
                >
                  {exclusion.excluded && <IconBan size={12} />}
                  <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                    {exclusion.excluded ? `Hidden: ${host}` : host}
                  </span>
                </span>
                <button
                  type="button"
                  class="kpz-btn"
                  style={{ padding: "2px 8px", fontSize: "11px", flexShrink: 0 }}
                  onClick={() => void handleToggleSiteExclusion()}
                >
                  {exclusion.excluded ? "Enable" : "Hide"}
                </button>
              </>
            ) : (
              <>
                <span style={{ display: "inline-flex", alignItems: "center", gap: "5px" }}>
                  <IconLock size={12} />
                  <span>{capabilities.vaultName || "KeePassZ"}</span>
                </span>
                <span>{entries.length} items</span>
              </>
            )}
          </div>
        </div>

        {/* Right Detail Pane — mirrors KeePassZ Desktop Detail View */}
        <div class="kpz-right-pane">
          {editMode === "new" ? (
            <EntryForm
              defaultTitle={tabTitle || host}
              defaultUrl={tabUrl && /^https?:\/\//.test(tabUrl) ? tabUrl : ""}
              groups={groups}
              onSaved={async (uuid) => {
                setEditMode("none");
                await loadEntries(query, filter, tabUrl, uuid);
                flashToast("Item saved");
              }}
              onCancel={() => setEditMode("none")}
            />
          ) : editMode === "edit" && detail ? (
            <EntryForm
              initial={detail}
              defaultTitle={detail.title}
              defaultUrl={detail.url}
              groups={groups}
              onSaved={async (uuid) => {
                setEditMode("none");
                await loadEntries(query, filter, tabUrl, uuid);
                flashToast("Item updated");
              }}
              onCancel={() => setEditMode("none")}
            />
          ) : detail ? (
            <>
              {/* Header: Squircle Badge + Title */}
              <div class="kpz-detail-header">
                <EntryBadge
                  title={detail.title}
                  iconId={detail.iconId}
                  customIconUuid={detail.customIconUuid}
                  icons={icons}
                  dark={dark}
                  size={40}
                />
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div class="kpz-detail-title">{detail.title}</div>
                  {detail.groupName && <div class="kpz-detail-sub">{detail.groupName}</div>}
                </div>
              </div>

              {/* Action Toolbar: Primary Autofill + Quiet Desktop Icon Actions */}
              <div class="kpz-detail-toolbar">
                {tabId && /^https?:\/\//.test(tabUrl) ? (
                  <button
                    type="button"
                    class="kpz-btn kpz-btn-primary"
                    style={{ padding: "5px 12px" }}
                    onClick={() => void handleAutofill(detail.uuid)}
                  >
                    <IconFillArrow size={14} />
                    <span>Autofill</span>
                  </button>
                ) : (
                  <span />
                )}
                <div style={{ display: "flex", alignItems: "center", gap: "2px" }}>
                  <button
                    type="button"
                    class="kpz-icon-btn"
                    title="Edit item"
                    onClick={async () => {
                      const full = await sendBg<{ entry: EntryDetail }>({
                        type: "get-entry",
                        uuid: detail.uuid,
                        includeSecret: true,
                      });
                      if (full.entry) setDetail(full.entry);
                      setEditMode("edit");
                    }}
                  >
                    <IconPencil size={15} />
                  </button>
                  <button
                    type="button"
                    class="kpz-icon-btn"
                    title={detail.favorite ? "Favorited" : "Not favorited"}
                    style={{ color: detail.favorite ? "var(--kpz-warning)" : undefined }}
                    onClick={async () => {
                      const full = await sendBg<{ entry: EntryDetail }>({
                        type: "get-entry",
                        uuid: detail.uuid,
                        includeSecret: true,
                      });
                      if (!full.entry) return;
                      await sendBg({
                        type: "save-entry",
                        uuid: full.entry.uuid,
                        title: full.entry.title,
                        username: full.entry.username,
                        password: full.entry.password ?? "",
                        url: full.entry.url,
                        notes: full.entry.notes,
                        groupUuid: full.entry.groupUuid,
                        favorite: !full.entry.favorite,
                      });
                      setDetail({ ...full.entry, favorite: !full.entry.favorite });
                      await loadEntries(query, filter, tabUrl, detail.uuid);
                    }}
                  >
                    <IconStar size={15} filled={detail.favorite} />
                  </button>
                  <button
                    type="button"
                    class="kpz-icon-btn"
                    title="Move to Trash"
                    onClick={async () => {
                      const res = await sendBg<{ ok: boolean }>({
                        type: "delete-entry",
                        uuid: detail.uuid,
                      });
                      if (res.ok) {
                        await loadEntries(query, filter, tabUrl);
                        flashToast("Moved to Trash");
                      }
                    }}
                  >
                    <IconTrash size={14} />
                  </button>
                </div>
              </div>

              {/* Grouped Primary Credentials Card (matches KeePassZ desktop grouped_card) */}
              {(detail.username || detail.hasPassword || detail.totp) && (
                <div class="kpz-field-card">
                  {detail.username && (
                    <div
                      class="kpz-field-row"
                      onClick={() => void copyText(detail.username, "Username copied")}
                      title="Click to copy username"
                    >
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <div class="kpz-field-label">Username</div>
                        <div class="kpz-field-value kpz-disambig">{detail.username}</div>
                      </div>
                      <span class="kpz-copy-hint">Copy</span>
                    </div>
                  )}

                  {detail.hasPassword && (
                    <div
                      class="kpz-field-row"
                      onClick={() => void copySecretPassword(detail.uuid)}
                      title="Click to copy password"
                    >
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <div class="kpz-field-label">Password</div>
                        <div
                          class={`kpz-field-value ${revealedPassword !== null ? "kpz-mono" : ""}`}
                        >
                          {revealedPassword !== null
                            ? formatPasswordColored(revealedPassword).map((t, idx) => (
                                <span key={idx} class={t.cls}>
                                  {t.ch}
                                </span>
                              ))
                            : "••••••••••"}
                        </div>
                      </div>
                      <div class="kpz-field-actions">
                        <span class="kpz-copy-hint">Copy</span>
                        <button
                          type="button"
                          class="kpz-icon-btn"
                          style={{ width: "26px", height: "26px" }}
                          title={revealedPassword !== null ? "Hide password" : "Reveal password"}
                          onClick={(e) => {
                            e.stopPropagation();
                            void toggleRevealPassword();
                          }}
                        >
                          {revealedPassword !== null ? (
                            <IconEyeOff size={14} />
                          ) : (
                            <IconEye size={14} />
                          )}
                        </button>
                      </div>
                    </div>
                  )}

                  {detail.totp && (
                    <div
                      class="kpz-field-row"
                      onClick={() => void copyText(detail.totp!.code, "One-time password copied")}
                      title="Click to copy one-time password"
                    >
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <div class="kpz-field-label">One-Time Password</div>
                        <div
                          class="kpz-field-value kpz-tabular"
                          style={{ fontSize: "15px", fontWeight: 600, letterSpacing: "0.06em" }}
                        >
                          {detail.totp.formatted}
                        </div>
                      </div>
                      <div class="kpz-field-actions">
                        <span class="kpz-copy-hint">Copy</span>
                        <TotpRing
                          remaining={detail.totp.remainingSecs}
                          period={detail.totp.periodSecs}
                        />
                      </div>
                    </div>
                  )}
                </div>
              )}

              {/* Website Row (matches desktop split_url_scheme styling) */}
              {detail.url && (
                <div
                  class="kpz-field-row"
                  style={{ borderRadius: "8px", borderBottom: "none", padding: "8px 10px", marginBottom: "6px" }}
                  onClick={() => void chrome.tabs.create({ url: detail.url })}
                  title="Open website"
                >
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div class="kpz-field-label">Website</div>
                    <div class="kpz-field-value" style={{ fontSize: "12.5px" }}>
                      {(() => {
                        const [scheme, rest] = splitUrlScheme(detail.url);
                        return (
                          <>
                            {scheme && <span class="kpz-url-scheme">{scheme}</span>}
                            <span class="kpz-url-host">{rest}</span>
                          </>
                        );
                      })()}
                    </div>
                  </div>
                  <span class="kpz-copy-hint">Open</span>
                </div>
              )}

              {/* Passkey Block (matches KeePassZ desktop Passkey section) */}
              {detail.passkey && (
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: "10px",
                    padding: "8px 10px",
                    marginBottom: "8px",
                  }}
                >
                  <span class="kpz-passkey-icon-box">
                    <IconFingerprint size={17} />
                  </span>
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div class="kpz-field-label">Passkey</div>
                    <div class="kpz-field-value kpz-disambig" style={{ fontSize: "12.5px" }}>
                      {detail.passkey.username || detail.passkey.rpId}
                    </div>
                    <div style={{ fontSize: "11px", color: "var(--kpz-text-muted)" }}>
                      {detail.passkey.rpId}
                    </div>
                  </div>
                </div>
              )}

              {/* Custom Fields */}
              {detail.customFields.length > 0 && (
                <div class="kpz-field-card">
                  {detail.customFields.map((cf, i) => (
                    <div
                      key={i}
                      class={`kpz-field-row ${cf.protected || !cf.value ? "static" : ""}`}
                      onClick={() => {
                        if (!cf.protected && cf.value) {
                          void copyText(cf.value, `${cf.name} copied`);
                        }
                      }}
                    >
                      <div style={{ minWidth: 0, flex: 1 }}>
                        <div class="kpz-field-label">{cf.name}</div>
                        <div class="kpz-field-value kpz-disambig">
                          {cf.protected ? "••••••••••" : cf.value}
                        </div>
                      </div>
                      {!cf.protected && cf.value && <span class="kpz-copy-hint">Copy</span>}
                    </div>
                  ))}
                </div>
              )}

              {/* Notes Card */}
              {detail.notes && (
                <div
                  class="kpz-field-card"
                  style={{ background: "var(--kpz-card)", borderColor: "transparent" }}
                >
                  <div class="kpz-field-row static">
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div class="kpz-field-label">Notes</div>
                      <div
                        class="kpz-field-value"
                        style={{ fontSize: "12px", whiteSpace: "pre-wrap" }}
                      >
                        {detail.notes}
                      </div>
                    </div>
                  </div>
                </div>
              )}

              {/* Quiet utility footer inside right pane */}
              {tabId && /^https?:\/\//.test(tabUrl) && (
                <div style={{ marginTop: "auto", paddingTop: "8px" }}>
                  <button
                    type="button"
                    class="kpz-btn kpz-btn-ghost"
                    style={{ fontSize: "11.5px", padding: "4px 7px" }}
                    onClick={() => {
                      chrome.tabs.sendMessage(tabId, { type: "kpz-start-custom-picker" }).catch(() => {});
                      if (!isPopout) window.close();
                    }}
                  >
                    <IconCrosshair size={13} />
                    <span>Map custom fields on this page</span>
                  </button>
                </div>
              )}
            </>
          ) : (
            <div class="kpz-center-view" style={{ color: "var(--kpz-text-muted)" }}>
              Select an item to view details or autofill.
            </div>
          )}

          {generatorOpen && (
            <GeneratorDrawer
              options={genOptions}
              history={genHistory}
              canAutofill={Boolean(tabId && /^https?:\/\//.test(tabUrl))}
              onChangeOptions={(next) => {
                setGenOptions(next);
                saveTransient({ generatorOptions: next });
              }}
              onGenerated={(pw) => {
                const nextHist = [pw, ...genHistory.filter((x) => x !== pw)].slice(0, 20);
                setGenHistory(nextHist);
                saveTransient({ generatedHistory: nextHist });
              }}
              onCopy={(pw) => void copyText(pw, "Password copied")}
              onAutofill={(pw) => void handleAutofillGenerated(pw)}
              onClose={() => {
                setGeneratorOpen(false);
                saveTransient({ generatorOpen: false });
              }}
            />
          )}
        </div>
      </div>

      {toast && <div class="kpz-mini-toast">{toast}</div>}
    </div>
  );
}

render(<PopupApp />, document.getElementById("root")!);
