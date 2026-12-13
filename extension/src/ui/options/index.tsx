import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { sendBg, subscribeEffectiveTheme } from "../../shared/browser-api";
import {
  type DefaultPmStatus,
  fetchDefaultPmStatus,
  resumePendingDefaultPm,
  setDefaultPmFromUserGesture,
  subscribeDefaultPmChanges,
} from "../../shared/default-pm";
import { DEFAULT_SETTINGS, type ExtensionSettings } from "../../shared/types";
import { KpzLogoMark } from "../components/Icons";

function ToggleSwitch({
  checked,
  disabled = false,
  onChange,
}: {
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <span class={`kpz-switch ${disabled ? "disabled" : ""}`}>
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange((e.target as HTMLInputElement).checked)}
      />
      <span class="kpz-switch-track" aria-hidden="true" />
    </span>
  );
}

function defaultPmDescription(status: DefaultPmStatus): string {
  switch (status.state) {
    case "controlled_by_other":
      return "Currently managed by another password manager extension in this browser.";
    case "not_controllable":
      return "Locked by your browser or organization policy and cannot be changed here.";
    case "unsupported":
      return "This browser does not expose built-in password manager controls to extensions.";
    default:
      return "Turns off the browser's built-in password saving prompts so they don't overlap with KeePassZ.";
  }
}

function OptionsApp() {
  const [settings, setSettings] = useState<ExtensionSettings>(DEFAULT_SETTINGS);
  const [defaultPm, setDefaultPm] = useState<DefaultPmStatus>({
    state: "disabled",
    enabled: false,
    canToggle: true,
    hasPermission: false,
  });
  const [defaultPmBusy, setDefaultPmBusy] = useState(false);
  const [newHost, setNewHost] = useState("");
  const [statusMsg, setStatusMsg] = useState("");

  const flash = (msg: string) => {
    setStatusMsg(msg);
    setTimeout(() => setStatusMsg((cur) => (cur === msg ? "" : cur)), 2500);
  };

  useEffect(() => subscribeEffectiveTheme(settings.theme), [settings.theme]);

  useEffect(() => {
    void sendBg<{ settings: ExtensionSettings }>({ type: "get-settings" }).then((res) => {
      if (res.settings) {
        setSettings(res.settings);
      }
    });

    const refreshDefaultPm = async () => {
      const resumed = await resumePendingDefaultPm();
      const status = resumed ?? (await fetchDefaultPmStatus());
      setDefaultPm(status);
    };

    void refreshDefaultPm();

    const unsubPm = subscribeDefaultPmChanges(() => {
      void refreshDefaultPm();
    });
    const onFocus = () => {
      void refreshDefaultPm();
    };
    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        void refreshDefaultPm();
      }
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      unsubPm();
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  const update = async (patch: Partial<ExtensionSettings>) => {
    const res = await sendBg<{ settings: ExtensionSettings }>({
      type: "update-settings",
      patch,
    });
    if (res.settings) {
      setSettings(res.settings);
      flash("Settings saved");
    }
  };

  const handleDefaultPmToggle = (nextEnabled: boolean) => {
    if (defaultPmBusy || !defaultPm.canToggle) return;
    setDefaultPmBusy(true);
    // Invoke synchronously inside the event handler so Firefox/Chrome preserve the user gesture.
    void setDefaultPmFromUserGesture(nextEnabled, defaultPm.hasPermission)
      .then((res) => {
        setDefaultPm(res.status);
        if (res.denied) {
          flash("Privacy permission was not granted");
        } else if (res.status.enabled) {
          flash("KeePassZ set as default password manager");
        } else if (!nextEnabled) {
          flash("Built-in password manager control released");
        } else if (res.status.state === "controlled_by_other") {
          flash("Controlled by another extension");
        } else if (res.status.state === "not_controllable") {
          flash("Managed by browser policy");
        }
      })
      .finally(() => {
        setDefaultPmBusy(false);
      });
  };

  return (
    <div class="kpz-options-shell">
      <div style={{ display: "flex", alignItems: "center", gap: "12px" }}>
        <KpzLogoMark size={32} />
        <div>
          <h1 style={{ margin: 0, fontSize: "19px", fontWeight: 600 }}>KeePassZ Browser Settings</h1>
          <div style={{ fontSize: "12.5px", color: "var(--kpz-text-muted)" }}>
            Configure autofill, passkeys, appearance, and hidden websites.
          </div>
        </div>
        {statusMsg && (
          <span
            style={{
              marginLeft: "auto",
              padding: "4px 10px",
              borderRadius: "99px",
              background: "var(--kpz-accent-soft)",
              color: "var(--kpz-detail-label)",
              fontSize: "12px",
              fontWeight: 600,
            }}
          >
            {statusMsg}
          </span>
        )}
      </div>

      {/* Autofill & Inline Behavior */}
      <div class="kpz-options-card">
        <div class="kpz-field-label" style={{ fontSize: "12px" }}>
          Autofill &amp; Inline Menu
        </div>

        <label
          class="kpz-options-row"
          style={{ cursor: defaultPm.canToggle && !defaultPmBusy ? "pointer" : "default" }}
        >
          <div>
            <div style={{ fontWeight: 600 }}>Make KeePassZ the default password manager</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              {defaultPmDescription(defaultPm)}
            </div>
          </div>
          <ToggleSwitch
            checked={defaultPm.enabled}
            disabled={!defaultPm.canToggle || defaultPmBusy}
            onChange={handleDefaultPmToggle}
          />
        </label>

        <div class="kpz-options-row">
          <div>
            <div style={{ fontWeight: 600 }}>Inline field icon display</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Show KeePassZ icon inside detected login, signup, and 2FA fields.
            </div>
          </div>
          <select
            class="kpz-select"
            style={{ width: "210px" }}
            value={settings.inlineIconMode}
            onChange={(e) =>
              void update({
                inlineIconMode: (e.target as HTMLSelectElement)
                  .value as ExtensionSettings["inlineIconMode"],
              })
            }
          >
            <option value="focus">On field focus (Recommended)</option>
            <option value="always">Always visible</option>
            <option value="off">Disabled</option>
          </select>
        </div>

        <label class="kpz-options-row" style={{ cursor: "pointer" }}>
          <div>
            <div style={{ fontWeight: 600 }}>Open suggestions automatically on focus</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Show the inline autofill card immediately when clicking into a login field.
            </div>
          </div>
          <ToggleSwitch
            checked={settings.autoOpenInlineOnFocus}
            onChange={(checked) => void update({ autoOpenInlineOnFocus: checked })}
          />
        </label>

        <label class="kpz-options-row" style={{ cursor: "pointer" }}>
          <div>
            <div style={{ fontWeight: 600 }}>Show right-click context menu</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Add KeePassZ autofill and password generator actions when right-clicking input fields.
            </div>
          </div>
          <ToggleSwitch
            checked={settings.showContextMenu}
            onChange={(checked) => void update({ showContextMenu: checked })}
          />
        </label>

        <label class="kpz-options-row" style={{ cursor: "pointer" }}>
          <div>
            <div style={{ fontWeight: 600 }}>Offer to save &amp; update logins</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Show a non-intrusive top-right card after signing in with new or changed credentials.
            </div>
          </div>
          <ToggleSwitch
            checked={settings.enableSavePrompt}
            onChange={(checked) => void update({ enableSavePrompt: checked })}
          />
        </label>

        <label class="kpz-options-row" style={{ cursor: "pointer" }}>
          <div>
            <div style={{ fontWeight: 600 }}>Offer to save and sign in with passkeys</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Intercept WebAuthn passkey requests (supports attaching to existing login entries).
            </div>
          </div>
          <ToggleSwitch
            checked={settings.enablePasskeys}
            onChange={(checked) => void update({ enablePasskeys: checked })}
          />
        </label>
      </div>

      {/* Appearance */}
      <div class="kpz-options-card">
        <div class="kpz-field-label" style={{ fontSize: "12px" }}>
          Appearance
        </div>
        <div class="kpz-options-row">
          <div>
            <div style={{ fontWeight: 600 }}>Theme</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Follow your browser and system appearance automatically, or choose Light or Dark.
            </div>
          </div>
          <select
            class="kpz-select"
            style={{ width: "210px" }}
            value={settings.theme}
            onChange={(e) =>
              void update({
                theme: (e.target as HTMLSelectElement).value as ExtensionSettings["theme"],
              })
            }
          >
            <option value="system">Auto (Browser / System)</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </select>
        </div>
      </div>

      {/* Hidden Websites */}
      <div class="kpz-options-card">
        <div class="kpz-field-label" style={{ fontSize: "12px" }}>
          Hidden Websites
        </div>
        <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
          Inline autofill icons and save prompts are suppressed on these sites. Manual autofill via
          the popup, right-click menu, or shortcut always stays available.
        </div>

        <form
          style={{ display: "flex", gap: "8px" }}
          onSubmit={async (e) => {
            e.preventDefault();
            if (!newHost.trim()) return;
            const res = await sendBg<{ settings: ExtensionSettings }>({
              type: "exclude-host",
              url: newHost.trim(),
            });
            if (res.settings) setSettings(res.settings);
            setNewHost("");
            flash("Added hidden site");
          }}
        >
          <input
            type="text"
            class="kpz-input"
            placeholder="example.com"
            value={newHost}
            onInput={(e) => setNewHost((e.target as HTMLInputElement).value)}
          />
          <button type="submit" class="kpz-btn kpz-btn-primary" style={{ flexShrink: 0 }}>
            Add Site
          </button>
        </form>

        {settings.ignoredHosts.length === 0 && (
          <div style={{ fontSize: "12px", color: "var(--kpz-text-subtle)", padding: "4px 0" }}>
            No hidden websites yet.
          </div>
        )}

        {settings.ignoredHosts.map((host) => (
          <div key={host} class="kpz-options-row">
            <div>
              <span class="kpz-pill kpz-pill-accent" style={{ marginRight: "8px" }}>
                SITE
              </span>
              <strong>{host}</strong>
            </div>
            <button
              type="button"
              class="kpz-btn"
              style={{ padding: "4px 9px", fontSize: "12px" }}
              onClick={async () => {
                const res = await sendBg<{ settings: ExtensionSettings }>({
                  type: "restore-exclusion",
                  rule: host,
                });
                if (res.settings) setSettings(res.settings);
              }}
            >
              Restore
            </button>
          </div>
        ))}
      </div>

      {/* Custom Field Mappings */}
      {Object.keys(settings.customFields).length > 0 && (
        <div class="kpz-options-card">
          <div class="kpz-field-label" style={{ fontSize: "12px" }}>
            Custom Login Field Mappings
          </div>
          {Object.values(settings.customFields).map((m) => (
            <div key={m.host} class="kpz-options-row">
              <div>
                <strong>{m.host}</strong>
                <div class="kpz-mono" style={{ fontSize: "11px", color: "var(--kpz-text-muted)" }}>
                  {[
                    m.usernameSelector && `user: ${m.usernameSelector}`,
                    m.passwordSelector && `pw: ${m.passwordSelector}`,
                    m.totpSelector && `totp: ${m.totpSelector}`,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </div>
              </div>
              <button
                type="button"
                class="kpz-btn kpz-btn-danger"
                style={{ padding: "4px 9px", fontSize: "12px" }}
                onClick={async () => {
                  const res = await sendBg<{ settings: ExtensionSettings }>({
                    type: "remove-custom-fields",
                    host: m.host,
                  });
                  if (res.settings) setSettings(res.settings);
                }}
              >
                Remove
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

render(<OptionsApp />, document.getElementById("root")!);
