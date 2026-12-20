import { describe, expect, it } from "vitest";
import { detectForms } from "../../src/content/detector/classifier";
import { assignExtraFields, fillCard, fillFormCredentials, formatExpiry } from "../../src/content/filler";
import type { CardData } from "../../src/shared/types";

function mount(html: string): Document {
  document.body.innerHTML = html;
  return document;
}

const value = (id: string) => (document.getElementById(id) as HTMLInputElement | HTMLSelectElement).value;

const card: CardData = {
  holder: "TARO YAMADA",
  number: "4111111111111111",
  last4: "1111",
  expMonth: "03",
  expYear: "2031",
  cvv: "123",
  brand: "visa",
};

describe("phone number logins", () => {
  it("uses a phone field before the password as the username", () => {
    const doc = mount(`<form><h1>ログイン</h1>
      <label for="tel">携帯電話番号</label><input id="tel" type="tel" autocomplete="tel" />
      <label for="pw">パスワード</label><input id="pw" type="password" />
      <button type="submit">ログイン</button></form>`);
    const [form] = detectForms(doc, { host: "x.jp" });
    expect(form.intent).toBe("login-standard");
    expect(form.usernameField?.id).toBe("tel");
    fillFormCredentials(form, { username: "09012345678", password: "pw" });
    expect(value("tel")).toBe("09012345678");
    expect(value("pw")).toBe("pw");
  });

  it("detects a phone-only first step on a sign-in page", () => {
    const doc = mount(`<form><h1>Log in</h1>
      <input id="tel" type="tel" placeholder="Mobile number" />
      <button type="submit">Log in</button></form>`);
    const [form] = detectForms(doc, { host: "x.test" });
    expect(form.intent).toBe("login-multistep-user");
    expect(form.usernameField?.id).toBe("tel");
  });

  it("ignores a phone field in a contact form", () => {
    const doc = mount(`<form><h1>Contact us</h1>
      <input id="tel" type="tel" placeholder="Phone number" />
      <button type="submit">Send</button></form>`);
    expect(detectForms(doc, { host: "x.test" })).toHaveLength(0);
  });
});

describe("logins with more fields", () => {
  it("fills a branch number from the entry's custom field", () => {
    const doc = mount(`<form><h1>ログイン</h1>
      <label for="br">店番号</label><input id="br" type="text" />
      <label for="ac">口座番号</label><input id="ac" type="text" />
      <label for="pw">ログインパスワード</label><input id="pw" type="password" />
      <button type="submit">ログイン</button></form>`);
    const [form] = detectForms(doc, { host: "bank.jp" });
    expect(form.usernameField?.id).toBe("ac");
    expect(form.extraFields?.map((x) => x.element.id)).toEqual(["br"]);
    fillFormCredentials(form, {
      username: "1234567",
      password: "secret",
      customFields: [{ name: "支店番号", value: "001" }],
    });
    expect([value("br"), value("ac"), value("pw")]).toEqual(["001", "1234567", "secret"]);
  });

  it("gives the guessed username box to a custom field with exactly its label", () => {
    const doc = mount(`<form><h1>ログイン</h1>
      <label for="ac">口座番号</label><input id="ac" type="text" />
      <label for="pw">パスワード</label><input id="pw" type="password" />
      <button type="submit">ログイン</button></form>`);
    const [form] = detectForms(doc, { host: "bank.jp" });
    fillFormCredentials(form, {
      username: "C-998877",
      password: "secret",
      customFields: [{ name: "口座番号", value: "7654321" }],
    });
    expect(value("ac")).toBe("7654321");
  });

  it("treats password + PIN on a sign-in page as a login, not a sign-up", () => {
    const doc = mount(`<form><h1>ログイン</h1>
      <label for="u">ユーザーID</label><input id="u" type="text" />
      <label for="pw">ログインパスワード</label><input id="pw" type="password" />
      <label for="pin">暗証番号</label><input id="pin" type="password" />
      <button type="submit">ログイン</button></form>`);
    const [form] = detectForms(doc, { host: "broker.jp" });
    expect(form.intent).toBe("login-standard");
    expect(form.passwordField?.id).toBe("pw");
    fillFormCredentials(form, { username: "u1", password: "p1", customFields: [{ name: "PIN", value: "4321" }] });
    expect([value("u"), value("pw"), value("pin")]).toEqual(["u1", "p1", "4321"]);
  });

  it("still sees password + confirmation as a sign-up", () => {
    const doc = mount(`<form><h1>Create account</h1>
      <input id="e" type="email" /><input id="p1" type="password" /><input id="p2" type="password" placeholder="Confirm password" />
      <button type="submit">Sign up</button></form>`);
    expect(detectForms(doc, { host: "x.test" })[0].intent).toBe("signup");
  });

  it("matches loosely, prefers mapped inputs and sends KPH: fields to the rest in order", () => {
    mount(`<input id="a" placeholder="お客さま番号"><input id="b" name="q1"><input id="c" name="q2">`);
    const el = (id: string) => document.getElementById(id) as HTMLInputElement;
    const out = assignExtraFields(
      [
        { element: el("a"), signals: "お客さま番号" },
        { element: el("b"), signals: "q1" },
        { element: el("c"), signals: "q2", mappedField: "合言葉" },
      ],
      [
        { name: "KPH: second", value: "S" },
        { name: "顧客番号", value: "C1" },
        { name: "合言葉", value: "ANSWER" },
      ],
    );
    expect(out.get(el("a"))).toBe("C1");
    expect(out.get(el("c"))).toBe("ANSWER");
    expect(out.get(el("b"))).toBe("S");
  });
});

describe("payment cards", () => {
  it("detects a Japanese checkout with expiry selects and fills it", () => {
    const year = new Date().getFullYear();
    const years = Array.from({ length: 11 }, (_, i) => `<option value="${year + i}">${year + i}年</option>`).join("");
    const months = Array.from({ length: 12 }, (_, i) => `<option value="${String(i + 1).padStart(2, "0")}">${i + 1}月</option>`).join("");
    const doc = mount(`<form><h2>お支払い</h2>
      <label for="no">カード番号</label><input id="no" name="cardno" maxlength="16" />
      <label>有効期限</label><select id="mm" name="expire_month"><option value="">--</option>${months}</select>
      <select id="yy" name="expire_year"><option value="">--</option>${years}</select>
      <label for="cvc">セキュリティコード</label><input id="cvc" name="securitycode" />
      <label for="name">カード名義人</label><input id="name" name="holdername" />
      <button type="submit">注文を確定する</button></form>`);
    const [form] = detectForms(doc, { host: "shop.jp" });
    expect(form.intent).toBe("credit-card");
    expect(form.cardFields?.number?.id).toBe("no");
    expect(form.cardFields?.expMonth?.id).toBe("mm");
    expect(form.cardFields?.expYear?.id).toBe("yy");
    expect(form.cardFields?.csc?.id).toBe("cvc");
    expect(form.cardFields?.name?.id).toBe("name");
    expect(form.fields.find((f) => f.element.id === "no")?.kind).toBe("cc-number");
    fillCard(form.cardFields!, { ...card, expYear: String(year + 5) });
    expect([value("no"), value("mm"), value("yy"), value("cvc"), value("name")])
      .toEqual(["4111111111111111", "03", String(year + 5), "123", "TARO YAMADA"]);
  });

  it("detects single-field payment frames by autocomplete", () => {
    const doc = mount(`<div><input id="exp" name="exp-date" autocomplete="cc-exp" placeholder="MM / YY" /></div>`);
    const [form] = detectForms(doc, { host: "js.stripe.com" });
    expect(form.intent).toBe("credit-card");
    expect(form.cardFields?.exp?.id).toBe("exp");
    fillCard(form.cardFields!, card);
    expect(value("exp")).toBe("03 / 31");
  });

  it("splits the number over four boxes", () => {
    const doc = mount(`<form><label for="n1">カード番号</label>
      <input id="n1" maxlength="4"><input id="n2" maxlength="4"><input id="n3" maxlength="4"><input id="n4" maxlength="4">
      <input id="cvv" name="cvv"></form>`);
    const [form] = detectForms(doc, { host: "shop.jp" });
    expect(form.cardFields?.numberParts?.map((el) => el.id)).toEqual(["n1", "n2", "n3", "n4"]);
    fillCard(form.cardFields!, card);
    expect(["n1", "n2", "n3", "n4"].map(value)).toEqual(["4111", "1111", "1111", "1111"]);
    expect(value("cvv")).toBe("123");
  });

  it("keeps card-number sign-ins as logins", () => {
    const doc = mount(`<form><h1>会員ログイン</h1>
      <label for="no">カード番号</label><input id="no" />
      <label for="pw">パスワード</label><input id="pw" type="password" />
      <button type="submit">ログイン</button></form>`);
    const [form] = detectForms(doc, { host: "card.jp" });
    expect(form.intent).toBe("login-standard");
    expect(form.usernameField?.id).toBe("no");
    expect(form.cardFields).toBeUndefined();
  });

  it("leaves a one-time-code 'security code' alone", () => {
    const doc = mount(`<form><h1>本人確認</h1><label for="c">セキュリティコード</label><input id="c" /><button>次へ</button></form>`);
    const [form] = detectForms(doc, { host: "bank.jp" });
    expect(form.intent).toBe("totp-single");
  });

  it("formats combined expiries the way the field asks", () => {
    const input = document.createElement("input");
    expect(formatExpiry(input, "03", "2031")).toBe("03/31");
    input.placeholder = "MM/YYYY";
    expect(formatExpiry(input, "03", "2031")).toBe("03/2031");
    input.placeholder = "";
    input.maxLength = 4;
    expect(formatExpiry(input, "03", "2031")).toBe("0331");
  });

  it("ignores birthday selects, omits receipt email fields, and detects split-iframe card frames", () => {
    const year = new Date().getFullYear();
    const months = Array.from({ length: 12 }, (_, i) => `<option value="${String(i + 1).padStart(2, "0")}">${i + 1}</option>`).join("");
    const years = Array.from({ length: 10 }, (_, i) => `<option value="${year + i}">${year + i}</option>`).join("");

    // Split parent frame: cardholder + expiry selects + birthday select + receipt email (number & CVV live in iframes)
    const doc = mount(`<form>
      <input id="donor-email" type="email" autocomplete="email" />
      <select id="bday-m" autocomplete="bday-month">${months}</select>
      <input id="owner" name="payment[credit_card_owner]" />
      <select id="exp-m" autocomplete="cc-exp-month">${months}</select>
      <select id="exp-y" autocomplete="cc-exp-year">${years}</select>
      <button type="submit">Donate</button>
    </form>`);
    const [parentForm] = detectForms(doc, { host: "donate.example.de" });
    expect(parentForm.intent).toBe("credit-card");
    expect(parentForm.cardFields?.name?.id).toBe("owner");
    expect(parentForm.cardFields?.expMonth?.id).toBe("exp-m");
    expect(parentForm.cardFields?.expYear?.id).toBe("exp-y");
    expect(parentForm.emailField).toBeUndefined();
    expect(parentForm.fields.some((f) => f.element.id === "donor-email")).toBe(false);

    // Standalone CVV hosted iframe
    const cvcDoc = mount(`<input id="cvc" name="cvc" type="tel" maxlength="4" />`);
    const [cvcForm] = detectForms(cvcDoc, { host: "pay.example.de" });
    expect(cvcForm.intent).toBe("credit-card");
    expect(cvcForm.cardFields?.csc?.id).toBe("cvc");
  });
});
