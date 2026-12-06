//! Async wrappers around `keepassz-auth`. OS authentication blocks until the user answers
//! (possibly minutes), so each call gets its own thread instead of a GPUI background worker.

use keepassz_auth::{AuthError, Availability, Purpose};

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
            Availability::Unavailable("System authentication failed to start.".into())
        })
}

/// Ask the OS to verify the user.
pub async fn authenticate(purpose: Purpose, reason: String) -> Result<(), AuthError> {
    on_thread(move || keepassz_auth::authenticate(purpose, &reason))
        .await
        .unwrap_or_else(|| Err(AuthError::Failed("authentication thread failed".into())))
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
