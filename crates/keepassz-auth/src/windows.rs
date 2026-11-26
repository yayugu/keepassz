//! Windows Hello through WinRT `UserConsentVerifier` (face, fingerprint, or PIN).

use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::core::HSTRING;

use crate::{AuthError, Availability, Method, Purpose};

fn describe(availability: UserConsentVerifierAvailability) -> &'static str {
    match availability {
        UserConsentVerifierAvailability::DeviceNotPresent => {
            "No Windows Hello device is available."
        }
        UserConsentVerifierAvailability::NotConfiguredForUser => {
            "Windows Hello is not set up for this account."
        }
        UserConsentVerifierAvailability::DisabledByPolicy => "Windows Hello is disabled by policy.",
        UserConsentVerifierAvailability::DeviceBusy => "The Windows Hello device is busy.",
        _ => "Windows Hello is unavailable.",
    }
}

pub fn availability() -> Availability {
    match UserConsentVerifier::CheckAvailabilityAsync().and_then(|op| op.join()) {
        Ok(UserConsentVerifierAvailability::Available) => {
            Availability::Available(Method::WindowsHello)
        }
        Ok(other) => Availability::Unavailable(describe(other).into()),
        Err(e) => Availability::Unavailable(format!("Windows Hello is unavailable: {e}")),
    }
}

pub fn authenticate(_purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    // TODO: IUserConsentVerifierInterop::RequestVerificationForWindowAsync to parent the
    // dialog to the KeePassZ window (otherwise it may open behind it).
    let result = UserConsentVerifier::RequestVerificationAsync(&HSTRING::from(reason))
        .and_then(|op| op.join())
        .map_err(|e| AuthError::Failed(e.to_string()))?;
    match result {
        UserConsentVerificationResult::Verified => Ok(()),
        UserConsentVerificationResult::Canceled => Err(AuthError::Cancelled),
        UserConsentVerificationResult::RetriesExhausted => Err(AuthError::Denied),
        UserConsentVerificationResult::DeviceNotPresent
        | UserConsentVerificationResult::NotConfiguredForUser
        | UserConsentVerificationResult::DisabledByPolicy => Err(AuthError::Unavailable(
            "Windows Hello is not available for this account.".into(),
        )),
        UserConsentVerificationResult::DeviceBusy => Err(AuthError::Failed(
            "The Windows Hello device is busy.".into(),
        )),
        _ => Err(AuthError::Denied),
    }
}
