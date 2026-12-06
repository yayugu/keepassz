//! LocalAuthentication: Touch ID / Face ID / Optic ID with the account password (or a paired
//! Apple Watch) as fallback (`LAPolicyDeviceOwnerAuthentication`).

use std::sync::mpsc;

use block2::RcBlock;
use objc2::runtime::Bool;
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LABiometryType, LAContext, LAError, LAPolicy};

use crate::{AuthError, Availability, Method, Purpose};

const POLICY: LAPolicy = LAPolicy::DeviceOwnerAuthentication;

pub fn availability() -> Availability {
    let context = unsafe { LAContext::new() };
    if let Err(err) = unsafe { context.canEvaluatePolicy_error(POLICY) } {
        return Availability::Unavailable(err.localizedDescription().to_string());
    }
    let method = match unsafe { context.biometryType() } {
        LABiometryType::TouchID => Method::TouchId,
        LABiometryType::FaceID => Method::FaceId,
        LABiometryType::OpticID => Method::OpticId,
        _ => Method::MacPassword,
    };
    Availability::Available(method)
}

pub fn authenticate(_purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    let context = unsafe { LAContext::new() };
    if let Err(err) = unsafe { context.canEvaluatePolicy_error(POLICY) } {
        return Err(AuthError::Unavailable(
            err.localizedDescription().to_string(),
        ));
    }
    let (tx, rx) = mpsc::channel::<Result<(), AuthError>>();
    let reply = RcBlock::new(move |success: Bool, error: *mut NSError| {
        let result = if success.as_bool() {
            Ok(())
        } else {
            // SAFETY: LocalAuthentication passes a valid NSError (or nil) to the reply block.
            match unsafe { error.as_ref() } {
                Some(e) => Err(map_error(e)),
                None => Err(AuthError::Denied),
            }
        };
        let _ = tx.send(result);
    });
    let reason = crate::format_macos_reason(reason);
    let reason = NSString::from_str(&reason);
    unsafe { context.evaluatePolicy_localizedReason_reply(POLICY, &reason, &reply) };
    rx.recv().unwrap_or_else(|_| {
        Err(AuthError::Failed(
            "LocalAuthentication did not reply".into(),
        ))
    })
}

fn map_error(error: &NSError) -> AuthError {
    let code = error.code();
    if code == LAError::UserCancel.0
        || code == LAError::SystemCancel.0
        || code == LAError::AppCancel.0
        || code == LAError::UserFallback.0
    {
        AuthError::Cancelled
    } else if code == LAError::AuthenticationFailed.0 || code == LAError::BiometryLockout.0 {
        AuthError::Denied
    } else if code == LAError::PasscodeNotSet.0
        || code == LAError::BiometryNotAvailable.0
        || code == LAError::BiometryNotEnrolled.0
        || code == LAError::NotInteractive.0
    {
        AuthError::Unavailable(error.localizedDescription().to_string())
    } else {
        AuthError::Failed(error.localizedDescription().to_string())
    }
}
