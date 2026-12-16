import { describe, expect, it } from "vitest";
import {
  cardFrames, isPaymentFrame, loginFrames, sameOrigin, senderFrameUrl, type FrameClaim,
} from "../src/background/frames";

const claim = (frameId: number, url: string, focused = false): FrameClaim => ({ frameId, url, focused });
const sender = (url: string, origin?: string) =>
  ({ url, origin, tab: { id: 1 }, frameId: 3 }) as unknown as chrome.runtime.MessageSender;

describe("frame URLs", () => {
  it("prefers the browser's record of the frame", () => {
    expect(senderFrameUrl(sender("https://login.example/x"), "https://evil.test/")).toBe("https://login.example/x");
  });

  it("trusts an about:blank frame's report only within the origin the browser gives", () => {
    expect(senderFrameUrl(sender("about:blank", "https://shop.example"), "https://shop.example/checkout"))
      .toBe("https://shop.example/checkout");
    expect(senderFrameUrl(sender("about:blank", "https://ads.example"), "https://shop.example/checkout"))
      .toBe("https://ads.example/");
  });

  it("compares origins, not hosts", () => {
    expect(sameOrigin("https://a.example/x", "https://a.example/y")).toBe(true);
    expect(sameOrigin("http://a.example/", "https://a.example/")).toBe(false);
    expect(sameOrigin("about:blank", "about:blank")).toBe(false);
  });
});

describe("login fills across frames", () => {
  const top = "https://shop.example/login";
  const claims = [
    claim(0, top),
    claim(4, "https://shop.example/embedded"),
    claim(7, "https://accounts.idp.example/signin"),
    claim(9, "https://ads.tracker.example/"),
  ];

  it("fills only the frames of a site the entry is for", async () => {
    const res = await loginFrames(claims, top, async (url) => url.startsWith("https://accounts.idp.example/"));
    expect(res).toMatchObject({ matched: true });
    expect(res.frames.map((c) => c.frameId)).toEqual([7]);
  });

  it("fills the page and its own frames with an entry saved for none of them", async () => {
    const res = await loginFrames(claims, top, async () => false);
    expect(res).toMatchObject({ matched: false });
    expect(res.frames.map((c) => c.frameId)).toEqual([0, 4]);
  });
});

describe("card fills across frames", () => {
  const top = "https://shop.example/checkout";
  const claims = [
    claim(0, top),
    claim(2, "https://js.stripe.com/v3/elements-inner-card.html"),
    claim(3, "https://js.stripe.com/v3/elements-inner-exp.html"),
    claim(5, "https://pay.example-psp.test/fields"),
    claim(6, "https://ads.tracker.example/"),
  ];

  it("fills hosted fields of known payment providers", () => {
    expect(cardFrames(claims, top).map((c) => c.frameId)).toEqual([0, 2, 3]);
  });

  it("fills the frame the card was picked in, and its siblings of the same origin", () => {
    const initiator = { frameId: 5, url: "https://pay.example-psp.test/fields" };
    expect(cardFrames([...claims, claim(8, "https://pay.example-psp.test/cvc")], top, initiator).map((c) => c.frameId))
      .toEqual([0, 2, 3, 5, 8]);
  });

  it("recognises payment providers by registrable domain only", () => {
    expect(isPaymentFrame("https://js.stripe.com/v3/")).toBe(true);
    expect(isPaymentFrame("https://checkoutshopper-live.adyen.com/x")).toBe(true);
    expect(isPaymentFrame("https://stripe.com.evil.test/")).toBe(false);
    expect(isPaymentFrame("http://js.stripe.com/")).toBe(false);
  });
});
