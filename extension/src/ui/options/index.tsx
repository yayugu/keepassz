import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import {
  applyThemeAttribute,
  resolveEffectiveTheme,
  sendBg,
} from "../../shared/browser-api";
import { DEFAULT_SETTINGS, type ExtensionSettings } from "../../shared/types";
import { KpzLogoMark } from "../components/Icons";

function OptionsApp() {
  const [settings, setSettings] = useState<ExtensionSettings>(DEFAULT_SETTINGS);
  const [newHost, setNewHost] = useState("");
  const [statusMsg, setStatusMsg] = useState("");

  const flash = (msg: string) => {
    setStatusMsg(msg);
    setTimeout(() => setStatusMsg((cur) => (cur === msg ? "" : cur)), 2500);
  };

  useEffect(() => {
    void sendBg<{ settings: ExtensionSettings }>({ type: "get-settings" }).then((res) => {
      if (res.settings) {
        setSettings(res.settings);
        applyThemeAttribute(resolveEffectiveTheme(res.settings.theme));
      }
    });
  }, []);

  const update = async (patch: Partial<ExtensionSettings>) => {
    const res = await sendBg<{ settings: ExtensionSettings }>({
      type: "update-settings",
      patch,
    });
    if (res.settings) {
      setSettings(res.settings);
      applyThemeAttribute(resolveEffectiveTheme(res.settings.theme));
      flash("Settings saved");
    }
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
                inlineIconMode: (e.target as HTMLSelectElement).value as ExtensionSettings["inlineIconMode"],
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
          <input
            type="checkbox"
            checked={settings.autoOpenInlineOnFocus}
            style={{ accentColor: "var(--kpz-accent)" }}
            onChange={(e) =>
              void update({ autoOpenInlineOnFocus: (e.target as HTMLInputElement).checked })
            }
          />
        </label>

        <label class="kpz-options-row" style={{ cursor: "pointer" }}>
          <div>
            <div style={{ fontWeight: 600 }}>Offer to save &amp; update logins</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Show a non-intrusive top-right card after signing in with new or changed credentials.
            </div>
          </div>
          <input
            type="checkbox"
            checked={settings.enableSavePrompt}
            style={{ accentColor: "var(--kpz-accent)" }}
            onChange={(e) =>
              void update({ enableSavePrompt: (e.target as HTMLInputElement).checked })
            }
          />
        </label>

        <label class="kpz-options-row" style={{ cursor: "pointer" }}>
          <div>
            <div style={{ fontWeight: 600 }}>Offer to save and sign in with passkeys</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Intercept WebAuthn passkey requests (supports attaching to existing login entries).
            </div>
          </div>
          <input
            type="checkbox"
            checked={settings.enablePasskeys}
            style={{ accentColor: "var(--kpz-accent)" }}
            onChange={(e) =>
              void update({ enablePasskeys: (e.target as HTMLInputElement).checked })
            }
          />
        </label>

        <div class="kpz-options-row">
          <div>
            <div style={{ fontWeight: 600 }}>Disable browser&apos;s built-in password manager</div>
            <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
              Prevents duplicate autofill and save prompts from Chrome/Firefox.
            </div>
          </div>
          <button
            type="button"
            class="kpz-btn"
            onClick={async () => {
              const res = await sendBg<{ ok: boolean }>({ type: "disable-browser-pm" });
              flash(res.ok ? "Built-in manager disabled" : "Permission not granted");
            }}
          >
            Disable Built-in PM
          </button>
        </div>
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
              Follow KeePassZ desktop &amp; system theme, or override explicitly.
            </div>
          </div>
          <select
            class="kpz-select"
            style={{ width: "180px" }}
            value={settings.theme}
            onChange={(e) =>
              void update({
                theme: (e.target as HTMLSelectElement).value as ExtensionSettings["theme"],
              })
            }
          >
            <option value="system">System / Desktop</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </select>
        </div>
      </div>

      {/* Hidden Sites & Ignored Fields */}
      <div class="kpz-options-card">
        <div class="kpz-field-label" style={{ fontSize: "12px" }}>
          Hidden Websites &amp; Ignored Fields
        </div>
        <div style={{ fontSize: "12px", color: "var(--kpz-text-muted)" }}>
          Inline autofill icons and save prompts are suppressed on these sites. Manual autofill via
          the popup or shortcut always stays available.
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

        {settings.ignoredHosts.length === 0 &&
          settings.ignoredPaths.length === 0 &&
          settings.ignoredFields.length === 0 && (
            <div style={{ fontSize: "12px", color: "var(--kpz-text-subtle)", padding: "4px 0" }}>
              No hidden websites or ignored fields yet.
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
                  reason: "host",
                  rule: host,
                });
                if (res.settings) setSettings(res.settings);
              }}
            >
              Restore
            </button>
          </div>
        ))}

        {settings.ignoredPaths.map((p) => (
          <div key={p} class="kpz-options-row">
            <div>
              <span class="kpz-pill kpz-pill-accent" style={{ marginRight: "8px" }}>
                PAGE
              </span>
              <span class="kpz-mono" style={{ fontSize: "12px" }}>
                {p}
              </span>
            </div>
            <button
              type="button"
              class="kpz-btn"
              style={{ padding: "4px 9px", fontSize: "12px" }}
              onClick={async () => {
                const res = await sendBg<{ settings: ExtensionSettings }>({
                  type: "restore-exclusion",
                  reason: "path",
                  rule: p,
                });
                if (res.settings) setSettings(res.settings);
              }}
            >
              Restore
            </button>
          </div>
        ))}

        {settings.ignoredFields.map((f, i) => (
          <div key={i} class="kpz-options-row">
            <div>
              <span class="kpz-pill kpz-pill-accent" style={{ marginRight: "8px" }}>
                FIELD
              </span>
              <strong>{f.host}</strong>{" "}
              <span class="kpz-mono" style={{ fontSize: "11.5px", color: "var(--kpz-text-muted)" }}>
                {f.selector}
              </span>
            </div>
            <button
              type="button"
              class="kpz-btn"
              style={{ padding: "4px 9px", fontSize: "12px" }}
              onClick={async () => {
                const res = await sendBg<{ settings: ExtensionSettings }>({
                  type: "restore-exclusion",
                  reason: "field",
                  host: f.host,
                  selector: f.selector,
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
