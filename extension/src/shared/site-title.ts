import { parse as parseTld } from "tldts";

export interface PageIdentitySignals {
  url: string;
  title?: string;
  ogSiteName?: string;
  applicationName?: string;
  appleAppTitle?: string;
}

const BIDI_AND_INVISIBLE_CHARS_RE = /[\u00AD\u200B-\u200F\u202A-\u202E\u2060-\u2069\uFEFF]/g;
const CONTROL_CHARS_RE = /[\u0000-\u001F\u007F]/g;

function cleanText(raw: string | undefined): string {
  if (!raw) return "";
  return raw
    .replace(BIDI_AND_INVISIBLE_CHARS_RE, "")
    .replace(CONTROL_CHARS_RE, " ")
    .replace(/\s+/g, " ")
    .trim();
}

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

const AUTH_ONLY_PHRASES_BY_LOCALE = {
  en: "(?:log\\s*in|login|sign\\s*in|signin|sign\\s*up|signup|register|registration|create(?:\\s+an?)?\\s+account|(?:log\\s*in|login|sign\\s*in|signin)\\s*(?:or|/|&)\\s*(?:sign\\s*up|signup|register|create(?:\\s+an?)?\\s+account)|member\\s+login|user\\s+login|customer\\s+login|account\\s+login|welcome|my\\s+account|account|accounts|account\\s+manager|identifier|continue|authorize|authentication|single\\s+sign[-\\s]on|sso|home|members|portal|login\\s+page)",
  ja: "(?:ログイン|サインイン|新規登録|会員登録|新規会員登録|アカウント作成|ログイン[・/／]新規登録|新規登録[・/／]ログイン|ログインする|ログイン画面(?:top)?|マイページ|会員ログイン|お客様サイト|ホーム)",
  de: "(?:anmelden|anmeldung|einloggen|registrieren|konto\\s+erstellen|anmelden\\s+oder\\s+konto\\s+erstellen|mein\\s+konto)",
  fr: "(?:connexion|se\\s+connecter|s['’]inscrire|inscription|cr[ée]er\\s+un\\s+compte|se\\s+connecter\\s+ou\\s+cr[ée]er\\s+un\\s+compte|espace\\s+client|mon\\s+compte)",
  es_pt_it: "(?:iniciar\\s+sesi[óo]n|iniciar\\s+sess[ãa]o|entrar|reg[íi]strate|registrarse|crear\\s+cuenta|accedi|accedi\\s+per\\s+continuare|accesso|area\\s+clienti|minha\\s+conta|mi\\s+cuenta|cadastre[-\\s]se)",
  nl_sv_pl_tr_ru: "(?:inloggen|aanmelden|aanmelden\\s+of\\s+een\\s+account\\s+aanmaken|logga\\s+in|logowanie|zaloguj\\s+si[ęe]|giri[şs]|giri[şs]\\s+yap|[üu]ye\\s+giri[şs]i|kay[ıi]t\\s+ol|[üu]ye\\s+ol|[üu]ye\\s+giri[şs]\\s+sayfas[ıi]\\s*&\\s*[üu]ye\\s+ol|вход|авторизация|войти|регистрация)",
  zh_ko: "(?:登录|登入|注册|註冊|用户中心|會員登入|會員中心|로그인|회원가입|계정|회원)",
} as const;

const AUTH_ONLY_RE = new RegExp(
  `^(?:${Object.values(AUTH_ONLY_PHRASES_BY_LOCALE).join("|")})[\\s!！.。]*$`,
  "i",
);

const AUTH_POLLUTION_RE =
  /\b(?:log\s*in|login|sign\s*in|signin|sign\s*up|signup|register|registration|free\s+trial|login\s+service|account\s+manager|your\s+application|my\s+account|create\s+(?:an?\s+)?account|accounts?|konten?|comptes?|anmelden|einloggen|connexion|inloggen|logowanie|giri[şs]|kay[ıi]t)\b|ログイン|サインイン|新規登録|会員登録|ログイン画面|登录|登入|注册|註冊|로그인|회원가입|авторизация|hosted\s+on|alojado\s+en|hébergé\s+sur|hospedado\s+em|ga\s+kirish/i;

const GENERIC_PLACEHOLDER_RE =
  /^(?:home|index|welcome|members?|users?|client|customer|portal|dashboard|admin|app|web|website|site|page|untitled|loading\.{0,3}|error|redirecting\.{0,3}|your\s+application|my\s+app|monetization|sign\s*in|log\s*in|会員|トップ|トップページ|ホーム|회원|знакомства)$/i;

const INTERNAL_CODENAME_RE =
  /^[a-z0-9]+[-_](?:frontend|backend|web|app|client|ui|auth|sso|portal|login|api|spa|fe|be)$/i;

const AUTH_VENDOR_RE =
  /^(?:fusionauth|keycloak|authelia|authentik|dex|ory|hydra|cas|shibboleth|adfs|openid|oauth|okta|auth0|cognito)$/i;

const META_TAGLINE_SEPARATOR_RE = /\s[|｜–—•]\s|\s-\s|[|｜：]/;

const PROMOTIONAL_BOILERPLATE_RE =
  /【公式】|公式通販|公式サイト|なら|無料|通販|マーケットプレイス|情報サイト|求人|모바일\s*쇼핑|좋은\s*일이|online\s+courses|free\s+solution|official\s+site|all\s+your\s+\w+\s+problems/i;

const CONTAINS_ALPHANUMERIC_RE = /[\p{L}\p{N}]/u;

const SEGMENT_HAS_AUTH_RE =
  /\b(?:log\s*in|login|sign\s*in|signin|sign\s*up|signup|register|registration|anmelden|einloggen|connexion|se\s+connecter|iniciar\s+sesi[óo]n|accedi|inloggen|logga\s+in|logowanie|giri[şs]|kay[ıi]t)\b|ログイン|サインイン|新規登録|会員登録|登录|登入|注册|로그인|회원가입|авторизация|вход/i;

const CJK_RE = /[\u3000-\u9FFF\uAC00-\uD7AF\uF900-\uFAFF]/;

const TITLE_SPLIT_RE = /\s+(?:\||｜|-|–|—|·|•|::|:|：|∞|\/)\s+|\s*[|｜：]\s*/;

const PREFIX_TITLE_WRAPPER_RES: readonly RegExp[] = [
  /^(?:log\s*in|login|sign\s*in|signin|sign\s*up|register|welcome|continue)\s+(?:to|with|at)\s+(?:the\s+|your\s+)?(.+?)(?:\s+account)?[!！.]*$/i,
  /^bei\s+(.+?)\s+(?:anmelden|einloggen)[!！.]*$/i,
  /^connexion\s+[àa]\s+(?:mon\s+compte\s+|votre\s+compte\s+)?(.+?)[!！.]*$/i,
  /^se\s+connecter\s+[àa]\s+(.+?)[!！.]*$/i,
  /^iniciar\s+sesi[óo]n\s+en\s+(.+?)[!！.]*$/i,
  /^accedi\s+a\s+(.+?)[!！.]*$/i,
  /^【([^【】]{2,24})】\s*(?:ログイン|サインイン|新規登録|会員登録|マイページ)$/,
];

const SUFFIX_AUTH_TITLE_WRAPPER_RE =
  /^([\p{L}\p{N}][\p{L}\p{N}.&+'’\- ]{0,24}?)\s+(?:log\s*in|login|sign\s*in|signin|sign\s*up|giri[şs]|로그인|ログイン|サインイン)$/iu;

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

function isCleanSiteMeta(
  raw: string | undefined,
  targetLabel: string,
  hostname: string,
  opts: { allowRootDomain?: boolean; forbiddenPlatform?: string } = {},
): boolean {
  const s = cleanText(raw);
  if (!s) return false;
  if (s.length === 1) {
    return /^[A-Z]$/.test(s) && s.toLowerCase() === targetLabel.toLowerCase();
  }
  const maxLen = CJK_RE.test(s) ? 18 : 32;
  if (s.length > maxLen) return false;
  if (/^https?:\/\//i.test(s) || s.includes("://")) return false;
  if (AUTH_ONLY_RE.test(s) || AUTH_POLLUTION_RE.test(s)) return false;
  if (GENERIC_PLACEHOLDER_RE.test(s)) return false;
  if (META_TAGLINE_SEPARATOR_RE.test(s)) return false;
  if (PROMOTIONAL_BOILERPLATE_RE.test(s)) return false;
  if (INTERNAL_CODENAME_RE.test(s)) return false;
  if (!CONTAINS_ALPHANUMERIC_RE.test(s) || /\{\{.*\}\}/.test(s)) return false;
  if (AUTH_VENDOR_RE.test(s) && targetLabel.toLowerCase() !== s.toLowerCase()) return false;
  const isShortUnrelatedCode = /^[a-z]{2,4}$/.test(s) && !targetLabel.toLowerCase().includes(s);
  if (isShortUnrelatedCode) return false;
  if (isHostLikeString(s, hostname) && !opts.allowRootDomain) return false;
  if (opts.forbiddenPlatform && s.toLowerCase() === opts.forbiddenPlatform.toLowerCase()) {
    return false;
  }
  return true;
}

function buildBrandMatchCandidates(
  label: string,
  fullDomain?: string,
): Array<{ key: string; isDomainHack: boolean }> {
  const keys: Array<{ key: string; isDomainHack: boolean }> = [];
  if (label && label.length >= 2) keys.push({ key: label, isDomainHack: false });
  if (fullDomain && fullDomain.includes(".")) {
    const joined = fullDomain.replace(/\./g, "");
    if (joined.length >= 4 && joined.toLowerCase() !== label.toLowerCase()) {
      keys.push({ key: joined, isDomainHack: true });
    }
  }
  return keys;
}

function matchLabelInText(
  text: string | undefined,
  label: string,
  fullDomain?: string,
): string | null {
  const clean = cleanText(text);
  if (!clean) return null;

  for (const { key, isDomainHack } of buildBrandMatchCandidates(label, fullDomain)) {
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

    const isInsideUrlOrEmail = before === "/" || before === "." || before === "@";
    if (isInsideUrlOrEmail || matched.length > stripped.length + 3) continue;
    const isShortLowercaseWord = stripped.length <= 3 && /[a-z]/i.test(stripped) && !/[A-Z]/.test(matched);
    if (isShortLowercaseWord) continue;
    const isLowercaseDomainStem = after === "." && matched === matched.toLowerCase() && /[a-z]/.test(matched);
    if (isLowercaseDomainStem) continue;
    return matched;
  }
  return null;
}

function unwrapTitleWrapper(text: string): string | null {
  for (const re of PREFIX_TITLE_WRAPPER_RES) {
    const m = text.match(re);
    const inner = m?.[1]?.trim();
    if (inner) return inner;
  }
  const suffixMatch = text.match(SUFFIX_AUTH_TITLE_WRAPPER_RE);
  const inner = suffixMatch?.[1]?.trim();
  if (inner && !SENTENCE_FRAGMENT_RE.test(inner)) return inner;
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
  if (PROMOTIONAL_BOILERPLATE_RE.test(s)) return false;
  if (META_TAGLINE_SEPARATOR_RE.test(s)) return false;
  if (INTERNAL_CODENAME_RE.test(s)) return false;
  if (!CONTAINS_ALPHANUMERIC_RE.test(s)) return false;
  if (isHostLikeString(s, hostname)) return false;
  const looksLikeSubdomainHost = /^[a-z0-9-]+(?:\.[a-z0-9-]+){2,}$/i.test(s);
  if (looksLikeSubdomainHost) return false;
  if (forbiddenPlatform && s.toLowerCase() === forbiddenPlatform.toLowerCase()) return false;
  return true;
}

function extractFromSeparatedTitle(
  clean: string,
  hostname: string,
  forbiddenPlatform?: string,
): string | null {
  const parts = clean
    .split(TITLE_SPLIT_RE)
    .map((p) => p.trim())
    .filter(Boolean);
  if (parts.length < 2 || parts.length > 3) return null;

  const authPredicates = [
    (p: string) => AUTH_ONLY_RE.test(p),
    (p: string) => AUTH_ONLY_RE.test(p) || SEGMENT_HAS_AUTH_RE.test(p),
  ];
  for (const isAuth of authPredicates) {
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
  return null;
}

function extractFromStructuredTitle(
  rawTitle: string | undefined,
  hostname: string,
  forbiddenPlatform?: string,
): string | null {
  const clean = cleanText(rawTitle);
  if (!clean) return null;

  const separated = extractFromSeparatedTitle(clean, hostname, forbiddenPlatform);
  if (separated) return separated;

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
  targetLabel: string;
  registrableDomain?: string;
  platformName?: string;
  fallback: string;
}

function pickTenantSubdomain(subdomain: string, platformDomain: string): string | null {
  const parts = subdomain
    .toLowerCase()
    .split(".")
    .filter(Boolean);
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

function resolvePrivateSuffixHost(
  hostname: string,
  hostWithPort: string,
  subLabel: string,
): HostResolution {
  const icann = parseTld(hostname, {
    allowIcannDomains: true,
    allowPrivateDomains: false,
    detectIp: true,
  });
  const platformStem = icann.domainWithoutSuffix || "";
  const isBareOrGenericSubdomain =
    !subLabel ||
    GENERIC_SUBDOMAINS.has(subLabel.toLowerCase()) ||
    subLabel.toLowerCase() === platformStem.toLowerCase();

  if (isBareOrGenericSubdomain) {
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

function resolveStandardHost(
  hostname: string,
  hostWithPort: string,
  domain: string,
  domainWithoutSuffix: string | null,
): HostResolution {
  const label = domainWithoutSuffix || hostname;
  if (GENERIC_SUBDOMAINS.has(label.toLowerCase())) {
    const prettyDom = domain ? domain[0].toUpperCase() + domain.slice(1) : hostname;
    return {
      kind: "standard",
      hostname,
      hostWithPort,
      targetLabel: "",
      registrableDomain: domain,
      fallback: prettyDom,
    };
  }
  return {
    kind: "standard",
    hostname,
    hostWithPort,
    targetLabel: label,
    registrableDomain: domain,
    fallback: titleCaseLabel(label) || hostname,
  };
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

  if (tld.isPrivate) {
    return resolvePrivateSuffixHost(hostname, hostWithPort, tld.domainWithoutSuffix || "");
  }

  return resolveStandardHost(hostname, hostWithPort, tld.domain, tld.domainWithoutSuffix);
}

function formatMultiTenant(tenantName: string, platformName: string | undefined): string {
  if (!platformName) return tenantName;
  const lowTenant = tenantName.toLowerCase();
  const lowPlatform = platformName.toLowerCase();
  if (lowTenant.includes(lowPlatform)) return tenantName;
  return `${tenantName} (${platformName})`;
}

function applyPlatformSuffix(host: HostResolution, name: string): string {
  return host.kind === "multi-tenant" ? formatMultiTenant(name, host.platformName) : name;
}

function suggestLocalOrIpTitle(signals: PageIdentitySignals, host: HostResolution): string {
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
    !META_TAGLINE_SEPARATOR_RE.test(rawTitle) &&
    isCleanExtractedTitle(rawTitle, host.hostname)
  ) {
    return rawTitle;
  }
  return host.fallback;
}

export function suggestSiteTitle(signals: PageIdentitySignals): string {
  const host = resolveHost(signals.url);
  if (!host.hostname) {
    return cleanText(signals.title) || "Login";
  }

  if (host.kind === "ip-or-local") {
    return suggestLocalOrIpTitle(signals, host);
  }

  const forbiddenPlatform = host.kind === "multi-tenant" ? host.platformName : undefined;
  const isRootOnlyHost =
    host.registrableDomain !== undefined &&
    (host.hostname === host.registrableDomain || host.hostname === `www.${host.registrableDomain}`);

  for (const raw of [signals.ogSiteName, signals.applicationName, signals.appleAppTitle]) {
    if (
      isCleanSiteMeta(raw, host.targetLabel, host.hostname, {
        allowRootDomain: isRootOnlyHost,
        forbiddenPlatform,
      })
    ) {
      return applyPlatformSuffix(host, cleanText(raw));
    }
  }

  for (const raw of [
    signals.title,
    signals.ogSiteName,
    signals.applicationName,
    signals.appleAppTitle,
  ]) {
    const matched = matchLabelInText(raw, host.targetLabel, host.registrableDomain);
    if (matched) return applyPlatformSuffix(host, matched);
  }

  const fromTitle = extractFromStructuredTitle(signals.title, host.hostname, forbiddenPlatform);
  if (fromTitle) return applyPlatformSuffix(host, fromTitle);

  return applyPlatformSuffix(host, host.fallback);
}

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
