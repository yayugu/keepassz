import { browserColorScheme, sendBackgroundMessage, watchBrowserColorScheme } from "../shared/browser-api";
import { fieldRulesFor, generatePassword, loadGeneratorOptions } from "../shared/generator";
import { PAGE_COLORS } from "../shared/palette";
import { isSiteDisabled, normalizeHost } from "../shared/storage";
import {
  DEFAULT_SETTINGS,
  type Capabilities,
  type CardData,
  type EntryDetail,
  type EntrySummary,
  type ExtensionSettings,
  type IconBundle,
  type IdentitySuggestion,
  type PasskeyOffer,
  type PendingCredentialSave,
} from "../shared/types";
import { CustomFieldPicker } from "./custom-picker";
import {
  detectForms,
  findFormForInput,
  isCardFieldKind,
  type ClassifiedField,
  type DetectedForm,
} from "./detector/classifier";
import { computeFieldSelector } from "./detector/dom";
import { autocompleteTokens } from "./detector/signals";
import { fillCard, fillFormCredentials, fillNewPassword, setInputValueSafely } from "./filler";
import { deepActiveElement, frameHasFocus, frameHost, frameUrl, isTopFrame } from "./frames";
import { IframeOverlay } from "./overlay-host";
import { SubmitWatcher } from "./submit-watcher";
import { iconSurface, isCanvasColorProbe, schemeAt } from "./surface";

type MenuMode = "login" | "generate" | "totp" | "card";
type PasskeyToastChoice = { action: "save" | "fallback" | "cancel"; targetEntryUuid?: string };

interface GeneratedTarget {
  form: DetectedForm | null;
  input: HTMLInputElement;
}

interface TotpPreview {
  entryUuid: string;
  title: string;
  username: string;
  code: string;
  remainingSecs: number;
  periodSecs: number;
}

const RESCAN_DEBOUNCE_MS = 80;
const RETHEME_DEBOUNCE_MS = 400;
const MAX_IDENTITY_SUGGESTIONS = 4;
const MAX_SEARCH_RESULTS = 12;

const TOAST_SITE_DISABLED_SIZE = { width: 340, height: 88 };
const TOAST_SAVE_CREDENTIAL_SIZE = { width: 364, height: 300 };
const TOAST_ADD_URL_SIZE = { width: 360, height: 88 };
const TOAST_PASSKEY_REGISTER_SIZE = { width: 356, height: 260 };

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
  let menuMode: MenuMode = "login";
  let keyboardMenuRowHighlighted = false;
  let rescanTimer: ReturnType<typeof setTimeout> | null = null;
  let rethemeTimer: ReturnType<typeof setTimeout> | undefined;
  let suppressFocusDuringFill = false;
  let passkeyToastResolver: ((choice: PasskeyToastChoice) => void) | null = null;

  let pendingConditionalPasskey: {
    reqId: string;
    publicKey: Record<string, unknown>;
    origin: string;
    offers: PasskeyOffer[];
  } | null = null;

  const fieldIds = new WeakMap<HTMLInputElement, number>();
  let nextFieldId = 1;

  function whileSuppressingFocus<T>(fn: () => T): T {
    suppressFocusDuringFill = true;
    try {
      return fn();
    } finally {
      suppressFocusDuringFill = false;
    }
  }

  function isInlineDisabledHere(): boolean {
    if (!settings.showInlineIcon) return true;
    return isSiteDisabled(settings, frameUrl());
  }

  function rescan(): void {
    const host = frameHost();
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
    rescanTimer = setTimeout(rescan, RESCAN_DEBOUNCE_MS);
  }

  function hideMenu(): void {
    menuOpen = false;
    keyboardMenuRowHighlighted = false;
    menuOverlay?.hide();
  }

  function hideInlineUi(): void {
    hideMenu();
    buttonOverlay?.hide();
    activeInput = null;
    activeForm = null;
    activeField = null;
  }

  function modeFor(field: ClassifiedField): MenuMode {
    if (field.kind === "new-password" || field.kind === "confirm-password") return "generate";
    if (field.kind === "otp-single" || field.kind === "otp-digit") return "totp";
    if (isCardFieldKind(field.kind)) return "card";
    return "login";
  }

  function fieldId(input: HTMLInputElement): number {
    let id = fieldIds.get(input);
    if (!id) fieldIds.set(input, (id = nextFieldId++));
    return id;
  }

  function newPasswordInputs(form: DetectedForm | null, input: HTMLInputElement): HTMLInputElement[] {
    const inputs = [form?.newPasswordField, form?.confirmPasswordField].filter(
      (el): el is HTMLInputElement => Boolean(el?.isConnected),
    );
    return inputs.length ? inputs : [input];
  }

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
    whileSuppressingFocus(() => {
      if (target.form && (target.form.newPasswordField || target.form.confirmPasswordField)) {
        fillNewPassword(target.form, password);
      } else {
        setInputValueSafely(target.input, password);
      }
    });
    // Persist generated password until saved, in case submission is not detected.
    if (record) {
      void sendBackgroundMessage({ type: "record-generated", password, url: frameUrl(), action: "filled" }).catch(() => {});
    }
  }

  function overlayTheme(overlay: IframeOverlay, anchor?: Element | null): "light" | "dark" {
    const theme = schemeAt(overlay.bounds(), anchor);
    overlay.setScheme(theme);
    return theme;
  }

  function retheme(): void {
    if (activeInput && activeField && buttonOverlay?.isVisible()) {
      paintButton(buttonOverlay, activeInput, activeField);
    }
    for (const overlay of [menuOverlay, toastOverlay]) {
      if (!overlay?.isVisible()) continue;
      const anchor = overlay === menuOverlay ? activeInput : null;
      overlay.post({ type: "kpz-theme-update", theme: overlayTheme(overlay, anchor) });
    }
    customPicker?.applyTheme();
  }

  function scheduleRetheme(): void {
    clearTimeout(rethemeTimer);
    rethemeTimer = setTimeout(retheme, RETHEME_DEBOUNCE_MS);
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
      if (data.type === "kpz-menu-active") {
        keyboardMenuRowHighlighted = Boolean(data.active);
        return;
      }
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

    const btnH = Math.max(1, Math.min(24, r.height - 4));
    const btnW = Math.max(1, Math.min(btnH + 2, r.width - 10));
    const btnLeft = Math.max(r.left + 4, r.right - btnW - 6);
    const btnTop = r.top + (r.height - btnH) / 2;
    ensureButtonOverlay().showAt({ left: btnLeft, top: btnTop, width: btnW, height: btnH });

    if (menuOpen) menuOverlay?.showMenu(r);
  }

  function paintButton(btn: IframeOverlay, input: HTMLInputElement, field: ClassifiedField): void {
    // Paint host and iframe together to avoid fractional-zoom edge gaps; matching color-scheme prevents Chrome's opaque backing.
    const bb = btn.bounds();
    const surface = iconSurface(input, { x: bb.left + bb.width / 2, y: bb.top + bb.height / 2 });
    const scheme = surface.dark ? "dark" : "light";
    Object.assign(btn.host.style, {
      background:
        surface.color ??
        (surface.dark ? PAGE_COLORS.inlineFallbackBgDark : PAGE_COLORS.inlineFallbackBgLight),
      boxShadow: surface.color
        ? "none"
        : `0 0 0 1px ${surface.dark ? PAGE_COLORS.inlineFallbackRingDark : PAGE_COLORS.inlineFallbackRingLight}`,
    });
    btn.setScheme(scheme);
    btn.post({
      type: "kpz-button-state",
      kind: modeFor(field),
      theme: scheme,
      language: settings.language,
      surface: surface.color,
    });
  }

  async function showInlineButtonFor(
    input: HTMLInputElement,
    form: DetectedForm,
    field: ClassifiedField,
  ): Promise<void> {
    if (isInlineDisabledHere()) return;
    activeInput = input;
    activeForm = form;
    activeField = field;

    const btn = ensureButtonOverlay();
    repositionOverlays();
    paintButton(btn, input, field);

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

  function wantsIdentities(form: DetectedForm, field: ClassifiedField): boolean {
    return form.intent === "signup" && (field.kind === "username" || field.kind === "email");
  }

  function isEmailField(field: ClassifiedField): boolean {
    const el = field.element;
    return field.kind === "email" || el.type.toLowerCase() === "email" || autocompleteTokens(el).includes("email");
  }

  async function fetchTopTotpInfo(entries: EntrySummary[]): Promise<TotpPreview | null> {
    const totpCandidate = entries.find((e) => e.hasTotp);
    if (!totpCandidate) return null;
    try {
      const detailRes = await sendBackgroundMessage<{ entry: EntryDetail }>({
        type: "get-entry",
        uuid: totpCandidate.uuid,
        includeSecret: false,
      });
      if (!detailRes.entry?.totp) return null;
      return {
        entryUuid: detailRes.entry.uuid,
        title: detailRes.entry.title,
        username: detailRes.entry.username,
        code: detailRes.entry.totp.code,
        remainingSecs: detailRes.entry.totp.remainingSecs,
        periodSecs: detailRes.entry.totp.periodSecs,
      };
    } catch {
      return null;
    }
  }

  async function openInlineMenu(
    input: HTMLInputElement,
    form: DetectedForm,
    field: ClassifiedField,
    opts: { force?: boolean } = {},
  ): Promise<void> {
    if (!opts.force && isInlineDisabledHere()) return;
    activeInput = input;
    activeForm = form;
    activeField = field;
    menuOpen = true;
    keyboardMenuRowHighlighted = false;

    const menu = ensureMenuOverlay();
    repositionOverlays();

    const mode = modeFor(field);
    menuMode = mode;
    const signup = mode === "login" && wantsIdentities(form, field);

    const candRes = await sendBackgroundMessage<{
      disabledOnSite?: boolean;
      capabilities?: Capabilities;
      entries: EntrySummary[];
      identities?: IdentitySuggestion[];
      icons: IconBundle;
    }>({
      type: "get-inline-candidates",
      url: frameUrl(),
      force: Boolean(opts.force),
      kind: mode === "card" ? "card" : "login",
      identities: signup,
    }).catch(() => ({
      disabledOnSite: false,
      capabilities: undefined,
      entries: [] as EntrySummary[],
      identities: [] as IdentitySuggestion[],
      icons: { builtin: {}, custom: {} } as IconBundle,
    }));

    if (candRes.disabledOnSite) {
      hideInlineUi();
      return;
    }
    if (!menuOpen || activeInput !== input) return;

    const totpInfo = mode === "totp" ? await fetchTopTotpInfo(candRes.entries) : null;
    const emailOnly = isEmailField(field);
    const identities = (candRes.identities ?? [])
      .filter((id) => !emailOnly || id.isEmail)
      .slice(0, MAX_IDENTITY_SUGGESTIONS);

    // Keep matching logins available alongside the generator on single-password forms, but not on change/confirm-password forms.
    const entriesForMenu =
      mode === "generate" && (form.intent === "change-password" || Boolean(form.confirmPasswordField))
        ? []
        : candRes.entries;

    menu.post({
      type: "kpz-menu-data",
      mode,
      url: frameUrl(),
      host: frameHost(),
      theme: overlayTheme(menu, input),
      language: settings.language,
      capabilities: candRes.capabilities,
      entries: entriesForMenu,
      icons: candRes.icons,
      generatorRules: mode === "generate" ? fieldRulesFor(newPasswordInputs(form, input)) : null,
      fieldId: fieldId(form.newPasswordField ?? input),
      totpInfo,
      passkeys: mode === "login" ? pendingConditionalPasskey?.offers ?? [] : [],
      identities: signup ? identities : [],
    });
  }

  function refreshOpenMenu(): void {
    if (menuOpen && activeInput && activeForm && activeField) {
      void openInlineMenu(activeInput, activeForm, activeField);
    }
  }

  function credentialsOf(entry: EntryDetail | Record<string, unknown>) {
    const e = entry as Partial<EntryDetail> & { totp?: unknown; customFields?: unknown };
    const totp = typeof e.totp === "string" ? e.totp : (e.totp as { code?: string } | null)?.code ?? "";
    return {
      username: typeof e.username === "string" ? e.username : "",
      password: typeof e.password === "string" ? e.password : "",
      totp,
      customFields: Array.isArray(e.customFields)
        ? (e.customFields as Array<{ name: string; value: string }>)
        : [],
    };
  }

  async function fillEntryHere(uuid: string, form: DetectedForm, target?: HTMLInputElement): Promise<void> {
    const res = await sendBackgroundMessage<{ entry?: EntryDetail }>({
      type: "get-entry",
      uuid,
      includeSecret: true,
      matchUrl: frameUrl(),
    });
    const entry = res.entry;
    if (!entry) return;
    const filled = whileSuppressingFocus(() =>
      fillFormCredentials(form, credentialsOf(entry), { targetInput: target }),
    );
    void sendBackgroundMessage({
      type: "record-multistep",
      entryUuid: entry.uuid,
      username: entry.username,
      url: frameUrl(),
    }).catch(() => {});
    if (filled && entry.matchesUrl === false && entry.category !== "credit_card") {
      void sendBackgroundMessage({ type: "offer-add-url", uuid: entry.uuid, title: entry.title, url: frameUrl() }).catch(() => {});
    }
  }

  function loginFormForFill(): DetectedForm | undefined {
    const isLogin = (f: DetectedForm) => f.intent !== "credit-card";
    if (activeForm && isLogin(activeForm) && activeForm.container.isConnected) return activeForm;
    const focused = deepActiveElement();
    if (focused instanceof HTMLInputElement) {
      const hit = findFormForInput(forms, focused);
      if (hit && isLogin(hit.form)) return hit.form;
    }
    return (
      forms.find((f) => isLogin(f) && f.passwordField) ??
      forms.find((f) => isLogin(f) && (f.usernameField || f.totpField || f.totpSplitFields)) ??
      forms.find(isLogin)
    );
  }

  function fillCardHere(card: CardData): boolean {
    let filled = false;
    for (const form of forms) {
      if (form.cardFields) filled = whileSuppressingFocus(() => fillCard(form.cardFields!, card)) || filled;
    }
    return filled;
  }

  async function handleMenuAction(data: Record<string, unknown>): Promise<void> {
    const action = String(data.action ?? "");
    if (action === "close") {
      hideMenu();
      return;
    }
    if (action === "fill-entry" && typeof data.uuid === "string") {
      const form = activeForm;
      const target = activeInput ?? undefined;
      hideMenu();
      if (form) await fillEntryHere(data.uuid, form, target);
      return;
    }
    if (action === "fill-card" && typeof data.uuid === "string") {
      hideMenu();
      // Route through background so split payment iframes can all receive the card fill.
      await sendBackgroundMessage({ type: "fill-card", uuid: data.uuid, url: frameUrl() }).catch(() => {});
      return;
    }
    if (action === "fill-identity" && typeof data.value === "string") {
      const input = activeInput;
      if (input) whileSuppressingFocus(() => setInputValueSafely(input, data.value as string));
      hideMenu();
      return;
    }
    if (action === "use-passkey" && typeof data.uuid === "string") {
      hideMenu();
      await usePasskey(data.uuid);
      return;
    }
    if (action === "fill-generated" && typeof data.password === "string") {
      if (activeInput) fillGenerated({ form: activeForm, input: activeInput }, data.password);
      hideMenu();
      return;
    }
    if (action === "fill-totp" && typeof data.code === "string") {
      const form = activeForm;
      if (form) whileSuppressingFocus(() => fillFormCredentials(form, { totp: data.code as string }));
      hideMenu();
      return;
    }
    if (action === "search-vault" && typeof data.query === "string") {
      const res = await sendBackgroundMessage<{ entries: EntrySummary[]; icons: IconBundle }>({
        type: "search-entries",
        query: data.query,
        filter: menuMode === "card" ? "cards" : "all",
        url: frameUrl(),
        limit: MAX_SEARCH_RESULTS,
      });
      menuOverlay?.post({
        type: "kpz-search-results",
        entries: res.entries,
        icons: res.icons,
      });
      return;
    }
    if (action === "request-unlock") {
      const res = await sendBackgroundMessage<{ unlocked: boolean }>({ type: "request-unlock" });
      if (res.unlocked) refreshOpenMenu();
      return;
    }
    if (action === "launch-app") {
      const res = await sendBackgroundMessage<{ ok?: boolean; error?: string }>({ type: "launch-and-connect" }).catch(
        (err) => ({ ok: false, error: err instanceof Error ? err.message : String(err) }),
      );
      if (res.ok) {
        refreshOpenMenu();
      } else {
        menuOverlay?.post({ type: "kpz-launch-failed", error: res.error ?? "Failed to launch KeePassZ" });
      }
      return;
    }
    if (action === "disable-site") {
      const res = await sendBackgroundMessage<{ host: string; settings: ExtensionSettings }>({
        type: "disable-site",
        url: frameUrl(),
      });
      if (res.settings) settings = res.settings;
      hideInlineUi();
      showSiteDisabledToast(res.host || frameHost());
    }
  }

  function showSiteDisabledToast(host: string): void {
    const t = ensureToastOverlay();
    t.showTopRight(TOAST_SITE_DISABLED_SIZE.width, TOAST_SITE_DISABLED_SIZE.height);
    t.post({
      type: "kpz-toast-show",
      kind: "site-disabled",
      host,
      theme: overlayTheme(t),
      language: settings.language,
    });
  }

  function showSaveToast(pending: PendingCredentialSave): void {
    hideInlineUi();
    const t = ensureToastOverlay();
    t.showTopRight(TOAST_SAVE_CREDENTIAL_SIZE.width, TOAST_SAVE_CREDENTIAL_SIZE.height);
    t.post({
      type: "kpz-toast-show",
      kind: "save-credential",
      pending,
      theme: overlayTheme(t),
      language: settings.language,
    });
  }

  function showAddUrlToast(offer: { uuid: string; title: string; host: string; url: string }): void {
    const t = ensureToastOverlay();
    t.showTopRight(TOAST_ADD_URL_SIZE.width, TOAST_ADD_URL_SIZE.height);
    t.post({
      type: "kpz-toast-show",
      kind: "add-url",
      ...offer,
      theme: overlayTheme(t),
      language: settings.language,
    });
  }

  function resolvePasskeyToast(choice: PasskeyToastChoice): void {
    const resolver = passkeyToastResolver;
    if (!resolver) return;
    passkeyToastResolver = null;
    toastOverlay?.hide();
    resolver(choice);
  }

  async function handleToastAction(data: Record<string, unknown>): Promise<void> {
    const action = String(data.action ?? "");
    if (action === "close") {
      toastOverlay?.hide();
      resolvePasskeyToast({ action: "cancel" });
      return;
    }
    if (action === "undo-disable-site") {
      const res = await sendBackgroundMessage<{ settings: ExtensionSettings }>({
        type: "enable-site",
        host: data.host,
        url: frameUrl(),
      });
      if (res.settings) settings = res.settings;
      toastOverlay?.hide();
      rescan();
      return;
    }
    if (action === "add-url" && typeof data.uuid === "string" && typeof data.url === "string") {
      const res = await sendBackgroundMessage<{ added?: boolean; error?: string }>({
        type: "add-entry-url",
        uuid: data.uuid,
        url: data.url,
      }).catch(() => ({ added: false }));
      toastOverlay?.post({ type: "kpz-add-url-result", added: Boolean(res.added) });
      return;
    }
    if (action === "save-entry") {
      const result = await sendBackgroundMessage<{ saved: boolean }>({
        type: "save-entry",
        uuid: data.uuid,
        title: data.title,
        username: data.username,
        password: data.password,
        url: data.url,
        groupUuid: data.groupUuid,
      }).catch(() => null);
      if (result?.saved) toastOverlay?.hide();
      else toastOverlay?.post({ type: "kpz-save-failed" });
      return;
    }
    if (action === "dismiss-save") {
      await sendBackgroundMessage({ type: "dismiss-pending-save" });
      toastOverlay?.hide();
      return;
    }
    if (action === "passkey-confirm") {
      resolvePasskeyToast({
        action: "save",
        targetEntryUuid:
          typeof data.targetEntryUuid === "string" && data.targetEntryUuid
            ? data.targetEntryUuid
            : undefined,
      });
      return;
    }
    if (action === "passkey-cancel") {
      resolvePasskeyToast({ action: "cancel" });
      return;
    }
    if (action === "passkey-fallback") {
      resolvePasskeyToast({ action: "fallback" });
    }
  }

  function startCustomPicker(): void {
    hideInlineUi();
    customPicker?.stop();
    customPicker = new CustomFieldPicker(async (mapping) => {
      customPicker = null;
      if (mapping) {
        const res = await sendBackgroundMessage<{ settings: ExtensionSettings }>({
          type: "save-custom-fields",
          mapping,
        });
        if (res.settings) settings = res.settings;
        rescan();
      }
    }, frameHost());
    customPicker.start(settings.language);
  }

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
    if (suppressFocusDuringFill || customPicker || isInlineDisabledHere()) return;

    rescan();
    let hit = findFormForInput(forms, target);
    if (!hit && pendingConditionalPasskey && autocompleteTokens(target).includes("webauthn")) {
      hit = buildFallbackFormForInput(target);
    }
    if (!hit) {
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

  document.addEventListener(
    "keydown",
    (ev) => {
      if (ev.isComposing || ev.altKey || ev.ctrlKey || ev.metaKey) return;
      const target = ev.composedPath?.()[0] ?? ev.target;
      if (ev.key === "Escape" && menuOpen) {
        hideMenu();
        return;
      }
      if (!activeInput || target !== activeInput) return;
      if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
        if (!menuOpen) {
          if (ev.key !== "ArrowDown" || !activeForm || !activeField || isInlineDisabledHere()) return;
          void openInlineMenu(activeInput, activeForm, activeField);
        } else {
          menuOverlay?.post({ type: "kpz-menu-key", key: ev.key });
        }
        ev.preventDefault();
        ev.stopPropagation();
      } else if (ev.key === "Enter" && menuOpen && keyboardMenuRowHighlighted) {
        menuOverlay?.post({ type: "kpz-menu-key", key: "Enter" });
        ev.preventDefault();
        ev.stopImmediatePropagation();
      } else if (ev.key === "Tab" && menuOpen) {
        hideMenu();
      }
    },
    true,
  );

  window.addEventListener("scroll", () => repositionOverlays(), true);
  window.addEventListener("resize", () => repositionOverlays());

  document.addEventListener("kpz:top-layer-changed", () => {
    buttonOverlay?.promote();
    menuOverlay?.promote();
    toastOverlay?.promote();
  });

  function replyPasskey(reqId: string, payload: Record<string, unknown>): void {
    // Serialize as JSON string so Firefox Xray wrappers do not hide detail properties from MAIN world.
    document.dispatchEvent(
      new CustomEvent("kpz:passkey-response", {
        detail: JSON.stringify({ reqId, ...payload }),
      }),
    );
  }

  async function usePasskey(uuid: string): Promise<void> {
    const pending = pendingConditionalPasskey;
    if (!pending) return;
    pendingConditionalPasskey = null;
    const res = await sendBackgroundMessage<{ fallback?: boolean; response?: Record<string, unknown>; error?: string }>({
      type: "passkey-get",
      publicKey: pending.publicKey,
      origin: pending.origin,
      entryUuid: uuid,
    }).catch(() => ({ fallback: true }) as { fallback?: boolean; response?: Record<string, unknown> });
    const ok = res.response && res.response.errorCode === undefined;
    replyPasskey(pending.reqId, ok ? { response: res.response } : { fallback: true });
  }

  async function handleConditionalPasskeyGet(
    reqId: string,
    publicKey: Record<string, unknown>,
    origin: string,
  ): Promise<void> {
    const res = await sendBackgroundMessage<{
      rpId?: string;
      accounts?: Array<{ uuid: string; title: string; username: string }>;
    }>({
      type: "passkey-conditional",
      publicKey,
      origin,
    });
    const accounts = res.accounts ?? [];
    if (!accounts.length) {
      replyPasskey(reqId, { fallback: true });
      return;
    }
    pendingConditionalPasskey = {
      reqId,
      publicKey,
      origin,
      offers: accounts.map((a) => ({ ...a, rpId: res.rpId ?? "" })),
    };
    if (menuMode === "login") refreshOpenMenu();
  }

  async function handlePasskeyCreate(
    reqId: string,
    publicKey: Record<string, unknown>,
    origin: string,
  ): Promise<void> {
    const cand = await sendBackgroundMessage<{ capabilities?: Capabilities; entries: EntrySummary[] }>({
      type: "passkey-candidates",
      origin,
    });
    if (!cand.capabilities?.connected || !cand.capabilities?.associated) {
      replyPasskey(reqId, { fallback: true });
      return;
    }
    const rp = (publicKey.rp as { id?: string; name?: string } | undefined) ?? {};
    const user = (publicKey.user as { name?: string; displayName?: string } | undefined) ?? {};
    const choice = await new Promise<PasskeyToastChoice>((resolve) => {
      passkeyToastResolver = resolve;
      hideInlineUi();
      const t = ensureToastOverlay();
      t.showTopRight(TOAST_PASSKEY_REGISTER_SIZE.width, TOAST_PASSKEY_REGISTER_SIZE.height);
      t.post({
        type: "kpz-toast-show",
        kind: "passkey-register",
        rpId: rp.id || window.location.hostname,
        rpName: rp.name || window.location.hostname,
        username: user.name || user.displayName || "",
        existingEntries: cand.entries,
        theme: overlayTheme(t),
        language: settings.language,
      });
    });
    if (choice.action === "cancel") {
      replyPasskey(reqId, { cancel: true });
      return;
    }
    if (choice.action === "fallback") {
      replyPasskey(reqId, { fallback: true });
      return;
    }
    const res = await sendBackgroundMessage<{ fallback?: boolean; response?: Record<string, unknown> }>({
      type: "passkey-register",
      publicKey,
      origin,
      targetEntryUuid: choice.targetEntryUuid,
    });
    replyPasskey(reqId, res.fallback ? { fallback: true } : { response: res.response });
  }

  async function handlePasskeyGet(
    reqId: string,
    publicKey: Record<string, unknown>,
    origin: string,
  ): Promise<void> {
    const res = await sendBackgroundMessage<{ fallback?: boolean; response?: Record<string, unknown> }>({
      type: "passkey-get",
      publicKey,
      origin,
    });
    replyPasskey(reqId, res.fallback ? { fallback: true } : { response: res.response });
  }

  document.addEventListener("kpz:passkey-abort", (ev) => {
    let reqId = "";
    try {
      reqId = String(JSON.parse(String((ev as CustomEvent).detail)).reqId ?? "");
    } catch {
      return;
    }
    if (pendingConditionalPasskey?.reqId !== reqId) return;
    pendingConditionalPasskey = null;
    if (menuMode === "login") refreshOpenMenu();
  });

  document.addEventListener("kpz:passkey-request", (ev) => {
    const detail = (ev as CustomEvent).detail as {
      reqId: string;
      kind: "create" | "get";
      conditional?: boolean;
      publicKey: Record<string, unknown>;
    };
    if (!detail?.reqId) return;
    const reqId = String(detail.reqId);
    // Always use this frame's own origin, never one claimed by the page.
    const origin = window.location.origin;

    void (async () => {
      if (!settings.enablePasskeys || !/^https?:/.test(origin)) {
        replyPasskey(reqId, { fallback: true });
        return;
      }
      try {
        if (detail.kind === "get" && detail.conditional) {
          await handleConditionalPasskeyGet(reqId, detail.publicKey, origin);
        } else if (detail.kind === "create") {
          await handlePasskeyCreate(reqId, detail.publicKey, origin);
        } else {
          await handlePasskeyGet(reqId, detail.publicKey, origin);
        }
      } catch {
        replyPasskey(reqId, { fallback: true });
      }
    })();
  });

  document.addEventListener("kpz:content-ping", () => {
    document.dispatchEvent(new CustomEvent("kpz:content-ready"));
  });
  document.dispatchEvent(new CustomEvent("kpz:content-ready"));

  function handleFillRequestMessage(m: Record<string, unknown>): void {
    rescan();
    const wanted =
      m.kind === "card"
        ? forms.some((f) => f.cardFields)
        : m.kind === "login"
          ? forms.some((f) => f.intent !== "credit-card") || deepActiveElement() instanceof HTMLInputElement
          : forms.length > 0 || Boolean(lastContextInput?.isConnected && frameHasFocus());
    if (wanted) {
      void sendBackgroundMessage({
        type: "kpz-claim-fill",
        fillId: m.fillId,
        url: frameUrl(),
        focused: frameHasFocus(),
      }).catch(() => {});
    }
  }

  function handlePerformFillMessage(entry: Record<string, unknown>): boolean {
    rescan();
    const creds = credentialsOf(entry);
    const targetForm = loginFormForFill();
    const focused = deepActiveElement();
    if (targetForm) {
      const targetInput = activeInput ?? (focused instanceof HTMLInputElement ? focused : undefined);
      return whileSuppressingFocus(() => fillFormCredentials(targetForm, creds, { targetInput }));
    }
    if (focused instanceof HTMLInputElement) {
      const isPw = focused.type.toLowerCase() === "password";
      const val = isPw ? creds.password : creds.username || creds.password;
      if (val) whileSuppressingFocus(() => setInputValueSafely(focused, val));
      return Boolean(val);
    }
    return false;
  }

  function resolveGeneratedTargetForMessage(fromContext: boolean): GeneratedTarget | null {
    if (!fromContext) return generatedTarget();
    const input = lastContextInput?.isConnected ? lastContextInput : null;
    if (!input) return null;
    const hit = findFormForInput(forms, input);
    const isNew = hit && (hit.field.kind === "new-password" || hit.field.kind === "confirm-password");
    return { form: isNew ? hit.form : null, input };
  }

  function handleCommandAutofill(fromContext: boolean): void {
    rescan();
    const ctxInput =
      fromContext && lastContextInput && lastContextInput.isConnected ? lastContextInput : null;
    const focused = deepActiveElement();
    const focusedHit = !ctxInput && focused instanceof HTMLInputElement ? findFormForInput(forms, focused) : null;
    const ctxHit = ctxInput ? findFormForInput(forms, ctxInput) : focusedHit;
    const fallback = !ctxHit && ctxInput ? buildFallbackFormForInput(ctxInput) : null;
    const targetForm = ctxHit?.form ?? fallback?.form ?? activeForm ?? forms[0];
    if (!targetForm) return;

    const preferredField = ctxHit?.field ?? fallback?.field;
    const preferredAnchor = preferredField?.element;
    const anchor =
      preferredAnchor ?? targetForm.usernameField ?? targetForm.passwordField ?? targetForm.fields[0]?.element;
    const anchorField =
      anchor &&
      (preferredField ??
        targetForm.fields.find((f) => f.element === anchor) ?? {
          element: anchor,
          kind: "username" as const,
          confidence: 1,
          selector: computeFieldSelector(anchor),
        });

    void (async () => {
      if (targetForm.intent === "credit-card" || (anchorField && modeFor(anchorField) === "card")) {
        if (anchor && anchorField) await openInlineMenu(anchor, targetForm, anchorField, { force: true });
        return;
      }
      const cand = await sendBackgroundMessage<{ entries: EntrySummary[] }>({
        type: "get-inline-candidates",
        url: frameUrl(),
        force: true,
      });
      if (cand.entries.length === 1) {
        await fillEntryHere(cand.entries[0].uuid, targetForm, preferredAnchor ?? activeInput ?? undefined);
      } else if (anchor && anchorField) {
        await openInlineMenu(anchor, targetForm, anchorField, { force: true });
      }
    })();
  }

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (!msg || typeof msg !== "object") return false;
    const m = msg as Record<string, unknown>;

    if (m.type === "kpz-fill-request" && typeof m.fillId === "string") {
      handleFillRequestMessage(m);
      return false;
    }

    if (m.type === "kpz-perform-fill" && m.entry && typeof m.entry === "object") {
      sendResponse({ ok: handlePerformFillMessage(m.entry as Record<string, unknown>) });
      return false;
    }

    if (m.type === "kpz-perform-card-fill" && m.card && typeof m.card === "object") {
      rescan();
      sendResponse({ ok: fillCardHere(m.card as CardData) });
      return false;
    }

    if (m.type === "kpz-offer-add-url" && isTopFrame && typeof m.uuid === "string") {
      showAddUrlToast({
        uuid: m.uuid,
        title: String(m.title ?? ""),
        host: String(m.host ?? ""),
        url: String(m.url ?? ""),
      });
      return false;
    }

    if (m.type === "kpz-fill-generated") {
      rescan();
      const target = resolveGeneratedTargetForMessage(Boolean(m.fromContext));
      // Return false silently in non-matching frames so only the filling frame replies to the popup.
      if (!target) return false;
      void (async () => {
        const fromPopup = typeof m.password === "string";
        const password = fromPopup ? (m.password as string) : await generateFor(target);
        fillGenerated(target, password, !fromPopup);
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
      handleCommandAutofill(Boolean(m.fromContext));
      return false;
    }

    if (m.type === "kpz-settings-updated" && m.settings) {
      settings = m.settings as ExtensionSettings;
      customPicker?.setLanguage(settings.language);
      for (const overlay of [buttonOverlay, menuOverlay, toastOverlay]) {
        overlay?.post({ type: "kpz-locale-update", language: settings.language });
      }
      if (isInlineDisabledHere()) hideInlineUi();
      rescan();
      return false;
    }

    if (m.type === "kpz-vault-event") {
      if (m.event === "locked") hideMenu();
      else if (m.event === "status") refreshOpenMenu();
      return false;
    }

    if (m.type === "kpz-show-save-toast" && m.pending) {
      if (!isTopFrame) return false;
      showSaveToast(m.pending as PendingCredentialSave);
      return false;
    }

    if (m.type === "kpz-start-custom-picker") {
      startCustomPicker();
      return false;
    }

    if (m.type === "kpz-page-form-info") {
      rescan();
      // Return false silently in frames without forms so only matching frames respond.
      if (!forms.length) return false;
      sendResponse({
        hasForm: true,
        host: normalizeHost(frameUrl()),
        intent: forms[0]?.intent ?? null,
      });
      return false;
    }

    return false;
  });

  const submitWatcher = new SubmitWatcher(
    () => forms,
    async (creds) => {
      if (isInlineDisabledHere()) return;
      try {
        const res = await sendBackgroundMessage<{ show: boolean; pending?: PendingCredentialSave }>({
          type: "queue-credential-save",
          ...creds,
        });
        if (res.show && res.pending) showSaveToast(res.pending);
      } catch {}
    },
    (creds) => {
      if (isInlineDisabledHere()) return;
      void sendBackgroundMessage({ type: "arm-credential-save", ...creds }).catch(() => {});
    },
    (username) => {
      if (isInlineDisabledHere()) return;
      void sendBackgroundMessage({
        type: "record-multistep-username",
        username,
        url: frameUrl(),
      }).catch(() => {});
    },
    frameUrl,
  );
  submitWatcher.start();

  const domObserver = new MutationObserver((records) => {
    if (records.some((r) => [...r.addedNodes, ...r.removedNodes].some((n) => !isCanvasColorProbe(n)))) {
      scheduleRescan();
    }
  });
  domObserver.observe(document.documentElement, { childList: true, subtree: true });

  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", scheduleRetheme);
  const themeAttrObserver = new MutationObserver(scheduleRetheme);
  for (const el of [document.documentElement, document.body]) {
    if (el) themeAttrObserver.observe(el, { attributes: true });
  }

  void (async () => {
    try {
      const res = await sendBackgroundMessage<{ settings: ExtensionSettings }>({
        type: "get-status",
        url: frameUrl(),
        ...(isTopFrame ? { colorScheme: browserColorScheme() } : {}),
      });
      if (res.settings) settings = res.settings;
    } catch {}
    if (isTopFrame) watchBrowserColorScheme(false);
    rescan();
    // Autofocused inputs fire focusin before injection; trigger manually when the document has focus.
    const focused = deepActiveElement();
    if (focused instanceof HTMLInputElement && document.hasFocus()) onFieldFocus(focused);
  })();
})();
