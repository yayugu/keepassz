use secrecy::{ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use crate::AuthError;

const FORMAT_VERSION_WINDOWS: u8 = 1;
const FORMAT_VERSION_MACOS_SE: u8 = 2;
const CHALLENGE_LEN: usize = 32;
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const KEK_CONTEXT: &[u8] = b"KeePassZ Quick Unlock v1\0";

pub fn supported() -> bool {
    #[cfg(debug_assertions)]
    if crate::mock_mode().is_some() {
        return cfg!(any(windows, target_os = "macos"));
    }
    #[cfg(windows)]
    {
        true
    }
    #[cfg(target_os = "macos")]
    {
        crate::macos::persist_supported()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        false
    }
}

pub fn supports_silent_create() -> bool {
    cfg!(target_os = "macos") && supported()
}

#[derive(Clone, PartialEq, Eq)]
enum HelloKeyKind {
    WindowsTpm {
        challenge: [u8; CHALLENGE_LEN],
        nonce: [u8; NONCE_LEN],
        wrapped_secret: Vec<u8>,
    },
    MacosSecureEnclave {
        wrapped_secret: Vec<u8>,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub struct HelloKey {
    public_key: [u8; KEY_LEN],
    kind: HelloKeyKind,
}

impl std::fmt::Debug for HelloKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HelloKey(..)")
    }
}

impl HelloKey {
    pub fn create() -> Result<Self, AuthError> {
        let (secret, public_key) = generate_keypair()?;

        #[cfg(target_os = "macos")]
        {
            #[cfg(debug_assertions)]
            if let Some(mock) = crate::mock_mode() {
                return create_mock_windows(&mock, *secret, public_key);
            }
            let wrapped_secret = crate::macos::se_wrap_secret(secret.as_ref())?;
            return Ok(Self {
                public_key,
                kind: HelloKeyKind::MacosSecureEnclave { wrapped_secret },
            });
        }

        #[cfg(not(target_os = "macos"))]
        {
            let mut challenge = [0u8; CHALLENGE_LEN];
            getrandom::fill(&mut challenge).map_err(|e| AuthError::Failed(e.to_string()))?;
            let signature = Zeroizing::new(sign(&challenge, true)?);
            let mut nonce = [0u8; NONCE_LEN];
            getrandom::fill(&mut nonce).map_err(|e| AuthError::Failed(e.to_string()))?;
            let wrapped_secret = wrap_secret(&derive_kek(&signature), &nonce, secret.as_ref())
                .ok_or_else(|| AuthError::Failed("Couldn't protect the key.".into()))?;
            Ok(Self {
                public_key,
                kind: HelloKeyKind::WindowsTpm {
                    challenge,
                    nonce,
                    wrapped_secret,
                },
            })
        }
    }

    pub fn create_silent() -> Result<Self, AuthError> {
        #[cfg(target_os = "macos")]
        {
            let (secret, public_key) = generate_keypair()?;
            #[cfg(debug_assertions)]
            if let Some(mock) = crate::mock_mode() {
                return create_mock_windows(&mock, *secret, public_key);
            }
            let wrapped_secret = crate::macos::se_wrap_secret_silent(secret.as_ref())?;
            Ok(Self {
                public_key,
                kind: HelloKeyKind::MacosSecureEnclave { wrapped_secret },
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            Err(AuthError::Unavailable(
                "Silent hardware key creation is only supported on macOS Secure Enclave.".into(),
            ))
        }
    }

    pub fn seal(&self, secret: &SecretString) -> Option<Vec<u8>> {
        crypto_box::PublicKey::from_bytes(self.public_key)
            .seal(
                &mut crypto_box::aead::OsRng,
                secret.expose_secret().as_bytes(),
            )
            .ok()
    }

    pub fn open(&self, sealed: &[u8]) -> Result<SecretString, AuthError> {
        let secret = match &self.kind {
            HelloKeyKind::WindowsTpm {
                challenge,
                nonce,
                wrapped_secret,
            } => {
                let signature = Zeroizing::new(sign(challenge, false)?);
                unwrap_secret(&derive_kek(&signature), nonce, wrapped_secret)
                    .ok_or(AuthError::KeyLost)?
            }
            HelloKeyKind::MacosSecureEnclave { wrapped_secret } => {
                let raw = unwrap_macos_se(wrapped_secret)?;
                copy_secret_key(&raw).ok_or(AuthError::KeyLost)?
            }
        };
        unseal_password(&secret, sealed)
    }

    #[cfg(target_os = "macos")]
    pub fn open_with_macos_context(
        &self,
        sealed: &[u8],
        ctx: &crate::MacAuthContext,
    ) -> Result<SecretString, AuthError> {
        let HelloKeyKind::MacosSecureEnclave { wrapped_secret } = &self.kind else {
            return self.open(sealed);
        };
        let raw = crate::macos::se_unwrap_secret_with_context(wrapped_secret, Some(ctx))?;
        let secret = copy_secret_key(&raw).ok_or(AuthError::KeyLost)?;
        unseal_password(&secret, sealed)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        match &self.kind {
            HelloKeyKind::WindowsTpm {
                challenge,
                nonce,
                wrapped_secret,
            } => {
                let mut out = Vec::with_capacity(
                    1 + CHALLENGE_LEN + KEY_LEN + NONCE_LEN + wrapped_secret.len(),
                );
                out.push(FORMAT_VERSION_WINDOWS);
                out.extend_from_slice(challenge);
                out.extend_from_slice(&self.public_key);
                out.extend_from_slice(nonce);
                out.extend_from_slice(wrapped_secret);
                out
            }
            HelloKeyKind::MacosSecureEnclave { wrapped_secret } => {
                let mut out = Vec::with_capacity(1 + KEY_LEN + wrapped_secret.len());
                out.push(FORMAT_VERSION_MACOS_SE);
                out.extend_from_slice(&self.public_key);
                out.extend_from_slice(wrapped_secret);
                out
            }
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (&version, rest) = bytes.split_first()?;
        match version {
            FORMAT_VERSION_WINDOWS => {
                if rest.len() <= CHALLENGE_LEN + KEY_LEN + NONCE_LEN {
                    return None;
                }
                let (challenge, rest) = rest.split_at(CHALLENGE_LEN);
                let (public_key, rest) = rest.split_at(KEY_LEN);
                let (nonce, wrapped_secret) = rest.split_at(NONCE_LEN);
                Some(Self {
                    public_key: public_key.try_into().ok()?,
                    kind: HelloKeyKind::WindowsTpm {
                        challenge: challenge.try_into().ok()?,
                        nonce: nonce.try_into().ok()?,
                        wrapped_secret: wrapped_secret.to_vec(),
                    },
                })
            }
            FORMAT_VERSION_MACOS_SE => {
                if rest.len() <= KEY_LEN {
                    return None;
                }
                let (public_key, wrapped_secret) = rest.split_at(KEY_LEN);
                Some(Self {
                    public_key: public_key.try_into().ok()?,
                    kind: HelloKeyKind::MacosSecureEnclave {
                        wrapped_secret: wrapped_secret.to_vec(),
                    },
                })
            }
            _ => None,
        }
    }
}

pub fn delete_hello_key() {
    #[cfg(debug_assertions)]
    if crate::mock_mode().is_some() {
        return;
    }
    #[cfg(windows)]
    crate::windows::delete_hello_key();
    #[cfg(target_os = "macos")]
    crate::macos::delete_se_key();
}

fn generate_keypair() -> Result<(Zeroizing<[u8; KEY_LEN]>, [u8; KEY_LEN]), AuthError> {
    let mut secret = Zeroizing::new([0u8; KEY_LEN]);
    getrandom::fill(secret.as_mut()).map_err(|e| AuthError::Failed(e.to_string()))?;
    let public_key = crypto_box::SecretKey::from_bytes(*secret)
        .public_key()
        .to_bytes();
    Ok((secret, public_key))
}

fn copy_secret_key(raw: &[u8]) -> Option<Zeroizing<[u8; KEY_LEN]>> {
    if raw.len() != KEY_LEN {
        return None;
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(raw);
    Some(key)
}

fn unseal_password(secret: &[u8; KEY_LEN], sealed: &[u8]) -> Result<SecretString, AuthError> {
    let plain = Zeroizing::new(
        crypto_box::SecretKey::from_bytes(*secret)
            .unseal(sealed)
            .map_err(|_| AuthError::Failed("The saved master password can't be read.".into()))?,
    );
    let text = std::str::from_utf8(&plain)
        .map_err(|_| AuthError::Failed("The saved master password can't be read.".into()))?;
    Ok(SecretString::from(text.to_string()))
}

#[cfg(all(target_os = "macos", debug_assertions))]
fn create_mock_windows(
    mock: &str,
    secret: [u8; KEY_LEN],
    public_key: [u8; KEY_LEN],
) -> Result<HelloKey, AuthError> {
    let mut challenge = [0u8; CHALLENGE_LEN];
    getrandom::fill(&mut challenge).map_err(|e| AuthError::Failed(e.to_string()))?;
    let signature = Zeroizing::new(mock_sign(mock, &challenge, true)?);
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|e| AuthError::Failed(e.to_string()))?;
    let wrapped_secret = wrap_secret(&derive_kek(&signature), &nonce, &secret)
        .ok_or_else(|| AuthError::Failed("Couldn't protect the key.".into()))?;
    Ok(HelloKey {
        public_key,
        kind: HelloKeyKind::WindowsTpm {
            challenge,
            nonce,
            wrapped_secret,
        },
    })
}

fn unwrap_macos_se(wrapped_secret: &[u8]) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    #[cfg(target_os = "macos")]
    {
        crate::macos::se_unwrap_secret(wrapped_secret)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = wrapped_secret;
        Err(AuthError::KeyLost)
    }
}

fn derive_kek(signature: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut hasher = Sha256::new();
    hasher.update(KEK_CONTEXT);
    hasher.update(signature);
    Zeroizing::new(hasher.finalize().into())
}

#[cfg(any(not(target_os = "macos"), debug_assertions, test))]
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
    copy_secret_key(&plain)
}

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
            "Keeping Quick Unlock after a restart is not supported on this platform.".into(),
        ))
    }
}

#[cfg(debug_assertions)]
fn mock_sign(mock: &str, challenge: &[u8], create: bool) -> Result<Vec<u8>, AuthError> {
    std::thread::sleep(crate::MOCK_PROMPT_DELAY);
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
            public_key: sk.public_key().to_bytes(),
            kind: HelloKeyKind::WindowsTpm {
                challenge: [1u8; CHALLENGE_LEN],
                nonce,
                wrapped_secret: wrap_secret(&derive_kek(signature), &nonce, &secret).unwrap(),
            },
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
        let HelloKeyKind::WindowsTpm {
            nonce,
            wrapped_secret,
            ..
        } = &key.kind
        else {
            panic!("expected WindowsTpm");
        };
        let secret = unwrap_secret(&derive_kek(b"signature"), nonce, wrapped_secret).unwrap();
        let plain = crypto_box::SecretKey::from_bytes(*secret)
            .unseal(&sealed)
            .unwrap();
        assert_eq!(plain, "correct horse ✓".as_bytes());
    }

    #[test]
    fn another_signature_does_not_unwrap() {
        let (key, _) = test_key(b"signature");
        let HelloKeyKind::WindowsTpm {
            nonce,
            wrapped_secret,
            ..
        } = &key.kind
        else {
            panic!("expected WindowsTpm");
        };
        assert!(unwrap_secret(&derive_kek(b"other"), nonce, wrapped_secret).is_none());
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

        let se_key = HelloKey {
            public_key: [9u8; KEY_LEN],
            kind: HelloKeyKind::MacosSecureEnclave {
                wrapped_secret: vec![0xAB; 113],
            },
        };
        let se_bytes = se_key.to_bytes();
        assert_eq!(se_bytes[0], FORMAT_VERSION_MACOS_SE);
        assert_eq!(HelloKey::from_bytes(&se_bytes), Some(se_key));
        assert_eq!(HelloKey::from_bytes(&se_bytes[..33]), None);
    }
}
