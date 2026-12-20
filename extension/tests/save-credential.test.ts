import { act } from "preact/test-utils";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { saveTarget } from "../src/background/save-target";
import type { PendingCredentialSave } from "../src/shared/types";

const work = { uuid: "work", login: "alex@example.org", password: "old" };
const other = { ...work, uuid: "other", password: "different" };

describe("save destination suggestion", () => {
  it("requires an identifiable account, not just a single result or a stale fill", () => {
    expect(saveTarget([work], "", "new").target).toBeUndefined();
    expect(saveTarget([work], "another", "new", work.uuid).target).toBeUndefined();
    expect(saveTarget([work], "", "new", work.uuid).target).toBe(work);
    expect(saveTarget([work], work.login.toUpperCase(), "new").target).toBe(work);
  });

  it("uses a fill to disambiguate duplicate names and skips unchanged credentials", () => {
    expect(saveTarget([work, other], work.login, "new").target).toBeUndefined();
    expect(saveTarget([work, other], work.login, "new", other.uuid).target).toBe(other);
    expect(saveTarget([work, other], work.login, other.password).unchanged).toBe(other);
  });
});

describe("credential prompt", () => {
  const root = document.createElement("div");
  beforeAll(async () => {
    root.id = "root";
    document.body.append(root);
    await import("../src/ui/toast/index");
  });
  afterEach(() => vi.restoreAllMocks());

  const message = (data: Record<string, unknown>) => act(() => {
    window.dispatchEvent(new MessageEvent("message", { source: window, data: { token: "", ...data } }));
  });
  function show(overrides: Partial<PendingCredentialSave> = {}) {
    const pending: PendingCredentialSave = {
      tabId: 1, title: "Example", username: "alex", password: "new", createdAt: 1,
      url: "https://example.org", origin: "https://example.org", ...overrides,
    };
    message({ type: "kpz-toast-show", kind: "save-credential", pending });
  }
  const radios = () => root.querySelectorAll<HTMLInputElement>('input[type="radio"]');
  const fields = () => root.querySelectorAll<HTMLInputElement>(".kpz-edit-field input");
  const primary = () => root.querySelector<HTMLButtonElement>(".kpz-btn-primary")!;
  const edit = (index: number, value: string) => act(() => {
    const input = fields()[index];
    input.value = value;
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });

  it("shows a single editable card for a first login and retries without losing edits", () => {
    const post = vi.spyOn(window, "postMessage").mockImplementation(() => {});
    show();
    expect(radios()).toHaveLength(0);
    expect(fields()).toHaveLength(3);
    expect(fields()[2].type).toBe("password");
    edit(0, "Renamed");
    act(() => primary().click());
    expect(post).toHaveBeenCalledWith(expect.objectContaining({
      action: "save-entry", title: "Renamed", url: "https://example.org", uuid: undefined,
    }), "*");
    expect(primary().disabled).toBe(true);
    message({ type: "kpz-save-failed" });
    expect(primary().disabled).toBe(false);
    expect(fields()[0].value).toBe("Renamed");
  });

  it("defaults to new when ambiguous and dismisses only this prompt", () => {
    const post = vi.spyOn(window, "postMessage").mockImplementation(() => {});
    show({ existingEntries: [{ uuid: work.uuid, title: "Work", username: work.login }] });
    expect(radios()[0].checked).toBe(true);
    expect(primary().textContent).toBe("Save as new");
    act(() => root.querySelector<HTMLButtonElement>(".kpz-btn-ghost")!.click());
    expect(post).toHaveBeenCalledWith(expect.objectContaining({ action: "dismiss-save" }), "*");
  });

  it("keeps independent drafts, shares only the submitted password and preserves the target URL", () => {
    const post = vi.spyOn(window, "postMessage").mockImplementation(() => {});
    show({ existingUuid: work.uuid, existingEntries: [
      { uuid: other.uuid, title: "Personal", username: "personal" },
      { uuid: work.uuid, title: "Work", username: work.login },
    ] });
    expect(radios()[1].checked).toBe(true);
    edit(0, "Team");
    act(() => radios()[0].click());
    expect(fields()[0].value).toBe("Example");
    edit(1, "edited");
    edit(2, "changed");
    act(() => radios()[2].click());
    expect(fields()[1].value).toBe("personal");
    act(() => radios()[0].click());
    expect(fields()[1].value).toBe("edited");
    act(() => radios()[1].click());
    act(() => primary().click());
    expect(post).toHaveBeenCalledWith(expect.objectContaining({
      action: "save-entry", uuid: work.uuid, title: "Team", username: work.login, password: "changed", url: "",
    }), "*");
  });
});
