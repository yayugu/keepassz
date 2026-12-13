import { describe, expect, it } from "vitest";
import { detectForms } from "../../src/content/detector/classifier";
import { fillFormCredentials, fillNewPassword } from "../../src/content/filler";

function mount(html: string): Document {
  document.body.innerHTML = html;
  return document;
}

describe("Smart Form Detection Engine", () => {
  it("detects standard login form with username and password", () => {
    const doc = mount(`
      <form>
        <h1>Sign in</h1>
        <label for="u">Username or email</label>
        <input id="u" type="text" autocomplete="username" />
        <label for="p">Password</label>
        <input id="p" type="password" autocomplete="current-password" />
        <button type="submit">Sign in</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("u");
    expect(forms[0].passwordField?.id).toBe("p");
  });

  it("detects Japanese login form without autocomplete attributes", () => {
    const doc = mount(`
      <form>
        <h2>会員ログイン</h2>
        <label for="id_in">会員ID / メールアドレス</label>
        <input id="id_in" type="text" placeholder="メールアドレスを入力" />
        <label for="pw_in">パスワード</label>
        <input id="pw_in" type="password" />
        <button type="submit">ログイン</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "shop.jp" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("id_in");
    expect(forms[0].passwordField?.id).toBe("pw_in");
  });

  it("detects multi-step Step 1 (email only + Next button)", () => {
    const doc = mount(`
      <div role="dialog">
        <h1>Sign in</h1>
        <input id="email" type="email" placeholder="Email" />
        <button type="button">Next</button>
      </div>
    `);
    const forms = detectForms(doc, { host: "accounts.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-multistep-user");
    expect(forms[0].usernameField?.id).toBe("email");
    expect(forms[0].passwordField).toBeUndefined();
  });

  it("detects multi-step Step 2 (password only)", () => {
    const doc = mount(`
      <form>
        <h2>Enter password</h2>
        <input id="pw" type="password" />
        <button type="submit">Continue</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "accounts.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-multistep-pw");
    expect(forms[0].passwordField?.id).toBe("pw");
  });

  it("detects signup form and fills both new + confirm password fields", () => {
    const doc = mount(`
      <form>
        <h1>Create account</h1>
        <input id="em" type="email" />
        <input id="npw" type="password" autocomplete="new-password" />
        <input id="cpw" type="password" placeholder="Confirm password" />
        <button type="submit">Sign up</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "newsite.test" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("signup");
    expect(forms[0].newPasswordField?.id).toBe("npw");
    expect(forms[0].confirmPasswordField?.id).toBe("cpw");

    fillNewPassword(forms[0], "Strong-Gen-99!");
    expect((doc.getElementById("npw") as HTMLInputElement).value).toBe("Strong-Gen-99!");
    expect((doc.getElementById("cpw") as HTMLInputElement).value).toBe("Strong-Gen-99!");
  });

  it("detects 3-field change-password form accurately", () => {
    const doc = mount(`
      <form>
        <h2>パスワード変更</h2>
        <input id="old" type="password" placeholder="現在のパスワード" />
        <input id="new1" type="password" placeholder="新しいパスワード" />
        <input id="new2" type="password" placeholder="新しいパスワード（確認用）" />
        <button type="submit">変更する</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "account.jp" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("change-password");
    expect(forms[0].passwordField?.id).toBe("old");
    expect(forms[0].newPasswordField?.id).toBe("new1");
    expect(forms[0].confirmPasswordField?.id).toBe("new2");
  });

  it("detects single-input OTP field", () => {
    const doc = mount(`
      <form>
        <h2>Two-factor authentication</h2>
        <input id="otp" type="text" autocomplete="one-time-code" inputmode="numeric" />
        <button type="submit">Verify</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "github.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("totp-single");
    expect(forms[0].totpField?.id).toBe("otp");
  });

  it("detects 6-box split OTP inputs and fills all 6 digits cleanly", () => {
    const doc = mount(`
      <form>
        <h2>認証コードを入力</h2>
        <div class="otp-row">
          <input id="d0" type="tel" maxlength="1" inputmode="numeric" />
          <input id="d1" type="tel" maxlength="1" inputmode="numeric" />
          <input id="d2" type="tel" maxlength="1" inputmode="numeric" />
          <input id="d3" type="tel" maxlength="1" inputmode="numeric" />
          <input id="d4" type="tel" maxlength="1" inputmode="numeric" />
          <input id="d5" type="tel" maxlength="1" inputmode="numeric" />
        </div>
        <button type="submit">Verify</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "bank.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("totp-split");
    expect(forms[0].totpSplitFields).toHaveLength(6);

    fillFormCredentials(forms[0], { totp: "482910" });
    const values = [0, 1, 2, 3, 4, 5].map(
      (i) => (doc.getElementById(`d${i}`) as HTMLInputElement).value,
    );
    expect(values).toEqual(["4", "8", "2", "9", "1", "0"]);
  });

  it("ignores search boxes, coupon fields, postal codes, and hidden honeypots", () => {
    const doc = mount(`
      <header><nav><input id="q" type="search" placeholder="サイト内検索" /></nav></header>
      <main>
        <form>
          <input id="coupon" type="text" name="promo_code" placeholder="クーポンコード" />
          <input id="zip" type="text" name="postal_code" placeholder="郵便番号" />
          <input id="honey" type="password" style="display:none" />
          <button type="submit">Apply</button>
        </form>
      </main>
    `);
    const forms = detectForms(doc, { host: "ec.example.com" });
    expect(forms).toHaveLength(0);
  });

  it("detects login inputs inside an Open Shadow DOM", () => {
    const doc = mount(`<div id="host"></div>`);
    const host = doc.getElementById("host")!;
    const sr = host.attachShadow({ mode: "open" });
    sr.innerHTML = `
      <form>
        <input id="su" type="email" autocomplete="username" />
        <input id="sp" type="password" autocomplete="current-password" />
        <button type="submit">Login</button>
      </form>
    `;
    const forms = detectForms(doc, { host: "wc.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("su");
    expect(forms[0].passwordField?.id).toBe("sp");
  });

  it("respects per-field exclusion rules", () => {
    const doc = mount(`
      <form>
        <input id="u" type="text" autocomplete="username" />
        <input id="p" type="password" />
        <button type="submit">Sign in</button>
      </form>
    `);
    const forms = detectForms(doc, {
      host: "example.com",
      ignoredFields: [{ host: "example.com", selector: "#u" }],
    });
    expect(forms).toHaveLength(1);
    expect(forms[0].usernameField).toBeUndefined();
    expect(forms[0].passwordField?.id).toBe("p");
  });

  it("respects custom field mapping overrides", () => {
    const doc = mount(`
      <div>
        <input id="weird_a" type="text" />
        <input id="weird_b" type="text" />
      </div>
    `);
    const forms = detectForms(doc, {
      host: "legacy.corp",
      customMapping: {
        host: "legacy.corp",
        usernameSelector: "#weird_a",
        passwordSelector: "#weird_b",
      },
    });
    expect(forms).toHaveLength(1);
    expect(forms[0].usernameField?.id).toBe("weird_a");
    expect(forms[0].passwordField?.id).toBe("weird_b");
  });

  it("classifies login form as login-standard even when secondary signup section/button shares the form (eki-net pattern)", () => {
    const doc = mount(`
      <form id="FrmMain" method="post" action="Login">
        <h1>ログイン</h1>
        <label for="TxtUserID">えきねっとユーザーID</label>
        <input type="text" id="TxtUserID" name="TxtUserID" />
        <label for="TxtPassword">えきねっとのパスワード</label>
        <input type="password" id="TxtPassword" name="TxtPassword" />
        <button type="button" id="BtnEkinetLogin">ログイン</button>
        <h3>JRE IDをお持ちの方</h3>
        <button type="button" id="BtnJREIDLoginNavigate">JRE ID ログイン</button>
        <h3>えきねっとのご利用が初めての方</h3>
        <button type="button" id="BtnNewRegist">新規会員登録</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "www.eki-net.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("TxtUserID");
    expect(forms[0].passwordField?.id).toBe("TxtPassword");
    expect(forms[0].newPasswordField).toBeUndefined();
    const pwClassified = forms[0].fields.find((f) => f.element.id === "TxtPassword");
    expect(pwClassified?.kind).toBe("current-password");

    expect(
      fillFormCredentials(forms[0], { username: "taro", password: "secret-password" }),
    ).toBe(true);
    expect((doc.getElementById("TxtUserID") as HTMLInputElement).value).toBe("taro");
    expect((doc.getElementById("TxtPassword") as HTMLInputElement).value).toBe("secret-password");
  });

  it("treats single-password login form with anti-autofill autocomplete=new-password as login", () => {
    const doc = mount(`
      <form>
        <h2>Sign in</h2>
        <input id="u" type="text" name="user" />
        <input id="p" type="password" autocomplete="new-password" />
        <button type="submit">Log in</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].passwordField?.id).toBe("p");
  });

  it("still classifies single-password signup form as signup", () => {
    const doc = mount(`
      <form>
        <h2>新規会員登録</h2>
        <input id="em" type="email" />
        <input id="pw" type="password" />
        <button type="submit">次へ</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "signup.example.jp" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("signup");
    expect(forms[0].newPasswordField?.id).toBe("pw");
  });
});
