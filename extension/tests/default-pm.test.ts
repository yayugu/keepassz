import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  applyDefaultPmSetting,
  getDefaultPmStatus,
  resumePendingDefaultPm,
  setPendingDefaultPm,
} from "../src/shared/default-pm";

interface MockChromeState {
  hasPrivacy: boolean;
  pwSaving: { value: boolean; levelOfControl: string };
  legacyAutofill?: { value: boolean; levelOfControl: string };
  sessionStore: Record<string, unknown>;
  localStore: Record<string, unknown>;
  pwSetSpy: ReturnType<typeof vi.fn>;
  pwClearSpy: ReturnType<typeof vi.fn>;
  legacySetSpy: ReturnType<typeof vi.fn>;
  legacyClearSpy: ReturnType<typeof vi.fn>;
}

function installMockChrome(initial?: Partial<MockChromeState>): MockChromeState {
  const state: MockChromeState = {
    hasPrivacy: false,
    pwSaving: { value: true, levelOfControl: "controllable_by_this_extension" },
    sessionStore: {},
    localStore: {},
    pwSetSpy: vi.fn(),
    pwClearSpy: vi.fn(),
    legacySetSpy: vi.fn(),
    legacyClearSpy: vi.fn(),
    ...initial,
  };

  const makeArea = (store: Record<string, unknown>) => ({
    get: vi.fn(async (key: string) => ({ [key]: store[key] })),
    set: vi.fn(async (obj: Record<string, unknown>) => {
      Object.assign(store, obj);
    }),
    remove: vi.fn(async (key: string) => {
      delete store[key];
    }),
  });

  const services: Record<string, unknown> = {
    passwordSavingEnabled: {
      get: vi.fn(async () => ({ ...state.pwSaving })),
      set: vi.fn(async ({ value }: { value: boolean }) => {
        state.pwSetSpy(value);
        state.pwSaving = { value, levelOfControl: "controlled_by_this_extension" };
      }),
      clear: vi.fn(async () => {
        state.pwClearSpy();
        state.pwSaving = { value: true, levelOfControl: "controllable_by_this_extension" };
      }),
    },
  };

  if (state.legacyAutofill) {
    services.autofillEnabled = {
      get: vi.fn(async () => ({ ...state.legacyAutofill! })),
      set: vi.fn(async ({ value }: { value: boolean }) => {
        state.legacySetSpy(value);
        state.legacyAutofill = { value, levelOfControl: "controlled_by_this_extension" };
      }),
      clear: vi.fn(async () => {
        state.legacyClearSpy();
        state.legacyAutofill = { value: true, levelOfControl: "controllable_by_this_extension" };
      }),
    };
  }

  (globalThis as unknown as { chrome: unknown }).chrome = {
    permissions: {
      contains: vi.fn(async () => state.hasPrivacy),
      request: vi.fn(async () => {
        state.hasPrivacy = true;
        return true;
      }),
    },
    privacy: { services },
    storage: {
      session: makeArea(state.sessionStore),
      local: makeArea(state.localStore),
    },
  };

  return state;
}

describe("default password manager control", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  afterEach(() => {
    delete (globalThis as unknown as { chrome?: unknown }).chrome;
  });

  it("reports disabled & toggleable when privacy permission is not yet granted", async () => {
    installMockChrome({ hasPrivacy: false });
    const status = await getDefaultPmStatus();
    expect(status).toEqual({
      state: "disabled",
      enabled: false,
      canToggle: true,
      hasPermission: false,
    });
  });

  it("reports controlled_by_other and not_controllable accurately", async () => {
    installMockChrome({
      hasPrivacy: true,
      pwSaving: { value: false, levelOfControl: "controlled_by_other_extensions" },
    });
    expect(await getDefaultPmStatus()).toMatchObject({
      state: "controlled_by_other",
      enabled: false,
      canToggle: false,
    });

    installMockChrome({
      hasPrivacy: true,
      pwSaving: { value: false, levelOfControl: "not_controllable" },
    });
    expect(await getDefaultPmStatus()).toMatchObject({
      state: "not_controllable",
      enabled: false,
      canToggle: false,
    });
  });

  it("enables via passwordSavingEnabled only, releases legacy autofillEnabled, and clears cleanly on disable", async () => {
    const state = installMockChrome({
      hasPrivacy: true,
      legacyAutofill: { value: false, levelOfControl: "controlled_by_this_extension" },
    });

    const on = await applyDefaultPmSetting(true);
    expect(on).toEqual({
      state: "enabled",
      enabled: true,
      canToggle: true,
      hasPermission: true,
    });
    expect(state.pwSetSpy).toHaveBeenCalledWith(false);
    expect(state.legacySetSpy).not.toHaveBeenCalled();
    expect(state.legacyClearSpy).toHaveBeenCalledTimes(1);

    const off = await applyDefaultPmSetting(false);
    expect(off).toEqual({
      state: "disabled",
      enabled: false,
      canToggle: true,
      hasPermission: true,
    });
    expect(state.pwClearSpy).toHaveBeenCalledTimes(1);
    expect(state.pwSetSpy).toHaveBeenCalledTimes(1);
  });

  it("resumes a pending enable flow after privacy permission is granted", async () => {
    const state = installMockChrome({ hasPrivacy: false });
    await setPendingDefaultPm(true);

    // Permission still not granted -> clears pending and returns null
    expect(await resumePendingDefaultPm()).toBeNull();

    // Simulate Firefox popup closing while permission prompt was accepted
    await setPendingDefaultPm(true);
    state.hasPrivacy = true;
    const resumed = await resumePendingDefaultPm();
    expect(resumed).toMatchObject({ state: "enabled", enabled: true });
    expect(state.pwSetSpy).toHaveBeenCalledWith(false);
  });
});
