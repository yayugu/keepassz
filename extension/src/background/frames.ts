/**
 * Which frames of a tab get secrets.
 *
 * Content scripts run in every frame, including cross-origin ads and widgets. A fill started
 * outside the page (popup, keyboard shortcut) asks the frames that have fields to claim it,
 * then sends credentials only to the frames that may have them:
 *
 * - logins: the frames of a site the entry is saved for (a sign-in iframe on another domain
 *   included); for an entry saved for none of them, the top page and its same-origin frames;
 * - cards: the top frame, frames of the top page's origin or of the frame the user picked the
 *   card in, and hosted fields of well-known payment providers (card number, expiry and CVC
 *   often sit in separate provider iframes).
 */

export interface FrameClaim {
  frameId: number;
  url: string;
  /** The frame has keyboard focus (and it is not on a child frame). */
  focused: boolean;
}

export type ClaimKind = "login" | "card" | "autofill";

interface Session {
  tabId: number;
  claims: FrameClaim[];
}

const sessions = new Map<string, Session>();
/** Frames answer synchronously; this covers busy pages and many frames. */
const CLAIM_WINDOW_MS = 160;

/** Asks every frame of the tab whether it has fields for `kind`, and collects the answers. */
export async function collectClaims(tabId: number, kind: ClaimKind): Promise<FrameClaim[]> {
  const fillId = crypto.randomUUID();
  const session: Session = { tabId, claims: [] };
  sessions.set(fillId, session);
  try {
    chrome.tabs.sendMessage(tabId, { type: "kpz-fill-request", fillId, kind }).catch(() => {});
    await new Promise((resolve) => setTimeout(resolve, CLAIM_WINDOW_MS));
    return session.claims.slice().sort((a, b) => a.frameId - b.frameId);
  } finally {
    sessions.delete(fillId);
  }
}

/** A frame's answer to `kpz-fill-request`. */
export function recordClaim(
  msg: Record<string, unknown>,
  sender: chrome.runtime.MessageSender,
): boolean {
  const session = sessions.get(String(msg.fillId ?? ""));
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

/**
 * The frame's URL, from the browser where it can tell. Frames without a URL of their own
 * (about:blank, srcdoc) report their creator's; that is trusted only within the origin the
 * browser vouches for.
 */
export function senderFrameUrl(sender: chrome.runtime.MessageSender, reported = ""): string {
  if (isWebUrl(sender.url)) return sender.url;
  const origin = (sender as { origin?: string }).origin;
  if (isWebUrl(origin)) {
    return isWebUrl(reported) && originOf(reported) === origin ? reported : `${origin}/`;
  }
  // Firefox gives neither for about:blank frames; the content script's answer is all there is.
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

/** Hosts of payment providers' hosted card fields (iframes on the merchant's page). */
const PAYMENT_FRAME_DOMAINS = [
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
  return PAYMENT_FRAME_DOMAINS.some((d) => host === d || host.endsWith(`.${d}`));
}

/**
 * Frames that get a login picked outside the page. The frames of a site the entry is saved for,
 * when there are any (a sign-in iframe gets it, the page's newsletter box does not); otherwise
 * the page and its same-origin frames, as the user asked for this entry here (`matched` false).
 */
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
  return { frames: claims.filter((c) => c.frameId === 0 || sameOrigin(c.url, topUrl)), matched: false };
}

export function cardFrames(
  claims: FrameClaim[],
  topUrl: string,
  initiator?: { frameId: number; url: string },
): FrameClaim[] {
  return claims.filter((c) =>
    c.frameId === 0
    || c.frameId === initiator?.frameId
    || sameOrigin(c.url, topUrl)
    || (initiator && sameOrigin(c.url, initiator.url))
    || isPaymentFrame(c.url));
}
