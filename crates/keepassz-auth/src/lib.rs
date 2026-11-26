//! OS user authentication for KeePassZ.
//!
//! - **Linux**: polkit (`org.keepassz.KeePassZ.*` actions, `auth_self`). polkit runs the
//!   `polkit-1` PAM stack, so a fingerprint reader configured through `pam_fprintd` is used
//!   before the account password. fprintd is only queried to label the button.
//! - **macOS**: LocalAuthentication (Touch ID / Face ID / Optic ID, falling back to the
//!   account password or a paired Apple Watch).
//! - **Windows**: Windows Hello (`UserConsentVerifier`).
//!
//! Used for Quick Unlock (re-opening a vault that was unlocked with the master password
//! earlier in this session, see [`SealedSecret`]) and for passkey user verification.
//! Every call is blocking: run it on a background thread.

use secrecy::{ExposeSecret as _, SecretString};
use zeroize::Zeroizing;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// Why the user is asked to authenticate (selects the polkit action / prompt text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Quick Unlock of a vault.
    Unlock,
    /// WebAuthn user verification for a passkey.
    VerifyUser,
}

/// How the OS will verify the user (for button labels and settings text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Fingerprint via polkit + fprintd (account password as fallback).
    Fingerprint,
    /// polkit without an enrolled fingerprint: the account password.
    SystemPassword,
    TouchId,
    FaceId,
    OpticId,
    /// macOS without biometrics: the account password / Apple Watch.
    MacPassword,
    WindowsHello,
}

impl Method {
    /// Short name, e.g. "Touch ID".
    pub fn label(self) -> &'static str {
        match self {
            Method::Fingerprint => "Fingerprint",
            Method::SystemPassword => "System Password",
            Method::TouchId => "Touch ID",
            Method::FaceId => "Face ID",
            Method::OpticId => "Optic ID",
            Method::MacPassword => "macOS Password",
            Method::WindowsHello => "Windows Hello",
        }
    }

    /// Whether the method is biometric (affects icon choice).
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available(Method),
    /// Not usable, with a user-facing reason.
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
    /// The user dismissed the dialog.
    #[error("Authentication was cancelled.")]
    Cancelled,
    /// Authentication failed (wrong password / unrecognized fingerprint, too many attempts).
    #[error("Authentication failed.")]
    Denied,
    /// No usable authenticator (not installed / not configured / no agent).
    #[error("{0}")]
    Unavailable(String),
    #[error("System authentication error: {0}")]
    Failed(String),
}

/// Whether OS authentication can be used right now. May block briefly (D-Bus / OS query).
pub fn availability() -> Availability {
    #[cfg(debug_assertions)]
    if let Some(mock) = mock_mode() {
        return match mock.as_str() {
            "off" => Availability::Unavailable("Disabled by KEEPASSZ_AUTH_MOCK=off.".into()),
            _ => Availability::Available(Method::Fingerprint),
        };
    }
    platform_availability()
}

/// Ask the OS to verify the user. Blocks until the user answers.
pub fn authenticate(purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    #[cfg(debug_assertions)]
    if let Some(mock) = mock_mode() {
        std::thread::sleep(std::time::Duration::from_millis(400));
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

/// Debug builds only: `KEEPASSZ_AUTH_MOCK=allow|deny|cancel|off` replaces the OS
/// authenticator so GUI flows can be exercised headlessly.
#[cfg(debug_assertions)]
fn mock_mode() -> Option<String> {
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

// ------------------------------------------------------------------------ sealed secrets

/// A secret (the master password) kept in memory only in encrypted form while the vault is
/// locked, so it is not lying around as plaintext. The key is a random per-seal key held next
/// to it: this is memory hygiene, the access gate is [`authenticate`]. Never persisted —
/// Quick Unlock ends when the app quits, like KeePassXC's polkit quick unlock.
pub struct SealedSecret {
    key: Zeroizing<[u8; 32]>,
    nonce: [u8; 24],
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
        let mut key = Zeroizing::new([0u8; 32]);
        let mut nonce = [0u8; 24];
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
