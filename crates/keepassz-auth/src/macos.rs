use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{OnceLock, mpsc};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFError, CFMutableDictionary, CFNumber, CFRetained, CFString,
    CFType, kCFBooleanTrue, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
};
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{
    LAAccessControlOperation, LABiometryType, LAContext, LAError, LAPolicy,
};
use objc2_security::{
    SecAccessControl, SecAccessControlCreateFlags, SecCSFlags, SecCode, SecItemCopyMatching,
    SecItemDelete, SecKey, SecStaticCode, errSecAuthFailed, errSecItemNotFound,
    errSecMissingEntitlement, errSecSuccess, errSecUserCanceled, kSecAttrAccessControl,
    kSecAttrAccessibleWhenUnlockedThisDeviceOnly, kSecAttrApplicationTag, kSecAttrIsPermanent,
    kSecAttrKeySizeInBits, kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom, kSecAttrLabel,
    kSecAttrTokenID, kSecAttrTokenIDSecureEnclave, kSecCSSigningInformation, kSecClass,
    kSecClassKey, kSecCodeInfoEntitlementsDict,
    kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA256AESGCM, kSecPrivateKeyAttrs,
    kSecReturnAttributes, kSecReturnRef, kSecUseAuthenticationContext,
    kSecUseDataProtectionKeychain,
};
use zeroize::Zeroizing;

use crate::{AuthError, Availability, Method, Purpose};

const POLICY: LAPolicy = LAPolicy::DeviceOwnerAuthentication;
const SE_KEY_TAG: &[u8] = b"org.keepassz.KeePassZ.quick-unlock";
const SE_KEY_SIZE_BITS: i32 = 256;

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
                Some(e) => Err(map_la_error(e)),
                None => Err(AuthError::Denied),
            }
        };
        let _ = tx.send(result);
    });
    let reason = NSString::from_str(reason);
    unsafe { context.evaluatePolicy_localizedReason_reply(POLICY, &reason, &reply) };
    rx.recv().unwrap_or_else(|_| {
        Err(AuthError::Failed(
            "LocalAuthentication did not reply".into(),
        ))
    })
}

fn map_la_error(error: &NSError) -> AuthError {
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

pub fn persist_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(probe_data_protection_keychain)
}

fn probe_data_protection_keychain() -> bool {
    if availability().method().is_none() {
        return false;
    }
    has_data_protection_keychain_entitlement()
}

// SecItemCopyMatching returns errSecItemNotFound even on unsigned binaries when no key exists;
// check entitlements directly so we don't fail later with errSecMissingEntitlement (-34018).
fn has_data_protection_keychain_entitlement() -> bool {
    unsafe {
        let mut code_ptr: *mut SecCode = ptr::null_mut();
        if SecCode::copy_self(SecCSFlags::DefaultFlags, NonNull::from(&mut code_ptr))
            != errSecSuccess
        {
            return false;
        }
        let Some(code_nn) = NonNull::new(code_ptr) else {
            return false;
        };
        let code = CFRetained::from_raw(code_nn);

        let mut static_ptr: *const SecStaticCode = ptr::null();
        if code.copy_static_code(SecCSFlags::DefaultFlags, NonNull::from(&mut static_ptr))
            != errSecSuccess
        {
            return false;
        }
        let Some(static_nn) = NonNull::new(static_ptr.cast_mut()) else {
            return false;
        };
        let static_code = CFRetained::from_raw(static_nn);

        let mut info_ptr: *const CFDictionary = ptr::null();
        if SecCode::copy_signing_information(
            &static_code,
            SecCSFlags(kSecCSSigningInformation),
            NonNull::from(&mut info_ptr),
        ) != errSecSuccess
        {
            return false;
        }
        let Some(info_nn) = NonNull::new(info_ptr.cast_mut()) else {
            return false;
        };
        let info = CFRetained::from_raw(info_nn);

        let ent_ptr =
            info.value((kSecCodeInfoEntitlementsDict as *const CFString).cast::<c_void>());
        if ent_ptr.is_null() {
            return false;
        }
        let ent_dict = &*ent_ptr.cast::<CFDictionary>();
        let k_groups = CFString::from_str("keychain-access-groups");
        let k_app_id = CFString::from_str("com.apple.application-identifier");
        !ent_dict
            .value((k_groups.as_ref() as *const CFString).cast::<c_void>())
            .is_null()
            || !ent_dict
                .value((k_app_id.as_ref() as *const CFString).cast::<c_void>())
                .is_null()
    }
}

pub fn se_wrap_secret_silent(secret: &[u8]) -> Result<Vec<u8>, AuthError> {
    if !persist_supported() {
        return Err(AuthError::Unavailable(
            "Keeping Quick Unlock after a restart requires a signed KeePassZ app with Data Protection Keychain access.".into(),
        ));
    }

    delete_se_key();

    let access_control = unsafe {
        let mut err: *mut CFError = ptr::null_mut();
        let ac = SecAccessControl::with_flags(
            None,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            SecAccessControlCreateFlags::PrivateKeyUsage
                | SecAccessControlCreateFlags::UserPresence,
            &mut err,
        );
        match ac {
            Some(ac) => ac,
            None => {
                return Err(take_cf_error(
                    err,
                    "Couldn't create Secure Enclave access control.",
                ));
            }
        }
    };

    let private_key = create_se_private_key(&access_control)?;
    let public_key = unsafe { private_key.public_key() }
        .ok_or_else(|| AuthError::Failed("Couldn't read Secure Enclave public key.".into()))?;

    let plaintext = CFData::from_bytes(secret);
    unsafe {
        let mut err: *mut CFError = ptr::null_mut();
        let data = public_key.encrypted_data(
            kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA256AESGCM,
            &plaintext,
            &mut err,
        );
        match data {
            Some(data) => Ok(data.to_vec()),
            None => {
                delete_se_key();
                Err(take_cf_error(
                    err,
                    "Couldn't encrypt key with Secure Enclave.",
                ))
            }
        }
    }
}

pub fn se_wrap_secret(secret: &[u8]) -> Result<Vec<u8>, AuthError> {
    let wrapped = se_wrap_secret_silent(secret)?;

    // Verify decryption immediately so Touch ID is confirmed before persisting the key.
    match se_unwrap_secret(&wrapped) {
        Ok(roundtrip) if roundtrip.as_slice() == secret => Ok(wrapped),
        Ok(_) => {
            delete_se_key();
            Err(AuthError::Failed(
                "Secure Enclave key verification failed.".into(),
            ))
        }
        Err(err) => {
            delete_se_key();
            Err(err)
        }
    }
}

pub struct MacAuthContext {
    ctx: Retained<LAContext>,
}

// SAFETY: Apple's `LAContext` is safe to pass across threads into Security.framework
// (`kSecUseAuthenticationContext`) and to call `invalidate()` on.
unsafe impl Send for MacAuthContext {}
unsafe impl Sync for MacAuthContext {}

impl Default for MacAuthContext {
    fn default() -> Self {
        Self::new()
    }
}

impl MacAuthContext {
    pub fn new() -> Self {
        let ctx = unsafe { LAContext::new() };
        Self { ctx }
    }

    pub fn as_raw_ptr(&self) -> *const c_void {
        Retained::as_ptr(&self.ctx).cast::<c_void>()
    }

    pub fn invalidate(&self) {
        unsafe { self.ctx.invalidate() };
    }

    pub fn can_evaluate_embedded(&self) -> bool {
        unsafe {
            self.ctx
                .canEvaluatePolicy_error(
                    LAPolicy::DeviceOwnerAuthenticationWithBiometricsOrCompanion,
                )
                .is_ok()
        }
    }

    pub fn evaluate_embedded(
        &self,
        for_se_decrypt: bool,
        reason: &str,
    ) -> async_channel::Receiver<Result<(), AuthError>> {
        let (tx, rx) = async_channel::bounded(1);
        let reply = RcBlock::new(move |success: Bool, error: *mut NSError| {
            let result = if success.as_bool() {
                Ok(())
            } else {
                // SAFETY: LocalAuthentication passes a valid NSError (or nil) to the reply block.
                match unsafe { error.as_ref() } {
                    Some(e) => Err(map_la_error(e)),
                    None => Err(AuthError::Denied),
                }
            };
            let _ = tx.try_send(result);
        });
        let reason_ns = NSString::from_str(reason);
        // Secure Enclave ECIES decryption checks UseKeyKeyExchange; pre-evaluating it avoids a second prompt.
        if for_se_decrypt {
            let ac = unsafe {
                let mut err: *mut CFError = ptr::null_mut();
                SecAccessControl::with_flags(
                    None,
                    kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                    SecAccessControlCreateFlags::PrivateKeyUsage
                        | SecAccessControlCreateFlags::UserPresence,
                    &mut err,
                )
            };
            if let Some(ac) = ac {
                unsafe {
                    self.ctx
                        .evaluateAccessControl_operation_localizedReason_reply(
                            &ac,
                            LAAccessControlOperation::UseKeyKeyExchange,
                            &reason_ns,
                            &reply,
                        );
                }
                return rx;
            }
        }
        unsafe {
            self.ctx
                .evaluatePolicy_localizedReason_reply(POLICY, &reason_ns, &reply);
        }
        rx
    }
}

pub fn se_unwrap_secret(wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    se_unwrap_secret_with_context(wrapped, None)
}

pub fn se_unwrap_secret_with_context(
    wrapped: &[u8],
    existing_context: Option<&MacAuthContext>,
) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    let owned_context;
    let context: &Retained<LAContext> = match existing_context {
        Some(existing) => &existing.ctx,
        None => {
            owned_context = unsafe { LAContext::new() };
            let reason = NSString::from_str("unlock your KeePassZ vault");
            unsafe { owned_context.setLocalizedReason(&reason) };
            &owned_context
        }
    };

    let query = build_key_query(true, Some(context))
        .ok_or_else(|| AuthError::Failed("Couldn't build Keychain query.".into()))?;

    let mut result: *const CFType = ptr::null();
    let status = unsafe { SecItemCopyMatching(&query, &mut result) };
    if status == errSecItemNotFound {
        return Err(AuthError::KeyLost);
    }
    if status == errSecMissingEntitlement {
        return Err(AuthError::Unavailable(
            "Keeping Quick Unlock after a restart requires a signed KeePassZ app.".into(),
        ));
    }
    if status == errSecUserCanceled {
        return Err(AuthError::Cancelled);
    }
    if status == errSecAuthFailed {
        return Err(AuthError::Denied);
    }
    if status != errSecSuccess || result.is_null() {
        return Err(AuthError::Failed(format!(
            "Keychain lookup failed (OSStatus {status})."
        )));
    }

    // SAFETY: `kSecClassKey` + `kSecReturnRef: true` returns an owned `SecKey` (+1 retain).
    let private_key: CFRetained<SecKey> =
        unsafe { CFRetained::from_raw(NonNull::new_unchecked(result.cast_mut().cast::<SecKey>())) };

    let ciphertext = CFData::from_bytes(wrapped);
    let decrypted = unsafe {
        let mut err: *mut CFError = ptr::null_mut();
        let data = private_key.decrypted_data(
            kSecKeyAlgorithmECIESEncryptionCofactorVariableIVX963SHA256AESGCM,
            &ciphertext,
            &mut err,
        );
        match data {
            Some(data) => Zeroizing::new(data.to_vec()),
            None => return Err(take_cf_error(err, "Couldn't decrypt key with Touch ID.")),
        }
    };
    Ok(decrypted)
}

pub fn delete_se_key() {
    let Some(dict) = new_cf_dict() else {
        return;
    };
    let tag = CFData::from_bytes(SE_KEY_TAG);
    unsafe {
        dict_set(&dict, kSecClass, kSecClassKey);
        dict_set(&dict, kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom);
        dict_set(&dict, kSecAttrApplicationTag, tag.as_ref());
        dict_set_bool(&dict, kSecUseDataProtectionKeychain, kCFBooleanTrue);
        let _ = SecItemDelete(&dict);
    }
}

fn new_cf_dict() -> Option<CFRetained<CFMutableDictionary>> {
    unsafe {
        CFMutableDictionary::new(
            None,
            0,
            &kCFTypeDictionaryKeyCallBacks,
            &kCFTypeDictionaryValueCallBacks,
        )
    }
}

fn create_se_private_key(
    access_control: &SecAccessControl,
) -> Result<CFRetained<SecKey>, AuthError> {
    let priv_attrs = new_cf_dict()
        .ok_or_else(|| AuthError::Failed("Out of memory creating key attributes.".into()))?;
    let attrs = new_cf_dict()
        .ok_or_else(|| AuthError::Failed("Out of memory creating key parameters.".into()))?;

    let tag = CFData::from_bytes(SE_KEY_TAG);
    let label = CFString::from_str("KeePassZ Quick Unlock");
    let key_size = CFNumber::new_i32(SE_KEY_SIZE_BITS);

    unsafe {
        dict_set_bool(&priv_attrs, kSecAttrIsPermanent, kCFBooleanTrue);
        dict_set(&priv_attrs, kSecAttrApplicationTag, tag.as_ref());
        dict_set(&priv_attrs, kSecAttrAccessControl, access_control);
        dict_set(&priv_attrs, kSecAttrLabel, label.as_ref());

        dict_set(&attrs, kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom);
        dict_set(&attrs, kSecAttrKeySizeInBits, key_size.as_ref());
        dict_set(&attrs, kSecAttrTokenID, kSecAttrTokenIDSecureEnclave);
        dict_set_bool(&attrs, kSecUseDataProtectionKeychain, kCFBooleanTrue);
        dict_set(&attrs, kSecPrivateKeyAttrs, priv_attrs.as_ref());

        let mut err: *mut CFError = ptr::null_mut();
        match SecKey::new_random_key(&attrs, &mut err) {
            Some(key) => Ok(key),
            None => Err(take_cf_error(err, "Couldn't create Secure Enclave key.")),
        }
    }
}

fn build_key_query(
    return_ref: bool,
    la_context: Option<&Retained<LAContext>>,
) -> Option<CFRetained<CFMutableDictionary>> {
    let dict = new_cf_dict()?;
    let tag = CFData::from_bytes(SE_KEY_TAG);
    unsafe {
        dict_set(&dict, kSecClass, kSecClassKey);
        dict_set(&dict, kSecAttrKeyType, kSecAttrKeyTypeECSECPrimeRandom);
        dict_set(&dict, kSecAttrApplicationTag, tag.as_ref());
        dict_set_bool(&dict, kSecUseDataProtectionKeychain, kCFBooleanTrue);
        if return_ref {
            dict_set_bool(&dict, kSecReturnRef, kCFBooleanTrue);
        } else {
            dict_set_bool(&dict, kSecReturnAttributes, kCFBooleanTrue);
        }
        if let Some(ctx) = la_context {
            let ctx_ptr: *const LAContext = Retained::as_ptr(ctx);
            CFMutableDictionary::set_value(
                Some(&dict),
                (kSecUseAuthenticationContext as *const CFString).cast::<c_void>(),
                ctx_ptr.cast::<c_void>(),
            );
        }
    }
    Some(dict)
}

unsafe fn dict_set(dict: &CFMutableDictionary, key: &CFString, value: &CFType) {
    unsafe {
        CFMutableDictionary::set_value(
            Some(dict),
            (key as *const CFString).cast::<c_void>(),
            (value as *const CFType).cast::<c_void>(),
        );
    }
}

unsafe fn dict_set_bool(dict: &CFMutableDictionary, key: &CFString, value: Option<&CFBoolean>) {
    if let Some(v) = value {
        unsafe { dict_set(dict, key, v.as_ref()) };
    }
}

unsafe fn take_cf_error(err: *mut CFError, fallback: &str) -> AuthError {
    let Some(ptr) = NonNull::new(err) else {
        return AuthError::Failed(fallback.into());
    };
    // SAFETY: Security.framework APIs populate `*mut CFError` with a +1 owned `CFError`.
    let cf_err = unsafe { CFRetained::from_raw(ptr) };
    let code = cf_err.code();
    let desc = cf_err
        .description()
        .map(|s| s.to_string())
        .unwrap_or_else(|| fallback.to_string());

    if code == errSecUserCanceled as isize
        || code == LAError::UserCancel.0
        || code == LAError::SystemCancel.0
        || code == LAError::AppCancel.0
        || code == LAError::UserFallback.0
    {
        AuthError::Cancelled
    } else if code == errSecAuthFailed as isize
        || code == LAError::AuthenticationFailed.0
        || code == LAError::BiometryLockout.0
    {
        AuthError::Denied
    } else if code == errSecItemNotFound as isize {
        AuthError::KeyLost
    } else if code == errSecMissingEntitlement as isize
        || code == LAError::PasscodeNotSet.0
        || code == LAError::BiometryNotAvailable.0
        || code == LAError::BiometryNotEnrolled.0
        || code == LAError::NotInteractive.0
    {
        AuthError::Unavailable(desc)
    } else {
        AuthError::Failed(desc)
    }
}
