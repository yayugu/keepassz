//! NaCl `crypto_box` (X25519 + XSalsa20-Poly1305) helpers for the KeePassXC-Browser protocol.
//!
//! The extension uses TweetNaCl's `nacl.box`, which is byte-compatible with libsodium's
//! `crypto_box_easy` (16-byte Poly1305 tag prepended to the ciphertext). Keys, nonces, and
//! ciphertexts travel as standard base64 strings.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use crypto_box::aead::generic_array::GenericArray;
use crypto_box::aead::{Aead, OsRng};
use std::sync::Arc;

use crypto_box::{PublicKey, SalsaBox, SecretKey};

pub const NONCE_LEN: usize = 24;
pub const KEY_LEN: usize = 32;

/// Largest plaintext we are willing to encrypt or decrypt (matches KeePassXC's 1 MiB limit).
pub const MAX_MESSAGE_LEN: usize = 1024 * 1024;

pub fn b64_encode(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    B64.decode(s.trim()).ok()
}

/// Little-endian increment of a base64 nonce (libsodium `sodium_increment`).
/// Every reply must carry the request nonce incremented by one.
pub fn increment_nonce(nonce_b64: &str) -> Option<String> {
    let mut n = b64_decode(nonce_b64)?;
    if n.len() != NONCE_LEN {
        return None;
    }
    let mut carry: u16 = 1;
    for b in n.iter_mut() {
        carry += u16::from(*b);
        *b = carry as u8;
        carry >>= 8;
    }
    Some(b64_encode(&n))
}

/// Fresh random 24-byte nonce (used by tests and the dev client).
pub fn random_nonce() -> String {
    let mut n = [0u8; NONCE_LEN];
    getrandom::fill(&mut n).expect("OS RNG unavailable");
    b64_encode(&n)
}

/// Ephemeral X25519 key pair generated per browser connection (`change-public-keys`).
pub struct KeyPair {
    secret: SecretKey,
}

impl KeyPair {
    pub fn generate() -> Self {
        Self {
            secret: SecretKey::generate(&mut OsRng),
        }
    }

    pub fn public_b64(&self) -> String {
        b64_encode(self.secret.public_key().as_bytes())
    }

    /// Precompute the shared box for talking with `peer_public_b64`.
    pub fn session_with(&self, peer_public_b64: &str) -> Option<SessionBox> {
        let bytes = b64_decode(peer_public_b64)?;
        let arr: [u8; KEY_LEN] = bytes.try_into().ok()?;
        let peer = PublicKey::from(arr);
        Some(SessionBox {
            inner: Arc::new(SalsaBox::new(&peer, &self.secret)),
        })
    }
}

/// Precomputed `crypto_box` shared key between our ephemeral secret and the peer public key.
#[derive(Clone)]
pub struct SessionBox {
    inner: Arc<SalsaBox>,
}

impl SessionBox {
    pub fn encrypt(&self, plaintext: &[u8], nonce_b64: &str) -> Option<String> {
        if plaintext.len() > MAX_MESSAGE_LEN {
            return None;
        }
        let nonce = decode_nonce(nonce_b64)?;
        let ct = self
            .inner
            .encrypt(GenericArray::from_slice(&nonce), plaintext)
            .ok()?;
        Some(b64_encode(&ct))
    }

    pub fn decrypt(&self, ciphertext_b64: &str, nonce_b64: &str) -> Option<Vec<u8>> {
        let nonce = decode_nonce(nonce_b64)?;
        let ct = b64_decode(ciphertext_b64)?;
        if ct.len() > MAX_MESSAGE_LEN + 16 {
            return None;
        }
        self.inner
            .decrypt(GenericArray::from_slice(&nonce), ct.as_slice())
            .ok()
    }
}

fn decode_nonce(nonce_b64: &str) -> Option<[u8; NONCE_LEN]> {
    b64_decode(nonce_b64)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn increment_nonce_carries_little_endian() {
        let mut n = [0u8; NONCE_LEN];
        n[0] = 0xff;
        n[1] = 0xff;
        let inc = b64_decode(&increment_nonce(&b64_encode(&n)).unwrap()).unwrap();
        assert_eq!(&inc[..3], &[0, 0, 1]);

        let all = [0xffu8; NONCE_LEN];
        let wrapped = b64_decode(&increment_nonce(&b64_encode(&all)).unwrap()).unwrap();
        assert!(wrapped.iter().all(|b| *b == 0));

        assert!(increment_nonce("AAAA").is_none());
    }

    #[test]
    fn box_roundtrip_between_two_parties() {
        let server = KeyPair::generate();
        let client = KeyPair::generate();
        let s2c = server.session_with(&client.public_b64()).unwrap();
        let c2s = client.session_with(&server.public_b64()).unwrap();
        let nonce = random_nonce();
        let ct = c2s.encrypt(b"{\"action\":\"x\"}", &nonce).unwrap();
        assert_eq!(s2c.decrypt(&ct, &nonce).unwrap(), b"{\"action\":\"x\"}");
        // Wrong nonce fails authentication
        assert!(s2c.decrypt(&ct, &random_nonce()).is_none());
    }

    /// Known-answer test from the original NaCl distribution (`tests/box.c`): Alice -> Bob.
    /// Confirms the MAC-prepended `crypto_box_easy` layout TweetNaCl uses.
    #[test]
    fn nacl_box_known_answer() {
        let alice_sk: [u8; 32] = [
            0x77, 0x07, 0x6d, 0x0a, 0x73, 0x18, 0xa5, 0x7d, 0x3c, 0x16, 0xc1, 0x72, 0x51, 0xb2,
            0x66, 0x45, 0xdf, 0x4c, 0x2f, 0x87, 0xeb, 0xc0, 0x99, 0x2a, 0xb1, 0x77, 0xfb, 0xa5,
            0x1d, 0xb9, 0x2c, 0x2a,
        ];
        let bob_pk: [u8; 32] = [
            0xde, 0x9e, 0xdb, 0x7d, 0x7b, 0x7d, 0xc1, 0xb4, 0xd3, 0x5b, 0x61, 0xc2, 0xec, 0xe4,
            0x35, 0x37, 0x3f, 0x83, 0x43, 0xc8, 0x5b, 0x78, 0x67, 0x4d, 0xad, 0xfc, 0x7e, 0x14,
            0x6f, 0x88, 0x2b, 0x4f,
        ];
        let nonce: [u8; 24] = [
            0x69, 0x69, 0x6e, 0xe9, 0x55, 0xb6, 0x2b, 0x73, 0xcd, 0x62, 0xbd, 0xa8, 0x75, 0xfc,
            0x73, 0xd6, 0x82, 0x19, 0xe0, 0x03, 0x6b, 0x7a, 0x0b, 0x37,
        ];
        let msg: [u8; 131] = [
            0xbe, 0x07, 0x5f, 0xc5, 0x3c, 0x81, 0xf2, 0xd5, 0xcf, 0x14, 0x13, 0x16, 0xeb, 0xeb,
            0x0c, 0x7b, 0x52, 0x28, 0xc5, 0x2a, 0x4c, 0x62, 0xcb, 0xd4, 0x4b, 0x66, 0x84, 0x9b,
            0x64, 0x24, 0x4f, 0xfc, 0xe5, 0xec, 0xba, 0xaf, 0x33, 0xbd, 0x75, 0x1a, 0x1a, 0xc7,
            0x28, 0xd4, 0x5e, 0x6c, 0x61, 0x29, 0x6c, 0xdc, 0x3c, 0x01, 0x23, 0x35, 0x61, 0xf4,
            0x1d, 0xb6, 0x6c, 0xce, 0x31, 0x4a, 0xdb, 0x31, 0x0e, 0x3b, 0xe8, 0x25, 0x0c, 0x46,
            0xf0, 0x6d, 0xce, 0xea, 0x3a, 0x7f, 0xa1, 0x34, 0x80, 0x57, 0xe2, 0xf6, 0x55, 0x6a,
            0xd6, 0xb1, 0x31, 0x8a, 0x02, 0x4a, 0x83, 0x8f, 0x21, 0xaf, 0x1f, 0xde, 0x04, 0x89,
            0x77, 0xeb, 0x48, 0xf5, 0x9f, 0xfd, 0x49, 0x24, 0xca, 0x1c, 0x60, 0x90, 0x2e, 0x52,
            0xf0, 0xa0, 0x89, 0xbc, 0x76, 0x89, 0x70, 0x40, 0xe0, 0x82, 0xf9, 0x37, 0x76, 0x38,
            0x48, 0x64, 0x5e, 0x07, 0x05,
        ];
        let expected_prefix: [u8; 16] = [
            0xf3, 0xff, 0xc7, 0x70, 0x3f, 0x94, 0x00, 0xe5, 0x2a, 0x7d, 0xfb, 0x4b, 0x3d, 0x33,
            0x05, 0xd9,
        ];
        let sk = SecretKey::from(alice_sk);
        let bx = SalsaBox::new(&PublicKey::from(bob_pk), &sk);
        let ct = bx
            .encrypt(GenericArray::from_slice(&nonce), &msg[..])
            .unwrap();
        assert_eq!(ct.len(), msg.len() + 16);
        assert_eq!(
            &ct[..16],
            &expected_prefix,
            "Poly1305 tag must be prepended"
        );
    }
}
