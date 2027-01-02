use secrecy::{ExposeSecret as _, SecretString};
use zeroize::Zeroizing;

pub mod fingerprint;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::MacAuthContext;
pub mod persist;
#[cfg(windows)]
mod windows;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Unlock,
    VerifyUser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Fingerprint,
    SystemPassword,
    TouchId,
    FaceId,
    OpticId,
    MacPassword,
    WindowsHello,
}

impl Method {
    pub fn label(self) -> &'static str {
        match self {
            Method::Fingerprint => "Fingerprint",
            Method::SystemPassword => "Login Password",
            Method::TouchId => "Touch ID",
            Method::FaceId => "Face ID",
            Method::OpticId => "Optic ID",
            Method::MacPassword => "macOS Password",
            Method::WindowsHello => "Windows Hello",
        }
    }

    pub fn is_biometric(self) -> bool {
        matches!(
            self,
            Method::Fingerprint
                | Method::TouchId
                | Method::FaceId
                | Method::OpticId
                | Method::WindowsHello
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DialogMethods {
    pub face: bool,
    pub security_key: bool,
}

pub fn dialog_methods() -> DialogMethods {
    #[cfg(debug_assertions)]
    if mock_mode().is_some() {
        let list = std::env::var("KEEPASSZ_AUTH_MOCK_DIALOG").unwrap_or_default();
        return DialogMethods {
            face: list.split(',').any(|m| m.trim() == "face"),
            security_key: list.split(',').any(|m| m.trim() == "key"),
        };
    }
    #[cfg(target_os = "linux")]
    {
        linux::dialog_methods()
    }
    #[cfg(not(target_os = "linux"))]
    {
        DialogMethods::default()
    }
}

pub const WINDOWS_REQUIREMENT: &str =
    "Requires TPM 2.0 and Windows Hello (PIN, face, or fingerprint) set up on this PC.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available(Method),
    Unavailable(String),
}

impl Availability {
    pub fn method(&self) -> Option<Method> {
        match self {
            Availability::Available(m) => Some(*m),
            Availability::Unavailable(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    #[error("Authentication was cancelled.")]
    Cancelled,
    #[error("Authentication failed.")]
    Denied,
    #[error("{0}")]
    Unavailable(String),
    #[cfg_attr(windows, error("Windows Hello was reset on this PC."))]
    #[cfg_attr(
        not(windows),
        error("The Quick Unlock key in Keychain is no longer available on this Mac.")
    )]
    KeyLost,
    #[error("System authentication error: {0}")]
    Failed(String),
}

pub fn availability() -> Availability {
    #[cfg(debug_assertions)]
    if let Some(mock) = mock_mode() {
        let method = match std::env::var("KEEPASSZ_AUTH_MOCK_METHOD").as_deref() {
            Ok("login-password") => Method::SystemPassword,
            Ok("windows-hello") => Method::WindowsHello,
            Ok("touch-id") => Method::TouchId,
            _ => Method::Fingerprint,
        };
        return match mock.as_str() {
            "off" if method == Method::WindowsHello => {
                Availability::Unavailable(WINDOWS_REQUIREMENT.into())
            }
            "off" => Availability::Unavailable("Disabled by KEEPASSZ_AUTH_MOCK=off.".into()),
            _ => Availability::Available(method),
        };
    }
    platform_availability()
}

pub fn authenticate(purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    #[cfg(debug_assertions)]
    if let Some(mock) = mock_mode() {
        std::thread::sleep(MOCK_PROMPT_DELAY);
        return match mock.as_str() {
            "allow" => Ok(()),
            "cancel" => Err(AuthError::Cancelled),
            "off" => Err(AuthError::Unavailable(
                "Disabled by KEEPASSZ_AUTH_MOCK=off.".into(),
            )),
            _ => Err(AuthError::Denied),
        };
    }
    platform_authenticate(purpose, reason)
}

#[cfg(debug_assertions)]
pub(crate) const MOCK_PROMPT_DELAY: std::time::Duration = std::time::Duration::from_millis(400);

#[cfg(debug_assertions)]
pub(crate) fn mock_mode() -> Option<String> {
    std::env::var("KEEPASSZ_AUTH_MOCK")
        .ok()
        .filter(|v| !v.is_empty())
}

#[cfg(target_os = "linux")]
fn platform_availability() -> Availability {
    linux::availability()
}
#[cfg(target_os = "linux")]
fn platform_authenticate(purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    linux::authenticate(purpose, reason)
}

#[cfg(target_os = "macos")]
fn platform_availability() -> Availability {
    macos::availability()
}
#[cfg(target_os = "macos")]
fn platform_authenticate(purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    macos::authenticate(purpose, reason)
}

#[cfg(windows)]
fn platform_availability() -> Availability {
    windows::availability()
}
#[cfg(windows)]
fn platform_authenticate(purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    windows::authenticate(purpose, reason)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn platform_availability() -> Availability {
    Availability::Unavailable("System authentication is not supported on this platform.".into())
}
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn platform_authenticate(_purpose: Purpose, _reason: &str) -> Result<(), AuthError> {
    Err(AuthError::Unavailable(
        "System authentication is not supported on this platform.".into(),
    ))
}

const SEAL_KEY_LEN: usize = 32;
const SEAL_NONCE_LEN: usize = 24;

// Keeps the master password out of plaintext in memory; callers gate unseal() behind authenticate().
pub struct SealedSecret {
    key: Zeroizing<[u8; SEAL_KEY_LEN]>,
    nonce: [u8; SEAL_NONCE_LEN],
    ciphertext: Vec<u8>,
}

impl std::fmt::Debug for SealedSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SealedSecret(..)")
    }
}

impl SealedSecret {
    pub fn seal(secret: &SecretString) -> Option<Self> {
        use crypto_secretbox::aead::{Aead as _, KeyInit as _};
        let mut key = Zeroizing::new([0u8; SEAL_KEY_LEN]);
        let mut nonce = [0u8; SEAL_NONCE_LEN];
        getrandom::fill(key.as_mut()).ok()?;
        getrandom::fill(&mut nonce).ok()?;
        let cipher = crypto_secretbox::XSalsa20Poly1305::new(key.as_ref().into());
        let ciphertext = cipher
            .encrypt(&nonce.into(), secret.expose_secret().as_bytes())
            .ok()?;
        Some(Self {
            key,
            nonce,
            ciphertext,
        })
    }

    pub fn unseal(&self) -> Option<SecretString> {
        use crypto_secretbox::aead::{Aead as _, KeyInit as _};
        let cipher = crypto_secretbox::XSalsa20Poly1305::new(self.key.as_ref().into());
        let plain = Zeroizing::new(
            cipher
                .decrypt(&self.nonce.into(), self.ciphertext.as_ref())
                .ok()?,
        );
        let text = std::str::from_utf8(&plain).ok()?;
        Some(SecretString::from(text.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_roundtrip() {
        let s = SecretString::from("correct horse ✓".to_string());
        let sealed = SealedSecret::seal(&s).unwrap();
        assert!(
            !sealed.ciphertext.windows(7).any(|w| w == b"correct"),
            "plaintext must not appear in the sealed form"
        );
        assert_eq!(sealed.unseal().unwrap().expose_secret(), "correct horse ✓");
    }

    #[test]
    fn tampered_secret_fails() {
        let mut sealed = SealedSecret::seal(&SecretString::from("pw".to_string())).unwrap();
        sealed.ciphertext[0] ^= 1;
        assert!(sealed.unseal().is_none());
    }

    #[test]
    fn method_labels() {
        assert_eq!(Method::TouchId.label(), "Touch ID");
        assert!(Method::Fingerprint.is_biometric());
        assert!(!Method::SystemPassword.is_biometric());
    }
}
