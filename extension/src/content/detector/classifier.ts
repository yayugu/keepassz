import type { CardFieldKind, CustomFieldMapping, FieldKind, FormIntent } from "../../shared/types";
import { type CardDetection, type CardFields, detectCardFields } from "./card";
import {
  collectFieldsDeep,
  computeFieldSelector,
  type ContainerContextText,
  containsDeep,
  findLogicalContainer,
  type FormControl,
  getAccessibleElementText,
  getContainerContextText,
  isElementVisible,
  querySelectorAllDeep,
} from "./dom";
import { autocompleteTokens, fieldSignalsText, inputType } from "./signals";

export { fieldSignalsText, normalizeSignalText } from "./signals";
export type { CardFields } from "./card";

export interface ClassifiedField {
  element: HTMLInputElement;
  kind: FieldKind;
  confidence: number;
  selector: string;
}

export interface ExtraField {
  element: HTMLInputElement;
  signals: string;
  mappedField?: string;
}

export interface DetectedForm {
  id: string;
  container: Element;
  intent: FormIntent;
  usernameField?: HTMLInputElement;
  isUsernameGuessedByPosition?: boolean;
  emailField?: HTMLInputElement;
  passwordField?: HTMLInputElement;
  newPasswordField?: HTMLInputElement;
  confirmPasswordField?: HTMLInputElement;
  totpField?: HTMLInputElement;
  totpSplitFields?: HTMLInputElement[];
  extraFields?: ExtraField[];
  cardFields?: CardFields;
  submitElement?: HTMLElement;
  fields: ClassifiedField[];
}

export interface DetectOptions {
  host?: string;
  customMapping?: CustomFieldMapping;
}

const SUPPORTED_INPUT_TYPES = new Set(["text", "email", "password", "tel", "number", ""]);
const TEXT_OR_NUMERIC_INPUT_TYPES = new Set(["text", "tel", "number", ""]);
const EXTRA_INPUT_TYPES = new Set(["text", "tel", "number", "password", ""]);

const SPLIT_OTP_MIN_DIGITS = 4;
const SPLIT_OTP_MAX_DIGITS = 8;
const SPLIT_OTP_MAX_BOX_WIDTH = 56;
const MAX_SPA_SUBMIT_ANCESTOR_DEPTH = 3;

// Excludes "country code" (e.g. "Email/Phone (without country code)") from matching `country`.
const HARD_NEGATIVE_RE =
  /\b(search|query|keyword|filter|coupon|promo|voucher|discount|giftcard|zip|postal|postcode|pincode|fax|amount|price|qty|quantity|comment|message|subject|captcha|cvv|cvc|card[-_ ]?number|expir|street|city|state|country(?!\s*code)|first[-_ ]?name|last[-_ ]?name|newsletter)\b|検索|キーワード|絞り込み|クーポン|プロモ|郵便番号|金額|数量|コメント|お問い合わせ|住所|氏名|フリガナ|カード番号|セキュリティコード|상태\s*메시지|메시지/i;

const OTP_DISQUALIFIER_RE =
  /\b(captcha|zip|postal|postcode|pincode|coupon|promo|voucher|discount|giftcard|cvv|cvc|card[-_ ]?number)\b|郵便番号|クーポン|プロモ|カード番号/i;

const DATE_TIME_NEGATIVE_RE =
  /\b(date|time|departure|arrival|return[-_ ]?date|calendar|birth|bday|dob|orario|andata|ritorno)\b|日付|時刻|生年月日/i;

const ADDRESS_NEGATIVE_RE = /\baddress\b/i;
const EMAIL_ADDRESS_PHRASE_RE = /\b(e[-_ ]?mail|mail)[-_\s]+address\b/gi;
const PHONE_NEGATIVE_RE =
  /\b(phone|mobile|cell|telefon|téléphone|teléfono|telefono|telefoon|telefonnummer|cep\s*telefonu)\b|電話番号|携帯|휴대폰|전화번호|手机|手機/i;

const SEARCH_ATTR_RE =
  /(^|[-_ ])(search|srch)([-_ ]|$)|search[-_]?input|search[-_]?box|search[-_]?query/;

const NEGATIVE_AC_TOKENS = new Set([
  "street-address",
  "address-line1",
  "address-line2",
  "address-line3",
  "address-level1",
  "address-level2",
  "address-level3",
  "address-level4",
  "postal-code",
  "country",
  "country-name",
  "given-name",
  "additional-name",
  "family-name",
  "cc-name",
  "cc-given-name",
  "cc-family-name",
  "cc-number",
  "cc-exp",
  "cc-exp-month",
  "cc-exp-year",
  "cc-csc",
  "cc-type",
  "bday",
  "bday-day",
  "bday-month",
  "bday-year",
]);

// JS \b is ASCII-only; keep non-ASCII terms outside \b(...) so they match.
const USERNAME_RE =
  /\b(user[-_ ]?name|user[-_ ]?id|userid|login[-_ ]?id|loginid|login|account|acct|member[-_ ]?id|handle|identifier|uid|uname|screen[-_ ]?name|screenname|e[-_ ]?mail|emailaddress|mailaddress|mail|benutzername|zugangsnummer|anmeldename|kundennummer|identifiant|courriel|usuario|utente|nome\s+utente|gebruikersnaam|inlognaam|uzytkownik|anvandarnamn|kullanici\s*adi|e[-_ ]?posta|eposta|e[-_ ]?post|epost|correo|brugernavn|brukernavn|nama\s+pengguna|nume\s+utilizator)\b|usuário|użytkownik|användarnamn|kullanıcı\s*adı|uživatelské\s+jméno|felhasználónév|käyttäjätunnus|sähköposti|tên\s+đăng\s+nhập|логин|почта|имя\s+пользователя|имя\s+ящика|логін|ім['’]я\s+користувача|електронна\s+пошта|όνομα\s+χρήστη|اسم\s+المستخدم|البريد\s+الإلكتروني|نام\s+کاربری|ایمیل|שם\s+משתמש|אימייל|उपयोगकर्ता\s+नाम|ईमेल|ชื่อผู้ใช้|อีเมล|ユーザー名|ユーザ名|ユーザーid|ユーザid|ログインid|ログイン名|会員id|アカウント|メールアドレス|eメール|メール|아이디|이메일|계정|账号|帳號|帐户|帳戶|用户名|用戶名|使用者名稱|邮箱|郵箱|电子邮箱|電子郵件|電郵|お客さま番号|お客様番号|okyakusama/i;

const STRONG_IDENTIFIER_RE =
  /\b(user[-_ ]?name|user[-_ ]?id|userid|login[-_ ]?id|loginid|login|member[-_ ]?id|screen[-_ ]?name|screenname|e[-_ ]?mail|emailaddress|mailaddress|mail|benutzername|zugangsnummer|identifiant|courriel|usuario|utente|gebruikersnaam|e[-_ ]?posta|eposta|e[-_ ]?post|epost|correo|brugernavn|brukernavn|nama\s+pengguna|nume\s+utilizator)\b|usuário|użytkownik|användarnamn|kullanıcı|uživatelské\s+jméno|felhasználónév|käyttäjätunnus|sähköposti|tên\s+đăng\s+nhập|логин|почта|имя\s+ящика|логін|електронна\s+пошта|όνομα\s+χρήστη|اسم\s+المستخدم|البريد\s+الإلكتروني|نام\s+کاربری|ایمیل|שם\s+משתמש|אימייל|उपयोगकर्ता\s+नाम|ईमेल|ชื่อผู้ใช้|อีเมล|ユーザー名|ユーザ名|ユーザーid|ユーザid|ログインid|会員id|メールアドレス|eメール|メール|아이디|이메일|账号|帳號|帐户|帳戶|用户名|用戶名|邮箱|郵箱|电子邮箱|電子郵件/i;

const EXPLICIT_USERNAME_ATTR_RE =
  /\b(user[-_ ]?name|user[-_ ]?id|userid|ouser[-_ ]?id|login[-_ ]?id|loginid|member[-_ ]?id|j[-_ ]?username\d*|screen[-_ ]?name|screenname|uname|uid|handle|acct|account)\b/i;

const EMAIL_RE =
  /\b(e[-_ ]?mail|emailaddress|mailaddress|mail|correo|e[-_ ]?post|epost|adresse\s+électronique)\b|メールアドレス|eメール|メール/i;

const CONFIRM_EMAIL_RE =
  /\b(confirm|retype|repeat|re[-_ ]?enter|verify)[-_\s]*(e[-_ ]?mail|mail)|\b(e[-_ ]?mail|mail)[-_\s]*(confirm|again|repeat|verify|2)\b|メールアドレス.*確認/i;

const FULL_NAME_LABEL_RE =
  /\b(your\s+name|full\s+name|real\s+name|first\s+and\s+last\s+name|vor[- ]?und\s+nachname|nom\s+complet|nombre\s+completo|nome\s+completo|volledige\s+naam)\b|姓名|お名前|성명/i;

const SIGNUP_NICKNAME_RE =
  /\b(nick[-_ ]?name|screen[-_ ]?name|screenname)\b|ニックネーム|ник(нейм)?|昵称|暱稱|닉네임/i;

const PASSWORD_WORD_RE =
  /\b(pass\w*|pswd|pwd|pw|pin|mot\s+de\s+passe|contrase[nñ]a|senha|wachtwoord|has[lł]o|l[oö]senord|sifre|parola|heslo|jelsz[oó]|salasana|adgangskode|passord|kata\s+sandi|kata\s+laluan)\b|şifre|parolă|mật\s+khẩu|пароль|κωδικός|كلمة\s+المرور|رمز\s+عبور|סיסמה|पासवर्ड|รหัสผ่าน|パスワード|비밀번호|密码|密碼/i;

const NEW_PW_RE =
  /\b(new[-_ ]?pass\w*|pass\w*[-_ ]?new|create[-_ ]?(a[-_ ]?)?pass\w*|choose[-_ ]?(a[-_ ]?)?pass\w*|set[-_ ]?(a[-_ ]?)?pass\w*|signup[-_ ]?pass\w*|register[-_ ]?pass\w*|registration[-_ ]?(form[-_ ]?)?pass\w*|neues\s+passwort|nouveau\s+mot\s+de\s+passe|nueva\s+contrase[nñ]a|nuova\s+password|nova\s+senha|nieuw\s+wachtwoord|nowe\s+has[lł]o|nytt\s+l[oö]senord|yeni\s+[sş]ifre)\b|новый\s+пароль|новий\s+пароль|新しいパスワード|新規パスワード|새\s*비밀번호|新密码|新密碼/i;

const CONFIRM_PW_RE =
  /\b(confirm|re[-_ ]?enter|retype|repeat|verify|again|pass\w*2|pw2|repass\w*|rptpass\w*|wiederholen|best[aä]tigen|confirmer|confirmar|repetir|conferma|herhaal|powt[oó]rz|potwierdz|bekr[aä]fta|tekrar|onayla)\b|potwierdź|повторите|подтвердите|повторіть|підтвердіть|確認|再入力|もう一度|확인|确认密码|確認密碼|再次输入|再次輸入/i;

const CURRENT_PW_RE =
  /\b(current[-_ ]?pass\w*|old[-_ ]?pass\w*|existing[-_ ]?pass\w*)\b|現在のパスワード|旧パスワード|현재\s*비밀번호|当前密码|目前密碼/i;

const OTP_RE =
  /\b(otp|totp|2fa|mfa|two[-_ ]?factor|auth[-_ ]?code|verif(y|ication)[-_ ]?code|one[-_ ]?time|security[-_ ]?code|passcode|token|pin[-_ ]?code)\b|ワンタイム|認証コード|確認コード|二段階|2段階|セキュリティコード|رمز\s+التحقق|کد\s+تایید|קוד\s+אימות|รหัสยืนยัน|mã\s+xác\s+nhận/i;

const STRONG_LOGIN_CONTEXT_RE =
  /\b(sign[-_ ]?in|log[-_ ]?in|signin|login|authenticate|anmelden|einloggen|se\s+connecter|connexion|s['’]identifier|iniciar?\s+sesi[oó]n|entrar|entra|acceder|ingresar|accedi|fazer\s+login|acessar|inloggen|aanmelden|zaloguj|logowanie|logga\s+in|log\s+ind|logg\s+inn|kirjaudu|giris(\s+yap)?|oturum\s+ac|masuk|log\s+masuk|autentificare|conectare|bejelentkez[eé]s|bel[eé]p[eé]s)\b|giriş(\s+yap)?|oturum\s+aç|přihlásit|přihlášení|conectează|đăng\s+nhập|войти|вход|увійти|вхід|σύνδεση|είσοδος|تسجيل\s+الدخول|دخول|ورود|כניסה|התחברות|साइन\s+इन|लॉग\s+इन|เข้าสู่ระบบ|ログイン|サインイン|로그인|登录|登入/i;

const LOGIN_CONTEXT_RE =
  /\b(sign[-_ ]?in|log[-_ ]?in|signin|login|authenticate|continue|next|proceed|anmelden|einloggen|weiter|fortfahren|se\s+connecter|connexion|s['’]identifier|continuer|suivant|iniciar?\s+sesi[oó]n|entrar|entra|acceder|ingresar|siguiente|continuar|accedi|avanti|continua|fazer\s+login|acessar|avan[cç]ar|pr[oó]ximo|inloggen|aanmelden|volgende|doorgaan|verder|zaloguj|logowanie|dalej|kontynuuj|logga\s+in|n[aä]sta|forts[aä]tt|log\s+ind|logg\s+inn|neste|fortsett|kirjaudu|seuraava|jatka|giris(\s+yap)?|oturum\s+ac|devam(\s+et)?|ileri|masuk|log\s+masuk|berikutnya|seterusnya|lanjutkan|autentificare|conectare|bejelentkez[eé]s|bel[eé]p[eé]s|tov[aá]bb|folytat[aá]s)\b|continúa|næste|fortsæt|přihlásit|přihlášení|další|pokračovat|conectează|înainte|continuă|giriş(\s+yap)?|oturum\s+aç|đăng\s+nhập|tiếp\s+theo|tiếp\s+tục|войти|вход|далее|продолжить|увійти|вхід|далі|продовжити|σύνδεση|είσοδος|επόμενο|συνέχεια|تسجيل\s+الدخول|دخول|التالي|متابعة|ورود|بعدی|ادامه|כניסה|התחברות|הבא|המשך|साइन\s+इन|लॉग\s+इन|अगला|आगे\s+बढ़ें|जारी\s+रखें|เข้าสู่ระบบ|ถัดไป|ดำเนินการต่อ|ログイン|サインイン|次へ|次に進む|続ける|続行|進む|로그인|다음|계속|登录|登入|下一步|继续|繼續/i;

const SIGNUP_CONTEXT_RE =
  /\b(sign[-_ ]?up|signup|register|create[-_ ]?(an?[-_ ]?|my[-_ ]?|your[-_ ]?)?(free[-_ ]?)?account|join|get[-_ ]?started|registrieren|konto\s+erstellen|s['’]inscrire|inscription|cr[eé]er\s+un\s+compte|registrarse|reg[ií]strate|crear\s+(una\s+)?cuenta|registrati|iscriviti|crea\s+(un\s+)?(account|profilo)|cadastrar|cadastre-se|criar\s+(uma\s+)?conta|registrar|registreren|account\s+aanmaken|maak\s+(een\s+)?account\s+aan|zarejestruj|rejestracja|utw[oó]rz\s+konto|zaloz\s+konto|registrera|skapa\s+(ett\s+)?konto|bli\s+medlem|opret\s+konto|registrer|rekister[oö]idy|luo\s+tili|kay[iı]t\s+ol|uye\s+ol|hesap\s+olu[sş]tur|daftar|regisztr[aá]ci[oó]|registrace|registrovat)\b|załóż\s+konto|üye\s+ol|înregistrare|đăng\s+ký|регистрация|зарегистрироваться|создать\s+аккаунт|реєстрація|зареєструватися|εγγραφή|إنشاء\s+حساب|تسجيل(?!\s+الدخول)|ثبت\s*نام|הרשמה|साइन\s+अप|पंजीकरण|สมัครสมาชิก|新規登録|新規作成|アカウントを作成|アカウント作成|アカウント登録|会員登録|新規会員登録|無料で始める|はじめる|始める|登録する|회원가입|가입하기|계정\s*만들기|注册|註冊|创建.*帐[户号]|创建.*账[户号]|建立帳號/i;

const CHANGE_PW_CONTEXT_RE =
  /\b(change[-_ ]?pass\w*|update[-_ ]?pass\w*|reset[-_ ]?pass\w*|passwort\s+[aä]ndern|passwort\s+zur[uü]cksetzen|changer\s+le\s+mot\s+de\s+passe|modifier\s+le\s+mot\s+de\s+passe|cambiar\s+contrase[nñ]a|cambia\s+password|alterar\s+senha|wachtwoord\s+wijzigen|zmie[nń]\s+has[lł]o|byt\s+l[oö]senord|sifre\s+de[gğ]i[sş]tir)\b|şifre\s+değiştir|сменить\s+пароль|изменить\s+пароль|змінити\s+пароль|đổi\s+mật\s+khẩu|パスワード変更|パスワードを再設定|パスワードの更新|パスワード再設定|비밀번호\s*변경|修改密码|更改密码|重置密码|變更密碼|重設密碼/i;

const SEARCH_SUBMIT_RE =
  /^\s*(search|find|finden|suchen|chercher|rechercher|buscar|cerca|zoeken|szukaj|s[oö]k|ara|найти|поиск|검색|搜索|搜尋|検索)\s*$/i;

const NON_LOGIN_FORM_META_RE =
  /\b(newsletter|mc4wp|mktoform|hsform|hs-form|wpcf7|forgot|pwreset|password[-_ ]?reset|reset[-_ ]?password|recover|srch|search[-_ ]?form|contact[-_ ]?form|feedback)\b|メルマガ|メールマガジン|ニュースレター|購読|订阅|訂閱|뉴스레터/i;

const FORGOT_PW_TEXT_RE =
  /\b(forgot(\s+your)?\s+pass\w*|reset(\s+your)?\s+pass\w*|recover(\s+your)?\s+(account|pass\w*)|lost\s+pass\w*|passwort\s+vergessen|mot\s+de\s+passe\s+oubli[eé]|olvid[eé]\s+.*contrase[nñ]a|password\s+dimenticata|esqueci\s+.*senha|wachtwoord\s+vergeten|nie\s+pami[eę]tam\s+has[lł]a|gl[oö]mt\s+l[oö]senord|sifremi\s+unuttum)\b|şifremi\s+unuttum|забыли\s+пароль|パスワードを忘れ|パスワード再発行|パスワード再設定|비밀번호\s*찾기|忘记密码|忘記密碼/i;

const EXCLUDED_SUBMIT_ACTION_RE =
  /\b(google|apple|facebook|github|gitlab|microsoft|twitter|amazon|yahoo|line|wechat|weibo|kakao|naver|discord|slack|sso|passkey|qr\s*code|forgot|help|info|information|cancel|back|dismiss|close|cookie|privacy|terms|settings|preferences|toggle|show|hide|requirements?|discourse\s+id|problem|trouble|issue)\b|ヘルプ|忘れた|お忘れ|パスワードを表示|キャンセル|戻る|QR|アプリでログイン|拒否|同意|Cookie|問題|问题|困り|نسيت|فراموش|ลืม|याद\s+नहीं|[?？؟]\s*$/i;

const EXCLUDED_SUBMIT_META_RE =
  /\b(google|apple|facebook|github|sso|passkey|forgot|cookie|dismiss|close|toggle|cancel|problem|modalbtn|tab-\d+)\b|js-modal/i;

const GENERIC_SUBMIT_BTN_RE =
  /^\s*(submit|envoyer|enviar|invia|absenden|versturen|skicka|отправить|送信|確認画面へ|제출|提交)\s*$/i;

const NEWSLETTER_META_RE =
  /\b(newsletter|mailing[-_ ]?list|unsubscribe|subscribe[-_ ]?(form|wrap|box|widget|section|container|bar|block|banner)|has[-_ ]?subscription|footersubscribe|footersubemail)\b|newsletter|email[-_]?opt[-_]?in|opt[-_]?in[-_]?email|mailing[-_]?list|メルマガ|メールマガジン|ニュースレター|購読/i;

const NEWSLETTER_TEXT_RE =
  /\b(newsletter|mailing[-_ ]?list|unsubscribe)\b|メルマガ|メールマガジン|ニュースレター|購読/i;

const SUBSCRIBE_RE = /\b(subscribe|subscription)\b/i;
const FORGOT_META_RE = /\b(forgot|pwreset|password[-_ ]?reset)\b/i;
const EXPLICIT_REGISTER_RE = /\b(register|registration|create[-_ ]?(an?[-_ ]?)?account|sign[-_ ]?up|signup)\b/i;
const LEAD_GEN_FIELD_RE =
  /\b(first[-_ ]?name|last[-_ ]?name|given[-_ ]?name|family[-_ ]?name|company|organization|job[-_ ]?title|your\s+name)\b/i;

type NegativeReason = "hard" | "address" | "phone" | null;

function negativeReason(type: string, acTokens: string[], sig: string): NegativeReason {
  if (acTokens.some((tok) => NEGATIVE_AC_TOKENS.has(tok))) return "hard";
  if (HARD_NEGATIVE_RE.test(sig)) return "hard";

  const isExplicitEmail = type === "email" || acTokens.includes("email");
  const sigWithoutEmailAddr = sig.replace(EMAIL_ADDRESS_PHRASE_RE, " ");
  if (ADDRESS_NEGATIVE_RE.test(sigWithoutEmailAddr) && !isExplicitEmail) {
    return "address";
  }

  const hasPhoneSignal =
    PHONE_NEGATIVE_RE.test(sig) || acTokens.some((tok) => tok === "tel" || tok.startsWith("tel-"));
  if (hasPhoneSignal && !isExplicitEmail && !STRONG_IDENTIFIER_RE.test(sig)) {
    return "phone";
  }

  return null;
}

function isSearchContext(input: HTMLInputElement): boolean {
  const type = inputType(input);
  if (type === "search" || input.getAttribute("role") === "searchbox") return true;
  const ac = (input.getAttribute("autocomplete") ?? "").toLowerCase();
  if (type === "email" || ac.includes("email") || ac.includes("username")) {
    return false;
  }
  const rawName = (input.getAttribute("name") ?? "").toLowerCase();
  const rawId = (input.getAttribute("id") ?? "").toLowerCase();
  if (type !== "password" && SEARCH_ATTR_RE.test(`${rawName} ${rawId}`)) {
    return true;
  }
  if (input.closest("[role='search'], header nav, nav")) {
    if (type === "password") return false;
    return !USERNAME_RE.test(fieldSignalsText(input));
  }
  return false;
}

function isFullNameField(input: HTMLInputElement, sig: string): boolean {
  const rawName = (input.getAttribute("name") ?? "").toLowerCase();
  const rawId = (input.getAttribute("id") ?? "").toLowerCase();
  // Rails/PHP user[name] generates id="user_name"; check [name] + full-name label before username tokens.
  if (/\[name\]$/.test(rawName) && !/username/.test(rawId) && FULL_NAME_LABEL_RE.test(sig)) {
    return true;
  }
  const hasExplicitUserToken =
    EXPLICIT_USERNAME_ATTR_RE.test(rawName) || EXPLICIT_USERNAME_ATTR_RE.test(rawId);
  if (hasExplicitUserToken) return false;
  return /[-_]name([-_]|$)/.test(rawId) && !/username/.test(rawId) && FULL_NAME_LABEL_RE.test(sig);
}

function classifyByAutocomplete(
  input: HTMLInputElement,
  type: string,
  acTokens: string[],
  sig: string,
  selector: string,
): ClassifiedField | null {
  if (acTokens.includes("one-time-code")) {
    if (!isSearchContext(input) && !HARD_NEGATIVE_RE.test(sig) && !DATE_TIME_NEGATIVE_RE.test(sig)) {
      const kind = input.maxLength === 1 ? "otp-digit" : "otp-single";
      return { element: input, kind, confidence: 0.98, selector };
    }
  }
  // Sites put autocomplete="new-password" on text search/honeypot inputs; honor password tokens only on type="password".
  if (type === "password" && acTokens.includes("new-password")) {
    const kind = CONFIRM_PW_RE.test(sig) ? "confirm-password" : "new-password";
    return { element: input, kind, confidence: 0.97, selector };
  }
  if (type === "password" && acTokens.includes("current-password")) {
    return { element: input, kind: "current-password", confidence: 0.97, selector };
  }
  if (acTokens.includes("username") && !isSearchContext(input) && !HARD_NEGATIVE_RE.test(sig)) {
    return { element: input, kind: "username", confidence: 0.96, selector };
  }
  return null;
}

function classifyPasswordInput(
  input: HTMLInputElement,
  sig: string,
  selector: string,
): ClassifiedField {
  if (CONFIRM_PW_RE.test(sig)) {
    return { element: input, kind: "confirm-password", confidence: 0.9, selector };
  }
  if (NEW_PW_RE.test(sig)) {
    return { element: input, kind: "new-password", confidence: 0.9, selector };
  }
  if (CURRENT_PW_RE.test(sig)) {
    return { element: input, kind: "current-password", confidence: 0.92, selector };
  }
  return { element: input, kind: "current-password", confidence: 0.85, selector };
}

function isOtpSignalField(
  input: HTMLInputElement,
  type: string,
  acTokens: string[],
  sig: string,
): boolean {
  if (type === "email" || acTokens.includes("email")) return false;
  const ownMeta = `${input.getAttribute("name") ?? ""} ${input.getAttribute("id") ?? ""} ${input.getAttribute("placeholder") ?? ""}`;
  const ownSaysEmail = EMAIL_RE.test(ownMeta) && !OTP_RE.test(ownMeta);
  return (
    !ownSaysEmail &&
    !OTP_DISQUALIFIER_RE.test(sig) &&
    OTP_RE.test(sig) &&
    !DATE_TIME_NEGATIVE_RE.test(sig)
  );
}

export function classifyField(input: HTMLInputElement): ClassifiedField {
  const selector = computeFieldSelector(input);
  const type = inputType(input);
  const acTokens = autocompleteTokens(input);
  const sig = fieldSignalsText(input);
  const inputMode = (input.getAttribute("inputmode") ?? "").toLowerCase();

  const byAc = classifyByAutocomplete(input, type, acTokens, sig, selector);
  if (byAc) return byAc;

  if (type === "password") {
    return classifyPasswordInput(input, sig, selector);
  }

  if (!SUPPORTED_INPUT_TYPES.has(type) || isSearchContext(input)) {
    return { element: input, kind: "other", confidence: 0, selector };
  }

  // Check OTP signals before phone negative checks since tel/numeric inputs overlap.
  if (isOtpSignalField(input, type, acTokens, sig)) {
    const kind = input.maxLength === 1 ? "otp-digit" : "otp-single";
    return { element: input, kind, confidence: 0.88, selector };
  }

  if (negativeReason(type, acTokens, sig) || CONFIRM_EMAIL_RE.test(sig) || isFullNameField(input, sig)) {
    return { element: input, kind: "other", confidence: 0, selector };
  }

  if (type === "email" || acTokens.includes("email") || inputMode === "email") {
    return { element: input, kind: "email", confidence: 0.9, selector };
  }
  if (USERNAME_RE.test(sig)) {
    const kind = EMAIL_RE.test(sig) ? "email" : "username";
    return { element: input, kind, confidence: 0.82, selector };
  }

  if (input.maxLength === 1 && (inputMode === "numeric" || type === "tel" || type === "number" || type === "text")) {
    return { element: input, kind: "otp-digit", confidence: 0.5, selector };
  }

  return { element: input, kind: "other", confidence: 0.1, selector };
}

function isPhoneIdentifier(input: HTMLInputElement): boolean {
  const type = inputType(input);
  if (!TEXT_OR_NUMERIC_INPUT_TYPES.has(type) || isSearchContext(input)) return false;
  return negativeReason(type, autocompleteTokens(input), fieldSignalsText(input)) === "phone";
}

function findSplitOtpGroup(inputs: HTMLInputElement[]): HTMLInputElement[] | undefined {
  const candidates = inputs.filter((el) => {
    if (!TEXT_OR_NUMERIC_INPUT_TYPES.has(inputType(el))) return false;
    if (el.maxLength === 1) return true;
    const rect = el.getBoundingClientRect();
    return (
      rect.width > 0 &&
      rect.width <= SPLIT_OTP_MAX_BOX_WIDTH &&
      el.getAttribute("inputmode") === "numeric"
    );
  });
  return candidates.length >= SPLIT_OTP_MIN_DIGITS && candidates.length <= SPLIT_OTP_MAX_DIGITS
    ? candidates
    : undefined;
}

function isExcludedSubmitCandidate(el: HTMLElement): boolean {
  if (el.getAttribute("role") === "tab" || el.closest("[role='tablist']")) return true;
  const popup = el.getAttribute("aria-haspopup");
  if (popup === "true" || popup === "dialog" || popup === "menu" || popup === "listbox") return true;
  if (EXCLUDED_SUBMIT_ACTION_RE.test(getAccessibleElementText(el))) return true;
  const idCls = `${el.id} ${typeof el.className === "string" ? el.className : ""} ${el.getAttribute("data-testid") ?? ""}`;
  return EXCLUDED_SUBMIT_META_RE.test(idCls);
}

function pickButtonMatchingContainerCue(
  matched: HTMLElement[],
  ctx: ContainerContextText,
): HTMLElement {
  const firstText = elementActionText(matched[0]);
  const cue = `${ctx.firstHeading} ${ctx.containerMeta}`;
  const cueLogin = STRONG_LOGIN_CONTEXT_RE.test(cue) && !SIGNUP_CONTEXT_RE.test(cue);
  const cueSignup = SIGNUP_CONTEXT_RE.test(cue) && !STRONG_LOGIN_CONTEXT_RE.test(cue);

  if (cueLogin && SIGNUP_CONTEXT_RE.test(firstText) && !LOGIN_CONTEXT_RE.test(firstText)) {
    const loginBtn = matched.find((b) => {
      const text = elementActionText(b);
      return LOGIN_CONTEXT_RE.test(text) && !SIGNUP_CONTEXT_RE.test(text);
    });
    if (loginBtn) return loginBtn;
  } else if (cueSignup && STRONG_LOGIN_CONTEXT_RE.test(firstText) && !SIGNUP_CONTEXT_RE.test(firstText)) {
    const signupBtn = matched.find((b) => {
      const text = elementActionText(b);
      return SIGNUP_CONTEXT_RE.test(text) && !STRONG_LOGIN_CONTEXT_RE.test(text);
    });
    if (signupBtn) return signupBtn;
  }
  return matched[0];
}

function findActionButtonInScope(
  scope: Element,
  allowGenericSubmit = false,
  ctx?: ContainerContextText,
): HTMLElement | undefined {
  const btns = querySelectorAllDeep<HTMLElement>(
    scope,
    "button, input[type='submit'], input[type='button'], [role='button']",
  ).filter((el) => isElementVisible(el) && !isExcludedSubmitCandidate(el));

  const matched = btns.filter((b) => {
    const text = elementActionText(b);
    return (
      text.length > 0 &&
      text.length <= 50 &&
      (LOGIN_CONTEXT_RE.test(text) ||
        SIGNUP_CONTEXT_RE.test(text) ||
        CHANGE_PW_CONTEXT_RE.test(text) ||
        (allowGenericSubmit && GENERIC_SUBMIT_BTN_RE.test(text)))
    );
  });
  if (matched.length <= 1 || !ctx) return matched[0];
  return pickButtonMatchingContainerCue(matched, ctx);
}

function collectExplicitSubmitControls(container: Element): HTMLElement[] {
  const explicits: HTMLElement[] = querySelectorAllDeep<HTMLElement>(
    container,
    "button[type='submit'], input[type='submit']",
  );
  if (container instanceof HTMLFormElement && container.id) {
    const root = container.getRootNode() as Document | ShadowRoot;
    const esc =
      typeof CSS !== "undefined" && typeof CSS.escape === "function"
        ? CSS.escape(container.id)
        : container.id.replace(/([^\w-])/g, "\\$1");
    for (const ext of querySelectorAllDeep<HTMLElement>(
      root,
      `button[form="${esc}"], input[type="submit"][form="${esc}"]`,
    )) {
      if (!explicits.includes(ext)) explicits.push(ext);
    }
  }
  return explicits;
}

function findSubmitAnchor(container: Element): HTMLElement | undefined {
  const anchors = querySelectorAllDeep<HTMLAnchorElement>(container, "a").filter(
    (a) => isElementVisible(a) && !isExcludedSubmitCandidate(a),
  );
  return anchors.find((a) => {
    const text = elementActionText(a);
    if (!text || text.length > 40) return false;
    const href = (a.getAttribute("href") ?? "").trim();
    const isActionHref = !href || href.startsWith("#") || href.toLowerCase().startsWith("javascript:");
    const clsId = `${a.id} ${typeof a.className === "string" ? a.className : ""}`;
    const looksLikeBtn = /\b(btn|button|submit|login)\b|btn[-_]|button[-_]/i.test(clsId);
    if (!isActionHref && !looksLikeBtn) return false;
    return STRONG_LOGIN_CONTEXT_RE.test(text) || SIGNUP_CONTEXT_RE.test(text) || CHANGE_PW_CONTEXT_RE.test(text);
  });
}

function findSubmitStyledDiv(container: Element): HTMLElement | undefined {
  const divs = querySelectorAllDeep<HTMLElement>(
    container,
    "div.submit, div[class*='btn_primary'], div[class*='btn-primary'], div[class*='login-btn'], div[class*='submit-btn']",
  ).filter((el) => isElementVisible(el) && !isExcludedSubmitCandidate(el));
  return divs.find((d) => {
    if (d.querySelector("input, button")) return false;
    const text = elementActionText(d);
    return (
      text.length > 0 &&
      text.length <= 32 &&
      (STRONG_LOGIN_CONTEXT_RE.test(text) || SIGNUP_CONTEXT_RE.test(text) || CHANGE_PW_CONTEXT_RE.test(text))
    );
  });
}

// Many SPA frameworks render Next/Login buttons as siblings outside the <form> wrapper.
function findNearbyAncestorActionButton(
  container: Element,
  ctx?: ContainerContextText,
): HTMLElement | undefined {
  let anc = container.parentElement;
  for (
    let i = 0;
    i < MAX_SPA_SUBMIT_ANCESTOR_DEPTH &&
    anc &&
    anc.tagName.toLowerCase() !== "body" &&
    anc.tagName.toLowerCase() !== "html";
    i++
  ) {
    if (anc.querySelectorAll("form").length > 1) break;
    const nearby = findActionButtonInScope(anc, false, ctx);
    if (nearby) return nearby;
    anc = anc.parentElement;
  }
  return undefined;
}

function findSubmitElement(
  container: Element,
  allowGenericSubmit = false,
  ctx?: ContainerContextText,
): HTMLElement | undefined {
  const explicits = collectExplicitSubmitControls(container);
  const visibleExplicit = explicits.find(
    (el) => isElementVisible(el) && !isExcludedSubmitCandidate(el),
  );
  if (visibleExplicit) return visibleExplicit;

  return (
    findActionButtonInScope(container, allowGenericSubmit, ctx) ??
    findSubmitAnchor(container) ??
    findSubmitStyledDiv(container) ??
    findNearbyAncestorActionButton(container, ctx) ??
    explicits.find((el) => isElementVisible(el))
  );
}

function elementActionText(el?: HTMLElement): string {
  return el ? getAccessibleElementText(el).toLowerCase() : "";
}

function hasStrongLoginCue(ctx: { firstHeading: string }, submitElement?: HTMLElement): boolean {
  const submitText = elementActionText(submitElement);
  return (
    (STRONG_LOGIN_CONTEXT_RE.test(submitText) && !SIGNUP_CONTEXT_RE.test(submitText)) ||
    (STRONG_LOGIN_CONTEXT_RE.test(ctx.firstHeading) && !SIGNUP_CONTEXT_RE.test(ctx.firstHeading))
  );
}

function isSinglePasswordSignup(
  single: ClassifiedField,
  ctx: ContainerContextText,
  submitElement?: HTMLElement,
): boolean {
  const acTokens = autocompleteTokens(single.element);
  const strongLogin = hasStrongLoginCue(ctx, submitElement);

  if (acTokens.includes("current-password") && strongLogin) {
    return false;
  }

  // Strip Rails Devise "new_session" (new login session, not new password) before testing NEW_PW_RE.
  const sig = fieldSignalsText(single.element).replace(/\bnew[-_ ]?session\b/gi, " ");
  if (NEW_PW_RE.test(sig) && !(strongLogin && /\blogin[-_ ]?register\b/i.test(sig))) {
    return true;
  }

  if (strongLogin) return false;
  if (single.kind === "new-password") return true;

  const submitText = elementActionText(submitElement);
  const hasSignupSubmit = SIGNUP_CONTEXT_RE.test(submitText) && !STRONG_LOGIN_CONTEXT_RE.test(submitText);
  const hasSignupHeading = SIGNUP_CONTEXT_RE.test(ctx.firstHeading) && !STRONG_LOGIN_CONTEXT_RE.test(ctx.firstHeading);
  if (hasSignupSubmit || hasSignupHeading) return true;

  const combinedCtx = `${ctx.headings} ${ctx.buttons}`;
  return SIGNUP_CONTEXT_RE.test(combinedCtx) && !STRONG_LOGIN_CONTEXT_RE.test(combinedCtx);
}

function resolveBySelector(
  root: Document | ShadowRoot,
  selector?: string,
): HTMLInputElement | undefined {
  if (!selector) return undefined;
  try {
    const el = root.querySelector(selector);
    return el instanceof HTMLInputElement ? el : undefined;
  } catch {
    return undefined;
  }
}

function extraFieldOf(el: HTMLInputElement, mappedField?: string): ExtraField {
  return { element: el, signals: fieldSignalsText(el), mappedField };
}

function detectCustomMapping(doc: Document, custom: CustomFieldMapping): DetectedForm | null {
  const u = resolveBySelector(doc, custom.usernameSelector);
  const p = resolveBySelector(doc, custom.passwordSelector);
  const t = resolveBySelector(doc, custom.totpSelector);
  const s = custom.submitSelector
    ? doc.querySelector<HTMLElement>(custom.submitSelector) ?? undefined
    : undefined;
  const extras = (custom.extraFields ?? [])
    .map((m) => ({ el: resolveBySelector(doc, m.selector), field: m.field }))
    .filter((m): m is { el: HTMLInputElement; field: string } => Boolean(m.el));
  const anchor = u ?? p ?? t ?? extras[0]?.el;
  if (!anchor) return null;
  const container = findLogicalContainer(anchor);
  const fields: ClassifiedField[] = [];
  const add = (element: HTMLInputElement, kind: FieldKind) =>
    fields.push({ element, kind, confidence: 1, selector: computeFieldSelector(element) });
  if (u) add(u, "username");
  if (p) add(p, "current-password");
  if (t) add(t, "otp-single");
  for (const m of extras) add(m.el, "other");
  return {
    id: "custom-0",
    container,
    intent: t && !p ? "totp-single" : "login-standard",
    usernameField: u,
    passwordField: p,
    totpField: t,
    extraFields: extras.map((m) => extraFieldOf(m.el, m.field)),
    submitElement: s,
    fields,
  };
}

export function detectForms(
  doc: Document = document,
  opts: DetectOptions = {},
): DetectedForm[] {
  const host = (opts.host ?? window.location.hostname).toLowerCase();
  const custom = opts.customMapping?.host.toLowerCase() === host ? opts.customMapping : undefined;
  if (custom && (custom.usernameSelector || custom.passwordSelector || custom.totpSelector)) {
    const mapped = detectCustomMapping(doc, custom);
    if (mapped) return [mapped];
  }
  const detected = detectAutomatically(doc);
  if (custom?.extraFields?.length) addMappedExtras(doc, detected, custom);
  return detected;
}

function addMappedExtras(doc: Document, forms: DetectedForm[], custom: CustomFieldMapping): void {
  for (const m of custom.extraFields ?? []) {
    const el = resolveBySelector(doc, m.selector);
    if (!el) continue;
    const form =
      forms.find((f) => containsDeep(f.container, el) && f.intent.startsWith("login")) ??
      forms.find((f) => f.intent.startsWith("login"));
    if (!form) continue;
    const extras = (form.extraFields ??= []);
    const existing = extras.find((x) => x.element === el);
    if (existing) existing.mappedField = m.field;
    else extras.push(extraFieldOf(el, m.field));
    if (!form.fields.some((f) => f.element === el)) {
      form.fields.push({ element: el, kind: "other", confidence: 1, selector: computeFieldSelector(el) });
    }
  }
}

function isForgotPasswordForm(
  submitText: string,
  ctx: ContainerContextText,
  hasStrongLogin: boolean,
  hasExplicitUserAc: boolean,
): boolean {
  return (
    FORGOT_PW_TEXT_RE.test(submitText) ||
    (!hasStrongLogin &&
      !hasExplicitUserAc &&
      (FORGOT_PW_TEXT_RE.test(ctx.firstHeading) || FORGOT_META_RE.test(ctx.containerMeta)))
  );
}

function isNewsletterForm(
  submitText: string,
  ctx: ContainerContextText,
  submitElement: HTMLElement | undefined,
  userField: ClassifiedField | undefined,
  hasStrongLogin: boolean,
  hasExplicitUserAc: boolean,
): boolean {
  if (hasExplicitUserAc) return false;
  const controlMeta = [
    userField?.element.id ?? "",
    typeof userField?.element.className === "string" ? userField.element.className : "",
    userField?.element.getAttribute("data-testid") ?? "",
    submitElement?.id ?? "",
    typeof submitElement?.className === "string" ? submitElement.className : "",
    submitElement?.getAttribute("data-testid") ?? "",
  ].join(" ");
  if (NEWSLETTER_META_RE.test(`${ctx.containerMeta} ${controlMeta}`)) return true;
  if (hasStrongLogin) return false;
  if (NON_LOGIN_FORM_META_RE.test(ctx.containerMeta)) return true;
  return (
    NEWSLETTER_TEXT_RE.test(`${ctx.headings} ${ctx.buttons}`) ||
    SUBSCRIBE_RE.test(submitText) ||
    SUBSCRIBE_RE.test(ctx.firstHeading)
  );
}

function isContactOrLeadForm(
  container: Element,
  submitText: string,
  ctx: ContainerContextText,
  inputs: HTMLInputElement[],
): boolean {
  const hasVisibleTextarea = querySelectorAllDeep(container, "textarea").some(
    (el) => el instanceof HTMLElement && isElementVisible(el),
  );
  if (hasVisibleTextarea) return true;

  if (EXPLICIT_REGISTER_RE.test(`${submitText} ${ctx.firstHeading} ${ctx.containerMeta}`)) {
    return false;
  }
  let leadFields = 0;
  for (const inp of inputs) {
    if (LEAD_GEN_FIELD_RE.test(fieldSignalsText(inp))) leadFields++;
  }
  return leadFields >= 2;
}

function isNonLoginPasswordlessForm(
  container: Element,
  ctx: ContainerContextText,
  submitElement: HTMLElement | undefined,
  inputs: HTMLInputElement[],
  userField?: ClassifiedField,
): boolean {
  const submitText = elementActionText(submitElement);
  if (submitText && SEARCH_SUBMIT_RE.test(submitText)) return true;

  const hasStrongLogin = hasStrongLoginCue(ctx, submitElement);
  const hasExplicitUserAc = Boolean(
    userField &&
      (userField.element.getAttribute("autocomplete") ?? "").toLowerCase().includes("username"),
  );
  const hasExplicitUsernameField = userField?.kind === "username";

  if (isForgotPasswordForm(submitText, ctx, hasStrongLogin, hasExplicitUserAc)) return true;
  if (isNewsletterForm(submitText, ctx, submitElement, userField, hasStrongLogin, hasExplicitUserAc)) {
    return true;
  }

  if (hasStrongLogin || hasExplicitUserAc || hasExplicitUsernameField) return false;
  if (container.closest?.("footer, [role='contentinfo']")) return true;
  return isContactOrLeadForm(container, submitText, ctx, inputs);
}

function groupControlsByContainer(controls: FormControl[]): Map<Element, FormControl[]> {
  const containerMap = new Map<Element, FormControl[]>();
  for (const control of controls) {
    const container = findLogicalContainer(control);
    const list = containerMap.get(container) ?? [];
    list.push(control);
    containerMap.set(container, list);
  }
  return containerMap;
}

function detectCardOrCardLogin(
  controls: FormControl[],
  inputs: HTMLInputElement[],
  combinedCtx: string,
): { card: CardDetection | null; cardNumberLogin?: HTMLInputElement } {
  const card = detectCardFields(controls, combinedCtx);
  if (!card) return { card: null };
  // Card issuers sometimes use card number + password as a login form.
  const kinds = [...card.kinds.values()];
  const hasNonCscPassword = inputs.some(
    (el) => inputType(el) === "password" && card.kinds.get(el) !== "cc-csc",
  );
  if (hasNonCscPassword && kinds.every((k) => k === "cc-number") && !card.fields.numberParts) {
    return { card: null, cardNumberLogin: card.fields.number };
  }
  return { card };
}

function detectSplitOtpForm(
  loginInputs: HTMLInputElement[],
  classified: ClassifiedField[],
  combinedCtx: string,
  container: Element,
  submitElement: HTMLElement | undefined,
  id: string,
): DetectedForm | null {
  const splitOtp = findSplitOtpGroup(loginInputs);
  if (!splitOtp || classified.some((c) => c.element.type === "password")) return null;
  const hasOtpCue =
    OTP_RE.test(combinedCtx) ||
    splitOtp.some((el) => (el.getAttribute("autocomplete") ?? "").includes("one-time-code")) ||
    splitOtp.every((el) => el.maxLength === 1);
  if (!hasOtpCue) return null;
  return {
    id,
    container,
    intent: "totp-split",
    totpSplitFields: splitOtp,
    submitElement,
    fields: splitOtp.map((el) => ({
      element: el,
      kind: "otp-digit",
      confidence: 0.92,
      selector: computeFieldSelector(el),
    })),
  };
}

// Some sites mask the user ID with type="password" immediately before the real password field.
function reclassifyMaskedUsernameField(pwFields: ClassifiedField[]): ClassifiedField[] {
  if (pwFields.length !== 2) return pwFields;
  const firstSig = fieldSignalsText(pwFields[0].element);
  const secondSig = fieldSignalsText(pwFields[1].element);
  if (
    PASSWORD_WORD_RE.test(firstSig) ||
    !STRONG_IDENTIFIER_RE.test(firstSig) ||
    !PASSWORD_WORD_RE.test(secondSig)
  ) {
    return pwFields;
  }
  const rawAttr = `${pwFields[0].element.getAttribute("name") ?? ""} ${pwFields[0].element.getAttribute("id") ?? ""}`;
  const attrSaysUser = EXPLICIT_USERNAME_ATTR_RE.test(rawAttr) && !/\b(e[-_]?mail|mail)\b/i.test(rawAttr);
  pwFields[0].kind = !attrSaysUser && EMAIL_RE.test(firstSig) ? "email" : "username";
  pwFields[0].confidence = 0.84;
  return [pwFields[1]];
}

function findPositionalUsernameField(
  classified: ClassifiedField[],
  firstPw: ClassifiedField,
  cardNumberLogin?: HTMLInputElement,
): { field: ClassifiedField; positional: boolean } | null {
  const firstPwIdx = classified.indexOf(firstPw);
  for (let i = firstPwIdx - 1; i >= 0; i--) {
    const cand = classified[i];
    const t = inputType(cand.element);
    if (cand.kind !== "other" || !SUPPORTED_INPUT_TYPES.has(t) || t === "password") continue;
    const reason =
      cand.element === cardNumberLogin
        ? "phone"
        : negativeReason(t, autocompleteTokens(cand.element), fieldSignalsText(cand.element));
    if ((reason === null || reason === "phone") && !isSearchContext(cand.element)) {
      cand.kind = t === "email" ? "email" : "username";
      cand.confidence = 0.72;
      return { field: cand, positional: reason === null };
    }
  }
  return null;
}

interface InferredIntent {
  intent: FormIntent;
  userField?: ClassifiedField;
  passwordField?: HTMLInputElement;
  newPasswordField?: HTMLInputElement;
  confirmPasswordField?: HTMLInputElement;
}

function inferFormIntent(params: {
  container: Element;
  ctx: ContainerContextText;
  combinedCtx: string;
  submitElement?: HTMLElement;
  loginInputs: HTMLInputElement[];
  classified: ClassifiedField[];
  pwFields: ClassifiedField[];
  otpSingle?: ClassifiedField;
  userField?: ClassifiedField;
}): InferredIntent {
  const { container, ctx, combinedCtx, submitElement, loginInputs, classified, pwFields, otpSingle } = params;
  let { userField } = params;

  if (pwFields.length >= 3) {
    pwFields[0].kind = "current-password";
    pwFields[1].kind = "new-password";
    pwFields[2].kind = "confirm-password";
    return {
      intent: "change-password",
      userField,
      passwordField: pwFields[0].element,
      newPasswordField: pwFields[1].element,
      confirmPasswordField: pwFields[2].element,
    };
  }

  if (pwFields.length === 2) {
    const firstSig = fieldSignalsText(pwFields[0].element);
    const secondSig = fieldSignalsText(pwFields[1].element);
    const isChange =
      CHANGE_PW_CONTEXT_RE.test(combinedCtx) ||
      (pwFields[0].kind === "current-password" && CURRENT_PW_RE.test(firstSig));
    // Two masked inputs on a clear sign-in form (e.g. bank password + PIN) stay login-standard.
    const isLoginPair =
      !isChange &&
      pwFields.every((f) => f.kind === "current-password") &&
      !CONFIRM_PW_RE.test(secondSig) &&
      !NEW_PW_RE.test(firstSig) &&
      hasStrongLoginCue(ctx, submitElement);
    if (isLoginPair) {
      pwFields[1].kind = "other";
      return { intent: "login-standard", userField, passwordField: pwFields[0].element };
    }
    if (isChange && !CONFIRM_PW_RE.test(secondSig)) {
      pwFields[0].kind = "current-password";
      pwFields[1].kind = "new-password";
      return {
        intent: "change-password",
        userField,
        passwordField: pwFields[0].element,
        newPasswordField: pwFields[1].element,
      };
    }
    pwFields[0].kind = "new-password";
    pwFields[1].kind = "confirm-password";
    return {
      intent: CHANGE_PW_CONTEXT_RE.test(combinedCtx) ? "change-password" : "signup",
      userField,
      newPasswordField: pwFields[0].element,
      confirmPasswordField: pwFields[1].element,
    };
  }

  if (pwFields.length === 1) {
    const single = pwFields[0];
    if (isSinglePasswordSignup(single, ctx, submitElement)) {
      single.kind = "new-password";
      return { intent: "signup", userField, newPasswordField: single.element };
    }
    single.kind = "current-password";
    return {
      intent: userField ? "login-standard" : "login-multistep-pw",
      userField,
      passwordField: single.element,
    };
  }

  if (otpSingle) {
    return { intent: "totp-single", userField };
  }

  if (userField) {
    if (!isNonLoginPasswordlessForm(container, ctx, submitElement, loginInputs, userField)) {
      const hasExplicitUserAc = (userField.element.getAttribute("autocomplete") ?? "")
        .toLowerCase()
        .includes("username");
      const submitText = elementActionText(submitElement);
      if (
        hasExplicitUserAc ||
        LOGIN_CONTEXT_RE.test(combinedCtx) ||
        SIGNUP_CONTEXT_RE.test(combinedCtx) ||
        LOGIN_CONTEXT_RE.test(submitText) ||
        SIGNUP_CONTEXT_RE.test(submitText)
      ) {
        return { intent: "login-multistep-user", userField };
      }
    }
    return { intent: "unknown", userField };
  }

  const texty = classified.filter(
    (c) => c.kind === "other" && TEXT_OR_NUMERIC_INPUT_TYPES.has(inputType(c.element)),
  );
  const phone = texty.length === 1 && isPhoneIdentifier(texty[0].element) ? texty[0] : undefined;
  if (
    phone &&
    hasStrongLoginCue(ctx, submitElement) &&
    !isNonLoginPasswordlessForm(container, ctx, submitElement, loginInputs)
  ) {
    phone.kind = "username";
    phone.confidence = 0.7;
    return { intent: "login-multistep-user", userField: phone };
  }

  return { intent: "unknown", userField };
}

function stripPostPasswordIdentifiers(
  classified: ClassifiedField[],
  passwordField: HTMLInputElement,
): void {
  const pwIdx = classified.findIndex((c) => c.element === passwordField);
  const hasPrePwId = classified.some(
    (c, idx) => idx < pwIdx && (c.kind === "username" || c.kind === "email"),
  );
  if (!hasPrePwId) return;
  for (let i = pwIdx + 1; i < classified.length; i++) {
    if (classified[i].kind === "username" || classified[i].kind === "email") {
      classified[i].kind = "other";
    }
  }
}

function promoteSignupNicknameField(classified: ClassifiedField[]): ClassifiedField | undefined {
  const nick = classified.find(
    (c) =>
      c.kind === "other" &&
      ["text", ""].includes(inputType(c.element)) &&
      SIGNUP_NICKNAME_RE.test(fieldSignalsText(c.element)) &&
      !HARD_NEGATIVE_RE.test(fieldSignalsText(c.element)),
  );
  if (!nick) return undefined;
  nick.kind = "username";
  nick.confidence = 0.76;
  return nick;
}

function clearSignupOtpFields(classified: ClassifiedField[]): void {
  for (const c of classified) {
    if (c.kind === "otp-single" || c.kind === "otp-digit") {
      c.kind = "other";
    }
  }
}

function detectAutomatically(doc: Document): DetectedForm[] {
  const allControls = collectFieldsDeep(doc).filter((el) => isElementVisible(el));
  if (allControls.length === 0) return [];

  const containerMap = groupControlsByContainer(allControls);
  const detected: DetectedForm[] = [];
  let formIdx = 0;

  for (const [container, controls] of containerMap.entries()) {
    const inputs = controls.filter((el): el is HTMLInputElement => el instanceof HTMLInputElement);
    const ctx = getContainerContextText(container);
    const combinedCtx = `${ctx.headings} ${ctx.buttons}`;
    const hasPasswordInput = inputs.some((el) => inputType(el) === "password");
    const submitElement = findSubmitElement(container, hasPasswordInput, ctx);

    const { card, cardNumberLogin } = detectCardOrCardLogin(controls, inputs, combinedCtx);
    const cardKinds = card?.kinds ?? new Map<FormControl, CardFieldKind>();
    const loginInputs = inputs.filter((el) => !cardKinds.has(el));
    const cardClassified: ClassifiedField[] = inputs
      .filter((el) => cardKinds.has(el))
      .map((el) => ({
        element: el,
        kind: cardKinds.get(el)!,
        confidence: 0.9,
        selector: computeFieldSelector(el),
      }));

    const classified = loginInputs.map(classifyField);

    const splitOtpForm = detectSplitOtpForm(
      loginInputs,
      classified,
      combinedCtx,
      container,
      submitElement,
      `form-${formIdx}`,
    );
    if (splitOtpForm) {
      formIdx++;
      detected.push(splitOtpForm);
      continue;
    }

    const pwFields = reclassifyMaskedUsernameField(
      classified.filter(
        (c) =>
          c.kind === "current-password" ||
          c.kind === "new-password" ||
          c.kind === "confirm-password",
      ),
    );

    const otpSingle = classified.find((c) => c.kind === "otp-single");
    let emailField = classified.find((c) => c.kind === "email");
    let explicitUsernameField = classified.find((c) => c.kind === "username");
    let userField = explicitUsernameField ?? emailField;
    let isUsernameGuessedByPosition = false;

    if (!userField && pwFields.length > 0) {
      const positional = findPositionalUsernameField(classified, pwFields[0], cardNumberLogin);
      if (positional) {
        userField = positional.field;
        isUsernameGuessedByPosition = positional.positional;
      }
    }

    const inferred = inferFormIntent({
      container,
      ctx,
      combinedCtx,
      submitElement,
      loginInputs,
      classified,
      pwFields,
      otpSingle,
      userField,
    });
    let { intent } = inferred;
    userField = inferred.userField;
    const { passwordField, newPasswordField, confirmPasswordField } = inferred;

    if (intent === "login-standard" && passwordField) {
      stripPostPasswordIdentifiers(classified, passwordField);
      emailField = classified.find((c) => c.kind === "email");
      explicitUsernameField = classified.find((c) => c.kind === "username");
      userField = explicitUsernameField ?? emailField;
    }

    if (intent === "signup" && !explicitUsernameField && emailField) {
      const nick = promoteSignupNicknameField(classified);
      if (nick) {
        explicitUsernameField = nick;
        userField = nick;
      }
    }

    // Verification codes on signup forms are email/SMS codes, not vault TOTP.
    if (intent === "signup") {
      clearSignupOtpFields(classified);
    }

    if (intent === "unknown" && !card) continue;
    if (intent === "unknown") intent = "credit-card";

    if (intent === "credit-card") {
      detected.push({
        id: `form-${formIdx++}`,
        container,
        intent,
        cardFields: card?.fields,
        submitElement,
        fields: cardClassified,
      });
      continue;
    }

    const isLogin =
      intent === "login-standard" ||
      intent === "login-multistep-pw" ||
      intent === "login-multistep-user";
    const extraFields = isLogin
      ? classified
          .filter(
            (c) =>
              c.kind === "other" &&
              EXTRA_INPUT_TYPES.has(inputType(c.element)) &&
              !isSearchContext(c.element),
          )
          .map((c) => extraFieldOf(c.element))
      : [];

    detected.push({
      id: `form-${formIdx++}`,
      container,
      intent,
      usernameField: userField?.element,
      isUsernameGuessedByPosition: isUsernameGuessedByPosition || undefined,
      emailField: emailField?.element ?? (userField?.kind === "email" ? userField.element : undefined),
      passwordField,
      newPasswordField,
      confirmPasswordField,
      totpField: intent === "signup" ? undefined : otpSingle?.element,
      extraFields: extraFields.length ? extraFields : undefined,
      cardFields: card?.fields,
      submitElement,
      fields: [...classified.filter((c) => c.kind !== "other"), ...cardClassified],
    });
  }

  return detected;
}

export function findFormForInput(
  forms: DetectedForm[],
  input: HTMLInputElement,
): { form: DetectedForm; field: ClassifiedField } | null {
  for (const form of forms) {
    const field = form.fields.find((f) => f.element === input);
    if (field) return { form, field };
    if (form.totpSplitFields?.includes(input)) {
      return {
        form,
        field: {
          element: input,
          kind: "otp-digit",
          confidence: 0.92,
          selector: computeFieldSelector(input),
        },
      };
    }
  }
  return null;
}

export function isCardFieldKind(kind: FieldKind): kind is CardFieldKind {
  return kind.startsWith("cc-");
}
