import { render } from "preact";
import { useState } from "preact/hooks";
import { t, useDocumentTitle } from "../../shared/i18n";
import { IconCard, IconClock, IconSparkles, KpzLogoMark } from "../components/Icons";
import { postParent, useOverlay } from "../overlay";

function InlineButtonApp() {
  const [kind, setKind] = useState<"login" | "generate" | "totp" | "card">("login");
  useDocumentTitle("ext.page_title.inline_button");
  useOverlay(({ type, kind, surface }) => {
    if (type !== "kpz-button-state") return;
    if (kind === "generate" || kind === "totp" || kind === "login" || kind === "card") setKind(kind);
    // The field's colour (or a neutral chip, painted by the host page, when it has none).
    document.body.style.background = typeof surface === "string" ? surface : "transparent";
  }, false);
  const title = kind === "generate" ? t("ext.inline.button_generate")
    : kind === "totp" ? t("ext.inline.button_totp")
    : kind === "card" ? t("ext.inline.button_card") : t("ext.inline.button_login");
  return (
    <button class="kpz-inline-trigger" title={title} onClick={() => postParent({ type: "kpz-button-click" })}>
      {kind === "generate" ? <IconSparkles /> : kind === "totp" ? <IconClock />
        : kind === "card" ? <IconCard /> : <KpzLogoMark size={16} />}
    </button>
  );
}

render(<InlineButtonApp />, document.getElementById("root")!);
