import { render } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import {
  applyThemeAttribute,
  formatPasswordColored,
  resolveEffectiveTheme,
} from "../../shared/browser-api";
import type { Capabilities, EntrySummary, IconBundle } from "../../shared/types";
import { EntryBadge, TotpRing } from "../components/EntryBadge";
import {
  IconBan,
  IconClock,
  IconCrosshair,
  IconFileX,
  IconFillArrow,
  IconFingerprint,
  IconPause,
  IconRefresh,
  IconSearch,
  IconSettings,
  IconSliders,
  IconUnlock,
  IconX,
  KpzLogoMark,
} from "../components/Icons";

const token = new URLSearchParams(window.location.search).get("token") ?? "";

function postParent(data: Record<string, unknown>): void {
  window.parent.postMessage({ ...data, token }, "*");
}

interface TotpPayload {
  entryUuid: string;
  title: string;
  username: string;
  code: string;
  remainingSecs: number;
  periodSecs: number;
}

function InlineMenuApp() {
  const cardRef = useRef<HTMLDivElement>(null);
  const [loaded, setLoaded] = useState(false);
  const [dark, setDark] = useState(true);
  const [mode, setMode] = useState<"login" | "generate" | "totp">("login");
  const [host, setHost] = useState("");
  const [fieldSelector, setFieldSelector] = useState("");
  const [capabilities, setCapabilities] = useState<Capabilities | null>(null);
  const [entries, setEntries] = useState<EntrySummary[]>([]);
  const [icons, setIcons] = useState<IconBundle>({ builtin: {}, custom: {} });
  const [generatedPw, setGeneratedPw] = useState("");
  const [totpInfo, setTotpInfo] = useState<TotpPayload | null>(null);
  const [launching, setLaunching] = useState(false);
  const [showQuickHide, setShowQuickHide] = useState(false);
  const [searching, setSearching] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchResults, setSearchResults] = useState<EntrySummary[] | null>(null);

  const reportHeight = () => {
    const el = cardRef.current;
    if (!el) return;
    const h = Math.ceil(el.getBoundingClientRect().height);
    if (h > 40) {
      postParent({ type: "kpz-iframe-resize", height: Math.min(400, h) });
    }
  };

  useEffect(() => {
    const el = cardRef.current;
    if (!el) return;
    reportHeight();
    if (typeof ResizeObserver !== "undefined") {
      const ro = new ResizeObserver(() => reportHeight());
      ro.observe(el);
      return () => ro.disconnect();
    }
    return undefined;
  }, [loaded]);

  useEffect(() => {
    if (!loaded) return;
    const id = requestAnimationFrame(reportHeight);
    return () => cancelAnimationFrame(id);
  });

  useEffect(() => {
    if (!totpInfo) return;
    const id = setInterval(() => {
      setTotpInfo((prev) =>
        prev
          ? { ...prev, remainingSecs: prev.remainingSecs > 1 ? prev.remainingSecs - 1 : prev.periodSecs }
          : null,
      );
    }, 1000);
    return () => clearInterval(id);
  }, [Boolean(totpInfo)]);

  useEffect(() => {
    const onMsg = (ev: MessageEvent) => {
      const d = ev.data as Record<string, unknown> | null;
      if (!d || d.token !== token) return;
      if (d.type === "kpz-menu-data") {
        const eff = resolveEffectiveTheme(
          (d.theme as "system" | "light" | "dark") ?? "system",
          d.desktopTheme as "light" | "dark" | undefined,
        );
        applyThemeAttribute(eff);
        setDark(eff === "dark");
        setMode((d.mode as "login" | "generate" | "totp") ?? "login");
        setHost(String(d.host ?? ""));
        setFieldSelector(String(d.fieldSelector ?? ""));
        setCapabilities((d.capabilities as Capabilities) ?? null);
        setEntries(Array.isArray(d.entries) ? (d.entries as EntrySummary[]) : []);
        setIcons((d.icons as IconBundle) ?? { builtin: {}, custom: {} });
        setGeneratedPw(String(d.generatedPassword ?? ""));
        setTotpInfo((d.totpInfo as TotpPayload | null) ?? null);
        setLaunching(false);
        setShowQuickHide(false);
        setSearching(false);
        setSearchQuery("");
        setSearchResults(null);
        setLoaded(true);
      } else if (d.type === "kpz-generated-update" && typeof d.password === "string") {
        setGeneratedPw(d.password);
      } else if (d.type === "kpz-launch-failed") {
        setLaunching(false);
      } else if (d.type === "kpz-search-results") {
        setSearchResults(Array.isArray(d.entries) ? (d.entries as EntrySummary[]) : []);
        if (d.icons) {
          setIcons((prev) => ({
            builtin: { ...prev.builtin, ...(d.icons as IconBundle).builtin },
            custom: { ...prev.custom, ...(d.icons as IconBundle).custom },
          }));
        }
      }
    };
    window.addEventListener("message", onMsg);
    postParent({ type: "kpz-iframe-ready" });
    return () => window.removeEventListener("message", onMsg);
  }, []);

  const isLocked = capabilities && capabilities.connected && !capabilities.vaultUnlocked;
  const isDisconnected = capabilities && !capabilities.connected;
  const isUnassociated =
    capabilities && capabilities.connected && capabilities.vaultUnlocked && !capabilities.associated;

  const listToRender = searchResults ?? entries;

  if (!loaded) return null;

  return (
    <div ref={cardRef} class="kpz-inline-card">
      {showQuickHide ? (
        <div class="kpz-quick-menu">
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              padding: "4px 6px 7px",
              borderBottom: "1px solid var(--kpz-border)",
              marginBottom: "4px",
            }}
          >
            <span style={{ display: "inline-flex", alignItems: "center", gap: "6px", fontWeight: 600, fontSize: "12px" }}>
              <KpzLogoMark size={14} />
              <span>Hide &amp; Autofill Options</span>
            </span>
            <button
              type="button"
              class="kpz-icon-btn"
              style={{ width: "22px", height: "22px" }}
              onClick={() => setShowQuickHide(false)}
              title="Back"
            >
              <IconX size={13} />
            </button>
          </div>

          <button
            type="button"
            class="kpz-quick-item primary-hide"
            onClick={() => postParent({ action: "exclude-host" })}
          >
            <IconBan size={14} />
            <span>Hide on {host || "this site"}</span>
          </button>
          <button
            type="button"
            class="kpz-quick-item"
            onClick={() => postParent({ action: "exclude-path" })}
          >
            <IconFileX size={14} />
            <span>Hide on this page only</span>
          </button>
          {fieldSelector && (
            <button
              type="button"
              class="kpz-quick-item"
              onClick={() => postParent({ action: "exclude-field", selector: fieldSelector })}
            >
              <IconCrosshair size={14} />
              <span>Ignore this field only</span>
            </button>
          )}
          <button
            type="button"
            class="kpz-quick-item"
            onClick={() => postParent({ action: "hide-session" })}
          >
            <IconPause size={14} />
            <span>Pause for this tab session</span>
          </button>
          <div style={{ borderTop: "1px solid var(--kpz-border)", margin: "4px 0" }} />
          <button
            type="button"
            class="kpz-quick-item"
            onClick={() => postParent({ action: "start-custom-picker" })}
          >
            <IconSliders size={14} />
            <span>Choose custom login fields…</span>
          </button>
          <button
            type="button"
            class="kpz-quick-item"
            onClick={() => postParent({ action: "open-options" })}
          >
            <IconSettings size={14} />
            <span>Autofill &amp; hidden sites settings</span>
          </button>
        </div>
      ) : isDisconnected ? (
        <div style={{ padding: "12px", display: "flex", flexDirection: "column", gap: "8px" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "7px", fontWeight: 600 }}>
            <KpzLogoMark size={16} />
            <span>KeePassZ is not running</span>
          </div>
          <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
            Open KeePassZ desktop to autofill on {host}.
          </div>
          <button
            type="button"
            class="kpz-btn kpz-btn-primary"
            disabled={launching}
            onClick={() => {
              setLaunching(true);
              postParent({ action: "launch-app" });
            }}
          >
            <IconUnlock size={14} />
            <span>{launching ? "Opening KeePassZ…" : "Open KeePassZ"}</span>
          </button>
        </div>
      ) : isLocked ? (
        <div style={{ padding: "12px", display: "flex", flexDirection: "column", gap: "8px" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "7px", fontWeight: 600 }}>
            <KpzLogoMark size={16} />
            <span>KeePassZ is locked</span>
          </div>
          <button
            type="button"
            class="kpz-btn kpz-btn-primary"
            onClick={() => postParent({ action: "request-unlock" })}
          >
            <IconUnlock size={14} />
            <span>Unlock KeePassZ</span>
          </button>
        </div>
      ) : isUnassociated ? (
        <div style={{ padding: "12px", display: "flex", flexDirection: "column", gap: "6px" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "7px", fontWeight: 600 }}>
            <KpzLogoMark size={16} />
            <span>Connect to KeePassZ</span>
          </div>
          <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
            Click the KeePassZ toolbar icon to pair this browser.
          </div>
        </div>
      ) : mode === "generate" ? (
        <div style={{ padding: "10px 12px", display: "flex", flexDirection: "column", gap: "8px" }}>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: "6px",
              fontSize: "11.5px",
              fontWeight: 500,
              color: "var(--kpz-detail-label)",
            }}
          >
            <KpzLogoMark size={14} />
            <span>Suggested Strong Password</span>
          </div>
          <div class="kpz-gen-preview kpz-mono" style={{ fontSize: "13px", minHeight: "36px" }}>
            {formatPasswordColored(generatedPw).map((t, i) => (
              <span key={i} class={t.cls}>
                {t.ch}
              </span>
            ))}
          </div>
          <div style={{ display: "flex", gap: "6px" }}>
            <button
              type="button"
              class="kpz-btn kpz-btn-primary"
              style={{ flex: 1 }}
              onClick={() => postParent({ action: "fill-generated", password: generatedPw })}
            >
              <IconFillArrow size={14} />
              <span>Use &amp; Fill</span>
            </button>
            <button
              type="button"
              class="kpz-btn"
              style={{ padding: "6px 10px" }}
              onClick={() => postParent({ action: "reroll-password" })}
              title="Generate another"
            >
              <IconRefresh size={14} />
            </button>
          </div>
        </div>
      ) : mode === "totp" && totpInfo ? (
        <div style={{ padding: "6px" }}>
          <button
            type="button"
            class="kpz-inline-item"
            onClick={() => postParent({ action: "fill-totp", code: totpInfo.code })}
          >
            <div style={{ flex: 1, minWidth: 0 }}>
              <div class="kpz-field-label">One-Time Password · {totpInfo.title}</div>
              <div
                class="kpz-tabular"
                style={{ fontSize: "17px", fontWeight: 600, letterSpacing: "0.08em" }}
              >
                {totpInfo.code.slice(0, 3)} {totpInfo.code.slice(3)}
              </div>
            </div>
            <TotpRing remaining={totpInfo.remainingSecs} period={totpInfo.periodSecs} />
          </button>
        </div>
      ) : (
        <>
          {searching && (
            <div style={{ padding: "8px 8px 4px" }}>
              <input
                type="text"
                class="kpz-input"
                placeholder="Search all KeePassZ items…"
                value={searchQuery}
                autoFocus
                onInput={(e) => {
                  const q = (e.target as HTMLInputElement).value;
                  setSearchQuery(q);
                  postParent({ action: "search-all", query: q });
                }}
              />
            </div>
          )}

          <div class="kpz-inline-list">
            {listToRender.length === 0 ? (
              <div style={{ padding: "12px 10px", fontSize: "12px", color: "var(--kpz-text-muted)" }}>
                No matching logins for <strong>{host}</strong>.
              </div>
            ) : (
              listToRender.map((entry) => (
                <button
                  key={entry.uuid}
                  type="button"
                  class="kpz-inline-item"
                  onClick={() => postParent({ action: "fill-entry", uuid: entry.uuid })}
                >
                  <EntryBadge
                    title={entry.title}
                    iconId={entry.iconId}
                    customIconUuid={entry.customIconUuid}
                    icons={icons}
                    dark={dark}
                    size={28}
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
                </button>
              ))
            )}
          </div>
        </>
      )}

      {/* Persistent Footer: Search all + Shortcut hint + 1-click "Hide on this site" */}
      {!showQuickHide && (
        <div class="kpz-inline-footer">
          <div style={{ display: "flex", alignItems: "center", gap: "6px" }}>
            {!isLocked && !isDisconnected && !isUnassociated && mode === "login" && (
              <button
                type="button"
                class="kpz-btn-ghost"
                style={{
                  border: "none",
                  padding: "3px 6px",
                  borderRadius: "5px",
                  fontSize: "11px",
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "4px",
                }}
                onClick={() => {
                  setSearching((s) => !s);
                  if (!searching) postParent({ action: "search-all", query: "" });
                }}
              >
                <IconSearch size={12} />
                <span>{searching ? "Site only" : "Search all"}</span>
              </button>
            )}
            <span class="kpz-kbd">Ctrl+Shift+L</span>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: "3px" }}>
            <button
              type="button"
              class="kpz-btn-ghost"
              style={{
                border: "none",
                padding: "3px 6px",
                borderRadius: "5px",
                fontSize: "11px",
                display: "inline-flex",
                alignItems: "center",
                gap: "4px",
              }}
              title={`Hide KeePassZ on ${host}`}
              onClick={() => postParent({ action: "exclude-host" })}
            >
              <IconBan size={12} />
              <span>Hide site</span>
            </button>
            <button
              type="button"
              class="kpz-icon-btn"
              style={{ width: "24px", height: "24px" }}
              title="More hide & autofill options"
              onClick={() => setShowQuickHide(true)}
            >
              <IconSettings size={13} />
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

render(<InlineMenuApp />, document.getElementById("root")!);
