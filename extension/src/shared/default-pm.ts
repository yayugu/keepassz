import { sendBg } from "./browser-api";
import { saveSettings } from "./storage";

export type DefaultPmControlState =
  | "enabled"
  | "disabled"
  | "controlled_by_other"
  | "not_controllable"
  | "unsupported";

export interface DefaultPmStatus {
  state: DefaultPmControlState;
  enabled: boolean;
  canToggle: boolean;
  hasPermission: boolean;
}

interface ChromeSettingLike<T> {
  get: (details: Record<string, unknown>) => Promise<{
    value: T;
    levelOfControl: string;
  }>;
  set: (details: { value: T }) => Promise<void>;
  clear: (details: Record<string, unknown>) => Promise<void>;
  onChange?: {
    addListener: (cb: (details: { value: T; levelOfControl: string }) => void) => void;
    removeListener: (cb: (details: { value: T; levelOfControl: string }) => void) => void;
  };
}

interface PrivacyServicesLike {
  passwordSavingEnabled?: ChromeSettingLike<boolean>;
  autofillEnabled?: ChromeSettingLike<boolean>;
}

const KEY_PENDING_DEFAULT_PM = "kpz_pending_default_pm";

function getPrivacyServices(): PrivacyServicesLike | undefined {
  return (chrome.privacy?.services as unknown as PrivacyServicesLike | undefined) ?? undefined;
}

function getPendingStorage(): chrome.storage.StorageArea | undefined {
  return chrome.storage?.session ?? chrome.storage?.local;
}

export async function getPendingDefaultPm(): Promise<boolean> {
  try {
    const area = getPendingStorage();
    if (!area) return false;
    const data = await area.get(KEY_PENDING_DEFAULT_PM);
    return Boolean(data[KEY_PENDING_DEFAULT_PM]);
  } catch {
    return false;
  }
}

export async function setPendingDefaultPm(pending: boolean): Promise<void> {
  try {
    const area = getPendingStorage();
    if (!area) return;
    if (pending) {
      await area.set({ [KEY_PENDING_DEFAULT_PM]: true });
    } else {
      await area.remove(KEY_PENDING_DEFAULT_PM);
    }
  } catch {
    // ignore
  }
}

export async function hasPrivacyPermission(): Promise<boolean> {
  try {
    return Boolean(await chrome.permissions?.contains({ permissions: ["privacy"] }));
  } catch {
    return false;
  }
}

/**
 * Releases any legacy `autofillEnabled` override written by earlier dev builds
 * so browser address/card autofill is not unintentionally suppressed.
 */
async function releaseLegacyAutofillOverride(services: PrivacyServicesLike): Promise<void> {
  const legacy = services.autofillEnabled;
  if (!legacy) return;
  try {
    const details = await legacy.get({});
    if (details.levelOfControl === "controlled_by_this_extension") {
      await legacy.clear({});
    }
  } catch {
    // ignore unsupported/deprecated API errors
  }
}

/**
 * Reads the live browser state of `privacy.services.passwordSavingEnabled`.
 * Note: does NOT store or trust a shadow boolean in extension settings — the
 * browser's own `levelOfControl` & `value` are the single source of truth.
 */
export async function getDefaultPmStatus(): Promise<DefaultPmStatus> {
  const hasPermission = await hasPrivacyPermission();
  if (!hasPermission) {
    const canRequest = typeof chrome.permissions?.request === "function";
    return {
      state: canRequest ? "disabled" : "unsupported",
      enabled: false,
      canToggle: canRequest,
      hasPermission: false,
    };
  }

  const services = getPrivacyServices();
  const pwSaving = services?.passwordSavingEnabled;
  if (!pwSaving) {
    return {
      state: "unsupported",
      enabled: false,
      canToggle: false,
      hasPermission: true,
    };
  }

  try {
    const details = await pwSaving.get({});
    if (details.levelOfControl === "controlled_by_this_extension" && details.value === false) {
      return {
        state: "enabled",
        enabled: true,
        canToggle: true,
        hasPermission: true,
      };
    }
    if (details.levelOfControl === "controlled_by_other_extensions") {
      return {
        state: "controlled_by_other",
        enabled: false,
        canToggle: false,
        hasPermission: true,
      };
    }
    if (details.levelOfControl === "not_controllable") {
      return {
        state: "not_controllable",
        enabled: false,
        canToggle: false,
        hasPermission: true,
      };
    }
    return {
      state: "disabled",
      enabled: false,
      canToggle: true,
      hasPermission: true,
    };
  } catch {
    return {
      state: "unsupported",
      enabled: false,
      canToggle: false,
      hasPermission: true,
    };
  }
}

/**
 * Applies or clears the browser built-in password manager override.
 * Assumes `"privacy"` permission is already granted (safe to call from background
 * or UI after permission grant).
 *
 * Uses `clear({})` when turning OFF so we relinquish control cleanly instead of
 * forcing `value: true` and locking out the user's own browser preference.
 */
export async function applyDefaultPmSetting(enabled: boolean): Promise<DefaultPmStatus> {
  const hasPermission = await hasPrivacyPermission();
  if (!hasPermission) {
    return getDefaultPmStatus();
  }

  const services = getPrivacyServices();
  const pwSaving = services?.passwordSavingEnabled;
  if (!pwSaving) {
    return {
      state: "unsupported",
      enabled: false,
      canToggle: false,
      hasPermission: true,
    };
  }

  await releaseLegacyAutofillOverride(services);

  try {
    if (enabled) {
      const details = await pwSaving.get({});
      if (
        details.levelOfControl === "controllable_by_this_extension" ||
        details.levelOfControl === "controlled_by_this_extension"
      ) {
        await pwSaving.set({ value: false });
        await saveSettings({ defaultPmPromptDismissed: true });
      }
    } else {
      await pwSaving.clear({});
    }
  } catch {
    // Re-read real state below so callers never show a stale value.
  }

  await setPendingDefaultPm(false);
  return getDefaultPmStatus();
}

/**
 * Completes a pending enable request after Firefox/Chrome grants `"privacy"`
 * (e.g. when the Firefox popup closes while the permission dialog is shown).
 */
export async function resumePendingDefaultPm(): Promise<DefaultPmStatus | null> {
  if (!(await getPendingDefaultPm())) return null;
  if (!(await hasPrivacyPermission())) {
    await setPendingDefaultPm(false);
    return null;
  }
  return applyDefaultPmSetting(true);
}

/**
 * Subscribes to external changes to the `"privacy"` permission or
 * `passwordSavingEnabled` setting (e.g., another extension taking over or
 * the user revoking permissions in browser settings).
 */
export function subscribeDefaultPmChanges(onChange: () => void): () => void {
  const cleanups: Array<() => void> = [];

  const permListener = (perms: chrome.permissions.Permissions) => {
    if (perms.permissions?.includes("privacy")) {
      onChange();
    }
  };
  if (chrome.permissions?.onAdded) {
    chrome.permissions.onAdded.addListener(permListener);
    cleanups.push(() => chrome.permissions.onAdded.removeListener(permListener));
  }
  if (chrome.permissions?.onRemoved) {
    chrome.permissions.onRemoved.addListener(permListener);
    cleanups.push(() => chrome.permissions.onRemoved.removeListener(permListener));
  }

  const pwChange = getPrivacyServices()?.passwordSavingEnabled?.onChange;
  if (pwChange) {
    const settingListener = () => onChange();
    pwChange.addListener(settingListener);
    cleanups.push(() => pwChange.removeListener(settingListener));
  }

  return () => {
    for (const fn of cleanups) fn();
  };
}

/**
 * Fetches live default-PM status from the UI page, falling back to the
 * background worker if `chrome.privacy` is not bound in this window yet.
 */
export async function fetchDefaultPmStatus(): Promise<DefaultPmStatus> {
  const local = await getDefaultPmStatus();
  if (local.hasPermission && local.state === "unsupported") {
    try {
      const res = await sendBg<{ status?: DefaultPmStatus }>({ type: "get-default-pm-status" });
      if (res.status) return res.status;
    } catch {
      // fall through to local result
    }
  }
  return local;
}

/**
 * MUST be invoked directly inside a UI click/change handler so Firefox and
 * Chrome preserve the user gesture for `chrome.permissions.request`.
 */
export async function setDefaultPmFromUserGesture(
  targetEnabled: boolean,
  currentHasPermission: boolean,
  options: {
    /**
     * Called once the permission prompt is requested and the pending intent is persisted, so
     * the caller may close its window (the background worker then completes the change from
     * `permissions.onAdded`).
     */
    onPermissionPrompt?: () => void;
  } = {},
): Promise<{ status: DefaultPmStatus; denied?: boolean }> {
  if (targetEnabled && !currentHasPermission) {
    if (typeof chrome.permissions?.request !== "function") {
      return { status: await fetchDefaultPmStatus(), denied: true };
    }
    // Call permissions.request synchronously BEFORE any await so Firefox keeps the user gesture.
    const reqPromise = Promise.resolve(chrome.permissions.request({ permissions: ["privacy"] }))
      .then(Boolean, () => false);
    await setPendingDefaultPm(true);
    options.onPermissionPrompt?.();
    if (!(await reqPromise)) {
      await setPendingDefaultPm(false);
      return { status: await fetchDefaultPmStatus(), denied: true };
    }
  }

  // Apply via background worker so `chrome.privacy` is guaranteed to be bound
  // immediately after granting the optional permission.
  try {
    const res = await sendBg<{ status?: DefaultPmStatus }>({
      type: "apply-default-pm",
      enabled: targetEnabled,
    });
    if (res.status) {
      return { status: res.status };
    }
  } catch {
    // fallback to applying directly in this page
  }

  const status = await applyDefaultPmSetting(targetEnabled);
  return { status };
}
