import { render } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { subscribeEffectiveTheme, type ThemeSetting } from "../../shared/browser-api";
import type { EntrySummary, PendingCredentialSave } from "../../shared/types";
import { IconEye, IconEyeOff, IconFingerprint, IconX, KpzLogoMark } from "../components/Icons";

const token = new URLSearchParams(window.location.search).get("token") ?? "";

function postParent(data: Record<string, unknown>): void {
  window.parent.postMessage({ ...data, token }, "*");
}

type ToastKind = "undo-hide" | "save-credential" | "passkey-register" | null;

function ToastApp() {
  const cardRef = useRef<HTMLDivElement>(null);
  const [themeSetting, setThemeSetting] = useState<ThemeSetting>("system");
  const [kind, setKind] = useState<ToastKind>(null);
  const [undoInfo, setUndoInfo] = useState<{ rule: string } | null>(null);
  const [pending, setPending] = useState<PendingCredentialSave | null>(null);
  const [title, setTitle] = useState("");
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [targetUuid, setTargetUuid] = useState("");
  const [showPw, setShowPw] = useState(false);

  const [pkRpName, setPkRpName] = useState("");
  const [pkRpId, setPkRpId] = useState("");
  const [pkUser, setPkUser] = useState("");
  const [pkExisting, setPkExisting] = useState<EntrySummary[]>([]);
  const [pkTargetUuid, setPkTargetUuid] = useState<string>("");

  const reportHeight = () => {
    const el = cardRef.current;
    if (!el) return;
    const h = Math.ceil(el.getBoundingClientRect().height);
    if (h > 36) {
      postParent({ type: "kpz-iframe-resize", height: h });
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
  }, [kind]);

  useEffect(() => {
    const id = requestAnimationFrame(reportHeight);
    return () => cancelAnimationFrame(id);
  });

  useEffect(() => subscribeEffectiveTheme(themeSetting), [themeSetting]);

  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null;
    const onMsg = (ev: MessageEvent) => {
      const d = ev.data as Record<string, unknown> | null;
      if (!d || d.token !== token) return;
      if (d.type === "kpz-theme-update") {
        if (d.theme === "system" || d.theme === "light" || d.theme === "dark") {
          setThemeSetting(d.theme);
        }
        return;
      }
      if (d.type === "kpz-toast-show") {
        if (timer) clearTimeout(timer);
        if (d.theme === "system" || d.theme === "light" || d.theme === "dark") {
          setThemeSetting(d.theme);
        }
        const k = d.kind as ToastKind;
        setKind(k);
        if (k === "undo-hide") {
          setUndoInfo({ rule: String(d.rule ?? "") });
          timer = setTimeout(() => postParent({ action: "close" }), 4500);
        } else if (k === "save-credential" && d.pending) {
          const p = d.pending as PendingCredentialSave;
          setPending(p);
          setTargetUuid(p.existingUuid ?? "");
          setTitle(p.existingTitle || p.title);
          setUsername(p.username);
          setPassword(p.password);
          setShowPw(false);
        } else if (k === "passkey-register") {
          setPkRpName(String(d.rpName ?? ""));
          setPkRpId(String(d.rpId ?? ""));
          setPkUser(String(d.username ?? ""));
          const ex = Array.isArray(d.existingEntries) ? (d.existingEntries as EntrySummary[]) : [];
          setPkExisting(ex);
          const match = ex.find(
            (e) =>
              d.username &&
              e.username.toLowerCase() === String(d.username).toLowerCase(),
          );
          setPkTargetUuid(match?.uuid ?? "");
        }
      }
    };
    window.addEventListener("message", onMsg);
    postParent({ type: "kpz-iframe-ready" });
    return () => {
      if (timer) clearTimeout(timer);
      window.removeEventListener("message", onMsg);
    };
  }, []);

  if (!kind) return null;

  if (kind === "undo-hide" && undoInfo) {
    return (
      <div
        ref={cardRef}
        class="kpz-toast-card"
        style={{ flexDirection: "row", alignItems: "center", padding: "10px 12px" }}
      >
        <KpzLogoMark size={16} />
        <div style={{ flex: 1, fontSize: "12.5px", minWidth: 0 }}>
          Hidden on <strong>{undoInfo.rule}</strong>
        </div>
        <button
          type="button"
          class="kpz-btn kpz-btn-primary"
          style={{ padding: "4px 10px", fontSize: "12px" }}
          onClick={() => postParent({ action: "undo-hide", rule: undoInfo.rule })}
        >
          Undo
        </button>
        <button
          type="button"
          class="kpz-icon-btn"
          style={{ width: "24px", height: "24px" }}
          onClick={() => postParent({ action: "close" })}
        >
          <IconX size={13} />
        </button>
      </div>
    );
  }

  if (kind === "save-credential" && pending) {
    const existingList = pending.existingEntries ?? [];
    const isUpdate = Boolean(targetUuid);
    return (
      <div ref={cardRef} class="kpz-toast-card">
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "7px", fontWeight: 600, fontSize: "13.5px" }}>
            <KpzLogoMark size={17} />
            <span>{isUpdate ? "Update password in KeePassZ?" : "Save login to KeePassZ?"}</span>
          </div>
          <button
            type="button"
            class="kpz-icon-btn"
            style={{ width: "24px", height: "24px" }}
            onClick={() => postParent({ action: "dismiss-save" })}
          >
            <IconX size={14} />
          </button>
        </div>

        <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
          {existingList.length > 0 && (
            <label style={{ display: "flex", flexDirection: "column", gap: "3px" }}>
              <span class="kpz-field-label">Save destination</span>
              <select
                class="kpz-select"
                value={targetUuid}
                onChange={(e) => {
                  const next = (e.target as HTMLSelectElement).value;
                  setTargetUuid(next);
                  const picked = existingList.find((x) => x.uuid === next);
                  setTitle(picked ? picked.title : pending.title);
                }}
              >
                <option value="">Save as new login</option>
                {existingList.map((entry) => (
                  <option key={entry.uuid} value={entry.uuid}>
                    Update: {entry.title} ({entry.username || "no user"})
                  </option>
                ))}
              </select>
            </label>
          )}
          <input
            type="text"
            class="kpz-input"
            placeholder="Title"
            value={title}
            onInput={(e) => setTitle((e.target as HTMLInputElement).value)}
          />
          <input
            type="text"
            class="kpz-input kpz-disambig"
            placeholder="Username"
            value={username}
            onInput={(e) => setUsername((e.target as HTMLInputElement).value)}
          />
          <div style={{ position: "relative" }}>
            <input
              type={showPw ? "text" : "password"}
              class="kpz-input kpz-mono"
              value={password}
              style={{ paddingRight: "34px" }}
              onInput={(e) => setPassword((e.target as HTMLInputElement).value)}
            />
            <button
              type="button"
              class="kpz-icon-btn"
              style={{ position: "absolute", right: "3px", top: "2px", width: "26px", height: "26px" }}
              onClick={() => setShowPw((v) => !v)}
              title="Show/Hide password"
            >
              {showPw ? <IconEyeOff size={14} /> : <IconEye size={14} />}
            </button>
          </div>
        </div>

        <div style={{ display: "flex", gap: "6px", marginTop: "2px" }}>
          <button
            type="button"
            class="kpz-btn kpz-btn-primary"
            style={{ flex: 1 }}
            onClick={() =>
              postParent({
                action: "save-entry",
                uuid: targetUuid || undefined,
                title,
                username,
                password,
                url: pending.url,
              })
            }
          >
            {isUpdate ? "Update" : "Save"}
          </button>
          <button
            type="button"
            class="kpz-btn kpz-btn-ghost"
            style={{ fontSize: "11.5px" }}
            onClick={() => postParent({ action: "never-site" })}
          >
            Never
          </button>
        </div>
      </div>
    );
  }

  if (kind === "passkey-register") {
    return (
      <div ref={cardRef} class="kpz-toast-card">
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "8px" }}>
          <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
            <span class="kpz-passkey-icon-box" style={{ width: "26px", height: "26px", borderRadius: "7px" }}>
              <IconFingerprint size={15} />
            </span>
            <span style={{ fontWeight: 600, fontSize: "13.5px" }}>Save Passkey to KeePassZ</span>
          </div>
          <button
            type="button"
            class="kpz-icon-btn"
            style={{ width: "24px", height: "24px" }}
            onClick={() => postParent({ action: "passkey-fallback" })}
          >
            <IconX size={14} />
          </button>
        </div>
        <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
          <strong style={{ color: "var(--kpz-text)" }}>{pkRpName}</strong> ({pkRpId})
          {pkUser ? ` · ${pkUser}` : ""}
        </div>

        {pkExisting.length > 0 && (
          <label style={{ display: "flex", flexDirection: "column", gap: "4px", fontSize: "12px" }}>
            <span class="kpz-field-label">Save destination</span>
            <select
              class="kpz-select"
              value={pkTargetUuid}
              onChange={(e) => setPkTargetUuid((e.target as HTMLSelectElement).value)}
            >
              <option value="">Create new passkey entry</option>
              {pkExisting.map((entry) => (
                <option key={entry.uuid} value={entry.uuid}>
                  Attach to: {entry.title} ({entry.username || "no user"})
                </option>
              ))}
            </select>
          </label>
        )}

        <div style={{ display: "flex", gap: "6px" }}>
          <button
            type="button"
            class="kpz-btn kpz-btn-primary"
            style={{ flex: 1 }}
            onClick={() =>
              postParent({ action: "passkey-confirm", targetEntryUuid: pkTargetUuid })
            }
          >
            Save Passkey
          </button>
          <button
            type="button"
            class="kpz-btn"
            onClick={() => postParent({ action: "passkey-fallback" })}
          >
            Use Browser
          </button>
        </div>
      </div>
    );
  }

  return null;
}

render(<ToastApp />, document.getElementById("root")!);
