import { render, type ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { sendBg, subscribeEffectiveTheme, watchBrowserColorScheme } from "../../shared/browser-api";
import {
  type DefaultPmStatus, fetchDefaultPmStatus, resumePendingDefaultPm,
  setDefaultPmFromUserGesture, subscribeDefaultPmChanges,
} from "../../shared/default-pm";
import { DEFAULT_SETTINGS, POPUP_ZOOM_STEPS, type ExtensionSettings } from "../../shared/types";
import { Segments, ToggleSwitch } from "../components/Controls";
import { IconMinus, IconPlus, KpzLogoMark } from "../components/Icons";

function defaultPmDescription(status: DefaultPmStatus): string {
  switch (status.state) {
    case "controlled_by_other":
      return "Another password manager controls this setting.";
    case "not_controllable":
      return "Your browser or organization manages this setting.";
    case "unsupported":
      return "This browser doesn’t let extensions control the built-in password manager.";
    default:
      return "Turn off the browser’s built-in password saving prompts.";
  }
}

function Group({ title, children }: { title: string; children: ComponentChildren }) {
  return (
    <section>
      <h2 class="kpz-section-label">{title}</h2>
      <div class="kpz-options-card">{children}</div>
    </section>
  );
}

function Row({ title, description, children, label }: {
  title: string;
  description?: string;
  children: ComponentChildren;
  label?: boolean;
}) {
  const Container = label ? "label" : "div";
  return (
    <Container class="kpz-options-row">
      <span class="kpz-grow">
        <span>{title}</span>
        {description && <span class="kpz-caption">{description}</span>}
      </span>
      {children}
    </Container>
  );
}

function OptionsApp() {
  const [settings, setSettings] = useState(DEFAULT_SETTINGS);
  const [defaultPm, setDefaultPm] = useState<DefaultPmStatus>({
    state: "disabled", enabled: false, canToggle: false, hasPermission: false,
  });
  const [defaultPmBusy, setDefaultPmBusy] = useState(false);
  const [newHost, setNewHost] = useState("");
  const [statusMsg, setStatusMsg] = useState("");
  const zoomIndex = POPUP_ZOOM_STEPS.indexOf(settings.popupZoom);
  const mappings = Object.values(settings.customFields);

  const flash = (msg: string) => {
    setStatusMsg(msg);
    setTimeout(() => setStatusMsg((cur) => cur === msg ? "" : cur), 2500);
  };

  useEffect(() => subscribeEffectiveTheme(settings.theme), [settings.theme]);
  useEffect(() => watchBrowserColorScheme(), []);
  useEffect(() => {
    void sendBg<{ settings: ExtensionSettings }>({ type: "get-settings" }).then((res) => {
      if (res.settings) setSettings(res.settings);
    });
    const refresh = async () => {
      const resumed = await resumePendingDefaultPm();
      setDefaultPm(resumed ?? await fetchDefaultPmStatus());
    };
    void refresh();
    const unsubscribe = subscribeDefaultPmChanges(refresh);
    const onVisibility = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    window.addEventListener("focus", refresh);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      unsubscribe();
      window.removeEventListener("focus", refresh);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  const save = async (message: Record<string, unknown>) => {
    const res = await sendBg<{ settings: ExtensionSettings }>(message);
    if (res.settings) {
      setSettings(res.settings);
      flash("Settings saved");
    }
  };
  const update = (patch: Partial<ExtensionSettings>) => void save({ type: "update-settings", patch });

  const toggleDefaultPm = (enabled: boolean) => {
    if (defaultPmBusy || !defaultPm.canToggle) return;
    setDefaultPmBusy(true);
    // Request permission in the user gesture, before yielding to the worker.
    void setDefaultPmFromUserGesture(enabled, defaultPm.hasPermission)
      .then(({ status, denied }) => {
        setDefaultPm(status);
        if (denied) flash("Privacy permission was not granted");
        else if (status.enabled) flash("KeePassZ set as default password manager");
        else if (!enabled) flash("Built-in password manager control released");
        else if (!status.canToggle) flash(defaultPmDescription(status));
      })
      .finally(() => setDefaultPmBusy(false));
  };

  return (
    <main class="kpz-options-shell">
      <header class="kpz-heading"><KpzLogoMark size={28} /><h1>KeePassZ Browser Settings</h1></header>
      <Group title="Appearance">
        <Row title="Theme">
          <Segments label="Theme" value={settings.theme} onChange={(theme) => update({ theme })}
            choices={[["system", "System"], ["light", "Light"], ["dark", "Dark"]] as const} />
        </Row>
        <Row title="Popup zoom" description="On websites, suggestions and save prompts follow page zoom.">
          <div class="kpz-zoom" role="group" aria-label="Popup zoom">
            {settings.popupZoom !== DEFAULT_SETTINGS.popupZoom && (
              <button class="kpz-btn kpz-btn-ghost kpz-compact" onClick={() => update({ popupZoom: DEFAULT_SETTINGS.popupZoom })}>Reset</button>
            )}
            <button class="kpz-btn kpz-compact" disabled={zoomIndex <= 0} title="Zoom out"
              onClick={() => update({ popupZoom: POPUP_ZOOM_STEPS[zoomIndex - 1] })}><IconMinus size={14} /></button>
            <output class="kpz-tabular">{settings.popupZoom}%</output>
            <button class="kpz-btn kpz-compact" disabled={zoomIndex >= POPUP_ZOOM_STEPS.length - 1} title="Zoom in"
              onClick={() => update({ popupZoom: POPUP_ZOOM_STEPS[zoomIndex + 1] })}><IconPlus size={14} /></button>
          </div>
        </Row>
      </Group>
      <Group title="Autofill">
        <Row label title="Show KeePassZ in login fields">
          <ToggleSwitch checked={settings.showInlineIcon} onChange={(showInlineIcon) => update({ showInlineIcon })} />
        </Row>
        <Row label title="Show suggestions when a field gets focus">
          <ToggleSwitch checked={settings.autoOpenInlineOnFocus} disabled={!settings.showInlineIcon} onChange={(autoOpenInlineOnFocus) => update({ autoOpenInlineOnFocus })} />
        </Row>
        <Row label title="Show KeePassZ in the right-click menu" description="Autofill or generate passwords from a field’s context menu.">
          <ToggleSwitch checked={settings.showContextMenu} onChange={(showContextMenu) => update({ showContextMenu })} />
        </Row>
        <Row label title="Sign in to HTTP authentication dialogs"
          description="Answer a site’s Basic/Digest sign-in with its saved login. With several, KeePassZ asks which one.">
          <ToggleSwitch checked={settings.fillHttpAuth} onChange={(fillHttpAuth) => update({ fillHttpAuth })} />
        </Row>
      </Group>
      <Group title="Passwords and Passkeys">
        <Row label title="Make KeePassZ the default password manager" description={defaultPmDescription(defaultPm)}>
          <ToggleSwitch checked={defaultPm.enabled} disabled={!defaultPm.canToggle || defaultPmBusy} onChange={toggleDefaultPm} />
        </Row>
        <Row label title="Offer to save and update logins">
          <ToggleSwitch checked={settings.enableSavePrompt} onChange={(enableSavePrompt) => update({ enableSavePrompt })} />
        </Row>
        <Row label title="Offer to save and sign in with passkeys">
          <ToggleSwitch checked={settings.enablePasskeys} onChange={(enablePasskeys) => update({ enablePasskeys })} />
        </Row>
      </Group>
      <Group title="Hidden Websites">
        <div class="kpz-options-row">
          <div class="kpz-grow">
            <p>Hide field icons and save prompts on these sites.</p>
            <p class="kpz-caption">You can still autofill manually from the popup, context menu or keyboard shortcut.</p>
            <form onSubmit={async (e) => {
              e.preventDefault();
              if (!newHost.trim()) return;
              await save({ type: "exclude-host", url: newHost.trim() });
              setNewHost("");
            }}>
              <input class="kpz-input" aria-label="Website" placeholder="example.com" value={newHost}
                onInput={(e) => setNewHost(e.currentTarget.value)} />
              <button type="submit" class="kpz-btn kpz-btn-primary" disabled={!newHost.trim()}>Add Site</button>
            </form>
          </div>
        </div>
        {settings.ignoredHosts.map((host) => (
          <Row key={host} title={host}>
            <button class="kpz-btn kpz-compact" onClick={() => void save({ type: "restore-exclusion", rule: host })}>Restore</button>
          </Row>
        ))}
      </Group>
      {mappings.length > 0 && (
        <Group title="Custom Login Fields">
          {mappings.map((m) => (
            <Row key={m.host} title={m.host} description={[
              m.usernameSelector && `Username: ${m.usernameSelector}`,
              m.passwordSelector && `Password: ${m.passwordSelector}`,
              m.totpSelector && `OTP: ${m.totpSelector}`,
              m.submitSelector && `Submit: ${m.submitSelector}`,
              ...(m.extraFields ?? []).map((x) => `${x.field}: ${x.selector}`),
            ].filter(Boolean).join(" · ")}>
              <button class="kpz-btn kpz-btn-danger kpz-compact"
                onClick={() => void save({ type: "remove-custom-fields", host: m.host })}>Remove</button>
            </Row>
          ))}
        </Group>
      )}
      {statusMsg && <div role="status" class="kpz-mini-toast">{statusMsg}</div>}
    </main>
  );
}

render(<OptionsApp />, document.getElementById("root")!);
