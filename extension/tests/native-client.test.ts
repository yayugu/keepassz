import { describe, expect, it } from "vitest";
import { NativeClient } from "../src/background/native-client";
import { decryptBox, encryptBox, generateKeyPair, incrementNonce } from "../src/shared/crypto";

describe("NativeClient replies", () => {
  it("pairs concurrent requests of one action with their replies by nonce, in any order", async () => {
    const server = generateKeyPair();
    const client = new NativeClient();
    const sent: Array<{ action: string; message: string; nonce: string }> = [];
    const internals = client as unknown as {
      port: unknown;
      serverPublicKey: Uint8Array;
      keyPair: { publicKey: Uint8Array; secretKey: Uint8Array };
      handleMessage: (msg: Record<string, unknown>) => void;
    };
    internals.port = { postMessage: (frame: (typeof sent)[number]) => sent.push(frame) };
    internals.serverPublicKey = server.publicKey;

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
});
