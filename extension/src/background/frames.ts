export interface FrameClaim {
  frameId: number;
  url: string;
  focused: boolean;
}

export type ClaimKind = "login" | "card" | "autofill";

interface ClaimSession {
  tabId: number;
  claims: FrameClaim[];
}

const claimSessions = new Map<string, ClaimSession>();
const CLAIM_COLLECTION_WINDOW_MS = 160;

export async function collectClaims(tabId: number, kind: ClaimKind): Promise<FrameClaim[]> {
  const fillId = crypto.randomUUID();
  const session: ClaimSession = { tabId, claims: [] };
  claimSessions.set(fillId, session);
  try {
    chrome.tabs.sendMessage(tabId, { type: "kpz-fill-request", fillId, kind }).catch(() => {});
    await new Promise((resolve) => setTimeout(resolve, CLAIM_COLLECTION_WINDOW_MS));
    return session.claims.slice().sort((a, b) => a.frameId - b.frameId);
  } finally {
    claimSessions.delete(fillId);
  }
}

export function recordClaim(
  msg: Record<string, unknown>,
  sender: chrome.runtime.MessageSender,
): boolean {
  const session = claimSessions.get(String(msg.fillId ?? ""));
  if (!session || sender.tab?.id !== session.tabId || typeof sender.frameId !== "number") return false;
  if (session.claims.some((c) => c.frameId === sender.frameId)) return true;
  session.claims.push({
    frameId: sender.frameId,
    url: senderFrameUrl(sender, typeof msg.url === "string" ? msg.url : ""),
    focused: Boolean(msg.focused),
  });
  return true;
}

function isWebUrl(url: string | undefined): url is string {
  return Boolean(url && /^https?:\/\//i.test(url));
}

export function senderFrameUrl(sender: chrome.runtime.MessageSender, reported = ""): string {
  if (isWebUrl(sender.url)) return sender.url;
  const senderOrigin = (sender as { origin?: string }).origin;
  if (isWebUrl(senderOrigin)) {
    return isWebUrl(reported) && originOf(reported) === senderOrigin ? reported : `${senderOrigin}/`;
  }
  // Firefox omits sender.url and sender.origin for about:blank frames.
  return isWebUrl(reported) ? reported : "";
}

export function originOf(url: string): string {
  try {
    const u = new URL(url);
    return /^https?:$/.test(u.protocol) ? u.origin : "";
  } catch {
    return "";
  }
}

export function sameOrigin(a: string, b: string): boolean {
  const oa = originOf(a);
  return Boolean(oa) && oa === originOf(b);
}

const PAYMENT_PROVIDER_HOSTS = [
  "stripe.com",
  "braintreegateway.com",
  "braintree-api.com",
  "adyen.com",
  "adyenpayments.com",
  "paypal.com",
  "squarecdn.com",
  "squareup.com",
  "checkout.com",
  "recurly.com",
  "chargebee.com",
  "spreedly.com",
  "shopifycs.com",
  "shopifyinc.com",
  "cybersource.com",
  "authorize.net",
  "mollie.com",
  "paddle.com",
  "razorpay.com",
  "worldpay.com",
  "pay.jp",
  "komoju.com",
  "mul-pay.jp",
  "gmo-pg.com",
  "sbpayment.jp",
  "veritrans.co.jp",
];

export function isPaymentFrame(url: string): boolean {
  if (!url.startsWith("https://")) return false;
  let host: string;
  try {
    host = new URL(url).hostname.toLowerCase();
  } catch {
    return false;
  }
  return PAYMENT_PROVIDER_HOSTS.some((d) => host === d || host.endsWith(`.${d}`));
}

function isTopOrSameOrigin(claim: FrameClaim, topUrl: string): boolean {
  return claim.frameId === 0 || sameOrigin(claim.url, topUrl);
}

export async function loginFrames(
  claims: FrameClaim[],
  topUrl: string,
  entryMatches: (url: string) => Promise<boolean>,
): Promise<{ frames: FrameClaim[]; matched: boolean }> {
  const matching: FrameClaim[] = [];
  for (const c of claims) {
    if (isWebUrl(c.url) && (await entryMatches(c.url).catch(() => false))) matching.push(c);
  }
  if (matching.length) return { frames: matching, matched: true };
  return { frames: claims.filter((c) => isTopOrSameOrigin(c, topUrl)), matched: false };
}

export function cardFrames(
  claims: FrameClaim[],
  topUrl: string,
  initiator?: { frameId: number; url: string },
): FrameClaim[] {
  return claims.filter((c) =>
    isTopOrSameOrigin(c, topUrl)
    || c.frameId === initiator?.frameId
    || (initiator && sameOrigin(c.url, initiator.url))
    || isPaymentFrame(c.url));
}
