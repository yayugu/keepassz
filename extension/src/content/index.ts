import { browserColorScheme, sendBg, watchBrowserColorScheme } from "../shared/browser-api";
import { isSiteDisabled, normalizeHost } from "../shared/storage";
import { fieldRulesFor, generatePassword, loadGeneratorOptions } from "../shared/generator";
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
import { PAGE_COLORS } from "../shared/palette";
import { iconSurface, isProbe, schemeAt } from "./surface";
import { fillCard, fillFormCredentials, fillNewPassword, setInputValueSafely } from "./filler";
import { deepActiveElement, frameHasFocus, frameHost, frameUrl, isTopFrame } from "./frames";
import { IframeOverlay } from "./overlay-host";
import { SubmitWatcher } from "./submit-watcher";

type MenuMode = "login" | "generate" | "totp" | "card";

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
  /** A menu row is highlighted from the keyboard (Enter picks it instead of submitting). */
  let menuRowActive = false;
  let rescanTimer: ReturnType<typeof setTimeout> | null = null;
  /** Filling moves focus through the fields; that must not open the menu on each of them. */
  let filling = false;
  function quietly<T>(fill: () => T): T {
    filling = true;
    try {
      return fill();
    } finally {
      filling = false;
    }
  }
  /** A page's `navigator.credentials.get({ mediation: "conditional" })` waiting for a pick. */
  let conditional: {
    reqId: string;
    publicKey: Record<string, unknown>;
    origin: string;
    offers: PasskeyOffer[];
  } | null = null;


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
    rescanTimer = setTimeout(rescan, 80);
  }

  function hideMenu(): void {
    menuOpen = false;
    menuRowActive = false;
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
    quietly(() => {
      if (target.form && (target.form.newPasswordField || target.form.confirmPasswordField)) {
        fillNewPassword(target.form, password);
      } else {
        setInputValueSafely(target.input, password);
      }
    });
    // Kept until it is saved, in case the site's submit is never detected.
    if (record) {
      void sendBg({ type: "record-generated", password, url: frameUrl(), action: "filled" }).catch(() => {});
    }
  }

  /** In-page UI suits what it covers; the theme setting is for KeePassZ's own pages. */
  function overlayTheme(overlay: IframeOverlay, anchor?: Element | null): "light" | "dark" {
    const theme = schemeAt(overlay.bounds(), anchor);
    overlay.setScheme(theme);
    return theme;
  }

  /** Reads the page again for whatever is open. */
  function retheme(): void {
    if (activeInput && activeField && buttonOverlay?.isVisible()) paintButton(buttonOverlay, activeInput, activeField);
    for (const overlay of [menuOverlay, toastOverlay]) {
      if (!overlay?.isVisible()) continue;
      const anchor = overlay === menuOverlay ? activeInput : null;
      overlay.post({ type: "kpz-theme-update", theme: overlayTheme(overlay, anchor) });
    }
    customPicker?.applyTheme();
  }

  let rethemeTimer: ReturnType<typeof setTimeout> | undefined;

  /** After the page's own colour transitions. */
  function scheduleRetheme(): void {
    clearTimeout(rethemeTimer);
    rethemeTimer = setTimeout(retheme, 400);
  }

  // ---- Overlays ------------------------------------------------------------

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
        menuRowActive = Boolean(data.active);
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

  /** The icon sits on the field's own colour. */
  function paintButton(btn: IframeOverlay, input: HTMLInputElement, field: ClassifiedField): void {
    // Painting the host (page pixels) and the frame both avoids edge gaps at fractional zoom;
    // matching color-schemes keeps Chrome from backing the frame with an opaque canvas.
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

  /** Sign-up forms suggest the usernames and emails already in the vault. */
  function wantsIdentities(form: DetectedForm, field: ClassifiedField): boolean {
    return form.intent === "signup" && (field.kind === "username" || field.kind === "email");
  }

  function isEmailField(field: ClassifiedField): boolean {
    const el = field.element;
    return field.kind === "email" || el.type.toLowerCase() === "email" || autocompleteTokens(el).includes("email");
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
    menuRowActive = false;

    const menu = ensureMenuOverlay();
    repositionOverlays();

    const mode = modeFor(field);
    menuMode = mode;
    const signup = mode === "login" && wantsIdentities(form, field);

    // Fetch live candidates; the suggestion card generates passwords itself.
    const candRes = await sendBg<{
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
    // The user moved on while KeePassZ answered.
    if (!menuOpen || activeInput !== input) return;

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
          const detailRes = await sendBg<{ entry: EntryDetail }>({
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

    const emailOnly = isEmailField(field);
    const identities = (candRes.identities ?? [])
      .filter((id) => !emailOnly || id.isEmail)
      .slice(0, 4);

    // On a single-password signup or combined login/signup form, still pass matching saved logins
    // alongside the password generator so users who want to sign in are never trapped by the
    // generator. Never offer existing logins on change-password or confirm-password forms.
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
      passkeys: mode === "login" ? conditional?.offers ?? [] : [],
      identities: signup ? identities : [],
    });
  }

  function refreshOpenMenu(): void {
    if (menuOpen && activeInput && activeForm && activeField) {
      void openInlineMenu(activeInput, activeForm, activeField);
    }
  }

  // ---- Filling -------------------------------------------------------------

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

  /** A login picked in this frame's menu. */
  async function fillEntryHere(uuid: string, form: DetectedForm, target?: HTMLInputElement): Promise<void> {
    const res = await sendBg<{ entry?: EntryDetail }>({
      type: "get-entry",
      uuid,
      includeSecret: true,
      matchUrl: frameUrl(),
    });
    const entry = res.entry;
    if (!entry) return;
    const filled = quietly(() => fillFormCredentials(form, credentialsOf(entry), { targetInput: target }));
    void sendBg({
      type: "record-multistep",
      entryUuid: entry.uuid,
      username: entry.username,
      url: frameUrl(),
    }).catch(() => {});
    // Found by search for a site it is not saved for: offer to remember this one.
    if (filled && entry.matchesUrl === false && entry.category !== "credit_card") {
      void sendBg({ type: "offer-add-url", uuid: entry.uuid, title: entry.title, url: frameUrl() }).catch(() => {});
    }
  }

  /** The form a fill from outside the page goes to. */
  function loginFormForFill(): DetectedForm | undefined {
    const isLogin = (f: DetectedForm) => f.intent !== "credit-card";
    if (activeForm && isLogin(activeForm) && activeForm.container.isConnected) return activeForm;
    const focused = deepActiveElement();
    if (focused instanceof HTMLInputElement) {
      const hit = findFormForInput(forms, focused);
      if (hit && isLogin(hit.form)) return hit.form;
    }
    return forms.find((f) => isLogin(f) && f.passwordField)
      ?? forms.find((f) => isLogin(f) && (f.usernameField || f.totpField || f.totpSplitFields))
      ?? forms.find(isLogin);
  }

  function fillCardHere(card: CardData): boolean {
    let filled = false;
    for (const form of forms) {
      if (form.cardFields) filled = quietly(() => fillCard(form.cardFields!, card)) || filled;
    }
    return filled;
  }

  // ---- Inline menu actions -------------------------------------------------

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
      // Card fields are often split over the page and its payment provider's frames.
      await sendBg({ type: "fill-card", uuid: data.uuid, url: frameUrl() }).catch(() => {});
      return;
    }
    if (action === "fill-identity" && typeof data.value === "string") {
      const input = activeInput;
      if (input) quietly(() => setInputValueSafely(input, data.value as string));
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
      if (form) quietly(() => fillFormCredentials(form, { totp: data.code as string }));
      hideMenu();
      return;
    }
    if (action === "search-vault" && typeof data.query === "string") {
      const res = await sendBg<{ entries: EntrySummary[]; icons: IconBundle }>({
        type: "search-entries",
        query: data.query,
        filter: menuMode === "card" ? "cards" : "all",
        url: frameUrl(),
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
      if (res.unlocked) refreshOpenMenu();
      return;
    }
    if (action === "launch-app") {
      const res = await sendBg<{ ok?: boolean; error?: string }>({ type: "launch-and-connect" }).catch(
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
      const res = await sendBg<{ host: string; settings: ExtensionSettings }>({
        type: "disable-site",
        url: frameUrl(),
      });
      if (res.settings) settings = res.settings;
      hideInlineUi();
      showSiteDisabledToast(res.host || frameHost());
      return;
    }
  }

  // ---- Toasts --------------------------------------------------------------

  function showSiteDisabledToast(host: string): void {
    const t = ensureToastOverlay();
    t.showTopRight(340, 88);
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
    t.showTopRight(364, 300);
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
    t.showTopRight(360, 88);
    t.post({
      type: "kpz-toast-show",
      kind: "add-url",
      ...offer,
      theme: overlayTheme(t),
      language: settings.language,
    });
  }

  // Active passkey registration resolver when waiting for user confirmation in toast
  let passkeyToastResolver:
    | ((choice: { action: "save" | "fallback" | "cancel"; targetEntryUuid?: string }) => void)
    | null = null;

  async function handleToastAction(data: Record<string, unknown>): Promise<void> {
    const action = String(data.action ?? "");
    if (action === "close") {
      toastOverlay?.hide();
      if (passkeyToastResolver) {
        const r = passkeyToastResolver;
        passkeyToastResolver = null;
        r({ action: "cancel" });
      }
      return;
    }
    if (action === "undo-disable-site") {
      const res = await sendBg<{ settings: ExtensionSettings }>({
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
      const res = await sendBg<{ added?: boolean; error?: string }>({
        type: "add-entry-url",
        uuid: data.uuid,
        url: data.url,
      }).catch(() => ({ added: false }));
      toastOverlay?.post({ type: "kpz-add-url-result", added: Boolean(res.added) });
      return;
    }
    if (action === "save-entry") {
      const result = await sendBg<{ saved: boolean }>({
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
    if (action === "passkey-cancel" && passkeyToastResolver) {
      const r = passkeyToastResolver;
      passkeyToastResolver = null;
      toastOverlay?.hide();
      r({ action: "cancel" });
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
    }, frameHost());
    customPicker.start(settings.language);
  }

  // ---- Page events ---------------------------------------------------------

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
    if (filling || customPicker || isInlineDisabledHere()) return;

    rescan();
    let hit = findFormForInput(forms, target);
    // A lone `autocomplete="username webauthn"` box while the page waits for a passkey.
    if (!hit && conditional && autocompleteTokens(target).includes("webauthn")) {
      hit = buildFallbackFormForInput(target);
    }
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

  // Keyboard: ↓/↑ move through the menu while typing in the field, Enter picks, Esc closes.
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
      } else if (ev.key === "Enter" && menuOpen && menuRowActive) {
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

  // Re-promote overlays whenever host page opens a <dialog>.showModal()
  document.addEventListener("kpz:top-layer-changed", () => {
    buttonOverlay?.promote();
    menuOverlay?.promote();
    toastOverlay?.promote();
  });

  // ---- Passkeys (bridge to the MAIN-world WebAuthn hooks) ------------------

  function replyPasskey(reqId: string, payload: Record<string, unknown>): void {
    // Serialize as JSON string so Firefox Xray wrappers do not hide detail properties from MAIN world.
    document.dispatchEvent(
      new CustomEvent("kpz:passkey-response", {
        detail: JSON.stringify({ reqId, ...payload }),
      }),
    );
  }

  async function usePasskey(uuid: string): Promise<void> {
    const c = conditional;
    if (!c) return;
    conditional = null;
    const res = await sendBg<{ fallback?: boolean; response?: Record<string, unknown>; error?: string }>({
      type: "passkey-get",
      publicKey: c.publicKey,
      origin: c.origin,
      entryUuid: uuid,
    }).catch(() => ({ fallback: true }) as { fallback?: boolean; response?: Record<string, unknown> });
    const ok = res.response && res.response.errorCode === undefined;
    replyPasskey(c.reqId, ok ? { response: res.response } : { fallback: true });
  }

  document.addEventListener("kpz:passkey-abort", (ev) => {
    let reqId = "";
    try {
      reqId = String(JSON.parse(String((ev as CustomEvent).detail)).reqId ?? "");
    } catch {
      return;
    }
    if (conditional?.reqId !== reqId) return;
    conditional = null;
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
    // This frame's origin, never one the page claims: the vault signs for it.
    const origin = window.location.origin;
    const publicKey = detail.publicKey;
    const reply = (payload: Record<string, unknown>) => replyPasskey(reqId, payload);

    void (async () => {
      if (!settings.enablePasskeys || !/^https?:/.test(origin)) {
        reply({ fallback: true });
        return;
      }
      try {
        if (detail.kind === "get" && detail.conditional) {
          const res = await sendBg<{ rpId?: string; accounts?: Array<{ uuid: string; title: string; username: string }> }>({
            type: "passkey-conditional",
            publicKey,
            origin,
          });
          const accounts = res.accounts ?? [];
          if (!accounts.length) {
            // Nothing to offer: the browser's own passkey autofill takes over.
            reply({ fallback: true });
            return;
          }
          conditional = {
            reqId,
            publicKey,
            origin,
            offers: accounts.map((a) => ({ ...a, rpId: res.rpId ?? "" })),
          };
          if (menuMode === "login") refreshOpenMenu();
          return;
        }
        if (detail.kind === "create") {
          const cand = await sendBg<{
            capabilities?: Capabilities;
            entries: EntrySummary[];
          }>({
            type: "passkey-candidates",
            origin,
          });
          if (!cand.capabilities?.connected || !cand.capabilities?.associated) {
            reply({ fallback: true });
            return;
          }
          // Show sleek right-top card allowing attach-to-existing or save-as-new (Bitwarden-style!)
          const rp = (publicKey.rp as { id?: string; name?: string } | undefined) ?? {};
          const user = (publicKey.user as { name?: string; displayName?: string } | undefined) ?? {};
          const choice = await new Promise<{ action: "save" | "fallback" | "cancel"; targetEntryUuid?: string }>(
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
                theme: overlayTheme(t),
                language: settings.language,
              });
            },
          );
          if (choice.action === "cancel") {
            reply({ cancel: true });
            return;
          }
          if (choice.action === "fallback") {
            reply({ fallback: true });
            return;
          }
          const res = await sendBg<{ fallback?: boolean; response?: Record<string, unknown> }>({
            type: "passkey-register",
            publicKey,
            origin,
            targetEntryUuid: choice.targetEntryUuid,
          });
          reply(res.fallback ? { fallback: true } : { response: res.response });
        } else {
          const res = await sendBg<{ fallback?: boolean; response?: Record<string, unknown> }>({
            type: "passkey-get",
            publicKey,
            origin,
          });
          reply(res.fallback ? { fallback: true } : { response: res.response });
        }
      } catch {
        reply({ fallback: true });
      }
    })();
  });

  // The MAIN-world hooks hold requests made before this script was injected.
  document.addEventListener("kpz:content-ping", () => {
    document.dispatchEvent(new CustomEvent("kpz:content-ready"));
  });
  document.dispatchEvent(new CustomEvent("kpz:content-ready"));

  // ---- Messages from background / popup ------------------------------------

  chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (!msg || typeof msg !== "object") return false;
    const m = msg as Record<string, unknown>;

    // A fill from the popup or shortcut: frames with matching fields claim it, and the
    // background sends secrets only to the frames that may have them.
    if (m.type === "kpz-fill-request" && typeof m.fillId === "string") {
      rescan();
      const wanted = m.kind === "card"
        ? forms.some((f) => f.cardFields)
        : m.kind === "login"
          // An undetected field the user was in still takes the username or password.
          ? forms.some((f) => f.intent !== "credit-card") || deepActiveElement() instanceof HTMLInputElement
          : forms.length > 0 || Boolean(lastContextInput?.isConnected && frameHasFocus());
      if (wanted) {
        void sendBg({ type: "kpz-claim-fill", fillId: m.fillId, url: frameUrl(), focused: frameHasFocus() })
          .catch(() => {});
      }
      return false;
    }

    if (m.type === "kpz-perform-fill" && m.entry && typeof m.entry === "object") {
      rescan();
      const creds = credentialsOf(m.entry as Record<string, unknown>);
      const targetForm = loginFormForFill();
      const focused = deepActiveElement();
      if (targetForm) {
        const targetInput = activeInput ?? (focused instanceof HTMLInputElement ? focused : undefined);
        sendResponse({ ok: quietly(() => fillFormCredentials(targetForm, creds, { targetInput })) });
      } else if (focused instanceof HTMLInputElement) {
        const isPw = focused.type.toLowerCase() === "password";
        const val = isPw ? creds.password : creds.username || creds.password;
        if (val) quietly(() => setInputValueSafely(focused, val));
        sendResponse({ ok: Boolean(val) });
      } else {
        sendResponse({ ok: false });
      }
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

    // The shortcut or the context menu, sent to this frame only.
    if (m.type === "kpz-command-autofill") {
      rescan();
      const ctxInput =
        m.fromContext && lastContextInput && lastContextInput.isConnected
          ? lastContextInput
          : null;
      const focused = deepActiveElement();
      const focusedHit = !ctxInput && focused instanceof HTMLInputElement ? findFormForInput(forms, focused) : null;
      const ctxHit = ctxInput ? findFormForInput(forms, ctxInput) : focusedHit;
      const fallback =
        !ctxHit && ctxInput ? buildFallbackFormForInput(ctxInput) : null;
      const targetForm = ctxHit?.form ?? fallback?.form ?? activeForm ?? forms[0];
      if (!targetForm) return false;
      const preferredField = ctxHit?.field ?? fallback?.field;
      const preferredAnchor = preferredField?.element;
      const anchor = preferredAnchor ?? targetForm.usernameField ?? targetForm.passwordField
        ?? targetForm.fields[0]?.element;
      const anchorField = anchor && (preferredField ??
        targetForm.fields.find((f) => f.element === anchor) ?? {
          element: anchor,
          kind: "username" as const,
          confidence: 1,
          selector: computeFieldSelector(anchor),
        });

      void (async () => {
        // Cards always ask which card.
        if (targetForm.intent === "credit-card" || (anchorField && modeFor(anchorField) === "card")) {
          if (anchor && anchorField) await openInlineMenu(anchor, targetForm, anchorField, { force: true });
          return;
        }
        const cand = await sendBg<{ entries: EntrySummary[] }>({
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
      return false;
    }

    if (m.type === "kpz-settings-updated" && m.settings) {
      settings = m.settings as ExtensionSettings;
      customPicker?.setLanguage(settings.language);
      for (const overlay of [buttonOverlay, menuOverlay, toastOverlay]) {
        overlay?.post({ type: "kpz-locale-update", language: settings.language });
      }
      if (isInlineDisabledHere()) {
        hideInlineUi();
      }
      rescan();
      return false;
    }

    if (m.type === "kpz-vault-event") {
      if (m.event === "locked") {
        hideMenu();
      } else if (m.event === "status") {
        refreshOpenMenu();
      }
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
      // Every frame hears this; only frames with something to fill answer.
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

  // ---- Save prompts & multi-step logins ------------------------------------

  const submitWatcher = new SubmitWatcher(
    () => forms,
    async (creds) => {
      if (isInlineDisabledHere()) return;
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
      if (isInlineDisabledHere()) return;
      void sendBg({ type: "arm-credential-save", ...creds }).catch(() => {});
    },
    // The username typed on the first page of a multi-step login, for the password page.
    (username) => {
      if (isInlineDisabledHere()) return;
      void sendBg({
        type: "record-multistep-username",
        username,
        url: frameUrl(),
      }).catch(() => {});
    },
    frameUrl,
  );
  submitWatcher.start();

  // Observe dynamic SPA DOM updates
  const mo = new MutationObserver((records) => {
    if (records.some((r) => [...r.addedNodes, ...r.removedNodes].some((n) => !isProbe(n)))) scheduleRescan();
  });
  mo.observe(document.documentElement, { childList: true, subtree: true });

  // Sites switch between light and dark with the browser, or by marking <html> or <body>.
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", scheduleRetheme);
  const marks = new MutationObserver(scheduleRetheme);
  for (const el of [document.documentElement, document.body]) if (el) marks.observe(el, { attributes: true });

  // Bootstrap initial settings
  void (async () => {
    try {
      const res = await sendBg<{ settings: ExtensionSettings }>({
        type: "get-status",
        url: frameUrl(),
        ...(isTopFrame ? { colorScheme: browserColorScheme() } : {}),
      });
      if (res.settings) settings = res.settings;
    } catch {
      // ignore on restricted pages
    }
    // The toolbar icon follows the browser's light/dark mode (Chrome; see `browserColorScheme`).
    if (isTopFrame) watchBrowserColorScheme(false);
    rescan();
    // A field focused before this script was injected (`autofocus`) sent its focusin already.
    // Without page focus, the browser sends a fresh one when the tab or window gets it.
    const focused = deepActiveElement();
    if (focused instanceof HTMLInputElement && document.hasFocus()) onFieldFocus(focused);
  })();
})();
