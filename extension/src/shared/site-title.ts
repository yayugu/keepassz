import { parse as parseTld } from "tldts";

/** Lightweight page metadata captured from the DOM for title inference. */
export interface PageIdentitySignals {
  url: string;
  title?: string;
  ogSiteName?: string;
  applicationName?: string;
  appleAppTitle?: string;
}

/**
 * Strip invisible / bidi isolate characters (e.g. Fluent L10n `\u2068`/`\u2069` on Mozilla sites)
 * and normalize whitespace.
 */
const INVISIBLE_RE = /[\u00AD\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/g;
const CTRL_RE = /[\u0000-\u001F\u007F]/g;

function cleanText(raw: string | undefined): string {
  if (!raw) return "";
  return raw.replace(INVISIBLE_RE, "").replace(CTRL_RE, " ").replace(/\s+/g, " ").trim();
}

/** Generic subdomains that identify an auth/infrastructure endpoint rather than a tenant. */
const GENERIC_SUBDOMAINS = new Set([
  "www",
  "www2",
  "www3",
  "m",
  "sp",
  "mobile",
  "login",
  "signin",
  "sign-in",
  "logon",
  "auth",
  "oauth",
  "sso",
  "id",
  "ids",
  "identity",
  "account",
  "accounts",
  "my",
  "myaccount",
  "member",
  "members",
  "membership",
  "portal",
  "secure",
  "user",
  "users",
  "connect",
  "passport",
  "client",
  "clients",
  "app",
  "apps",
  "web",
  "admin",
  "console",
  "dashboard",
  "mail",
  "webmail",
  "mylogin",
  "signinssl",
  "sec-sso",
  "direct",
  "signup",
  "register",
  "api",
  "dev",
  "developer",
  "developers",
  "docs",
  "support",
  "help",
  "status",
  "blog",
  "partners",
  "partnercommunity",
  "nic",
  "aa",
]);

/**
 * Multi-tenant SaaS / IdP domains where a non-generic subdomain identifies a distinct
 * organization or workspace. PSL private suffixes (e.g. `*.github.io`, `*.netlify.app`,
 * `*.herokuapp.com`) are handled automatically via `tldts`'s `isPrivate` flag.
 */
const MULTI_TENANT_DOMAINS: Record<string, string> = {
  "atlassian.net": "Atlassian",
  "slack.com": "Slack",
  "okta.com": "Okta",
  "oktapreview.com": "Okta",
  "auth0.com": "Auth0",
  "onelogin.com": "OneLogin",
  "myshopify.com": "Shopify",
  "zendesk.com": "Zendesk",
  "salesforce.com": "Salesforce",
  "force.com": "Salesforce",
  "sharepoint.com": "SharePoint",
  "cybozu.com": "Cybozu",
  "kintone.com": "Kintone",
  "backlog.com": "Backlog",
  "backlog.jp": "Backlog",
  "notion.site": "Notion",
  "freshdesk.com": "Freshdesk",
  "service-now.com": "ServiceNow",
  "servicenow.com": "ServiceNow",
  "myworkday.com": "Workday",
  "workday.com": "Workday",
  "bamboohr.com": "BambooHR",
  "b2clogin.com": "Microsoft",
  "awsapps.com": "AWS",
};

/** Canonical casing for common PSL private-suffix hosting platforms when formatting `Tenant (Platform)`. */
const PRIVATE_PLATFORM_NAMES: Record<string, string> = {
  github: "GitHub",
  gitlab: "GitLab",
  bitbucket: "Bitbucket",
  herokuapp: "Heroku",
  netlify: "Netlify",
  vercel: "Vercel",
  firebaseapp: "Firebase",
  azurewebsites: "Azure",
  cloudfront: "CloudFront",
  wordpress: "WordPress",
  blogspot: "Blogger",
  myshopify: "Shopify",
  onrender: "Render",
  fly: "Fly.io",
  pages: "Cloudflare Pages",
  workers: "Cloudflare Workers",
  web: "Firebase",
  r2: "Cloudflare",
  appspot: "App Engine",
  run: "Cloud Run",
  amazonaws: "AWS",
};

/** Auth-only phrases across major languages (must match the whole segment). */
const AUTH_ONLY_RE = new RegExp(
  "^(?:" +
    [
      // English
      "(?:log\\s*in|login|sign\\s*in|signin|sign\\s*up|signup|register|registration|create(?:\\s+an?)?\\s+account|(?:log\\s*in|login|sign\\s*in|signin)\\s*(?:or|/|&)\\s*(?:sign\\s*up|signup|register|create(?:\\s+an?)?\\s+account)|member\\s+login|user\\s+login|customer\\s+login|account\\s+login|welcome|my\\s+account|account|accounts|account\\s+manager|identifier|continue|authorize|authentication|single\\s+sign[-\\s]on|sso|home|members|portal|login\\s+page)",
      // Japanese
      "(?:ログイン|サインイン|新規登録|会員登録|新規会員登録|アカウント作成|ログイン[・/／]新規登録|新規登録[・/／]ログイン|ログインする|ログイン画面(?:top)?|マイページ|会員ログイン|お客様サイト|ホーム)",
      // German
      "(?:anmelden|anmeldung|einloggen|registrieren|konto\\s+erstellen|anmelden\\s+oder\\s+konto\\s+erstellen|mein\\s+konto)",
      // French
      "(?:connexion|se\\s+connecter|s['’]inscrire|inscription|cr[ée]er\\s+un\\s+compte|se\\s+connecter\\s+ou\\s+cr[ée]er\\s+un\\s+compte|espace\\s+client|mon\\s+compte)",
      // Spanish / Portuguese / Italian
      "(?:iniciar\\s+sesi[óo]n|iniciar\\s+sess[ãa]o|entrar|reg[íi]strate|registrarse|crear\\s+cuenta|accedi|accedi\\s+per\\s+continuare|accesso|area\\s+clienti|minha\\s+conta|mi\\s+cuenta|cadastre[-\\s]se)",
      // Dutch / Swedish / Polish / Turkish / Russian
      "(?:inloggen|aanmelden|aanmelden\\s+of\\s+een\\s+account\\s+aanmaken|logga\\s+in|logowanie|zaloguj\\s+si[ęe]|giri[şs]|giri[şs]\\s+yap|[üu]ye\\s+giri[şs]i|kay[ıi]t\\s+ol|[üu]ye\\s+ol|[üu]ye\\s+giri[şs]\\s+sayfas[ıi]\\s*&\\s*[üu]ye\\s+ol|вход|авторизация|войти|регистрация)",
      // Chinese / Korean
      "(?:登录|登入|注册|註冊|用户中心|會員登入|會員中心|로그인|회원가입|계정|회원)",
    ].join("|") +
    ")[\\s!！.。]*$",
  "i",
);

/** Substrings indicating a noisy / auth-polluted / boilerplate title or meta tag. */
const AUTH_POLLUTION_RE =
  /\b(?:log\s*in|login|sign\s*in|signin|sign\s*up|signup|register|registration|free\s+trial|login\s+service|account\s+manager|your\s+application|my\s+account|create\s+(?:an?\s+)?account|accounts?|konten?|comptes?|anmelden|einloggen|connexion|inloggen|logowanie|giri[şs]|kay[ıi]t)\b|ログイン|サインイン|新規登録|会員登録|ログイン画面|登录|登入|注册|註冊|로그인|회원가입|авторизация|hosted\s+on|alojado\s+en|hébergé\s+sur|hospedado\s+em|ga\s+kirish/i;

/** Generic placeholder words that should never become an entry's title on their own. */
const GENERIC_PLACEHOLDER_RE =
  /^(?:home|index|welcome|members?|users?|client|customer|portal|dashboard|admin|app|web|website|site|page|untitled|loading\.{0,3}|error|redirecting\.{0,3}|your\s+application|my\s+app|monetization|sign\s*in|log\s*in|会員|トップ|トップページ|ホーム|회원|знакомства)$/i;

/** Internal build / codename patterns often dumped into `<meta name="application-name">`. */
const INTERNAL_CODENAME_RE =
  /^[a-z0-9]+[-_](?:frontend|backend|web|app|client|ui|auth|sso|portal|login|api|spa|fe|be)$/i;

/** Third-party auth vendor names that leak into `application-name` on unrelated sites. */
const AUTH_VENDOR_RE =
  /^(?:fusionauth|keycloak|authelia|authentik|dex|ory|hydra|cas|shibboleth|adfs|openid|oauth|okta|auth0|cognito)$/i;

/** Separator inside a meta tag (almost always indicates tagline/SEO fluff, not a pure brand name). */
const META_SEP_RE = /\s[|｜–—•]\s|\s-\s|[|｜：]/;

/** Promotional / SEO boilerplate patterns in CJK and Latin titles. */
const PROMO_RE =
  /【公式】|公式通販|公式サイト|なら|無料|通販|マーケットプレイス|情報サイト|求人|모바일\s*쇼핑|좋은\s*일이|online\s+courses|free\s+solution|official\s+site|all\s+your\s+\w+\s+problems/i;

/** Matches strings that contain at least one Unicode letter or number (any script). */
const HAS_ALNUM_RE = /[\p{L}\p{N}]/u;

/** Auth phrase appearing inside a longer segment (e.g. "Log in to the site | Moodle"). */
const SEGMENT_HAS_AUTH_RE =
  /\b(?:log\s*in|login|sign\s*in|signin|sign\s*up|signup|register|registration|anmelden|einloggen|connexion|se\s+connecter|iniciar\s+sesi[óo]n|accedi|inloggen|logga\s+in|logowanie|giri[şs]|kay[ıi]t)\b|ログイン|サインイン|新規登録|会員登録|登录|登入|注册|로그인|회원가입|авторизация|вход/i;

const CJK_RE = /[\u3000-\u9FFF\uAC00-\uD7AF\uF900-\uFAFF]/;

const TITLE_SPLIT_RE = /\s+(?:\||｜|-|–|—|·|•|::|:|：|∞|\/)\s+|\s*[|｜：]\s*/;

/** Wrapper patterns like "Log in to Foo", "Welcome to Bar", "【楽天】ログイン", "Bei DIE ZEIT anmelden". */
const TITLE_WRAPPER_RES: RegExp[] = [
  /^(?:log\s*in|login|sign\s*in|signin|sign\s*up|register|welcome|continue)\s+(?:to|with|at)\s+(?:the\s+|your\s+)?(.+?)(?:\s+account)?[!！.]*$/i,
  /^bei\s+(.+?)\s+(?:anmelden|einloggen)[!！.]*$/i,
  /^connexion\s+[àa]\s+(?:mon\s+compte\s+|votre\s+compte\s+)?(.+?)[!！.]*$/i,
  /^se\s+connecter\s+[àa]\s+(.+?)[!！.]*$/i,
  /^iniciar\s+sesi[óo]n\s+en\s+(.+?)[!！.]*$/i,
  /^accedi\s+a\s+(.+?)[!！.]*$/i,
  /^【([^【】]{2,24})】\s*(?:ログイン|サインイン|新規登録|会員登録|マイページ)$/,
  /^([\p{L}\p{N}][\p{L}\p{N}.&+'’\- ]{0,24}?)\s+(?:log\s*in|login|sign\s*in|signin|sign\s*up|giri[şs]|로그인|ログイン|サインイン)$/iu,
];

/** Leading/trailing sentence-like words that disqualify a `<X> Login` suffix unwrap. */
const SENTENCE_FRAGMENT_RE =
  /\b(?:to|for|your|enter|please|click|use|with|from|into|continue|email|address|password)\b/i;

function titleCaseLabel(label: string): string {
  const s = label.trim();
  if (!s) return "";
  if (s.toLowerCase().startsWith("xn--")) return s;
  return s
    .split(/[-_\s]+/)
    .filter(Boolean)
    .map((word) => word[0].toUpperCase() + word.slice(1).toLowerCase())
    .join(" ");
}

function escapeRegExp(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function isHostLikeString(s: string, hostname: string): boolean {
  const low = s.toLowerCase();
  if (low === hostname.toLowerCase()) return true;
  if (hostname.toLowerCase().startsWith("www.") && low === hostname.toLowerCase().slice(4)) {
    return true;
  }
  return false;
}

/** Whether a `<meta>` site name is clean enough to trust directly. */
function isCleanSiteMeta(
  raw: string | undefined,
  targetLabel: string,
  hostname: string,
  opts: { allowRootDomain?: boolean; forbiddenPlatform?: string } = {},
): boolean {
  const s = cleanText(raw);
  if (!s) return false;
  // Allow single uppercase brand letter (e.g. "X") only when it matches the domain label.
  if (s.length === 1) {
    return /^[A-Z]$/.test(s) && s.toLowerCase() === targetLabel.toLowerCase();
  }
  const maxLen = CJK_RE.test(s) ? 18 : 32;
  if (s.length > maxLen) return false;
  if (/^https?:\/\//i.test(s) || s.includes("://")) return false;
  if (AUTH_ONLY_RE.test(s) || AUTH_POLLUTION_RE.test(s)) return false;
  if (GENERIC_PLACEHOLDER_RE.test(s)) return false;
  if (META_SEP_RE.test(s)) return false;
  if (PROMO_RE.test(s)) return false;
  if (INTERNAL_CODENAME_RE.test(s)) return false;
  if (!HAS_ALNUM_RE.test(s) || /\{\{.*\}\}/.test(s)) return false;
  if (AUTH_VENDOR_RE.test(s) && targetLabel.toLowerCase() !== s.toLowerCase()) return false;
  // Reject 2–4 char all-lowercase internal codes unrelated to the domain (e.g. "ams").
  if (/^[a-z]{2,4}$/.test(s) && !targetLabel.toLowerCase().includes(s)) return false;
  // Reject hostnames with subdomains (e.g. "account.qualcomm.com"); allow short root domain like "dev.to".
  if (isHostLikeString(s, hostname) && !opts.allowRootDomain) return false;
  if (opts.forbiddenPlatform && s.toLowerCase() === opts.forbiddenPlatform.toLowerCase()) {
    return false;
  }
  return true;
}

/**
 * 1Password-inspired casing & word-spacing recovery: find `label` inside `text` ignoring case
 * and optional intra-word separators (spaces, hyphens, dots, `&`, `☆`, `'`), preserving the
 * page's own brand typography (e.g. `stackoverflow` -> `Stack Overflow`, `bookwalker` ->
 * `BOOK☆WALKER`, `dr` -> `D&R`, `atcoder` -> `AtCoder`).
 */
function matchLabelInText(
  text: string | undefined,
  label: string,
  fullDomain?: string,
): string | null {
  const clean = cleanText(text);
  if (!clean) return null;

  const keys: Array<{ key: string; isDomainHack: boolean }> = [];
  if (label && label.length >= 2) keys.push({ key: label, isDomainHack: false });
  // Domain hacks: e.g. `lobste.rs` -> `lobsters`, `linktr.ee` -> `linktree`
  if (fullDomain && fullDomain.includes(".")) {
    const joined = fullDomain.replace(/\./g, "");
    if (joined.length >= 4 && joined.toLowerCase() !== label.toLowerCase()) {
      keys.push({ key: joined, isDomainHack: true });
    }
  }

  for (const { key, isDomainHack } of keys) {
    const stripped = key.toLowerCase().replace(/[^a-z0-9]/g, "");
    if (stripped.length < 2) continue;
    const sep = isDomainHack ? "[\\s\\-·☆&']?" : "[\\s\\-.·☆&']?";
    const pattern = stripped.split("").map(escapeRegExp).join(sep);
    const re = new RegExp(`(?<![A-Za-z0-9])${pattern}(?![A-Za-z0-9])`, "i");
    const m = clean.match(re);
    if (!m) continue;

    const matched = m[0].trim();
    if (isDomainHack && matched.includes(".")) continue;
    const idx = m.index ?? 0;
    const before = idx > 0 ? clean[idx - 1] : "";
    const after = clean[idx + m[0].length] || "";

    // Skip matches inside URLs, emails, or dotted hostnames (`account.qualcomm.com`).
    if (before === "/" || before === "." || before === "@") continue;
    if (matched.length > stripped.length + 3) continue;
    // Short 2–3 letter alphabetic labels must contain at least one uppercase letter
    // (matches `BBC`, `DMM`, `Wix`, `Box`, `D&R`, `OK` while rejecting common words like `in`/`to`/`go`).
    if (stripped.length <= 3 && /[a-z]/i.test(stripped) && !/[A-Z]/.test(matched)) continue;
    // Lowercase stem immediately before a TLD dot (`lichess.org`, `akakce.com`) is a raw domain,
    // not intentional lowercase brand styling — let fallback Title Case it instead.
    if (after === "." && matched === matched.toLowerCase() && /[a-z]/.test(matched)) continue;
    return matched;
  }
  return null;
}

/** Unwrap common "Log in to X" / "Welcome to X" / "【X】ログイン" title patterns. */
function unwrapTitleWrapper(text: string): string | null {
  for (let i = 0; i < TITLE_WRAPPER_RES.length; i++) {
    const m = text.match(TITLE_WRAPPER_RES[i]);
    if (m && m[1]) {
      const inner = m[1].trim();
      if (!inner) continue;
      // The trailing `<X> Login` pattern (last rule) must not strip verbs/sentences like
      // "Enter your email address to sign in".
      if (i === TITLE_WRAPPER_RES.length - 1 && SENTENCE_FRAGMENT_RE.test(inner)) continue;
      return inner;
    }
  }
  return null;
}

function isCleanExtractedTitle(
  cand: string,
  hostname: string,
  forbiddenPlatform?: string,
): boolean {
  const s = cand.trim();
  if (s.length < 2) return false;
  const maxLen = CJK_RE.test(s) ? 15 : 28;
  if (s.length > maxLen) return false;
  if (/^https?:\/\//i.test(s) || s.includes("://")) return false;
  if (AUTH_ONLY_RE.test(s) || AUTH_POLLUTION_RE.test(s)) return false;
  if (GENERIC_PLACEHOLDER_RE.test(s)) return false;
  if (PROMO_RE.test(s)) return false;
  if (META_SEP_RE.test(s)) return false;
  if (INTERNAL_CODENAME_RE.test(s)) return false;
  if (!HAS_ALNUM_RE.test(s)) return false;
  if (isHostLikeString(s, hostname)) return false;
  // Avoid returning a bare lowercase hostname with subdomain (e.g. "account.foo.com").
  if (/^[a-z0-9-]+(?:\.[a-z0-9-]+){2,}$/i.test(s)) return false;
  if (forbiddenPlatform && s.toLowerCase() === forbiddenPlatform.toLowerCase()) return false;
  return true;
}

/**
 * Extract a clean site name from `<title>` only when the structure is unambiguously
 * `<Auth phrase> <sep> <Site name>` (or wrapped like `Sign in to <Site name>`).
 */
function extractFromStructuredTitle(
  rawTitle: string | undefined,
  hostname: string,
  forbiddenPlatform?: string,
): string | null {
  const clean = cleanText(rawTitle);
  if (!clean) return null;

  // 1. Split by standard title separators: first separate pure auth-only segments (so
  //    "Login to Disney+ | Login or Signup" yields "Login to Disney+" -> "Disney+"),
  //    then fall back to broader auth-containing segments ("Log in to the site | Moodle").
  const parts = clean
    .split(TITLE_SPLIT_RE)
    .map((p) => p.trim())
    .filter(Boolean);
  if (parts.length >= 2 && parts.length <= 3) {
    const predicates = [
      (p: string) => AUTH_ONLY_RE.test(p),
      (p: string) => AUTH_ONLY_RE.test(p) || SEGMENT_HAS_AUTH_RE.test(p),
    ];
    for (const isAuth of predicates) {
      const authParts = parts.filter(isAuth);
      const nonAuth = parts.filter((p) => !isAuth(p));
      if (authParts.length >= 1 && nonAuth.length === 1) {
        const piece = nonAuth[0];
        const unwrapped = unwrapTitleWrapper(piece) ?? piece;
        if (isCleanExtractedTitle(unwrapped, hostname, forbiddenPlatform)) {
          return unwrapped;
        }
      }
    }
  }

  // 2. Single-segment wrapper patterns (e.g. "【楽天】ログイン", "Sign in to Disney+", "Bei DIE ZEIT anmelden").
  const unwrapped = unwrapTitleWrapper(clean);
  if (unwrapped && isCleanExtractedTitle(unwrapped, hostname, forbiddenPlatform)) {
    return unwrapped;
  }

  return null;
}

interface HostResolution {
  kind: "ip-or-local" | "standard" | "multi-tenant";
  hostname: string;
  hostWithPort: string;
  /** Primary label to match against text (e.g. `stackoverflow`, or tenant slug `uchicago`). */
  targetLabel: string;
  /** Registrable domain for domain-hack matching (standard sites only). */
  registrableDomain?: string;
  /** Hosting / SaaS platform display name for multi-tenant hosts (e.g. `Okta`, `GitHub`). */
  platformName?: string;
  /** Fallback string when no signal yields a better title. */
  fallback: string;
}

function pickTenantSubdomain(subdomain: string, platformDomain: string): string | null {
  const parts = subdomain
    .toLowerCase()
    .split(".")
    .filter(Boolean);
  // Walk right-to-left skipping generic wrappers like `my` in `acme.my.salesforce.com`.
  const platformStem = platformDomain.split(".")[0];
  for (let i = parts.length - 1; i >= 0; i--) {
    const part = parts[i];
    if (GENERIC_SUBDOMAINS.has(part) || part === platformStem) continue;
    return part;
  }
  return null;
}

function formatPrivatePlatform(icannStem: string): string {
  const low = icannStem.toLowerCase();
  return PRIVATE_PLATFORM_NAMES[low] ?? titleCaseLabel(icannStem);
}

function resolveHost(url: string): HostResolution {
  let hostname = "";
  let hostWithPort = "";
  try {
    const parsed = new URL(url);
    hostname = parsed.hostname.toLowerCase().replace(/\.$/, "");
    hostWithPort = parsed.port ? `${hostname}:${parsed.port}` : hostname;
  } catch {
    return { kind: "ip-or-local", hostname: "", hostWithPort: "", targetLabel: "", fallback: "" };
  }

  const tld = parseTld(hostname, {
    allowIcannDomains: true,
    allowPrivateDomains: true,
    detectIp: true,
  });

  if (!tld.hostname || tld.isIp || hostname === "localhost" || !tld.domain) {
    return {
      kind: "ip-or-local",
      hostname,
      hostWithPort,
      targetLabel: "",
      fallback: hostWithPort || hostname,
    };
  }

  // 1. Known multi-tenant SaaS / IdP domains (e.g. `uchicago.okta.com`, `acme.slack.com`).
  const knownPlatform = MULTI_TENANT_DOMAINS[tld.domain];
  if (knownPlatform && tld.subdomain) {
    const tenant = pickTenantSubdomain(tld.subdomain, tld.domain);
    if (tenant) {
      return {
        kind: "multi-tenant",
        hostname,
        hostWithPort,
        targetLabel: tenant,
        platformName: knownPlatform,
        fallback: titleCaseLabel(tenant),
      };
    }
  }

  // 2. PSL private suffixes (e.g. `*.github.io`, `*.netlify.app`, `*.herokuapp.com`, `sso.myfritz.net`).
  if (tld.isPrivate) {
    const icann = parseTld(hostname, {
      allowIcannDomains: true,
      allowPrivateDomains: false,
      detectIp: true,
    });
    const platformStem = icann.domainWithoutSuffix || "";
    const subLabel = tld.domainWithoutSuffix || "";

    // Bare private suffix (e.g. `uk.com`, `ddnss.de`, `kasserver.com`) or generic auth subdomain
    // (e.g. `sso.myfritz.net`, `aa.altervista.org`) -> treat as the platform itself.
    if (
      !subLabel ||
      GENERIC_SUBDOMAINS.has(subLabel.toLowerCase()) ||
      subLabel.toLowerCase() === platformStem.toLowerCase()
    ) {
      const label = platformStem || hostname;
      return {
        kind: "standard",
        hostname,
        hostWithPort,
        targetLabel: label,
        registrableDomain: icann.domain || undefined,
        fallback: titleCaseLabel(label) || hostname,
      };
    }

    const platformName = platformStem ? formatPrivatePlatform(platformStem) : undefined;
    return {
      kind: "multi-tenant",
      hostname,
      hostWithPort,
      targetLabel: subLabel,
      platformName,
      fallback: titleCaseLabel(subLabel),
    };
  }

  // 3. Standard website.
  const label = tld.domainWithoutSuffix || hostname;
  // Government/institutional domains whose registrable label itself is an auth word
  // (e.g. `login.gov`, `account.gov.uk`, `login.nhs.uk`): never collapse to bare "Login" / "Account".
  if (GENERIC_SUBDOMAINS.has(label.toLowerCase())) {
    const dom = tld.domain;
    const prettyDom = dom ? dom[0].toUpperCase() + dom.slice(1) : hostname;
    return {
      kind: "standard",
      hostname,
      hostWithPort,
      targetLabel: "",
      registrableDomain: dom,
      fallback: prettyDom,
    };
  }
  return {
    kind: "standard",
    hostname,
    hostWithPort,
    targetLabel: label,
    registrableDomain: tld.domain,
    fallback: titleCaseLabel(label) || hostname,
  };
}

function formatMultiTenant(tenantName: string, platformName: string | undefined): string {
  if (!platformName) return tenantName;
  const lowTenant = tenantName.toLowerCase();
  const lowPlatform = platformName.toLowerCase();
  if (lowTenant.includes(lowPlatform)) return tenantName;
  return `${tenantName} (${platformName})`;
}

/**
 * Infer a clean, human-readable vault entry title for any website without relying on a
 * fixed service catalog.
 */
export function suggestSiteTitle(signals: PageIdentitySignals): string {
  const host = resolveHost(signals.url);
  if (!host.hostname) {
    return cleanText(signals.title) || "Login";
  }

  // Self-hosted / localhost / IP apps: prefer a clean app name from metadata or title, else host[:port].
  if (host.kind === "ip-or-local") {
    for (const raw of [signals.ogSiteName, signals.applicationName, signals.appleAppTitle]) {
      if (isCleanSiteMeta(raw, "", host.hostname)) {
        return cleanText(raw);
      }
    }
    const fromTitle = extractFromStructuredTitle(signals.title, host.hostname);
    if (fromTitle) return fromTitle;
    const rawTitle = cleanText(signals.title);
    if (
      rawTitle &&
      !META_SEP_RE.test(rawTitle) &&
      isCleanExtractedTitle(rawTitle, host.hostname)
    ) {
      return rawTitle;
    }
    return host.fallback;
  }

  const forbiddenPlatform = host.kind === "multi-tenant" ? host.platformName : undefined;
  const isRootOnlyHost =
    host.registrableDomain !== undefined &&
    (host.hostname === host.registrableDomain || host.hostname === `www.${host.registrableDomain}`);

  // Step 1: Clean site-name metadata (`og:site_name` -> `application-name` -> `apple-mobile-web-app-title`).
  for (const raw of [signals.ogSiteName, signals.applicationName, signals.appleAppTitle]) {
    if (
      isCleanSiteMeta(raw, host.targetLabel, host.hostname, {
        allowRootDomain: isRootOnlyHost,
        forbiddenPlatform,
      })
    ) {
      const name = cleanText(raw);
      return host.kind === "multi-tenant" ? formatMultiTenant(name, host.platformName) : name;
    }
  }

  // Step 2: Domain-label match against `<title>` (and rejected metadata) to recover brand casing & spacing.
  for (const raw of [
    signals.title,
    signals.ogSiteName,
    signals.applicationName,
    signals.appleAppTitle,
  ]) {
    const matched = matchLabelInText(raw, host.targetLabel, host.registrableDomain);
    if (matched) {
      return host.kind === "multi-tenant"
        ? formatMultiTenant(matched, host.platformName)
        : matched;
    }
  }

  // Step 3: Strict structured `<title>` extraction (e.g. `ログイン - ニコニコ`, `npm | Sign In`, `Monash University - Sign In`).
  const fromTitle = extractFromStructuredTitle(signals.title, host.hostname, forbiddenPlatform);
  if (fromTitle) {
    return host.kind === "multi-tenant"
      ? formatMultiTenant(fromTitle, host.platformName)
      : fromTitle;
  }

  // Step 4: Clean PSL fallback.
  return host.kind === "multi-tenant"
    ? formatMultiTenant(host.fallback, host.platformName)
    : host.fallback;
}

/**
 * Normalize a captured page URL before storing it in a new login entry: strips transient
 * OAuth `state`, session tokens, and login paths while keeping scheme, host, and port.
 */
export function normalizeLoginUrl(rawUrl: string): string {
  const trimmed = rawUrl.trim();
  if (!trimmed) return "";
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "http:" || parsed.protocol === "https:") {
      return parsed.origin;
    }
    return trimmed;
  } catch {
    return trimmed;
  }
}
