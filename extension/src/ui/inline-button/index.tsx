import { render } from "preact";
import { useState } from "preact/hooks";
import { IconClock, IconSparkles, KpzLogoMark } from "../components/Icons";
import { postParent, useOverlay } from "../overlay";

function InlineButtonApp() {
  const [kind, setKind] = useState<"login" | "generate" | "totp">("login");
  useOverlay(({ type, kind, surface }) => {
    if (type !== "kpz-button-state") return;
    if (kind === "generate" || kind === "totp" || kind === "login") setKind(kind);
    // The field's colour (or a neutral chip, painted by the host page, when it has none).
    document.body.style.background = typeof surface === "string" ? surface : "transparent";
  }, false);
  const title = kind === "generate" ? "Generate password with KeePassZ"
    : kind === "totp" ? "Fill one-time password with KeePassZ" : "Fill with KeePassZ";
  return (
    <button class="kpz-inline-trigger" title={title} onClick={() => postParent({ type: "kpz-button-click" })}>
      {kind === "generate" ? <IconSparkles /> : kind === "totp" ? <IconClock /> : <KpzLogoMark size={16} />}
    </button>
  );
}

render(<InlineButtonApp />, document.getElementById("root")!);
