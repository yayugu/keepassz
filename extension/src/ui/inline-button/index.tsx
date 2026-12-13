import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { subscribeEffectiveTheme, type ThemeSetting } from "../../shared/browser-api";
import { IconClock, IconKey, KpzLogoMark } from "../components/Icons";

const token = new URLSearchParams(window.location.search).get("token") ?? "";

function postParent(data: Record<string, unknown>): void {
  window.parent.postMessage({ ...data, token }, "*");
}

function InlineButtonApp() {
  const [kind, setKind] = useState<"login" | "generate" | "totp">("login");
  const [themeSetting, setThemeSetting] = useState<ThemeSetting>("system");

  useEffect(() => subscribeEffectiveTheme(themeSetting), [themeSetting]);

  useEffect(() => {
    const onMsg = (ev: MessageEvent) => {
      const d = ev.data as Record<string, unknown> | null;
      if (!d || d.token !== token) return;
      if (d.type === "kpz-button-state") {
        if (d.kind === "generate" || d.kind === "totp" || d.kind === "login") {
          setKind(d.kind);
        }
        if (d.theme === "system" || d.theme === "light" || d.theme === "dark") {
          setThemeSetting(d.theme);
        }
      } else if (d.type === "kpz-theme-update") {
        if (d.theme === "system" || d.theme === "light" || d.theme === "dark") {
          setThemeSetting(d.theme);
        }
      }
    };
    window.addEventListener("message", onMsg);
    postParent({ type: "kpz-iframe-ready" });
    return () => window.removeEventListener("message", onMsg);
  }, []);

  const title =
    kind === "generate"
      ? "Generate password with KeePassZ"
      : kind === "totp"
        ? "Fill 2FA code with KeePassZ"
        : "Fill with KeePassZ";

  return (
    <button
      type="button"
      title={title}
      onClick={(e) => {
        e.preventDefault();
        e.stopPropagation();
        postParent({ type: "kpz-button-click" });
      }}
      style={{
        width: "26px",
        height: "22px",
        borderRadius: "6px",
        border: "1px solid var(--kpz-border)",
        background: "var(--kpz-popover)",
        color: "var(--kpz-ring)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        padding: "0",
        boxShadow: "0 1px 3px rgba(0, 0, 0, 0.2)",
      }}
    >
      {kind === "generate" ? (
        <IconKey size={13} strokeWidth={2.1} />
      ) : kind === "totp" ? (
        <IconClock size={13} strokeWidth={2.1} />
      ) : (
        <KpzLogoMark size={15} />
      )}
    </button>
  );
}

render(<InlineButtonApp />, document.getElementById("root")!);
