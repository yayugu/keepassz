//! Passkeys (WebAuthn credentials) stored in KDBX entries.
//!
//! KeePassZ acts as a software platform authenticator. Credentials are stored exactly like
//! KeePassXC stores them (`KPEX_PASSKEY_*` string fields, PKCS#8 PEM private key), so a vault
//! works with KeePassXC, KeePassDX, Strongbox, and KeePassZ alike.
//!
//! This module is UI- and transport-independent: the KeePassXC-Browser protocol uses it today,
//! and native KeePassZ passkey support can reuse the same pieces.
//!
//! - [`parse_creation_options`] / [`parse_request_options`]: WebAuthn client-side validation of
//!   `navigator.credentials.create/get` options (origin, RP ID, algorithms, challenge).
//! - [`create_credential`] / [`get_assertion`]: authenticator operations producing
//!   `PublicKeyCredential` JSON (base64url fields), "none" attestation, signature counter 0.
//! - `Vault::{find_passkeys, store_passkey, entry_passkey}`: KDBX persistence.

use std::net::IpAddr;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::NaiveDateTime;
use getrandom::SysRng;
use getrandom::rand_core::UnwrapErr;
use keepass::db::{GroupId, fields};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::browser::matching::handle_url;
use crate::error::{Result, VaultError};
use crate::vault::{EntryDraft, Vault};

/// KeePassZ authenticator model id (AAGUID) reported in attestation data.
pub const AAGUID: [u8; 16] = [
    0x40, 0xff, 0xbd, 0x27, 0xba, 0xe5, 0x43, 0xea, 0x95, 0xd4, 0x1c, 0x80, 0x98, 0x5e, 0xff, 0xaa,
];

/// COSE algorithm identifiers we can create and sign with.
pub const ALG_ES256: i64 = -7;
pub const ALG_EDDSA: i64 = -8;
pub const ALG_RS256: i64 = -257;

/// KeePassXC / KeePassXC-Browser entry attribute names.
pub const ATTR_USERNAME: &str = "KPEX_PASSKEY_USERNAME";
pub const ATTR_CREDENTIAL_ID: &str = "KPEX_PASSKEY_CREDENTIAL_ID";
pub const ATTR_PRIVATE_KEY_PEM: &str = "KPEX_PASSKEY_PRIVATE_KEY_PEM";
pub const ATTR_RELYING_PARTY: &str = "KPEX_PASSKEY_RELYING_PARTY";
pub const ATTR_USER_HANDLE: &str = "KPEX_PASSKEY_USER_HANDLE";
pub const ATTR_FLAG_BE: &str = "KPEX_PASSKEY_FLAG_BE";
pub const ATTR_FLAG_BS: &str = "KPEX_PASSKEY_FLAG_BS";
/// Strongbox stores the credential id here instead of `KPEX_PASSKEY_CREDENTIAL_ID`.
pub const ATTR_GENERATED_USER_ID: &str = "KPEX_PASSKEY_GENERATED_USER_ID";
pub const ATTR_KPXC_USERNAME: &str = "KPXC_PASSKEY_USERNAME";
pub const PASSKEY_TAG: &str = "Passkey";

const CREDENTIAL_ID_BYTES: usize = 32;
const RSA_BITS: usize = 2048;

const FLAG_UP: u8 = 1 << 0;
const FLAG_UV: u8 = 1 << 2;
const FLAG_BE: u8 = 1 << 3;
const FLAG_BS: u8 = 1 << 4;
const FLAG_AT: u8 = 1 << 6;

/// Passkey string fields are managed by this module and hidden from generic custom fields.
pub fn is_passkey_field(key: &str) -> bool {
    key.starts_with("KPEX_PASSKEY") || key.starts_with("KPXC_PASSKEY")
}

/// KeePassXC-Browser passkey error codes (mapped to DOMExceptions by the extension).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PasskeyError {
    NoLoginsFound = 15,
    CredentialExcluded = 21,
    RequestCanceled = 22,
    EmptyPublicKey = 24,
    InvalidUrl = 25,
    OriginNotAllowed = 26,
    DomainNotValid = 27,
    RpIdMismatch = 28,
    NoSupportedAlgorithms = 29,
    UnknownError = 31,
    InvalidChallenge = 32,
    InvalidUserId = 33,
}

impl PasskeyError {
    pub fn code(self) -> u8 {
        self as u8
    }
}

pub type PasskeyResult<T> = std::result::Result<T, PasskeyError>;

pub fn b64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Decode base64url (also tolerates standard alphabet and padding).
pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let normalized: String = s
        .trim()
        .trim_end_matches('=')
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            c => c,
        })
        .collect();
    URL_SAFE_NO_PAD.decode(normalized).ok()
}

// ------------------------------------------------------------------------------------ keys

enum KeyInner {
    Es256(p256::ecdsa::SigningKey),
    EdDsa(ed25519_dalek::SigningKey),
    Rs256(Box<rsa::PrivateKey>),
}

/// A credential private key (P-256 ECDSA, Ed25519, or RSA-2048 PKCS#1 v1.5).
pub struct PasskeyKey(KeyInner);

impl PasskeyKey {
    pub fn generate(alg: i64) -> PasskeyResult<Self> {
        use p256::elliptic_curve::Generate as _;
        Ok(Self(match alg {
            ALG_ES256 => KeyInner::Es256(
                p256::ecdsa::SigningKey::try_generate_from_rng(&mut SysRng)
                    .map_err(|_| PasskeyError::UnknownError)?,
            ),
            ALG_EDDSA => {
                KeyInner::EdDsa(ed25519_dalek::SigningKey::generate(&mut UnwrapErr(SysRng)))
            }
            ALG_RS256 => KeyInner::Rs256(Box::new(
                rsa::PrivateKey::new(&mut SysRng, RSA_BITS)
                    .map_err(|_| PasskeyError::UnknownError)?,
            )),
            _ => return Err(PasskeyError::NoSupportedAlgorithms),
        }))
    }

    /// Parse a PKCS#8 PEM private key (as written by KeePassXC/Botan or KeePassZ).
    pub fn from_pem(pem: &str) -> Option<Self> {
        use p256::pkcs8::DecodePrivateKey as _;
        if let Ok(k) = p256::ecdsa::SigningKey::from_pkcs8_pem(pem) {
            return Some(Self(KeyInner::Es256(k)));
        }
        if let Ok(k) = ed25519_dalek::SigningKey::from_pkcs8_pem(pem) {
            return Some(Self(KeyInner::EdDsa(k)));
        }
        if let Ok(k) = rsa::PrivateKey::from_pkcs8_pem(pem) {
            return Some(Self(KeyInner::Rs256(Box::new(k))));
        }
        None
    }

    pub fn to_pem(&self) -> String {
        use p256::pkcs8::{EncodePrivateKey as _, LineEnding};
        let doc = match &self.0 {
            KeyInner::Es256(k) => k.to_pkcs8_pem(LineEnding::LF),
            KeyInner::EdDsa(k) => k.to_pkcs8_pem(LineEnding::LF),
            KeyInner::Rs256(k) => k.to_pkcs8_pem(LineEnding::LF),
        };
        doc.map(|d| d.to_string()).unwrap_or_default()
    }

    pub fn algorithm(&self) -> i64 {
        match &self.0 {
            KeyInner::Es256(_) => ALG_ES256,
            KeyInner::EdDsa(_) => ALG_EDDSA,
            KeyInner::Rs256(_) => ALG_RS256,
        }
    }

    /// COSE_Key encoding of the public key (RFC 8152 / WebAuthn §6.5.1.1).
    pub fn cose_public_key(&self) -> Vec<u8> {
        let mut out = Vec::new();
        match &self.0 {
            KeyInner::Es256(k) => {
                let point = k.verifying_key().to_sec1_point(false);
                cbor_head(&mut out, 5, 5);
                cbor_int(&mut out, 1); // kty
                cbor_int(&mut out, 2); // EC2
                cbor_int(&mut out, 3); // alg
                cbor_int(&mut out, ALG_ES256);
                cbor_int(&mut out, -1); // crv
                cbor_int(&mut out, 1); // P-256
                cbor_int(&mut out, -2);
                cbor_bytes(
                    &mut out,
                    point.x().map(|x| x.as_slice()).unwrap_or_default(),
                );
                cbor_int(&mut out, -3);
                cbor_bytes(
                    &mut out,
                    point.y().map(|y| y.as_slice()).unwrap_or_default(),
                );
            }
            KeyInner::EdDsa(k) => {
                cbor_head(&mut out, 5, 4);
                cbor_int(&mut out, 1);
                cbor_int(&mut out, 1); // OKP
                cbor_int(&mut out, 3);
                cbor_int(&mut out, ALG_EDDSA);
                cbor_int(&mut out, -1);
                cbor_int(&mut out, 6); // Ed25519
                cbor_int(&mut out, -2);
                cbor_bytes(&mut out, k.verifying_key().as_bytes());
            }
            KeyInner::Rs256(k) => {
                use rsa::traits::PublicKeyParts as _;
                cbor_head(&mut out, 5, 4);
                cbor_int(&mut out, 1);
                cbor_int(&mut out, 3); // RSA
                cbor_int(&mut out, 3);
                cbor_int(&mut out, ALG_RS256);
                cbor_int(&mut out, -1);
                // Minimal big-endian unsigned integers (RFC 8230), e.g. `01 00 01` for e.
                cbor_bytes(&mut out, &k.n().as_ref().to_be_bytes_trimmed_vartime());
                cbor_int(&mut out, -2);
                cbor_bytes(&mut out, &k.e().to_be_bytes_trimmed_vartime());
            }
        }
        out
    }

    /// DER SubjectPublicKeyInfo (`AuthenticatorAttestationResponse.getPublicKey()`).
    pub fn spki_der(&self) -> Vec<u8> {
        use p256::pkcs8::EncodePublicKey as _;
        let doc = match &self.0 {
            KeyInner::Es256(k) => k.verifying_key().to_public_key_der(),
            KeyInner::EdDsa(k) => k.verifying_key().to_public_key_der(),
            KeyInner::Rs256(k) => k.to_public_key().to_public_key_der(),
        };
        doc.map(|d| d.as_bytes().to_vec()).unwrap_or_default()
    }

    /// WebAuthn signature: ES256 → DER ECDSA/SHA-256, EdDSA → raw 64 bytes, RS256 → PKCS#1 v1.5.
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        use p256::ecdsa::signature::Signer as _;
        match &self.0 {
            KeyInner::Es256(k) => {
                let sig: p256::ecdsa::Signature = k.sign(message);
                sig.to_der().as_bytes().to_vec()
            }
            KeyInner::EdDsa(k) => k.sign(message).to_bytes().to_vec(),
            KeyInner::Rs256(k) => k.pkcs1v15_sign::<Sha256>(message).unwrap_or_default(),
        }
    }
}

// ------------------------------------------------------------------------------------ CBOR

fn cbor_head(out: &mut Vec<u8>, major: u8, value: u64) {
    let m = major << 5;
    match value {
        0..=23 => out.push(m | value as u8),
        24..=0xff => out.extend_from_slice(&[m | 24, value as u8]),
        0x100..=0xffff => {
            out.push(m | 25);
            out.extend_from_slice(&(value as u16).to_be_bytes());
        }
        0x1_0000..=0xffff_ffff => {
            out.push(m | 26);
            out.extend_from_slice(&(value as u32).to_be_bytes());
        }
        _ => {
            out.push(m | 27);
            out.extend_from_slice(&value.to_be_bytes());
        }
    }
}

fn cbor_int(out: &mut Vec<u8>, v: i64) {
    if v >= 0 {
        cbor_head(out, 0, v as u64);
    } else {
        cbor_head(out, 1, (-1 - v) as u64);
    }
}

fn cbor_bytes(out: &mut Vec<u8>, b: &[u8]) {
    cbor_head(out, 2, b.len() as u64);
    out.extend_from_slice(b);
}

fn cbor_text(out: &mut Vec<u8>, s: &str) {
    cbor_head(out, 3, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// `{"fmt": "none", "attStmt": {}, "authData": <bytes>}`
fn attestation_object_none(auth_data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    cbor_head(&mut out, 5, 3);
    cbor_text(&mut out, "fmt");
    cbor_text(&mut out, "none");
    cbor_text(&mut out, "attStmt");
    cbor_head(&mut out, 5, 0);
    cbor_text(&mut out, "authData");
    cbor_bytes(&mut out, auth_data);
    out
}

// ---------------------------------------------------------------------- WebAuthn client side

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserVerification {
    Required,
    Preferred,
    Discouraged,
}

impl UserVerification {
    fn parse(v: Option<&str>) -> Self {
        match v {
            Some("required") => UserVerification::Required,
            Some("discouraged") => UserVerification::Discouraged,
            _ => UserVerification::Preferred,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RegistrationRequest {
    pub origin: String,
    pub rp_id: String,
    pub rp_name: String,
    /// base64url `user.id` (becomes the user handle).
    pub user_id: String,
    pub user_name: String,
    pub user_display_name: String,
    pub challenge: String,
    pub algorithm: i64,
    pub exclude_credentials: Vec<String>,
    pub cred_props: bool,
    pub user_verification: UserVerification,
    /// The app verified the user for this request (needed when UV is `Required`).
    pub verified: bool,
}

#[derive(Debug, Clone)]
pub struct AssertionRequest {
    pub origin: String,
    pub rp_id: String,
    pub challenge: String,
    /// base64url credential ids the RP accepts (empty = discoverable credentials).
    pub allow_credentials: Vec<String>,
    pub user_verification: UserVerification,
    /// The app verified the user for this request (needed when UV is `Required`).
    pub verified: bool,
}

fn is_localhost(host: &str) -> bool {
    let h = host.trim_end_matches('.');
    h == "localhost" || h.ends_with(".localhost")
}

/// Secure contexts only: `https://` origins, plus `localhost` for local development.
pub fn origin_allowed(origin: &str) -> bool {
    let Ok(url) = url::Url::parse(origin) else {
        return false;
    };
    match url.scheme() {
        "https" => true,
        "http" => url.host_str().is_some_and(is_localhost),
        _ => false,
    }
}

/// Effective domain (host) of an origin; IP addresses and invalid hosts are rejected.
pub fn effective_domain(origin: &str) -> PasskeyResult<String> {
    let url = url::Url::parse(origin).map_err(|_| PasskeyError::OriginNotAllowed)?;
    let host = url
        .host_str()
        .ok_or(PasskeyError::OriginNotAllowed)?
        .to_ascii_lowercase();
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() || host.ends_with('.') || bare.parse::<IpAddr>().is_ok() || !host.is_ascii()
    {
        return Err(PasskeyError::DomainNotValid);
    }
    Ok(host)
}

/// Is `rp_id` a registrable domain suffix of `host` (and not a public suffix)?
fn is_registrable_suffix(rp_id: &str, host: &str) -> bool {
    if rp_id == host {
        return true;
    }
    if !host.ends_with(&format!(".{rp_id}")) {
        return false;
    }
    psl::suffix_str(rp_id) != Some(rp_id)
}

/// RP ID defaults to the effective domain; an explicit one must be a registrable suffix of it
/// (or the origin must be listed in the RP's related origins, WebAuthn L3).
pub fn validate_rp_id(
    rp_id: Option<&str>,
    origin: &str,
    related_origins: &[String],
) -> PasskeyResult<String> {
    let host = effective_domain(origin)?;
    let Some(rp) = rp_id
        .map(|r| r.trim().to_ascii_lowercase())
        .filter(|r| !r.is_empty())
    else {
        return Ok(host);
    };
    if is_registrable_suffix(&rp, &host) || related_origins.iter().any(|o| o == origin) {
        Ok(rp)
    } else {
        Err(PasskeyError::RpIdMismatch)
    }
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn credential_ids(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|c| str_of(c, "type").is_none_or(|t| t == "public-key"))
                .filter_map(|c| str_of(c, "id").map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn check_challenge(pk: &Value) -> PasskeyResult<String> {
    let challenge = str_of(pk, "challenge").unwrap_or_default();
    if challenge.len() < 16 || b64url_decode(challenge).is_none() {
        return Err(PasskeyError::InvalidChallenge);
    }
    Ok(challenge.to_string())
}

/// Validate `PublicKeyCredentialCreationOptions` (binary fields already base64url, as sent by
/// KeePassXC-Browser) for `origin`.
pub fn parse_creation_options(
    pk: &Value,
    origin: &str,
    related_origins: &[String],
) -> PasskeyResult<RegistrationRequest> {
    if pk.as_object().is_none_or(Map::is_empty) {
        return Err(PasskeyError::EmptyPublicKey);
    }
    if !origin_allowed(origin) {
        return Err(PasskeyError::InvalidUrl);
    }
    let challenge = check_challenge(pk)?;
    let user = pk.get("user").cloned().unwrap_or(Value::Null);
    let user_id = str_of(&user, "id").unwrap_or_default().to_string();
    match b64url_decode(&user_id) {
        Some(b) if (1..=64).contains(&b.len()) => {}
        _ => return Err(PasskeyError::InvalidUserId),
    }
    let rp = pk.get("rp").cloned().unwrap_or(Value::Null);
    let rp_id = validate_rp_id(str_of(&rp, "id"), origin, related_origins)?;

    // First supported algorithm in the RP's preference order; ES256 if none listed.
    let params = pk
        .get("pubKeyCredParams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let algorithm = if params.is_empty() {
        ALG_ES256
    } else {
        params
            .iter()
            .filter(|p| str_of(p, "type").is_none_or(|t| t == "public-key"))
            .filter_map(|p| p.get("alg").and_then(Value::as_i64))
            .find(|a| matches!(*a, ALG_ES256 | ALG_EDDSA | ALG_RS256))
            .ok_or(PasskeyError::NoSupportedAlgorithms)?
    };

    let selection = pk
        .get("authenticatorSelection")
        .cloned()
        .unwrap_or(Value::Null);
    Ok(RegistrationRequest {
        origin: origin.to_string(),
        rp_name: str_of(&rp, "name").unwrap_or(&rp_id).to_string(),
        rp_id,
        user_id,
        user_name: str_of(&user, "name").unwrap_or_default().to_string(),
        user_display_name: str_of(&user, "displayName").unwrap_or_default().to_string(),
        challenge,
        algorithm,
        exclude_credentials: credential_ids(pk.get("excludeCredentials")),
        cred_props: pk
            .get("extensions")
            .and_then(|e| e.get("credProps"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        user_verification: UserVerification::parse(str_of(&selection, "userVerification")),
        verified: false,
    })
}

/// Validate `PublicKeyCredentialRequestOptions` for `origin`.
pub fn parse_request_options(
    pk: &Value,
    origin: &str,
    related_origins: &[String],
) -> PasskeyResult<AssertionRequest> {
    if pk.as_object().is_none_or(Map::is_empty) {
        return Err(PasskeyError::EmptyPublicKey);
    }
    if !origin_allowed(origin) {
        return Err(PasskeyError::InvalidUrl);
    }
    let challenge = check_challenge(pk)?;
    let rp_id = validate_rp_id(str_of(pk, "rpId"), origin, related_origins)?;
    Ok(AssertionRequest {
        origin: origin.to_string(),
        rp_id,
        challenge,
        allow_credentials: credential_ids(pk.get("allowCredentials")),
        user_verification: UserVerification::parse(str_of(pk, "userVerification")),
        verified: false,
    })
}

/// `CollectedClientData` JSON in the WebAuthn serialization order.
pub fn client_data_json(get: bool, challenge: &str, origin: &str) -> String {
    json!({
        "type": if get { "webauthn.get" } else { "webauthn.create" },
        "challenge": challenge,
        "origin": origin,
        "crossOrigin": false,
    })
    .to_string()
}

/// Authenticator data: rpIdHash ‖ flags ‖ signCount(0) [‖ attested credential data].
/// UV is always set: an unlocked vault counts as verified, and when the RP *requires*
/// verification the app performs it first (OS authentication or master password).
pub fn authenticator_data(
    rp_id: &str,
    backup_eligible: bool,
    backup_state: bool,
    attested: Option<(&[u8], &[u8])>,
) -> Vec<u8> {
    let mut out = Sha256::digest(rp_id.as_bytes()).to_vec();
    let mut flags = FLAG_UP | FLAG_UV;
    if backup_eligible {
        flags |= FLAG_BE;
    }
    if backup_state {
        flags |= FLAG_BS;
    }
    if attested.is_some() {
        flags |= FLAG_AT;
    }
    out.push(flags);
    out.extend_from_slice(&0u32.to_be_bytes());
    if let Some((credential_id, cose_key)) = attested {
        out.extend_from_slice(&AAGUID);
        out.extend_from_slice(&(credential_id.len() as u16).to_be_bytes());
        out.extend_from_slice(credential_id);
        out.extend_from_slice(cose_key);
    }
    out
}

/// A passkey as stored in a KDBX entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPasskey {
    pub rp_id: String,
    pub username: String,
    /// base64url credential id.
    pub credential_id: String,
    /// base64url user handle (`user.id`).
    pub user_handle: String,
    pub private_key_pem: String,
    pub backup_eligible: bool,
    pub backup_state: bool,
}

/// Create a new credential. Returns what to store and the `PublicKeyCredential` JSON.
/// `userVerification: "required"` fails unless the caller verified the user (`req.verified`).
pub fn create_credential(req: &RegistrationRequest) -> PasskeyResult<(StoredPasskey, Value)> {
    if req.user_verification == UserVerification::Required && !req.verified {
        return Err(PasskeyError::RequestCanceled);
    }
    let key = PasskeyKey::generate(req.algorithm)?;
    let mut raw_id = [0u8; CREDENTIAL_ID_BYTES];
    getrandom::fill(&mut raw_id).map_err(|_| PasskeyError::UnknownError)?;
    let credential_id = b64url(&raw_id);
    let cose = key.cose_public_key();
    let auth_data = authenticator_data(&req.rp_id, true, true, Some((&raw_id, &cose)));
    let client_data = client_data_json(false, &req.challenge, &req.origin);

    let mut extension_results = Map::new();
    if req.cred_props {
        extension_results.insert("credProps".into(), json!({ "rk": true }));
    }

    let credential = json!({
        "authenticatorAttachment": "platform",
        "id": credential_id,
        "type": "public-key",
        "response": {
            "attestationObject": b64url(&attestation_object_none(&auth_data)),
            "clientDataJSON": b64url(client_data.as_bytes()),
            "clientExtensionResults": Value::Object(extension_results),
            "authenticatorData": b64url(&auth_data),
            "publicKey": b64url(&key.spki_der()),
            "publicKeyAlgorithm": key.algorithm(),
        },
    });
    let stored = StoredPasskey {
        rp_id: req.rp_id.clone(),
        username: req.user_name.clone(),
        credential_id,
        user_handle: req.user_id.clone(),
        private_key_pem: key.to_pem(),
        backup_eligible: true,
        backup_state: true,
    };
    Ok((stored, credential))
}

/// Sign an assertion with a stored passkey. Returns the `PublicKeyCredential` JSON.
pub fn get_assertion(req: &AssertionRequest, passkey: &StoredPasskey) -> PasskeyResult<Value> {
    if req.user_verification == UserVerification::Required && !req.verified {
        return Err(PasskeyError::RequestCanceled);
    }
    let key = PasskeyKey::from_pem(&passkey.private_key_pem).ok_or(PasskeyError::UnknownError)?;
    let auth_data = authenticator_data(
        &req.rp_id,
        passkey.backup_eligible,
        passkey.backup_state,
        None,
    );
    let client_data = client_data_json(true, &req.challenge, &req.origin);
    let mut signed = auth_data.clone();
    signed.extend_from_slice(&Sha256::digest(client_data.as_bytes()));
    let signature = key.sign(&signed);
    Ok(json!({
        "authenticatorAttachment": "platform",
        "id": passkey.credential_id,
        "type": "public-key",
        "response": {
            "authenticatorData": b64url(&auth_data),
            "clientDataJSON": b64url(client_data.as_bytes()),
            "clientExtensionResults": {},
            "signature": b64url(&signature),
            "userHandle": passkey.user_handle,
        },
    }))
}

// ------------------------------------------------------------------------------- KDBX storage

/// A stored passkey found for a relying party.
#[derive(Debug, Clone)]
pub struct PasskeyMatch {
    pub entry_id: Uuid,
    pub title: String,
    pub passkey: StoredPasskey,
    pub last_modified: Option<NaiveDateTime>,
}

fn flag_field(entry: &keepass::db::Entry, key: &str) -> bool {
    entry
        .get(key)
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(true)
}

/// Fast, zero-allocation check matching [`passkey_from_entry`].
pub(crate) fn entry_has_passkey(entry: &keepass::db::Entry) -> bool {
    entry.get(ATTR_PRIVATE_KEY_PEM).is_some()
        && entry.get(ATTR_RELYING_PARTY).is_some()
        && (entry.get(ATTR_GENERATED_USER_ID).is_some() || entry.get(ATTR_CREDENTIAL_ID).is_some())
}

fn passkey_from_entry(entry: &keepass::db::Entry) -> Option<StoredPasskey> {
    let pem = entry.get(ATTR_PRIVATE_KEY_PEM)?.to_string();
    let rp_id = entry.get(ATTR_RELYING_PARTY)?.to_string();
    let credential_id = entry
        .get(ATTR_GENERATED_USER_ID)
        .or_else(|| entry.get(ATTR_CREDENTIAL_ID))?
        .to_string();
    let username = entry
        .get(ATTR_KPXC_USERNAME)
        .or_else(|| entry.get(ATTR_USERNAME))
        .unwrap_or_default()
        .to_string();
    Some(StoredPasskey {
        rp_id,
        username,
        credential_id,
        user_handle: entry.get(ATTR_USER_HANDLE).unwrap_or_default().to_string(),
        private_key_pem: pem,
        backup_eligible: flag_field(entry, ATTR_FLAG_BE),
        backup_state: flag_field(entry, ATTR_FLAG_BS),
    })
}

fn write_passkey(entry: &mut keepass::db::Entry, pk: &StoredPasskey) {
    entry.fields.retain(|k, _| !is_passkey_field(k));
    entry.set_unprotected(ATTR_USERNAME, pk.username.clone());
    entry.set_protected(ATTR_CREDENTIAL_ID, pk.credential_id.clone());
    entry.set_protected(ATTR_PRIVATE_KEY_PEM, pk.private_key_pem.clone());
    entry.set_unprotected(ATTR_RELYING_PARTY, pk.rp_id.clone());
    entry.set_protected(ATTR_USER_HANDLE, pk.user_handle.clone());
    entry.set_unprotected(ATTR_FLAG_BE, if pk.backup_eligible { "1" } else { "0" });
    entry.set_unprotected(ATTR_FLAG_BS, if pk.backup_state { "1" } else { "0" });
    if !entry
        .tags
        .iter()
        .any(|t| t.eq_ignore_ascii_case(PASSKEY_TAG))
    {
        entry.tags.push(PASSKEY_TAG.to_string());
    }
}

/// Where a newly registered passkey should be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasskeyTarget {
    /// Replace the passkey of / add a passkey to this entry.
    Existing(Uuid),
    /// Create a new entry.
    New,
}

impl Vault {
    /// Passkey stored in an entry, if any.
    pub fn entry_passkey(&self, id: Uuid) -> Option<StoredPasskey> {
        let entry = self.db.entry(id.into())?;
        passkey_from_entry(&entry)
    }

    /// Live (not trashed / archived) entries whose passkey belongs to `rp_id`, newest first.
    pub fn find_passkeys(&self, rp_id: &str) -> Vec<PasskeyMatch> {
        let bin = self.recycle_bin_id();
        let archive = self.archive_group_id();
        let mut out = Vec::new();
        let mut stack = vec![self.db.root().id()];
        while let Some(gid) = stack.pop() {
            if Some(gid) == bin || Some(gid) == archive {
                continue;
            }
            let Some(group) = self.db.group(gid) else {
                continue;
            };
            stack.extend(group.group_ids());
            for eid in group.entry_ids() {
                let Some(entry) = self.db.entry(eid) else {
                    continue;
                };
                if let Some(pk) = passkey_from_entry(&entry)
                    && pk.rp_id.eq_ignore_ascii_case(rp_id)
                {
                    out.push(PasskeyMatch {
                        entry_id: eid.uuid(),
                        title: entry.get(fields::TITLE).unwrap_or_default().to_string(),
                        passkey: pk,
                        last_modified: entry.times.last_modification,
                    });
                }
            }
        }
        out.sort_by_key(|m| std::cmp::Reverse(m.last_modified));
        out
    }

    /// Remove the passkey from an entry (fields and `Passkey` tag). The previous version stays
    /// in the entry history. Returns `false` when the entry has no passkey.
    pub fn remove_passkey(&mut self, id: Uuid) -> Result<bool> {
        if self.entry_passkey(id).is_none() {
            return Ok(false);
        }
        let now = chrono::Utc::now().naive_utc();
        let mut entry = self
            .db
            .entry_mut(id.into())
            .ok_or(VaultError::EntryNotFound(id))?;
        entry.track_changes().edit(|e| {
            e.fields.retain(|k, _| !is_passkey_field(k));
            e.tags.retain(|t| !t.eq_ignore_ascii_case(PASSKEY_TAG));
            e.times.last_modification = Some(now);
        });
        Ok(true)
    }

    /// Pick where to save a new passkey: the entry already holding a passkey for the same
    /// account (re-registration), else a matching login without a passkey (same site and
    /// username, like 1Password), else a new entry.
    pub fn passkey_target(&self, req: &RegistrationRequest) -> PasskeyTarget {
        if let Some(m) = self
            .find_passkeys(&req.rp_id)
            .into_iter()
            .find(|m| m.passkey.user_handle == req.user_id)
        {
            return PasskeyTarget::Existing(m.entry_id);
        }
        if req.user_name.is_empty() {
            return PasskeyTarget::New;
        }
        self.search_entries("")
            .into_iter()
            .find(|e| {
                e.username.eq_ignore_ascii_case(&req.user_name)
                    && handle_url(&e.url, &req.origin, "", false, false)
                    && self.entry_passkey(e.id).is_none()
            })
            .map(|e| PasskeyTarget::Existing(e.id))
            .unwrap_or(PasskeyTarget::New)
    }

    /// Persist a passkey. New entries get the RP name as title, the origin as URL, and land in
    /// `group` (or the root). Updates keep the previous version in entry history.
    pub fn store_passkey(
        &mut self,
        target: &PasskeyTarget,
        pk: &StoredPasskey,
        rp_name: &str,
        origin: &str,
        group: Option<Uuid>,
    ) -> Result<Uuid> {
        let now = chrono::Utc::now().naive_utc();
        match target {
            PasskeyTarget::Existing(id) => {
                let mut entry = self
                    .db
                    .entry_mut((*id).into())
                    .ok_or(VaultError::EntryNotFound(*id))?;
                entry.track_changes().edit(|e| {
                    write_passkey(e, pk);
                    e.times.last_modification = Some(now);
                });
                Ok(*id)
            }
            PasskeyTarget::New => {
                let group_id = group.filter(|g| self.db.group(GroupId::from_uuid(*g)).is_some());
                let title = if rp_name.trim().is_empty() {
                    pk.rp_id.clone()
                } else {
                    rp_name.trim().to_string()
                };
                let id = self.add_entry(EntryDraft {
                    title,
                    username: pk.username.clone(),
                    url: origin.to_string(),
                    group_id,
                    ..Default::default()
                })?;
                let mut entry = self
                    .db
                    .entry_mut(id.into())
                    .ok_or(VaultError::EntryNotFound(id))?;
                write_passkey(&mut entry, pk);
                Ok(id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier as _;
    use secrecy::SecretString;

    fn creation(rp_id: Option<&str>, algs: &[i64]) -> Value {
        let mut v = json!({
            "challenge": b64url(b"0123456789abcdef0123"),
            "rp": {"name": "Example"},
            "user": {"id": b64url(b"user-1"), "name": "alice@example.com", "displayName": "Alice"},
            "pubKeyCredParams": algs.iter().map(|a| json!({"type":"public-key","alg":a})).collect::<Vec<_>>(),
            "authenticatorSelection": {"userVerification": "preferred"},
            "excludeCredentials": [],
            "extensions": {"credProps": true},
        });
        if let Some(r) = rp_id {
            v["rp"]["id"] = json!(r);
        }
        v
    }

    #[test]
    fn origin_and_rp_id_rules() {
        assert!(origin_allowed("https://example.com"));
        assert!(origin_allowed("http://localhost:8765"));
        assert!(origin_allowed("http://app.localhost"));
        assert!(!origin_allowed("http://example.com"));
        assert_eq!(
            validate_rp_id(None, "https://login.example.com", &[]).unwrap(),
            "login.example.com"
        );
        assert_eq!(
            validate_rp_id(Some("example.com"), "https://login.example.com", &[]).unwrap(),
            "example.com"
        );
        assert_eq!(
            validate_rp_id(Some("co.uk"), "https://bank.co.uk", &[]),
            Err(PasskeyError::RpIdMismatch)
        );
        assert_eq!(
            validate_rp_id(Some("other.com"), "https://example.com", &[]),
            Err(PasskeyError::RpIdMismatch)
        );
        assert_eq!(
            validate_rp_id(
                Some("other.com"),
                "https://example.com",
                &["https://example.com".into()]
            )
            .unwrap(),
            "other.com"
        );
        assert_eq!(
            effective_domain("https://127.0.0.1"),
            Err(PasskeyError::DomainNotValid)
        );
    }

    #[test]
    fn option_validation() {
        let o = "https://example.com";
        assert_eq!(
            parse_creation_options(&json!({}), o, &[]).unwrap_err(),
            PasskeyError::EmptyPublicKey
        );
        let mut short = creation(None, &[-7]);
        short["challenge"] = json!("abc");
        assert_eq!(
            parse_creation_options(&short, o, &[]).unwrap_err(),
            PasskeyError::InvalidChallenge
        );
        assert_eq!(
            parse_creation_options(&creation(None, &[-35, -36]), o, &[]).unwrap_err(),
            PasskeyError::NoSupportedAlgorithms
        );
        assert_eq!(
            parse_creation_options(&creation(None, &[-7]), "http://example.com", &[]).unwrap_err(),
            PasskeyError::InvalidUrl
        );
        let r = parse_creation_options(&creation(None, &[-257, -7]), o, &[]).unwrap();
        assert_eq!(r.algorithm, ALG_RS256, "RP preference order is kept");
        assert_eq!(r.rp_id, "example.com");
        assert!(r.cred_props);
        assert_eq!(
            parse_creation_options(&creation(None, &[]), o, &[])
                .unwrap()
                .algorithm,
            ALG_ES256
        );
    }

    fn verify(stored: &StoredPasskey, cred: &Value, rp_id: &str) {
        let resp = &cred["response"];
        let auth = b64url_decode(resp["authenticatorData"].as_str().unwrap()).unwrap();
        assert_eq!(&auth[..32], Sha256::digest(rp_id.as_bytes()).as_slice());
        assert_eq!(auth[32] & (FLAG_UP | FLAG_UV), FLAG_UP | FLAG_UV);
        let cdj = b64url_decode(resp["clientDataJSON"].as_str().unwrap()).unwrap();
        let mut msg = auth.clone();
        msg.extend_from_slice(&Sha256::digest(&cdj));
        let sig = b64url_decode(resp["signature"].as_str().unwrap()).unwrap();
        let key = PasskeyKey::from_pem(&stored.private_key_pem).unwrap();
        match &key.0 {
            KeyInner::Es256(k) => {
                let s = p256::ecdsa::Signature::from_der(&sig).unwrap();
                k.verifying_key().verify(&msg, &s).unwrap();
            }
            KeyInner::EdDsa(k) => {
                let s = ed25519_dalek::Signature::from_slice(&sig).unwrap();
                k.verifying_key().verify(&msg, &s).unwrap();
            }
            KeyInner::Rs256(k) => {
                k.to_public_key()
                    .pkcs1v15_verify::<Sha256>(&msg, &sig)
                    .unwrap();
            }
        }
    }

    #[test]
    fn register_and_assert_all_algorithms() {
        let origin = "https://login.example.com";
        for alg in [ALG_ES256, ALG_EDDSA, ALG_RS256] {
            let req = parse_creation_options(&creation(Some("example.com"), &[alg]), origin, &[])
                .unwrap();
            let (stored, cred) = create_credential(&req).unwrap();
            assert_eq!(cred["response"]["publicKeyAlgorithm"], alg);
            assert_eq!(cred["id"], stored.credential_id);
            assert_eq!(
                cred["response"]["clientExtensionResults"]["credProps"]["rk"],
                true
            );
            assert_eq!(stored.user_handle, b64url(b"user-1"));
            assert!(
                stored
                    .private_key_pem
                    .starts_with("-----BEGIN PRIVATE KEY-----")
            );

            // attestationObject → authData → attested credential data
            let att =
                b64url_decode(cred["response"]["attestationObject"].as_str().unwrap()).unwrap();
            let auth =
                b64url_decode(cred["response"]["authenticatorData"].as_str().unwrap()).unwrap();
            assert!(att.windows(auth.len()).any(|w| w == auth.as_slice()));
            assert_eq!(auth[32] & FLAG_AT, FLAG_AT);
            assert_eq!(&auth[37..53], &AAGUID);
            assert_eq!(u16::from_be_bytes([auth[53], auth[54]]) as usize, 32);
            let cose = PasskeyKey::from_pem(&stored.private_key_pem)
                .unwrap()
                .cose_public_key();
            assert_eq!(&auth[55 + 32..], cose.as_slice());

            let get = json!({
                "challenge": b64url(b"fedcba9876543210fedc"),
                "rpId": "example.com",
                "allowCredentials": [{"type":"public-key","id": stored.credential_id}],
                "userVerification": "required",
            });
            let mut areq = parse_request_options(&get, origin, &[]).unwrap();
            assert_eq!(areq.user_verification, UserVerification::Required);
            assert_eq!(
                get_assertion(&areq, &stored).unwrap_err(),
                PasskeyError::RequestCanceled,
                "UV required: the app must verify the user first"
            );
            areq.verified = true;
            let assertion = get_assertion(&areq, &stored).unwrap();
            assert_eq!(assertion["response"]["userHandle"], stored.user_handle);
            verify(&stored, &assertion, "example.com");
        }
    }

    #[test]
    fn cbor_encoding_of_negative_and_long_values() {
        let mut out = Vec::new();
        cbor_int(&mut out, -257);
        assert_eq!(out, vec![0x39, 0x01, 0x00]);
        let mut out = Vec::new();
        cbor_int(&mut out, -7);
        assert_eq!(out, vec![0x26]);
        let mut out = Vec::new();
        cbor_bytes(&mut out, &[0u8; 256]);
        assert_eq!(&out[..3], &[0x59, 0x01, 0x00]);
        assert_eq!(
            attestation_object_none(&[1, 2])[..4],
            [0xa3, 0x63, b'f', b'm']
        );
    }

    #[test]
    fn storage_is_keepassxc_compatible_and_survives_kdbx() {
        let mut v = Vault::new("x");
        let login = v
            .add_entry(EntryDraft {
                title: "Example".into(),
                username: "alice@example.com".into(),
                password: "pw".into(),
                url: "https://login.example.com".into(),
                ..Default::default()
            })
            .unwrap();
        let req = parse_creation_options(
            &creation(Some("example.com"), &[-7]),
            "https://login.example.com",
            &[],
        )
        .unwrap();
        // Matching login without a passkey gets the passkey attached
        let target = v.passkey_target(&req);
        assert_eq!(target, PasskeyTarget::Existing(login));
        let (stored, _) = create_credential(&req).unwrap();
        let id = v
            .store_passkey(&target, &stored, &req.rp_name, &req.origin, None)
            .unwrap();
        assert_eq!(id, login);

        let pw = SecretString::from("pw".to_string());
        let v = Vault::open_bytes(&v.save_bytes(&pw, None).unwrap(), &pw, None).unwrap();
        let entry = v.db.entry(login.into()).unwrap();
        assert_eq!(entry.get(ATTR_RELYING_PARTY), Some("example.com"));
        assert_eq!(entry.get(ATTR_USERNAME), Some("alice@example.com"));
        assert!(matches!(
            entry.fields.get(ATTR_PRIVATE_KEY_PEM),
            Some(keepass::db::Value::Protected(_))
        ));
        assert_eq!(entry.get(ATTR_FLAG_BE), Some("1"));
        assert!(entry.tags.iter().any(|t| t == PASSKEY_TAG));
        // Password survives
        assert_eq!(entry.get(fields::PASSWORD), Some("pw"));

        let found = v.find_passkeys("example.com");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].passkey, stored);
        // Re-registering the same account targets the same entry
        assert_eq!(v.passkey_target(&req), PasskeyTarget::Existing(login));
        // The passkey is not exposed as a generic custom field
        assert!(
            v.get_entry(login)
                .unwrap()
                .custom_fields
                .iter()
                .all(|f| !is_passkey_field(&f.name))
        );
    }

    #[test]
    fn editing_an_entry_keeps_its_passkey() {
        let mut v = Vault::new("x");
        let req =
            parse_creation_options(&creation(None, &[-7]), "https://example.com", &[]).unwrap();
        let (stored, _) = create_credential(&req).unwrap();
        let id = v
            .store_passkey(&PasskeyTarget::New, &stored, "Example", &req.origin, None)
            .unwrap();
        let d = v.get_entry(id).unwrap();
        assert!(d.custom_fields.is_empty());
        v.update_entry(
            id,
            EntryDraft {
                title: "Renamed".into(),
                username: d.username.clone(),
                url: d.url.clone(),
                tags: d.tags.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(v.entry_passkey(id), Some(stored));
        assert_eq!(v.get_entry(id).unwrap().title, "Renamed");
    }
}
