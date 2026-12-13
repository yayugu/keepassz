import nacl from "tweetnacl";

export interface BoxKeyPair {
  publicKey: Uint8Array;
  secretKey: Uint8Array;
}

export function generateKeyPair(): BoxKeyPair {
  const kp = nacl.box.keyPair();
  return { publicKey: kp.publicKey, secretKey: kp.secretKey };
}

export function randomNonce(): Uint8Array {
  return nacl.randomBytes(nacl.box.nonceLength);
}

export function randomClientId(): string {
  return toBase64(nacl.randomBytes(24));
}

export function toBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary);
}

export function fromBase64(b64: string): Uint8Array {
  const binary = atob(b64);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

/**
 * Matches keepassz-core/src/browser/crypto.rs `increment_nonce` (little-endian +1).
 */
export function incrementNonce(nonceB64: string): string {
  const bytes = fromBase64(nonceB64);
  for (let i = 0; i < bytes.length; i++) {
    const sum = bytes[i] + 1;
    bytes[i] = sum & 0xff;
    if (sum <= 0xff) break;
  }
  return toBase64(bytes);
}

export function encryptBox(
  plaintextJson: Record<string, unknown>,
  nonceB64: string,
  serverPublicKey: Uint8Array,
  clientSecretKey: Uint8Array,
): string {
  const encoded = new Uint8Array(new TextEncoder().encode(JSON.stringify(plaintextJson)));
  const nonce = fromBase64(nonceB64);
  const cipher = nacl.box(encoded, nonce, serverPublicKey, clientSecretKey);
  return toBase64(cipher);
}

export function decryptBox<T = Record<string, unknown>>(
  cipherB64: string,
  nonceB64: string,
  serverPublicKey: Uint8Array,
  clientSecretKey: Uint8Array,
): T | null {
  try {
    const cipher = fromBase64(cipherB64);
    const nonce = fromBase64(nonceB64);
    const plain = nacl.box.open(cipher, nonce, serverPublicKey, clientSecretKey);
    if (!plain) return null;
    return JSON.parse(new TextDecoder().decode(plain)) as T;
  } catch {
    return null;
  }
}
