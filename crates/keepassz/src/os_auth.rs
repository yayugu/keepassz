//! Async wrappers around `keepassz-auth`. OS authentication blocks until the user answers
//! (possibly minutes), so each call gets its own thread instead of a GPUI background worker.

use std::sync::Arc;

use keepassz_auth::persist::HelloKey;
use keepassz_auth::{AuthError, Availability, Purpose};
use secrecy::SecretString;

async fn on_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("keepassz-os-auth".into())
        .spawn(move || {
            let _ = tx.send_blocking(f());
        })
        .ok()?;
    rx.recv().await.ok()
}

/// Probe whether system authentication can be used.
pub async fn availability() -> Availability {
    on_thread(keepassz_auth::availability)
        .await
        .unwrap_or_else(|| {
            Availability::Unavailable(crate::i18n::ts("browser_prompt.system_auth_failed_start"))
        })
}

/// Ask the OS to verify the user.
pub async fn authenticate(purpose: Purpose, reason: String) -> Result<(), AuthError> {
    on_thread(move || keepassz_auth::authenticate(purpose, &reason))
        .await
        .unwrap_or_else(|| Err(AuthError::Failed("authentication thread failed".into())))
}

/// Create the OS hardware key that keeps the master password after a restart (shows the
/// Windows Hello / Touch ID dialog).
pub async fn create_hello_key() -> Result<HelloKey, AuthError> {
    on_thread(HelloKey::create)
        .await
        .unwrap_or_else(|| Err(AuthError::Failed("authentication thread failed".into())))
}

/// Create the macOS Secure Enclave key silently after a master-password unlock (no prompt).
pub async fn create_hello_key_silent() -> Result<HelloKey, AuthError> {
    on_thread(HelloKey::create_silent)
        .await
        .unwrap_or_else(|| Err(AuthError::Failed("authentication thread failed".into())))
}

/// Open a master password saved with `key` (shows the Windows Hello / Touch ID dialog).
pub async fn open_saved_password(
    key: Arc<HelloKey>,
    sealed: Arc<Vec<u8>>,
) -> Result<SecretString, AuthError> {
    on_thread(move || key.open(&sealed))
        .await
        .unwrap_or_else(|| Err(AuthError::Failed("authentication thread failed".into())))
}

/// Open a master password saved with `key` using an already Touch-ID-authenticated macOS
/// `LAContext` (from `LAAuthenticationView`) so no floating system dialog appears.
#[cfg(target_os = "macos")]
pub async fn open_saved_password_with_context(
    key: Arc<HelloKey>,
    sealed: Arc<Vec<u8>>,
    ctx: keepassz_auth::MacAuthContext,
) -> Result<SecretString, AuthError> {
    on_thread(move || {
        let res = key.open_with_macos_context(&sealed, &ctx);
        ctx.invalidate();
        res
    })
    .await
    .unwrap_or_else(|| Err(AuthError::Failed("authentication thread failed".into())))
}

/// Delete the Windows Hello key (Keep after restart turned off). Fire and forget.
pub fn forget_hello_key() {
    let _ = std::thread::Builder::new()
        .name("keepassz-os-auth".into())
        .spawn(keepassz_auth::persist::delete_hello_key);
}

/// The fingerprint reader (for the lock screen's wording) and what the OS dialog offers
/// besides the login password (for its links).
pub async fn fingerprint_details() -> (
    Option<keepassz_auth::fingerprint::Reader>,
    keepassz_auth::DialogMethods,
) {
    on_thread(|| {
        (
            keepassz_auth::fingerprint::reader(),
            keepassz_auth::dialog_methods(),
        )
    })
    .await
    .unwrap_or_default()
}
