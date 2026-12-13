import { describe, expect, it, vi } from "vitest";
import { detectForms } from "../src/content/detector/classifier";
import { SubmitWatcher } from "../src/content/submit-watcher";

function setup() {
  document.body.innerHTML = `
    <form id="f" action="/welcome">
      <input id="email" type="email" autocomplete="username" value="new@kpz.test">
      <input id="pw" type="password" autocomplete="new-password" value="Secret-123">
      <input id="confirm" type="password" autocomplete="new-password" value="Secret-123">
      <button id="eye" type="button">Show</button>
      <button id="go">Create account</button>
    </form>`;
  const forms = detectForms(document, { host: "kpz.test" });
  const onCapture = vi.fn();
  const onArm = vi.fn();
  const watcher = new SubmitWatcher(() => forms, onCapture, onArm);
  watcher.start();
  return { onCapture, onArm };
}

const press = (id: string) =>
  document.getElementById(id)!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0 }));

describe("SubmitWatcher arming", () => {
  it("hands over credentials as the submit button is pressed", () => {
    const { onArm, onCapture } = setup();
    press("go");
    expect(onArm).toHaveBeenCalledTimes(1);
    expect(onArm.mock.calls[0][0]).toMatchObject({ username: "new@kpz.test", password: "Secret-123" });
    expect(onCapture).not.toHaveBeenCalled();
  });

  it("arms on Enter in a field but not on other buttons", () => {
    const { onArm } = setup();
    press("eye");
    expect(onArm).not.toHaveBeenCalled();
    document.getElementById("email")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(onArm).toHaveBeenCalledTimes(1);
  });

  it("does not arm mismatched confirmation passwords", () => {
    const { onArm } = setup();
    (document.getElementById("confirm") as HTMLInputElement).value = "Other-456";
    press("go");
    expect(onArm).not.toHaveBeenCalled();
  });
});
