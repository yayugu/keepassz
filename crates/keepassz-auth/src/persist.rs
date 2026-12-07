//! Quick Unlock that survives a restart (Windows only, Settings → Security → Keep after
//! restart).
//!
//! The master password is saved on disk sealed (a `crypto_box` sealed box) to an X25519 key
//! pair. The pair's secret half is wrapped with a key that only Windows Hello can produce: a
//! TPM-backed Windows Hello credential (`KeyCredentialManager`) signs a random challenge, and
//! the SHA-256 of that signature is the wrapping key. The credential signs with RSA PKCS#1
//! v1.5, so the signature is the same every time, and it never leaves the TPM.
//!
//! Sealing a new password needs only the public half, so saving one (after an unlock with the
//! master password, or a password change) never prompts. Creating the credential and opening a
//! saved password sign the challenge, which shows the Windows Hello dialog.
//!
//! Every call is blocking: run it on a background thread.

use secrecy::{ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::AuthError;

const FORMAT_VERSION: u8 = 1;
const CHALLENGE_LEN: usize = 32;
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const KEK_CONTEXT: &[u8] = b"KeePassZ Quick Unlock v1\0";

/// Whether a saved master password can be kept on this platform.
pub fn supported() -> bool {
    cfg!(windows)
}

/// The key pair a saved master password is sealed to, with its secret half wrapped by Windows
/// Hello. Safe to store: it opens nothing without the Windows Hello credential.
#[derive(Clone, PartialEq, Eq)]
pub struct HelloKey {
    challenge: [u8; CHALLENGE_LEN],
    public_key: [u8; KEY_LEN],
    nonce: [u8; NONCE_LEN],
    wrapped_secret: Vec<u8>,
}

impl std::fmt::Debug for HelloKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HelloKey(..)")
    }
}

impl HelloKey {
    /// Create (or replace) the Windows Hello credential and a key pair wrapped by it. Shows
    /// the Windows Hello dialog.
    pub fn create() -> Result<Self, AuthError> {
        let mut challenge = [0u8; CHALLENGE_LEN];
        getrandom::fill(&mut challenge).map_err(|e| AuthError::Failed(e.to_string()))?;
        let signature = Zeroizing::new(sign(&challenge, true)?);
        let mut secret = Zeroizing::new([0u8; KEY_LEN]);
        getrandom::fill(secret.as_mut()).map_err(|e| AuthError::Failed(e.to_string()))?;
        let public_key = crypto_box::SecretKey::from_bytes(*secret)
            .public_key()
            .to_bytes();
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| AuthError::Failed(e.to_string()))?;
        let wrapped_secret = wrap_secret(&derive_kek(&signature), &nonce, secret.as_ref())
            .ok_or_else(|| AuthError::Failed("Couldn't protect the key.".into()))?;
        Ok(Self {
            challenge,
            public_key,
            nonce,
            wrapped_secret,
        })
    }

    /// Seal `secret` so that only [`Self::open`] can read it. No prompt.
    pub fn seal(&self, secret: &SecretString) -> Option<Vec<u8>> {
        crypto_box::PublicKey::from_bytes(self.public_key)
            .seal(
                &mut crypto_box::aead::OsRng,
                secret.expose_secret().as_bytes(),
            )
            .ok()
    }

    /// Read a secret sealed with [`Self::seal`]. Shows the Windows Hello dialog.
    /// [`AuthError::KeyLost`] when the credential is gone or no longer matches this key.
    pub fn open(&self, sealed: &[u8]) -> Result<SecretString, AuthError> {
        let signature = Zeroizing::new(sign(&self.challenge, false)?);
        let secret = unwrap_secret(&derive_kek(&signature), &self.nonce, &self.wrapped_secret)
            .ok_or(AuthError::KeyLost)?;
        let plain = Zeroizing::new(
            crypto_box::SecretKey::from_bytes(*secret)
                .unseal(sealed)
                .map_err(|_| {
                    AuthError::Failed("The saved master password can't be read.".into())
                })?,
        );
        let text = std::str::from_utf8(&plain)
            .map_err(|_| AuthError::Failed("The saved master password can't be read.".into()))?;
        Ok(SecretString::from(text.to_string()))
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(1 + CHALLENGE_LEN + KEY_LEN + NONCE_LEN + self.wrapped_secret.len());
        out.push(FORMAT_VERSION);
        out.extend_from_slice(&self.challenge);
        out.extend_from_slice(&self.public_key);
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.wrapped_secret);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (&version, rest) = bytes.split_first()?;
        if version != FORMAT_VERSION || rest.len() <= CHALLENGE_LEN + KEY_LEN + NONCE_LEN {
            return None;
        }
        let (challenge, rest) = rest.split_at(CHALLENGE_LEN);
        let (public_key, rest) = rest.split_at(KEY_LEN);
        let (nonce, wrapped_secret) = rest.split_at(NONCE_LEN);
        Some(Self {
            challenge: challenge.try_into().ok()?,
            public_key: public_key.try_into().ok()?,
            nonce: nonce.try_into().ok()?,
            wrapped_secret: wrapped_secret.to_vec(),
        })
    }
}

/// Delete the Windows Hello credential (best effort; Keep after restart turned off).
pub fn delete_hello_key() {
    #[cfg(debug_assertions)]
    if crate::mock_mode().is_some() {
        return;
    }
    #[cfg(windows)]
    crate::windows::delete_hello_key();
}

fn derive_kek(signature: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut hasher = Sha256::new();
    hasher.update(KEK_CONTEXT);
    hasher.update(signature);
    Zeroizing::new(hasher.finalize().into())
}

fn wrap_secret(kek: &[u8; 32], nonce: &[u8; NONCE_LEN], secret: &[u8]) -> Option<Vec<u8>> {
    use crypto_secretbox::aead::{Aead as _, KeyInit as _};
    crypto_secretbox::XSalsa20Poly1305::new(kek.into())
        .encrypt(nonce.into(), secret)
        .ok()
}

fn unwrap_secret(
    kek: &[u8; 32],
    nonce: &[u8; NONCE_LEN],
    wrapped: &[u8],
) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    use crypto_secretbox::aead::{Aead as _, KeyInit as _};
    let plain = Zeroizing::new(
        crypto_secretbox::XSalsa20Poly1305::new(kek.into())
            .decrypt(nonce.into(), wrapped)
            .ok()?,
    );
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    if plain.len() != KEY_LEN {
        return None;
    }
    key.copy_from_slice(&plain);
    Some(key)
}

/// Sign `challenge` with the Windows Hello credential, creating (replacing) it first when
/// `create` is set. Shows the Windows Hello dialog.
fn sign(challenge: &[u8], create: bool) -> Result<Vec<u8>, AuthError> {
    #[cfg(debug_assertions)]
    if let Some(mock) = crate::mock_mode() {
        return mock_sign(&mock, challenge, create);
    }
    #[cfg(windows)]
    {
        crate::windows::hello_sign(challenge, create)
    }
    #[cfg(not(windows))]
    {
        let _ = (challenge, create);
        Err(AuthError::Unavailable(
            "Keeping Quick Unlock after a restart is only available on Windows.".into(),
        ))
    }
}

/// Debug builds: a stand-in for the Windows Hello signature (`KEEPASSZ_AUTH_MOCK`).
#[cfg(debug_assertions)]
fn mock_sign(mock: &str, challenge: &[u8], create: bool) -> Result<Vec<u8>, AuthError> {
    std::thread::sleep(std::time::Duration::from_millis(400));
    match mock {
        "allow" => {}
        "cancel" => return Err(AuthError::Cancelled),
        "off" => return Err(AuthError::Unavailable(crate::WINDOWS_REQUIREMENT.into())),
        _ => return Err(AuthError::Denied),
    }
    if !create && std::env::var("KEEPASSZ_AUTH_MOCK_KEY").as_deref() == Ok("lost") {
        return Err(AuthError::KeyLost);
    }
    let mut hasher = Sha256::new();
    hasher.update(b"keepassz mock windows hello signature");
    hasher.update(challenge);
    Ok(hasher.finalize().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key(signature: &[u8]) -> (HelloKey, crypto_box::SecretKey) {
        let secret = [7u8; KEY_LEN];
        let sk = crypto_box::SecretKey::from_bytes(secret);
        let nonce = [3u8; NONCE_LEN];
        let key = HelloKey {
            challenge: [1u8; CHALLENGE_LEN],
            public_key: sk.public_key().to_bytes(),
            nonce,
            wrapped_secret: wrap_secret(&derive_kek(signature), &nonce, &secret).unwrap(),
        };
        (key, sk)
    }

    #[test]
    fn sealed_password_opens_with_the_unwrapped_secret() {
        let (key, _) = test_key(b"signature");
        let sealed = key
            .seal(&SecretString::from("correct horse ✓".to_string()))
            .unwrap();
        assert!(!sealed.windows(7).any(|w| w == b"correct"));
        let secret =
            unwrap_secret(&derive_kek(b"signature"), &key.nonce, &key.wrapped_secret).unwrap();
        let plain = crypto_box::SecretKey::from_bytes(*secret)
            .unseal(&sealed)
            .unwrap();
        assert_eq!(plain, "correct horse ✓".as_bytes());
    }

    #[test]
    fn another_signature_does_not_unwrap() {
        let (key, _) = test_key(b"signature");
        assert!(unwrap_secret(&derive_kek(b"other"), &key.nonce, &key.wrapped_secret).is_none());
    }

    #[test]
    fn bytes_roundtrip() {
        let (key, _) = test_key(b"signature");
        let bytes = key.to_bytes();
        assert_eq!(HelloKey::from_bytes(&bytes), Some(key));
        assert_eq!(HelloKey::from_bytes(&bytes[..40]), None);
        let mut other_version = bytes.clone();
        other_version[0] = 99;
        assert_eq!(HelloKey::from_bytes(&other_version), None);
    }
}
