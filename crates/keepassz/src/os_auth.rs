use std::sync::Arc;

use keepassz_auth::persist::HelloKey;
use keepassz_auth::{AuthError, Availability, Purpose};
use secrecy::SecretString;

const AUTH_THREAD_FAILED: &str = "authentication thread failed";

// OS auth dialogs block until the user responds (potentially minutes), so avoid GPUI worker threads.
async fn on_dedicated_thread<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = async_channel::bounded(1);
    std::thread::Builder::new()
        .name("keepassz-os-auth".into())
        .spawn(move || {
            let _ = tx.send_blocking(f());
        })
        .ok()?;
    rx.recv().await.ok()
}

fn thread_failed<T>() -> Result<T, AuthError> {
    Err(AuthError::Failed(AUTH_THREAD_FAILED.into()))
}

pub async fn availability() -> Availability {
    on_dedicated_thread(keepassz_auth::availability)
        .await
        .unwrap_or_else(|| {
            Availability::Unavailable(crate::i18n::ts("browser_prompt.system_auth_failed_start"))
        })
}

pub async fn authenticate(purpose: Purpose, reason: String) -> Result<(), AuthError> {
    on_dedicated_thread(move || keepassz_auth::authenticate(purpose, &reason))
        .await
        .unwrap_or_else(thread_failed)
}

pub async fn create_hello_key() -> Result<HelloKey, AuthError> {
    on_dedicated_thread(HelloKey::create)
        .await
        .unwrap_or_else(thread_failed)
}

pub async fn create_hello_key_silent() -> Result<HelloKey, AuthError> {
    on_dedicated_thread(HelloKey::create_silent)
        .await
        .unwrap_or_else(thread_failed)
}

pub async fn open_saved_password(
    key: Arc<HelloKey>,
    sealed: Arc<Vec<u8>>,
) -> Result<SecretString, AuthError> {
    on_dedicated_thread(move || key.open(&sealed))
        .await
        .unwrap_or_else(thread_failed)
}

#[cfg(target_os = "macos")]
pub async fn open_saved_password_with_context(
    key: Arc<HelloKey>,
    sealed: Arc<Vec<u8>>,
    ctx: keepassz_auth::MacAuthContext,
) -> Result<SecretString, AuthError> {
    on_dedicated_thread(move || {
        let res = key.open_with_macos_context(&sealed, &ctx);
        ctx.invalidate();
        res
    })
    .await
    .unwrap_or_else(thread_failed)
}

pub fn forget_hello_key() {
    let _ = std::thread::Builder::new()
        .name("keepassz-os-auth".into())
        .spawn(keepassz_auth::persist::delete_hello_key);
}

pub async fn fingerprint_details() -> (
    Option<keepassz_auth::fingerprint::Reader>,
    keepassz_auth::DialogMethods,
) {
    on_dedicated_thread(|| {
        (
            keepassz_auth::fingerprint::reader(),
            keepassz_auth::dialog_methods(),
        )
    })
    .await
    .unwrap_or_default()
}
