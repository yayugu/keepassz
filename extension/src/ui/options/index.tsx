import { render, type ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";
import { sendBg, subscribeEffectiveTheme, watchBrowserColorScheme } from "../../shared/browser-api";
import {
  type DefaultPmStatus, fetchDefaultPmStatus, resumePendingDefaultPm,
  setDefaultPmFromUserGesture, subscribeDefaultPmChanges,
} from "../../shared/default-pm";
import {
  applyLocale, LOCALE_NATIVE_NAMES, SUPPORTED_LOCALES, t, useDocumentTitle, useLocale,
  type LanguageSetting,
} from "../../shared/i18n";
import { DEFAULT_SETTINGS, POPUP_ZOOM_STEPS, type ExtensionSettings } from "../../shared/types";
import { Segments, ToggleSwitch } from "../components/Controls";
import { IconMinus, IconPlus, KpzLogoMark } from "../components/Icons";

function defaultPmDescription(status: DefaultPmStatus): string {
  switch (status.state) {
    case "controlled_by_other":
      return t("ext.options.default_pm_desc_other");
    case "not_controllable":
      return t("ext.options.default_pm_desc_managed");
    case "unsupported":
      return t("ext.options.default_pm_desc_unsupported");
    default:
      return t("ext.options.default_pm_desc_default");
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

  useLocale(settings.language);
  useDocumentTitle("ext.options.title");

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
      applyLocale(res.settings.language);
      setSettings(res.settings);
      flash(t("ext.options.saved"));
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
        if (denied) flash(t("ext.options.default_pm_denied"));
        else if (status.enabled) flash(t("ext.options.default_pm_enabled"));
        else if (!enabled) flash(t("ext.options.default_pm_released"));
        else if (!status.canToggle) flash(defaultPmDescription(status));
      })
      .finally(() => setDefaultPmBusy(false));
  };

  const languageChoices: readonly (readonly [LanguageSetting, string])[] = [
    ["system", t("ext.options.language_browser")],
    ...SUPPORTED_LOCALES.map((code) => [code, LOCALE_NATIVE_NAMES[code]] as const),
  ];

  return (
    <main class="kpz-options-shell">
      <header class="kpz-heading"><KpzLogoMark size={28} /><h1>{t("ext.options.title")}</h1></header>
      <Group title={t("settings.general.group_appearance")}>
        <Row title={t("settings.general.theme")} description={t("ext.options.theme_desc")}>
          <Segments label={t("settings.general.theme")} value={settings.theme} onChange={(theme) => update({ theme })}
            choices={[
              ["system", t("ext.options.theme_browser")],
              ["light", t("settings.general.theme_light")],
              ["dark", t("settings.general.theme_dark")],
            ] as const} />
        </Row>
        <Row title={t("settings.general.language")}>
          {languageChoices.length <= 4 ? (
            <Segments label={t("settings.general.language")} value={settings.language}
              onChange={(language) => update({ language })} choices={languageChoices} />
          ) : (
            <select class="kpz-select" aria-label={t("settings.general.language")} value={settings.language}
              onChange={(e) => update({ language: e.currentTarget.value as LanguageSetting })}>
              {languageChoices.map(([code, label]) => <option key={code} value={code}>{label}</option>)}
            </select>
          )}
        </Row>
        <Row title={t("ext.options.popup_zoom")} description={t("ext.options.popup_zoom_desc")}>
          <div class="kpz-zoom" role="group" aria-label={t("ext.options.popup_zoom")}>
            {settings.popupZoom !== DEFAULT_SETTINGS.popupZoom && (
              <button class="kpz-btn kpz-btn-ghost kpz-compact" onClick={() => update({ popupZoom: DEFAULT_SETTINGS.popupZoom })}>
                {t("settings.general.zoom_reset")}
              </button>
            )}
            <button class="kpz-btn kpz-compact" disabled={zoomIndex <= 0} title={t("settings.general.zoom_out")}
              onClick={() => update({ popupZoom: POPUP_ZOOM_STEPS[zoomIndex - 1] })}><IconMinus size={14} /></button>
            <output class="kpz-tabular">{settings.popupZoom}%</output>
            <button class="kpz-btn kpz-compact" disabled={zoomIndex >= POPUP_ZOOM_STEPS.length - 1} title={t("settings.general.zoom_in")}
              onClick={() => update({ popupZoom: POPUP_ZOOM_STEPS[zoomIndex + 1] })}><IconPlus size={14} /></button>
          </div>
        </Row>
      </Group>
      <Group title={t("ext.options.group_autofill")}>
        <Row label title={t("ext.options.show_inline_icon")}>
          <ToggleSwitch checked={settings.showInlineIcon} onChange={(showInlineIcon) => update({ showInlineIcon })} />
        </Row>
        <Row label title={t("ext.options.auto_open_inline")}>
          <ToggleSwitch checked={settings.autoOpenInlineOnFocus} disabled={!settings.showInlineIcon} onChange={(autoOpenInlineOnFocus) => update({ autoOpenInlineOnFocus })} />
        </Row>
        <Row label title={t("ext.options.show_context_menu")} description={t("ext.options.show_context_menu_desc")}>
          <ToggleSwitch checked={settings.showContextMenu} onChange={(showContextMenu) => update({ showContextMenu })} />
        </Row>
        <Row label title={t("ext.options.fill_http_auth")}
          description={t("ext.options.fill_http_auth_desc")}>
          <ToggleSwitch checked={settings.fillHttpAuth} onChange={(fillHttpAuth) => update({ fillHttpAuth })} />
        </Row>
      </Group>
      <Group title={t("ext.options.group_passwords_passkeys")}>
        <Row label title={t("ext.options.default_pm_title")} description={defaultPmDescription(defaultPm)}>
          <ToggleSwitch checked={defaultPm.enabled} disabled={!defaultPm.canToggle || defaultPmBusy} onChange={toggleDefaultPm} />
        </Row>
        <Row label title={t("ext.options.enable_save_prompt")}>
          <ToggleSwitch checked={settings.enableSavePrompt} onChange={(enableSavePrompt) => update({ enableSavePrompt })} />
        </Row>
        <Row label title={t("ext.options.enable_passkeys")}>
          <ToggleSwitch checked={settings.enablePasskeys} onChange={(enablePasskeys) => update({ enablePasskeys })} />
        </Row>
      </Group>
      <Group title={t("ext.options.group_disabled_sites")}>
        <div class="kpz-options-row">
          <div class="kpz-grow">
            <p>{t("ext.options.disabled_sites_desc")}</p>
            <p class="kpz-caption">{t("ext.options.disabled_sites_hint")}</p>
            <form onSubmit={async (e) => {
              e.preventDefault();
              if (!newHost.trim()) return;
              await save({ type: "disable-site", url: newHost.trim() });
              setNewHost("");
            }}>
              <input class="kpz-input" aria-label={t("field.website")} placeholder="example.com" value={newHost}
                onInput={(e) => setNewHost(e.currentTarget.value)} />
              <button type="submit" class="kpz-btn kpz-btn-primary" disabled={!newHost.trim()}>{t("ext.options.add_site")}</button>
            </form>
          </div>
        </div>
        {settings.ignoredHosts.map((host) => (
          <Row key={host} title={host}>
            <button class="kpz-btn kpz-compact" onClick={() => void save({ type: "enable-site", host })}>
              {t("common.remove")}
            </button>
          </Row>
        ))}
      </Group>
      {mappings.length > 0 && (
        <Group title={t("ext.options.group_custom_fields")}>
          {mappings.map((m) => (
            <Row key={m.host} title={m.host} description={[
              m.usernameSelector && t("ext.options.mapping_item", { label: t("field.username"), selector: m.usernameSelector }),
              m.passwordSelector && t("ext.options.mapping_item", { label: t("field.password"), selector: m.passwordSelector }),
              m.totpSelector && t("ext.options.mapping_item", { label: t("ext.picker.otp_short"), selector: m.totpSelector }),
              m.submitSelector && t("ext.options.mapping_item", { label: t("ext.picker.submit"), selector: m.submitSelector }),
              ...(m.extraFields ?? []).map((x) => t("ext.options.mapping_item", { label: x.field, selector: x.selector })),
            ].filter(Boolean).join(" · ")}>
              <button class="kpz-btn kpz-btn-danger kpz-compact"
                onClick={() => void save({ type: "remove-custom-fields", host: m.host })}>{t("common.remove")}</button>
            </Row>
          ))}
        </Group>
      )}
      {statusMsg && <div role="status" class="kpz-mini-toast">{statusMsg}</div>}
    </main>
  );
}

render(<OptionsApp />, document.getElementById("root")!);
