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
  it("hands over credentials and site identity metadata as the submit button is pressed", () => {
    document.head.innerHTML = `
      <title>ログイン - Example</title>
      <meta property="og:site_name" content="Example Cloud">
      <meta name="application-name" content="ExampleApp">
    `;
    const { onArm, onCapture } = setup();
    press("go");
    expect(onArm).toHaveBeenCalledTimes(1);
    expect(onArm.mock.calls[0][0]).toMatchObject({
      username: "new@kpz.test",
      password: "Secret-123",
      title: "ログイン - Example",
      ogSiteName: "Example Cloud",
      applicationName: "ExampleApp",
    });
    expect(onCapture).not.toHaveBeenCalled();
    document.head.innerHTML = "";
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

describe("SubmitWatcher multi-step logins", () => {
  it("reports the username sent from an identifier-only step", () => {
    document.body.innerHTML = `
      <form id="f" action="/password">
        <h1>Sign in</h1>
        <input id="user" type="email" autocomplete="username" value="me@kpz.test">
        <button id="next" type="button">Next</button>
      </form>`;
    const forms = detectForms(document, { host: "kpz.test" });
    expect(forms[0]?.intent).toBe("login-multistep-user");
    const onIdentifier = vi.fn();
    new SubmitWatcher(() => forms, vi.fn(), vi.fn(), onIdentifier).start();
    press("next");
    document.getElementById("user")!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    expect(onIdentifier).toHaveBeenCalledTimes(1);
    expect(onIdentifier).toHaveBeenCalledWith("me@kpz.test");
  });

  it("captures submit events inside an open ShadowRoot and pointerdown on anchor/div submits", () => {
    document.body.innerHTML = `<div id="host"></div>`;
    const sr = document.getElementById("host")!.attachShadow({ mode: "open" });
    sr.innerHTML = `
      <form id="sf">
        <input id="su" type="email" autocomplete="username" value="shadow@kpz.test" />
        <input id="sp" type="password" autocomplete="current-password" value="ShadowPass!1" />
        <button type="submit">Log in</button>
      </form>`;
    const shadowForms = detectForms(document, { host: "shadow.test" });
    const onCapture = vi.fn();
    new SubmitWatcher(() => shadowForms, onCapture).start();
    sr.getElementById("sf")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    expect(onCapture).toHaveBeenCalledTimes(1);
    expect(onCapture.mock.calls[0][0]).toMatchObject({ username: "shadow@kpz.test", password: "ShadowPass!1" });

    document.body.innerHTML = `
      <div class="login-box">
        <input id="u" type="text" name="username" value="anchor@kpz.test" />
        <input id="p" type="password" name="password" value="AnchorPass!2" />
        <a id="go-link" href="#" class="btn btn-login">Sign in</a>
      </div>`;
    const anchorForms = detectForms(document, { host: "anchor.test" });
    const onArm = vi.fn();
    new SubmitWatcher(() => anchorForms, vi.fn(), onArm).start();
    document.getElementById("go-link")!.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true, button: 0 }));
    expect(onArm).toHaveBeenCalledTimes(1);
    expect(onArm.mock.calls[0][0]).toMatchObject({ username: "anchor@kpz.test", password: "AnchorPass!2" });
  });
});
