import { sendBackgroundMessage } from "./browser-api";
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
  }
}

export async function hasPrivacyPermission(): Promise<boolean> {
  try {
    return Boolean(await chrome.permissions?.contains({ permissions: ["privacy"] }));
  } catch {
    return false;
  }
}

async function releaseLegacyAutofillOverride(services: PrivacyServicesLike): Promise<void> {
  const legacy = services.autofillEnabled;
  if (!legacy) return;
  try {
    const details = await legacy.get({});
    if (details.levelOfControl === "controlled_by_this_extension") {
      await legacy.clear({});
    }
  } catch {
  }
}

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
      // clear() relinquishes control instead of forcing value: true over the user's own preference.
      await pwSaving.clear({});
    }
  } catch {
  }

  await setPendingDefaultPm(false);
  return getDefaultPmStatus();
}

export async function resumePendingDefaultPm(): Promise<DefaultPmStatus | null> {
  if (!(await getPendingDefaultPm())) return null;
  if (!(await hasPrivacyPermission())) {
    await setPendingDefaultPm(false);
    return null;
  }
  return applyDefaultPmSetting(true);
}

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

export async function fetchDefaultPmStatus(): Promise<DefaultPmStatus> {
  const local = await getDefaultPmStatus();
  if (local.hasPermission && local.state === "unsupported") {
    // Fall back to the background worker if chrome.privacy isn't bound in this window yet.
    try {
      const res = await sendBackgroundMessage<{ status?: DefaultPmStatus }>({ type: "get-default-pm-status" });
      if (res.status) return res.status;
    } catch {
    }
  }
  return local;
}

export async function setDefaultPmFromUserGesture(
  targetEnabled: boolean,
  currentHasPermission: boolean,
  options: {
    onPermissionPrompt?: () => void;
  } = {},
): Promise<{ status: DefaultPmStatus; denied?: boolean }> {
  if (targetEnabled && !currentHasPermission) {
    if (typeof chrome.permissions?.request !== "function") {
      return { status: await fetchDefaultPmStatus(), denied: true };
    }
    // Invoke permissions.request synchronously before any await so Firefox preserves the user gesture.
    const reqPromise = Promise.resolve(chrome.permissions.request({ permissions: ["privacy"] }))
      .then(Boolean, () => false);
    await setPendingDefaultPm(true);
    options.onPermissionPrompt?.();
    if (!(await reqPromise)) {
      await setPendingDefaultPm(false);
      return { status: await fetchDefaultPmStatus(), denied: true };
    }
  }

  // Route through the background worker where chrome.privacy is bound immediately after grant.
  try {
    const res = await sendBackgroundMessage<{ status?: DefaultPmStatus }>({
      type: "apply-default-pm",
      enabled: targetEnabled,
    });
    if (res.status) {
      return { status: res.status };
    }
  } catch {
  }

  const status = await applyDefaultPmSetting(targetEnabled);
  return { status };
}
