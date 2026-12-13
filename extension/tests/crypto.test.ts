import { describe, expect, it } from "vitest";
import {
  decryptBox,
  encryptBox,
  generateKeyPair,
  incrementNonce,
  randomNonce,
  toBase64,
} from "../src/shared/crypto";

describe("NaCl crypto compatibility", () => {
  it("roundtrips box encrypt/decrypt and increments little-endian nonce", () => {
    const client = generateKeyPair();
    const server = generateKeyPair();
    const n0 = toBase64(randomNonce());
    const n1 = incrementNonce(n0);
    expect(n1).not.toBe(n0);

    const payload = { action: "kpz-search-entries", query: "github" };
    const cipher = encryptBox(payload, n0, server.publicKey, client.secretKey);
    const plain = decryptBox<typeof payload>(cipher, n0, client.publicKey, server.secretKey);
    expect(plain).toEqual(payload);
  });

  it("handles carry across byte boundary in incrementNonce", () => {
    const bytes = new Uint8Array(24);
    bytes[0] = 0xff;
    bytes[1] = 0x00;
    const next = incrementNonce(toBase64(bytes));
    const expected = new Uint8Array(24);
    expected[0] = 0x00;
    expected[1] = 0x01;
    expect(next).toBe(toBase64(expected));
  });
});
