import { sendBg } from "../shared/browser-api";
import { isUrlExcluded, normalizeHost } from "../shared/storage";
import { fieldRulesFor, generatePassword, loadGeneratorOptions } from "../shared/generator";
import {
  DEFAULT_SETTINGS,
  type Capabilities,
  type EntrySummary,
  type ExtensionSettings,
  type IconBundle,
  type PendingCredentialSave,
} from "../shared/types";
import { CustomFieldPicker } from "./custom-picker";
import {
  detectForms,
  findFormForInput,
  type ClassifiedField,
  type DetectedForm,
} from "./detector/classifier";
import { computeFieldSelector } from "./detector/dom";
import { fieldSurface } from "./field-surface";
import { fillFormCredentials, fillNewPassword, setInputValueSafely } from "./filler";
import { IframeOverlay } from "./overlay-host";
import { SubmitWatcher } from "./submit-watcher";

(() => {
  if ((window as unknown as Record<string, unknown>).__kpzContentInstalled) return;
  (window as unknown as Record<string, unknown>).__kpzContentInstalled = true;

  let settings: ExtensionSettings = { ...DEFAULT_SETTINGS };
  let forms: DetectedForm[] = [];
  let activeInput: HTMLInputElement | null = null;
  let activeForm: DetectedForm | null = null;
  let activeField: ClassifiedField | null = null;
  let lastContextInput: HTMLInputElement | null = null;

  let buttonOverlay: IframeOverlay | null = null;
  let menuOverlay: IframeOverlay | null = null;
  let toastOverlay: IframeOverlay | null = null;
  let customPicker: CustomFieldPicker | null = null;
  let menuOpen = false;
  let rescanTimer: ReturnType<typeof setTimeout> | null = null;

  function isExcludedHere(): boolean {
    if (!settings.showInlineIcon) return true;
    return isUrlExcluded(settings, window.location.href).excluded;
  }

  function currentHost(): string {
    return window.location.hostname.toLowerCase();
  }

  function rescan(): void {
    const host = currentHost();
    forms = detectForms(document, {
      host,
      customMapping: settings.customFields[host],
    });
    if (activeInput && !activeInput.isConnected) {
      hideInlineUi();
    } else if (activeInput && buttonOverlay?.isVisible()) {
      repositionOverlays();
    }
  }

  function scheduleRescan(): void {
    if (rescanTimer) clearTimeout(rescanTimer);
    rescanTimer = setTimeout(rescan, 80);
  }

  function hideMenu(): void {
    menuOpen = false;
    menuOverlay?.hide();
  }

  function hideInlineUi(): void {
    hideMenu();
    buttonOverlay?.hide();
    activeInput = null;
    activeForm = null;
    activeField = null;
  }

  // ---- Generated passwords -------------------------------------------------

  // The suggestion card keeps its password and options while it serves the same field, even
  // when refocusing the window reopens the menu.
  const fieldIds = new WeakMap<HTMLInputElement, number>();
  let nextFieldId = 1;
  function fieldId(input: HTMLInputElement): number {
    let id = fieldIds.get(input);
    if (!id) fieldIds.set(input, (id = nextFieldId++));
    return id;
  }

  interface GeneratedTarget {
    form: DetectedForm | null;
    input: HTMLInputElement;
  }

  function newPasswordInputs(form: DetectedForm | null, input: HTMLInputElement): HTMLInputElement[] {
    const inputs = [form?.newPasswordField, form?.confirmPasswordField]
      .filter((el): el is HTMLInputElement => Boolean(el?.isConnected));
    return inputs.length ? inputs : [input];
  }

  /** Where a generated password from the popup goes: the field the user last worked in when
   * it takes a new password (or is any password field they chose), else a sign-up form. */
  function generatedTarget(): GeneratedTarget | null {
    if (activeForm && activeInput?.isConnected) {
      const input = activeForm.newPasswordField ?? activeForm.confirmPasswordField;
      if (input?.isConnected) return { form: activeForm, input };
      if (activeInput.type.toLowerCase() === "password") return { form: null, input: activeInput };
    }
    const form = forms.find((f) => f.newPasswordField?.isConnected);
    return form ? { form, input: form.newPasswordField! } : null;
  }

  async function generateFor(target: GeneratedTarget): Promise<string> {
    const options = await loadGeneratorOptions();
    return generatePassword(options, fieldRulesFor(newPasswordInputs(target.form, target.input))).password;
  }

  function fillGenerated(target: GeneratedTarget, password: string, record = true): void {
    if (target.form && (target.form.newPasswordField || target.form.confirmPasswordField)) {
      fillNewPassword(target.form, password);
    } else {
      setInputValueSafely(target.input, password);
    }
    // Kept until it is saved, in case the site's submit is never detected.
    if (record) {
      void sendBg({ type: "record-generated", password, url: window.location.href, action: "filled" }).catch(() => {});
    }
  }

  function ensureButtonOverlay(): IframeOverlay {
    if (buttonOverlay) return buttonOverlay;
    buttonOverlay = new IframeOverlay("inline-button.html", (data) => {
      if (data.type === "kpz-button-click") {
        if (menuOpen) {
          hideMenu();
        } else if (activeInput && activeForm && activeField) {
          void openInlineMenu(activeInput, activeForm, activeField);
        }
      }
    });
    return buttonOverlay;
  }

  function ensureMenuOverlay(): IframeOverlay {
    if (menuOverlay) return menuOverlay;
    menuOverlay = new IframeOverlay("inline-menu.html", (data) => {
      void handleMenuAction(data);
    });
    return menuOverlay;
  }

  function ensureToastOverlay(): IframeOverlay {
    if (toastOverlay) return toastOverlay;
    toastOverlay = new IframeOverlay("toast.html", (data) => {
      void handleToastAction(data);
    });
    return toastOverlay;
  }

  function repositionOverlays(): void {
    if (!activeInput || !activeInput.isConnected) {
      hideInlineUi();
      return;
    }
    const r = activeInput.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0 || r.bottom < 0 || r.top > window.innerHeight) {
      buttonOverlay?.hide();
      hideMenu();
      return;
    }

    // Keep the trigger in the field's coordinate system, even on dense forms.
    const btnH = Math.max(1, Math.min(24, r.height - 4));
    const btnW = Math.max(1, Math.min(btnH + 2, r.width - 10));
    const btnLeft = Math.max(r.left + 4, r.right - btnW - 6);
    const btnTop = r.top + (r.height - btnH) / 2;
    ensureButtonOverlay().showAt({
      left: btnLeft,
      top: btnTop,
      width: btnW,
      height: btnH,
    });

    if (menuOpen) menuOverlay?.showMenu(r);
  }

  async function showInlineButtonFor(
    input: HTMLInputElement,
    form: DetectedForm,
    field: ClassifiedField,
  ): Promise<void> {
    if (isExcludedHere()) return;
    activeInput = input;
    activeForm = form;
    activeField = field;

    const btn = ensureButtonOverlay();
    repositionOverlays();

    const kind =
      field.kind === "new-password" || field.kind === "confirm-password"
        ? "generate"
        : field.kind === "otp-single" || field.kind === "otp-digit"
          ? "totp"
          : "login";

    // The icon follows the page, not the extension theme: it sits on the field's own colour.
    // Painting the host (page pixels) and the frame both avoids edge gaps at fractional zoom;
    // matching color-schemes keeps Chrome from backing the frame with an opaque canvas.
    const surface = fieldSurface(input);
    const scheme = surface.dark ? "dark" : "light";
    Object.assign(btn.host.style, {
      background: surface.color ?? (surface.dark ? "#25272d" : "#fff"),
      boxShadow: surface.color ? "none" : `0 0 0 1px ${surface.dark ? "#ffffff24" : "#0f172a1f"}`,
    });
    btn.iframe.style.colorScheme = scheme;
    btn.post({ type: "kpz-button-state", kind, theme: scheme, surface: surface.color });

    if (settings.autoOpenInlineOnFocus) {
      await openInlineMenu(input, form, field);
    }
  }

  function buildFallbackFormForInput(input: HTMLInputElement): {
    form: DetectedForm;
    field: ClassifiedField;
  } {
    const isPassword = input.type.toLowerCase() === "password";
    const field: ClassifiedField = {
      element: input,
      kind: isPassword ? "current-password" : "username",
      confidence: 1,
      selector: computeFieldSelector(input),
    };
    const form: DetectedForm = {
      id: "kpz-context-fallback",
      container: input.form ?? input.parentElement ?? document.body,
      intent: isPassword ? "login-multistep-pw" : "login-multistep-user",
      usernameField: isPassword ? undefined : input,
      passwordField: isPassword ? input : undefined,
      fields: [field],
    };
    return { form, field };
  }

  async function openInlineMenu(
    input: HTMLInputElement,
    form: DetectedForm,
    field: ClassifiedField,
    opts: { force?: boolean } = {},
  ): Promise<void> {
    if (!opts.force && isExcludedHere()) return;
    activeInput = input;
    activeForm = form;
    activeField = field;
    menuOpen = true;

    const menu = ensureMenuOverlay();
    repositionOverlays();

    const mode =
      field.kind === "new-password" || field.kind === "confirm-password"
        ? "generate"
        : field.kind === "otp-single" || field.kind === "otp-digit"
          ? "totp"
          : "login";

    // Fetch live candidates; the suggestion card generates passwords itself.
    const candRes = await sendBg<{
      excluded?: boolean;
      capabilities?: Capabilities;
      entries: EntrySummary[];
      icons: IconBundle;
    }>({
      type: "get-inline-candidates",
      url: window.location.href,
      force: Boolean(opts.force),
    }).catch(() => ({
      excluded: false,
      capabilities: undefined,
      entries: [] as EntrySummary[],
      icons: { builtin: {}, custom: {} } as IconBundle,
    }));

    if (candRes.excluded) {
      hideInlineUi();
      return;
    }

    // If TOTP mode, resolve live TOTP code for top matching entry with TOTP
    let totpInfo: {
      entryUuid: string;
      title: string;
      username: string;
      code: string;
      remainingSecs: number;
      periodSecs: number;
    } | null = null;
    if (mode === "totp") {
      const totpCandidate = candRes.entries.find((e) => e.hasTotp);
      if (totpCandidate) {
        try {
          const detailRes = await sendBg<{
            entry: {
              uuid: string;
              title: string;
              username: string;
              totp: { code: string; remainingSecs: number; periodSecs: number } | null;
            };
          }>({
            type: "get-entry",
            uuid: totpCandidate.uuid,
            includeSecret: false,
          });
          if (detailRes.entry?.totp) {
            totpInfo = {
              entryUuid: detailRes.entry.uuid,
              title: detailRes.entry.title,
              username: detailRes.entry.username,
              code: detailRes.entry.totp.code,
              remainingSecs: detailRes.entry.totp.remainingSecs,
              periodSecs: detailRes.entry.totp.periodSecs,
            };
          }
        } catch {
          // ignore
        }
      }
    }

    menu.post({
      type: "kpz-menu-data",
      mode,
      url: window.location.href,
      host: currentHost(),
      theme: settings.theme,
      capabilities: candRes.capabilities,
      entries: candRes.entries,
      icons: candRes.icons,
      generatorRules: mode === "generate" ? fieldRulesFor(newPasswordInputs(form, input)) : null,
      fieldId: fieldId(form.newPasswordField ?? input),
      totpInfo,
    });
  }

  async function handleMenuAction(data: Record<string, unknown>): Promise<void> {
    const action = String(data.action ?? "");
    if (action === "close") {
      hideMenu();
      return;
    }
    if (action === "fill-entry" && typeof data.uuid === "string") {
      try {
        const res = await sendBg<{
          entry: {
            uuid: string;
            username: string;
            password: string | null;
            totp: { code: string } | null;
          };
        }>({
          type: "get-entry",
          uuid: data.uuid,
          includeSecret: true,
        });
        if (activeForm && res.entry) {
          fillFormCredentials(
            activeForm,
            {
              username: res.entry.username,
              password: res.entry.password ?? "",
              totp: res.entry.totp?.code ?? "",
            },
            { targetInput: activeInput ?? undefined },
          );
          void sendBg({
            type: "record-multistep",
            entryUuid: res.entry.uuid,
            username: res.entry.username,
            url: window.location.href,
          });
        }
      } finally {
        hideMenu();
      }
      return;
    }
    if (action === "fill-generated" && typeof data.password === "string") {
      if (activeInput) fillGenerated({ form: activeForm, input: activeInput }, data.password);
      hideMenu();
      return;
    }
    if (action === "fill-totp" && typeof data.code === "string") {
      if (activeForm) {
        fillFormCredentials(activeForm, { totp: data.code });
      }
      hideMenu();
      return;
    }
    if (action === "search-all" && typeof data.query === "string") {
      const res = await sendBg<{ entries: EntrySummary[]; icons: IconBundle }>({
        type: "search-entries",
        query: data.query,
        filter: "all",
        url: window.location.href,
        limit: 12,
      });
      menuOverlay?.post({
        type: "kpz-search-results",
        entries: res.entries,
        icons: res.icons,
      });
      return;
    }
    if (action === "request-unlock") {
      const res = await sendBg<{ unlocked: boolean }>({ type: "request-unlock" });
      if (res.unlocked && activeInput && activeForm && activeField) {
        await openInlineMenu(activeInput, activeForm, activeField);
      }
      return;
    }
    if (action === "launch-app") {
      const res = await sendBg<{ ok?: boolean; error?: string }>({ type: "launch-and-connect" }).catch(
        (err) => ({ ok: false, error: err instanceof Error ? err.message : String(err) }),
      );
      if (res.ok && activeInput && activeForm && activeField) {
        await openInlineMenu(activeInput, activeForm, activeField);
      } else {
        menuOverlay?.post({ type: "kpz-launch-failed", error: res.error ?? "Failed to launch KeePassZ" });
      }
      return;
    }
    if (action === "exclude-host") {
      const res = await sendBg<{ host: string; settings: ExtensionSettings }>({
        type: "exclude-host",
        url: window.location.href,
      });
      if (res.settings) settings = res.settings;
      hideInlineUi();
      showUndoHideToast(res.host || currentHost());
      return;
    }
    if (action === "start-custom-picker") {
      startCustomPicker();
      return;
    }
    if (action === "open-options") {
      hideMenu();
      await sendBg({ type: "open-options" }).catch(() => {});
      return;
    }
  }

  function showUndoHideToast(rule: string): void {
    const t = ensureToastOverlay();
    t.showTopRight(340, 88);
    t.post({
      type: "kpz-toast-show",
      kind: "undo-hide",
      rule,
      host: currentHost(),
      url: window.location.href,
      theme: settings.theme,
    });
  }

  function showSaveToast(pending: PendingCredentialSave): void {
    hideInlineUi();
    const t = ensureToastOverlay();
    t.showTopRight(356, 300);
    t.post({
      type: "kpz-toast-show",
      kind: "save-credential",
      pending,
      theme: settings.theme,
    });
  }

  // Active passkey registration resolver when waiting for user confirmation in toast
  let passkeyToastResolver:
    | ((choice: { action: "save" | "fallback"; targetEntryUuid?: string }) => void)
    | null = null;

  async function handleToastAction(data: Record<string, unknown>): Promise<void> {
    const action = String(data.action ?? "");
    if (action === "close") {
      toastOverlay?.hide();
      if (passkeyToastResolver) {
        const r = passkeyToastResolver;
        passkeyToastResolver = null;
        r({ action: "fallback" });
      }
      return;
    }
    if (action === "undo-hide") {
      const res = await sendBg<{ settings: ExtensionSettings }>({
        type: "restore-exclusion",
        rule: data.rule,
        url: window.location.href,
      });
      if (res.settings) settings = res.settings;
      toastOverlay?.hide();
      rescan();
      return;
    }
    if (action === "save-entry") {
      await sendBg({
        type: "save-entry",
        uuid: data.uuid,
        title: data.title,
        username: data.username,
        password: data.password,
        url: data.url,
        groupUuid: data.groupUuid,
      });
      toastOverlay?.hide();
      return;
    }
    if (action === "never-site") {
      const res = await sendBg<{ settings: ExtensionSettings }>({
        type: "exclude-host",
        url: window.location.href,
      });
      if (res.settings) settings = res.settings;
      await sendBg({ type: "dismiss-pending-save" });
      toastOverlay?.hide();
      hideInlineUi();
      return;
    }
    if (action === "dismiss-save") {
      await sendBg({ type: "dismiss-pending-save" });
      toastOverlay?.hide();
      return;
    }
    if (action === "passkey-confirm" && passkeyToastResolver) {
      const r = passkeyToastResolver;
      passkeyToastResolver = null;
      toastOverlay?.hide();
      r({
        action: "save",
        targetEntryUuid:
          typeof data.targetEntryUuid === "string" && data.targetEntryUuid
            ? data.targetEntryUuid
            : undefined,
      });
      return;
    }
    if (action === "passkey-fallback" && passkeyToastResolver) {
      const r = passkeyToastResolver;
      passkeyToastResolver = null;
      toastOverlay?.hide();
      r({ action: "fallback" });
      return;
    }
  }

  function startCustomPicker(): void {
    hideInlineUi();
    customPicker?.stop();
    customPicker = new CustomFieldPicker(async (mapping) => {
      customPicker = null;
      if (mapping) {
        const res = await sendBg<{ settings: ExtensionSettings }>({
          type: "save-custom-fields",
          mapping,
        });
        if (res.settings) settings = res.settings;
        rescan();
      }
    });
    customPicker.start(settings.theme);
  }

  // Event listeners
  document.addEventListener(
    "contextmenu",
    (ev) => {
      const path = ev.composedPath?.() ?? [ev.target];
      const target = path[0];
      lastContextInput = target instanceof HTMLInputElement ? target : null;
    },
    true,
  );

  function onFieldFocus(target: HTMLInputElement): void {
    if (customPicker || isExcludedHere()) return;

    rescan();
    const hit = findFormForInput(forms, target);
    if (!hit) {
      // Also check if user focused a field not in our current form list -> hide previous menu
      if (activeInput && activeInput !== target) {
        hideInlineUi();
      }
      return;
    }
    void showInlineButtonFor(target, hit.form, hit.field);
  }

  document.addEventListener(
    "focusin",
    (ev) => {
      const path = ev.composedPath?.() ?? [ev.target];
      const target = path[0];
      if (target instanceof HTMLInputElement) onFieldFocus(target);
    },
    true,
  );

  document.addEventListener(
    "mousedown",
    (ev) => {
      const t = ev.target as Node | null;
      if (!t) return;
      if (activeInput && (t === activeInput || activeInput.contains(t))) return;
      if (buttonOverlay?.host.contains(t) || menuOverlay?.host.contains(t)) return;
      if (menuOpen) hideMenu();
    },
    true,
  );

  document.addEventListener("keydown", (ev) => {
    if (ev.key === "Escape" && menuOpen) {
      hideMenu();
    }
  });

  window.addEventListener("scroll", () => repositionOverlays(), true);
  window.addEventListener("resize", () => repositionOverlays());

  // Re-promote overlays whenever host page opens a <dialog>.showModal()
  document.addEventListener("kpz:top-layer-changed", () => {
    buttonOverlay?.promote();
    menuOverlay?.promote();
    toastOverlay?.promote();
  });

  // MAIN-world WebAuthn (Passkey) bridge
  document.addEventListener("kpz:passkey-request", (ev) => {
    const detail = (ev as CustomEvent).detail as {
      reqId: string;
      kind: "create" | "get";
      origin: string;
      publicKey: Record<string, unknown>;
    };
    if (!detail?.reqId) return;

    const reply = (payload: Record<string, unknown>) => {
      // Serialize as JSON string so Firefox Xray wrappers do not hide detail properties from MAIN world.
      document.dispatchEvent(
        new CustomEvent("kpz:passkey-response", {
          detail: JSON.stringify({ reqId: detail.reqId, ...payload }),
        }),
      );
    };

    void (async () => {
      if (!settings.enablePasskeys) {
        reply({ fallback: true });
        return;
      }
      try {
        if (detail.kind === "create") {
          const cand = await sendBg<{
            capabilities?: Capabilities;
            entries: EntrySummary[];
          }>({
            type: "passkey-candidates",
            origin: detail.origin,
          });
          if (!cand.capabilities?.connected || !cand.capabilities?.associated) {
            reply({ fallback: true });
            return;
          }
          // Show sleek right-top card allowing attach-to-existing or save-as-new (Bitwarden-style!)
          const rp = (detail.publicKey.rp as { id?: string; name?: string } | undefined) ?? {};
          const user = (detail.publicKey.user as { name?: string; displayName?: string } | undefined) ?? {};
          const choice = await new Promise<{ action: "save" | "fallback"; targetEntryUuid?: string }>(
            (resolve) => {
              passkeyToastResolver = resolve;
              hideInlineUi();
              const t = ensureToastOverlay();
              t.showTopRight(356, 260);
              t.post({
                type: "kpz-toast-show",
                kind: "passkey-register",
                rpId: rp.id || window.location.hostname,
                rpName: rp.name || window.location.hostname,
                username: user.name || user.displayName || "",
                existingEntries: cand.entries,
                theme: settings.theme,
              });
            },
          );
          if (choice.action === "fallback") {
            reply({ fallback: true });
            return;
          }
          const res = await sendBg<{ fallback?: boolean; response?: Record<string, unknown> }>({
            type: "passkey-register",
            publicKey: detail.publicKey,
            origin: detail.origin,
            targetEntryUuid: choice.targetEntryUuid,
          });
          reply(res.fallback ? { fallback: true } : { response: res.response });
        } else {
          const res = await sendBg<{ fallback?: boolean; response?: Record<string, unknown> }>({
            type: "passkey-get",
            publicKey: detail.publicKey,
            origin: detail.origin,
          });
          reply(res.fallback ? { fallback: true } : { response: res.response });
        }
      } catch {
        reply({ fallback: true });
      }
    })();
  });

  // Messages from background / popup
  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (!msg || typeof msg !== "object") return false;
    const m = msg as Record<string, unknown>;

    if (m.type === "kpz-perform-fill" && m.entry && typeof m.entry === "object") {
      rescan();
      const targetForm = activeForm ?? forms[0];
      const entry = m.entry as { username?: string; password?: string; totp?: string };
      if (targetForm) {
        const targetInput =
          activeInput ??
          (document.activeElement instanceof HTMLInputElement
            ? document.activeElement
            : undefined);
        const ok = fillFormCredentials(targetForm, entry, { targetInput });
        sendResponse({ ok });
      } else if (document.activeElement instanceof HTMLInputElement) {
        const isPw = document.activeElement.type.toLowerCase() === "password";
        const val = isPw ? entry.password : entry.username || entry.password;
        if (val) {
          setInputValueSafely(document.activeElement, val);
          sendResponse({ ok: true });
        } else {
          sendResponse({ ok: false });
        }
      } else {
        sendResponse({ ok: false });
      }
      return false;
    }

    if (m.type === "kpz-fill-generated") {
      rescan();
      let target: GeneratedTarget | null = null;
      if (m.fromContext) {
        // Whatever editable field was right-clicked, in this frame only.
        const input = lastContextInput?.isConnected ? lastContextInput : null;
        if (!input) return false;
        const hit = findFormForInput(forms, input);
        const isNew = hit && (hit.field.kind === "new-password" || hit.field.kind === "confirm-password");
        target = { form: isNew ? hit.form : null, input };
      } else {
        target = generatedTarget();
      }
      // Frames without a target stay silent so the one that fills answers the popup.
      if (!target) return false;
      const resolved = target;
      void (async () => {
        // The popup records what it fills itself.
        const fromPopup = typeof m.password === "string";
        const password = fromPopup ? (m.password as string) : await generateFor(resolved);
        fillGenerated(resolved, password, !fromPopup);
        sendResponse({ ok: true });
      })();
      return true;
    }

    if (m.type === "kpz-generator-target") {
      rescan();
      const target = generatedTarget();
      if (!target) return false;
      sendResponse({ rules: fieldRulesFor(newPasswordInputs(target.form, target.input)) });
      return false;
    }

    if (m.type === "kpz-command-autofill") {
      rescan();
      const ctxInput =
        m.fromContext && lastContextInput && lastContextInput.isConnected
          ? lastContextInput
          : null;
      const ctxHit = ctxInput ? findFormForInput(forms, ctxInput) : null;
      const fallback =
        !ctxHit && ctxInput ? buildFallbackFormForInput(ctxInput) : null;
      const targetForm = ctxHit?.form ?? fallback?.form ?? activeForm ?? forms[0];
      if (!targetForm) return false;
      const preferredAnchor = ctxHit?.field.element ?? fallback?.field.element;
      const preferredField = ctxHit?.field ?? fallback?.field;

      void (async () => {
        const cand = await sendBg<{ entries: EntrySummary[] }>({
          type: "get-inline-candidates",
          url: window.location.href,
          force: true,
        });
        if (cand.entries.length === 1) {
          const d = await sendBg<{
            entry: { username: string; password: string | null; totp: { code: string } | null };
          }>({
            type: "get-entry",
            uuid: cand.entries[0].uuid,
            includeSecret: true,
          });
          fillFormCredentials(
            targetForm,
            {
              username: d.entry.username,
              password: d.entry.password ?? "",
              totp: d.entry.totp?.code ?? "",
            },
            { targetInput: preferredAnchor ?? activeInput ?? undefined },
          );
        } else {
          const anchor =
            preferredAnchor ?? targetForm.usernameField ?? targetForm.passwordField;
          if (anchor) {
            const field =
              preferredField ??
              targetForm.fields.find((f) => f.element === anchor) ?? {
                element: anchor,
                kind: "username" as const,
                confidence: 1,
                selector: computeFieldSelector(anchor),
              };
            await openInlineMenu(anchor, targetForm, field, { force: true });
          }
        }
      })();
      return false;
    }

    if (m.type === "kpz-settings-updated" && m.settings) {
      settings = m.settings as ExtensionSettings;
      customPicker?.setTheme(settings.theme);
      menuOverlay?.post({ type: "kpz-theme-update", theme: settings.theme });
      toastOverlay?.post({ type: "kpz-theme-update", theme: settings.theme });
      if (isExcludedHere()) {
        hideInlineUi();
      }
      rescan();
      return false;
    }

    if (m.type === "kpz-vault-event") {
      if (m.event === "locked") {
        hideMenu();
      } else if (
        (m.event === "unlocked" || m.event === "connected") &&
        menuOpen &&
        activeInput &&
        activeForm &&
        activeField
      ) {
        void openInlineMenu(activeInput, activeForm, activeField);
      }
      return false;
    }

    if (m.type === "kpz-show-save-toast" && m.pending) {
      showSaveToast(m.pending as PendingCredentialSave);
      return false;
    }

    if (m.type === "kpz-start-custom-picker") {
      startCustomPicker();
      return false;
    }

    if (m.type === "kpz-page-form-info") {
      rescan();
      sendResponse({
        hasForm: forms.length > 0,
        host: normalizeHost(window.location.href),
        intent: forms[0]?.intent ?? null,
      });
      return false;
    }

    return false;
  });

  // Watch form submissions for Save / Update credential card
  const submitWatcher = new SubmitWatcher(
    () => forms,
    async (creds) => {
      if (isExcludedHere()) return;
      try {
        const res = await sendBg<{ show: boolean; pending?: PendingCredentialSave }>({
          type: "queue-credential-save",
          ...creds,
        });
        if (res.show && res.pending) {
          showSaveToast(res.pending);
        }
      } catch {
        // ignore
      }
    },
    (creds) => {
      if (isExcludedHere()) return;
      void sendBg({ type: "arm-credential-save", ...creds }).catch(() => {});
    },
  );
  submitWatcher.start();

  // Observe dynamic SPA DOM updates
  const mo = new MutationObserver(() => scheduleRescan());
  mo.observe(document.documentElement, { childList: true, subtree: true });

  // Bootstrap initial settings
  void (async () => {
    try {
      const res = await sendBg<{ settings: ExtensionSettings }>({
        type: "get-status",
        url: window.location.href,
      });
      if (res.settings) settings = res.settings;
    } catch {
      // ignore on restricted pages
    }
    rescan();
    // A field focused before this script was injected (`autofocus`) sent its focusin already.
    // Without page focus, the browser sends a fresh one when the tab or window gets it.
    let focused = document.activeElement;
    while (focused?.shadowRoot?.activeElement) focused = focused.shadowRoot.activeElement;
    if (focused instanceof HTMLInputElement && document.hasFocus()) onFieldFocus(focused);
  })();
})();
