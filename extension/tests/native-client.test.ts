import { describe, expect, it } from "vitest";
import { NativeClient } from "../src/background/native-client";
import { decryptBox, encryptBox, generateKeyPair, incrementNonce } from "../src/shared/crypto";

type Frame = { action: string; message: string; nonce: string };

function connectedClient() {
  const server = generateKeyPair();
  const client = new NativeClient();
  const sent: Frame[] = [];
  const internals = client as unknown as {
    port: unknown;
    serverPublicKey: Uint8Array;
    keyPair: { publicKey: Uint8Array; secretKey: Uint8Array };
    handleMessage: (msg: Record<string, unknown>) => void;
  };
  internals.port = { postMessage: (frame: Frame) => sent.push(frame) };
  internals.serverPublicKey = server.publicKey;
  return { server, client, sent, internals };
}

describe("NativeClient replies", () => {
  it("pairs concurrent requests of one action with their replies by nonce, in any order", async () => {
    const { server, client, sent, internals } = connectedClient();

    const first = client.sendEncrypted("kpz-capabilities", { tag: "first" });
    const second = client.sendEncrypted("kpz-capabilities", { tag: "second" });
    await Promise.resolve();
    expect(sent).toHaveLength(2);

    // The host answers the second request first.
    for (const frame of [...sent].reverse()) {
      const request = decryptBox(frame.message, frame.nonce, internals.keyPair.publicKey, server.secretKey)!;
      const nonce = incrementNonce(frame.nonce);
      internals.handleMessage({
        action: frame.action,
        nonce,
        message: encryptBox({ action: frame.action, echo: request.tag }, nonce, internals.keyPair.publicKey, server.secretKey),
      });
    }
    await expect(first).resolves.toMatchObject({ echo: "first" });
    await expect(second).resolves.toMatchObject({ echo: "second" });
  });

  it("delivers an error only to the request it answers", async () => {
    const { server, client, sent, internals } = connectedClient();
    const first = client.sendEncrypted("get-logins", { url: "https://a.test/" });
    const second = client.sendEncrypted("get-logins", { url: "https://b.test/" });
    await Promise.resolve();
    const [a, b] = sent;

    // The second request fails first; the first one then succeeds.
    internals.handleMessage({
      action: "get-logins",
      errorCode: "15",
      error: "No logins found",
      nonce: incrementNonce(b.nonce),
    });
    const nonce = incrementNonce(a.nonce);
    internals.handleMessage({
      action: "get-logins",
      nonce,
      message: encryptBox({ action: "get-logins", count: 1 }, nonce, internals.keyPair.publicKey, server.secretKey),
    });
    await expect(first).resolves.toMatchObject({ count: 1 });
    await expect(second).rejects.toMatchObject({ errorCode: "15" });
  });
});
