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

  it("detects and autofills email field with 'Email Address' placeholder (mackerel.io pattern)", () => {
    const doc = mount(`
      <section>
        <h1>Mackerel Sign in</h1>
        <form action="/signin" method="POST">
          <label class="form-field">
            <p class="field-input">
              <input id="mc-email" type="email" name="email" placeholder="Email Address" tabindex="1" />
            </p>
          </label>
          <label class="form-field">
            <p class="field-input">
              <input id="mc-pw" type="password" name="password" autocomplete="current-password" placeholder="Password" tabindex="2" />
            </p>
          </label>
          <input type="submit" value="Sign in" />
        </form>
      </section>
    `);
    const forms = detectForms(doc, { host: "mackerel.io" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("mc-email");
    expect(forms[0].emailField?.id).toBe("mc-email");
    expect(forms[0].passwordField?.id).toBe("mc-pw");

    expect(
      fillFormCredentials(forms[0], { username: "dev@example.com", password: "pw-secret" }),
    ).toBe(true);
    expect((doc.getElementById("mc-email") as HTMLInputElement).value).toBe("dev@example.com");
    expect((doc.getElementById("mc-pw") as HTMLInputElement).value).toBe("pw-secret");
  });

  it("detects snake_case, camelCase, and combined email-or-phone login fields", () => {
    for (const [label, html] of [
      [
        "snake_case mail_address",
        `<form><h1>Sign in</h1><input id="id" type="text" name="mail_address" /><input type="password" /><button type="submit">Sign in</button></form>`,
      ],
      [
        "camelCase emailAddress",
        `<form><h1>Sign in</h1><input id="id" type="text" name="emailAddress" placeholder="Email address" /><input type="password" /><button type="submit">Sign in</button></form>`,
      ],
      [
        "email or phone (EN)",
        `<form><h1>Sign in</h1><input id="id" type="text" name="loginfmt" placeholder="Email, phone, or Skype" /><button type="submit">Next</button></form>`,
      ],
      [
        "email address or phone number",
        `<form><h1>Log in</h1><input id="id" type="text" placeholder="Email address or phone number" /><input type="password" /><button type="submit">Log in</button></form>`,
      ],
      [
        "email or phone (JP)",
        `<form><h1>ログイン</h1><input id="id" type="text" placeholder="メールアドレスまたは電話番号" /><input type="password" /><button type="submit">ログイン</button></form>`,
      ],
    ] as const) {
      const doc = mount(html);
      const forms = detectForms(doc, { host: "example.com" });
      expect(forms, label).toHaveLength(1);
      expect(forms[0].emailField?.id, label).toBe("id");
      expect(forms[0].usernameField?.id, label).toBe("id");
    }
  });

  it("still rejects physical address, mailing address, standalone phone, and email subject fields", () => {
    const doc = mount(`
      <form>
        <h1>Sign in</h1>
        <input id="addr" type="text" name="address" placeholder="Street Address" />
        <input id="mailing" type="text" name="mailing_address" placeholder="Mailing Address" />
        <input id="acct_addr" type="text" name="account_address" placeholder="Address" />
        <input id="phone" type="tel" name="phone" placeholder="Phone number" />
        <input id="subj" type="text" name="email_subject" placeholder="Email subject" />
        <input id="street_ac" type="text" autocomplete="street-address" placeholder="Email" />
        <button type="submit">Next</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "example.com" });
    expect(forms).toHaveLength(0);
  });

  it("routes email-like usernames to the email field when a form has both username and email fields", () => {
    const doc = mount(`
      <form>
        <h1>Sign in</h1>
        <input id="acct" type="text" name="account" placeholder="Account ID" />
        <input id="em" type="email" name="email" placeholder="Email Address" />
        <input id="pw" type="password" name="password" />
        <button type="submit">Sign in</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "app.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].usernameField?.id).toBe("acct");
    expect(forms[0].emailField?.id).toBe("em");

    fillFormCredentials(forms[0], { username: "alice@example.com", password: "s3cret" });
    expect((doc.getElementById("acct") as HTMLInputElement).value).toBe("");
    expect((doc.getElementById("em") as HTMLInputElement).value).toBe("alice@example.com");
    expect((doc.getElementById("pw") as HTMLInputElement).value).toBe("s3cret");

    // Non-email username fills the username/account field instead.
    (doc.getElementById("em") as HTMLInputElement).value = "";
    fillFormCredentials(forms[0], { username: "alice-corp", password: "s3cret" });
    expect((doc.getElementById("acct") as HTMLInputElement).value).toBe("alice-corp");
    expect((doc.getElementById("em") as HTMLInputElement).value).toBe("");
  });

  it("ignores inputs inside hidden ancestors (display:none, opacity:0, hidden) and prefers visible submit buttons", () => {
    const doc = mount(`
      <form>
        <input id="email" type="email" autocomplete="email" />
        <div style="display:none"><input id="hidden-pw" type="password" autocomplete="current-password" /></div>
        <div style="opacity:0"><input id="honeypot" type="text" autocomplete="new-password" name="country" /></div>
        <input id="hidden-sub" type="submit" style="display:none" value="Hidden" />
        <button id="vis-sub" type="button">Continue</button>
      </form>
    `);
    const forms = detectForms(doc, { host: "step1.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-multistep-user");
    expect(forms[0].emailField?.id).toBe("email");
    expect(forms[0].passwordField).toBeUndefined();
    expect(forms[0].submitElement?.id).toBe("vis-sub");
  });

  it("ignores anti-autofill autocomplete abuse on search and date inputs", () => {
    const doc = mount(`
      <form>
        <input id="search" type="text" name="header-search-input" autocomplete="new-password" placeholder="Search" />
        <input id="dep" type="text" id="_departureDate-dt-input" autocomplete="one-time-code" aria-label="Departure date" />
        <button type="submit">Search</button>
      </form>
    `);
    expect(detectForms(doc, { host: "travel.example.com" })).toHaveLength(0);
  });

  it("detects multilingual multi-step logins including Cyrillic, accented European, and aria-labelledby submits", () => {
    for (const [label, html] of [
      [
        "Russian (Cyrillic)",
        `<form><input id="u" type="text" placeholder="Имя ящика" /><button id="s" type="submit">Войти</button></form>`,
      ],
      [
        "Turkish",
        `<form><input id="u" type="email" placeholder="E-posta adresi" /><button id="s" type="button">Devam Et</button></form>`,
      ],
      [
        "German",
        `<form><input id="u" type="email" /><button id="s" type="button">Weiter</button></form>`,
      ],
      [
        "Polish",
        `<form><input id="u" type="email" /><button id="s" type="button">Dalej</button></form>`,
      ],
      [
        "Chinese (TC)",
        `<form><input id="u" type="text" placeholder="帳號或 Email" /><button id="s" type="button">繼續</button></form>`,
      ],
      [
        "Amazon aria-labelledby submit",
        `<form><input id="u" type="text" name="email" /><span id="lbl">次に進む</span><input id="s" type="submit" aria-labelledby="lbl" /></form>`,
      ],
    ] as const) {
      const doc = mount(html);
      const forms = detectForms(doc, { host: "intl.example.com" });
      expect(forms, label).toHaveLength(1);
      expect(forms[0].intent, label).toBe("login-multistep-user");
      expect(forms[0].submitElement?.id, label).toBe("s");
    }
  });

  it("groups inputs across nested Shadow DOMs and finds external, anchor, and sibling submit buttons", () => {
    // 1. External button bound via HTML form="<id>"
    let doc = mount(`
      <form id="login-form">
        <input id="u" type="text" autocomplete="username" />
        <input id="p" type="password" autocomplete="current-password" />
      </form>
      <button id="ext-submit" form="login-form" type="submit">Log In</button>
    `);
    let forms = detectForms(doc, { host: "forum.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].submitElement?.id).toBe("ext-submit");

    // 2. Shadow DOM slotted submit button & multi-shadow inputs inside custom form
    doc = mount(`<faceplate-form id="login"><div id="u-host"></div><div id="p-host"></div><button id="go" type="button">Anmelden</button></faceplate-form>`);
    const uShadow = doc.getElementById("u-host")!.attachShadow({ mode: "open" });
    uShadow.innerHTML = `<input id="su" type="text" name="username" autocomplete="username" />`;
    const pShadow = doc.getElementById("p-host")!.attachShadow({ mode: "open" });
    pShadow.innerHTML = `<input id="sp" type="password" name="password" autocomplete="current-password" />`;
    forms = detectForms(doc, { host: "reddit.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("su");
    expect(forms[0].passwordField?.id).toBe("sp");
    expect(forms[0].submitElement?.id).toBe("go");

    // 3. Anchor styled as submit button while skipping tab headers and question links
    doc = mount(`
      <form>
        <button role="tab" id="tab-0" type="button">ログイン</button>
        <input id="u" type="text" name="userid" />
        <input id="p" type="password" name="password" />
        <a id="help" href="#">ログインでお困りですか？</a>
        <a id="login-a" href="#" class="btn btn-login">ログイン</a>
      </form>
    `);
    forms = detectForms(doc, { host: "bank.example.jp" });
    expect(forms).toHaveLength(1);
    expect(forms[0].submitElement?.id).toBe("login-a");
  });

  it("rejects newsletter, password-reset, and search forms without password fields", () => {
    const doc = mount(`
      <app-newsletter>
        <form id="newsletter-form">
          <h2>Get news</h2>
          <input id="nl" type="email" name="email" />
          <button type="submit">Sign Up Now</button>
        </form>
      </app-newsletter>
      <form id="forgot">
        <input id="fp" type="email" name="loginname" />
        <input type="submit" value="Reset Password" />
      </form>
      <form id="srch">
        <input id="sw" type="text" placeholder="ユーザー名" />
        <input type="submit" value="検索" />
      </form>
    `);
    expect(detectForms(doc, { host: "site.example.com" })).toHaveLength(0);
  });

  it("handles masked type=password username fields and country-code placeholders", () => {
    let doc = mount(`
      <form>
        <input id="login_id" type="password" name="login_id" placeholder="帳號ID或email" />
        <input id="login_pswd" type="password" name="login_pswd" placeholder="密碼 Password" />
        <button type="button">登入</button>
      </form>
    `);
    let forms = detectForms(doc, { host: "books.example.tw" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("login_id");
    expect(forms[0].passwordField?.id).toBe("login_pswd");

    doc = mount(`
      <form>
        <input id="bn" type="text" name="username" placeholder="Email/Phone (without country code)" />
        <button type="submit">Log In</button>
      </form>
    `);
    forms = detectForms(doc, { host: "exchange.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-multistep-user");
    expect(forms[0].usernameField?.id).toBe("bn");
  });

  it("prefers disabled visible input[type=button] over hidden submit, skips OTP on signup, and rejects CSS-module newsletter inputs", () => {
    // 1. Disabled visible input[type="button"] beats hidden input[type="submit"]
    let doc = mount(`
      <form>
        <input id="u" type="text" name="username" />
        <input id="continue-btn" type="button" value="Continue" disabled />
        <input id="hidden-sub" type="submit" style="display:none" />
      </form>
    `);
    let forms = detectForms(doc, { host: "cloud.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].submitElement?.id).toBe("continue-btn");

    // 2. Signup form keeps signup intent but does not emit email/SMS verification code as TOTP
    doc = mount(`
      <form>
        <h1>Sign up</h1>
        <input id="em" type="email" name="email" />
        <input id="code" type="text" name="verification_code" placeholder="Verification code" />
        <input id="pw1" type="password" autocomplete="new-password" />
        <input id="pw2" type="password" placeholder="Confirm password" />
        <button type="submit">Create account</button>
      </form>
    `);
    forms = detectForms(doc, { host: "reg.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("signup");
    expect(forms[0].totpField).toBeUndefined();
    expect(forms[0].fields.some((f) => f.kind === "otp-single")).toBe(false);

    // 3. CSS-module newsletter / email opt-in inputs without password fields are rejected
    doc = mount(`
      <form>
        <input id="nl1" type="email" name="email" class="Newsletters_input__BTkfA" placeholder="Enter your email" />
        <button type="submit" class="Newsletters_button__R1rlj">Sign Up</button>
      </form>
      <form>
        <input id="nl2" type="text" name="Email" class="UYniKq_emailOptInInput" placeholder="Enter your email" />
        <button type="submit">Continue</button>
      </form>
    `);
    expect(detectForms(doc, { host: "news.example.com" })).toHaveLength(0);
  });

  it("handles extended multilingual logins, Arabic sign-in vs signup, and non-ASCII forgot buttons", () => {
    // Arabic sign-in ("تسجيل الدخول") must stay login-standard, not signup
    let doc = mount(`
      <form>
        <h1>تسجيل الدخول</h1>
        <input id="u" type="email" name="email" />
        <input id="p" type="password" name="password" />
        <button id="s" type="submit">تسجيل الدخول</button>
      </form>
    `);
    let forms = detectForms(doc, { host: "ar.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].passwordField?.id).toBe("p");

    // Multistep with forgot-email button inside wrapper and Next button in sibling (ar/fa/hi/th/vi/uk)
    for (const [label, forgotTxt, nextTxt] of [
      ["Arabic", "هل نسيت بريدك الإلكتروني؟", "التالي"],
      ["Persian", "ایمیلتان را فراموش کرده‌اید؟", "بعدی"],
      ["Hindi", "ईमेल पता याद नहीं है?", "आगे बढ़ें"],
      ["Thai", "หากลืมอีเมล", "ถัดไป"],
      ["Vietnamese", "Bạn quên địa chỉ email?", "Tiếp theo"],
      ["Ukrainian", "Забули електронну адресу?", "Далі"],
    ] as const) {
      doc = mount(`
        <div class="card">
          <section class="step">
            <input id="u" type="email" name="identifier" />
            <button id="forgot" type="button">${forgotTxt}</button>
          </section>
          <div class="actions">
            <button id="next" type="button">${nextTxt}</button>
          </div>
        </div>
      `);
      forms = detectForms(doc, { host: "accounts.example.com" });
      expect(forms, label).toHaveLength(1);
      expect(forms[0].intent, label).toBe("login-multistep-user");
      expect(forms[0].submitElement?.id, label).toBe("next");
    }
  });

  it("avoids hidden submit fallbacks, OTP false positives on email/pincode/captcha, and Devise login-as-signup", () => {
    // 1. Never return a hidden <input type="submit"> when no visible submit exists
    let doc = mount(`
      <form>
        <input id="u" type="email" autocomplete="username" />
        <input id="hidden-sub" type="submit" style="display:none" value="Continue" />
      </form>
    `);
    let forms = detectForms(doc, { host: "hidden-sub.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].submitElement).toBeUndefined();

    // 2. Explicit email, postal pincode, and captcha must not be classified as otp-single
    doc = mount(`
      <form>
        <h1>Login</h1>
        <input id="otp-email" type="email" name="email" autocomplete="email" placeholder="you@example.com" />
        <input id="pin" type="text" name="postalPincode" placeholder="Postal Pincode" maxlength="6" />
        <input id="cap" type="text" name="txtCaptcha" placeholder="Verification Code" maxlength="6" />
        <button type="submit">Sign in</button>
      </form>
    `);
    forms = detectForms(doc, { host: "otp-fp.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-multistep-user");
    expect(forms[0].emailField?.id).toBe("otp-email");
    expect(forms[0].totpField).toBeUndefined();

    // 3. Rails Devise new_session_user_password with current-password + Log in stays login-standard
    doc = mount(`
      <form id="new_session">
        <input id="u" type="email" name="user[email]" />
        <input id="new_session_user_password" type="password" name="user[password]" autocomplete="current-password" />
        <button type="submit">Log in</button>
      </form>
    `);
    forms = detectForms(doc, { host: "devise.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].passwordField?.id).toBe("new_session_user_password");

    // 4. Footer newsletter and explicit Newsletter-Body with German "anmelden" are rejected
    doc = mount(`
      <section class="Newsletter-Body">
        <input id="de-nl" type="email" name="email" placeholder="E-Mail-Adresse" />
        <button type="button">anmelden</button>
      </section>
      <footer>
        <form>
          <input id="ft-nl" type="email" name="email" placeholder="Email Address" />
          <button type="submit">Sign Up</button>
        </form>
      </footer>
    `);
    expect(detectForms(doc, { host: "portal.example.de" })).toHaveLength(0);

    // 5. Password-bearing form detects generic Submit / role="button" submit controls
    doc = mount(`
      <form>
        <h1>Sign up</h1>
        <input id="em" type="email" name="email" />
        <input id="pw" type="password" autocomplete="new-password" />
        <div id="fb-sub" role="button">Submit</div>
      </form>
    `);
    forms = detectForms(doc, { host: "social.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("signup");
    expect(forms[0].submitElement?.id).toBe("fb-sub");
  });

  it("handles combined login/signup forms, empty readonly anti-autofill inputs, signup names, and email-vs-OTP", () => {
    // 1. Combined "Sign up / Log in" button or "Sign In | Create Account" heading defaults to login-standard
    let doc = mount(`
      <form>
        <h1>Sign In | Create Account</h1>
        <input id="u" type="email" name="email" />
        <input id="p" type="password" name="password" />
        <button id="s" type="submit">Sign up / Log in</button>
      </form>
    `);
    let forms = detectForms(doc, { host: "combined.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].passwordField?.id).toBe("p");

    // 2. Secondary "Sign up" role="button" before "Log in" inside a sign-in container picks "Log in"
    doc = mount(`
      <div class="ds-sign-in-form__main">
        <input id="u" type="text" placeholder="Email" />
        <input id="p" type="password" placeholder="Password" />
        <div id="reg" role="button">Sign up</div>
        <div id="login" role="button">Log in</div>
      </div>
    `);
    forms = detectForms(doc, { host: "signin.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].submitElement?.id).toBe("login");

    // 3. Empty readonly anti-autofill inputs are detected, while pre-filled readonly inputs are skipped
    doc = mount(`
      <form>
        <input id="locked" type="text" name="email" value="fixed@example.com" readonly />
        <input id="u" type="text" name="username" placeholder="Username" readonly />
        <input id="p" type="password" name="password" readonly />
        <button type="submit">Sign in</button>
      </form>
    `);
    forms = detectForms(doc, { host: "ro.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].usernameField?.id).toBe("u");
    expect(forms[0].passwordField?.id).toBe("p");

    // 4. Rails user[name] with Chinese "姓名" is skipped in favor of user[username], and Russian nickname is picked
    doc = mount(`
      <form>
        <h1>立即注册</h1>
        <input id="user_name" type="text" name="user[name]" placeholder="姓名" />
        <input id="user_username" type="text" name="user[username]" placeholder="个人空间地址" />
        <input id="user_pw" type="password" name="user[password]" />
        <button type="submit">立即注册</button>
      </form>
    `);
    forms = detectForms(doc, { host: "gitee.example.cn" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("signup");
    expect(forms[0].usernameField?.id).toBe("user_username");

    doc = mount(`
      <form>
        <h1>Зарегистрироваться</h1>
        <input id="nick" type="text" name="name" placeholder="Имя или ник" />
        <input id="em" type="text" name="email" inputmode="email" placeholder="Почта" />
        <input id="pw" type="password" name="password" placeholder="Пароль" />
        <button type="submit">Зарегистрироваться</button>
      </form>
    `);
    forms = detectForms(doc, { host: "funpay.example.ru" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("signup");
    expect(forms[0].usernameField?.id).toBe("nick");

    // 5. Text input with own name/placeholder "email" is not hijacked as otp-single by nearby verification-code text
    doc = mount(`
      <form>
        <label for="em">Email <span>Email verification code</span></label>
        <input id="em" type="text" name="email" placeholder="Email" />
        <input id="pw" type="password" name="password" placeholder="Password" />
        <button type="submit">Log in</button>
      </form>
    `);
    forms = detectForms(doc, { host: "sejda.example.com" });
    expect(forms).toHaveLength(1);
    expect(forms[0].intent).toBe("login-standard");
    expect(forms[0].emailField?.id).toBe("em");
    expect(forms[0].totpField).toBeUndefined();

    // 6. Subscribe-wrap / has-subscription containers without passwords are rejected
    doc = mount(`
      <form class="wp-block-form has-subscription">
        <input id="sub" type="email" name="email" placeholder="Email Address" />
        <button type="submit">Sign up</button>
      </form>
    `);
    expect(detectForms(doc, { host: "news.example.org" })).toHaveLength(0);
  });
});
