use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use url::Url;

use crate::sync::{SyncError, SyncResultVal};

pub const DEFAULT_OAUTH_PORT: u16 = 53682;
/// Registered loopback callback ports for KeePassZ's built-in Dropbox app.
///
/// Dropbox requires exact-match redirect URIs (no RFC 8252 dynamic loopback port matching), so we
/// pre-register several ports spread across the 1024–32767 range — outside Linux's default
/// ephemeral range (32768–60999) and Windows/macOS ephemeral + Hyper-V excluded port ranges
/// (49152–65535) — and keep [`DEFAULT_OAUTH_PORT`] as a final fallback.
pub const DROPBOX_OAUTH_PORTS: &[u16] = &[17382, 23482, 29182, 31482, DEFAULT_OAUTH_PORT];
pub const DROPBOX_REDIRECT_URI: &str = "http://127.0.0.1:53682/oauth/dropbox/callback";
pub const GOOGLE_REDIRECT_URI: &str = "http://127.0.0.1/oauth/google/callback";
pub const ONEDRIVE_REDIRECT_URI: &str = "http://localhost/oauth/onedrive/callback";

/// Built-in public PKCE App Key for KeePassZ Dropbox integration (dev status; no client secret).
pub const BUILTIN_DROPBOX_APP_KEY: &str = "n6b3pv7vzfza41o";

/// Built-in Microsoft Entra ID application (client) ID for KeePassZ OneDrive integration.
/// Public client (personal Microsoft accounts, PKCE + loopback redirect; no client secret).
pub const BUILTIN_ONEDRIVE_CLIENT_ID: &str = "877737f6-20c9-460f-81d0-83d9e3a2ba8f";

/// Salt for the built-in credential obfuscation key (`SHA-256("keepassz" || salt)`).
///
/// Google "Desktop app" OAuth clients are distributed inside the binary and Google does not
/// treat their client secret as confidential (PKCE + loopback redirect protect the flow).
/// The values below are only obfuscated so they are not trivially grep-able / scraped from
/// the public repository; this is not a security boundary.
const BUILTIN_CREDENTIAL_SALT: &[u8] = b"55ExdFiiom3ZoWW36ZkFRDWm";

#[rustfmt::skip]
const BUILTIN_GOOGLE_CLIENT_ID_ENC: [u8; 72] = [
    0x42, 0x1b, 0x45, 0xeb, 0x7c, 0x0e, 0x32, 0x76, 0x80, 0xe8, 0x70, 0xaa, 0x7e, 0x40, 0x4a, 0xdc,
    0xe6, 0x46, 0x83, 0x99, 0x30, 0xef, 0xa7, 0x51, 0xd6, 0x7c, 0x29, 0x9c, 0x46, 0x2f, 0xe7, 0xf0,
    0xd8, 0x32, 0x58, 0xca, 0x4a, 0x50, 0xf3, 0x4d, 0x70, 0x16, 0x86, 0x89, 0x9f, 0xa9, 0x5f, 0xf9,
    0xb2, 0x6c, 0xda, 0xff, 0xe0, 0x5f, 0x8c, 0x04, 0xcb, 0x25, 0x3c, 0x19, 0x8e, 0x70, 0xab, 0x88,
    0x92, 0x88, 0xa9, 0xf3, 0x87, 0x80, 0x37, 0x66,
];

#[rustfmt::skip]
const BUILTIN_GOOGLE_CLIENT_SECRET_ENC: [u8; 35] = [
    0x7a, 0x2f, 0xda, 0x62, 0x3c, 0x94, 0xa5, 0x70, 0x0a, 0xd6, 0xa4, 0x8b, 0x97, 0x60, 0xed, 0x2b,
    0xc0, 0x5a, 0x54, 0xd1, 0xd7, 0x9e, 0xb6, 0x3e, 0x64, 0x9d, 0x8f, 0x0b, 0xdf, 0x4f, 0x3c, 0xda,
    0x58, 0x8d, 0x89,
];

/// Decrypts a built-in credential: XOR with a SHA-256 counter-mode keystream derived from
/// `SHA-256(SHA-256("keepassz" || salt) || label)`.
fn decode_builtin_credential(label: &str, data: &[u8]) -> String {
    let key = Sha256::new()
        .chain_update(b"keepassz")
        .chain_update(BUILTIN_CREDENTIAL_SALT)
        .finalize();
    let nonce = Sha256::new()
        .chain_update(key)
        .chain_update(label.as_bytes())
        .finalize();
    let plain: Vec<u8> = data
        .chunks(32)
        .enumerate()
        .flat_map(|(i, chunk)| {
            let block = Sha256::new()
                .chain_update(nonce)
                .chain_update((i as u32).to_le_bytes())
                .finalize();
            chunk
                .iter()
                .zip(block)
                .map(|(c, k)| c ^ k)
                .collect::<Vec<_>>()
        })
        .collect();
    String::from_utf8(plain).unwrap_or_default()
}

fn builtin_google_client_id() -> String {
    decode_builtin_credential("google_client_id", &BUILTIN_GOOGLE_CLIENT_ID_ENC)
}

fn builtin_google_client_secret() -> String {
    decode_builtin_credential("google_client_secret", &BUILTIN_GOOGLE_CLIENT_SECRET_ENC)
}

/// Non-sensitive Google Drive scope: grants access only to files created by KeePassZ or
/// explicitly chosen by the user via Google Picker (no CASA audit required).
pub const GOOGLE_DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

/// Delegated scopes for personal OneDrive (Microsoft Graph).
pub const ONEDRIVE_SCOPES: &str = "Files.ReadWrite User.Read offline_access";

const DROPBOX_AUTH_URL: &str = "https://www.dropbox.com/oauth2/authorize";
const DROPBOX_TOKEN_URL: &str = "https://api.dropboxapi.com/oauth2/token";
const DROPBOX_ACCOUNT_URL: &str = "https://api.dropboxapi.com/2/users/get_current_account";

const GOOGLE_AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_ABOUT_URL: &str =
    "https://www.googleapis.com/drive/v3/about?fields=user(emailAddress)";

const ONEDRIVE_AUTH_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/authorize";
const ONEDRIVE_TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const ONEDRIVE_PROFILE_URL: &str =
    "https://graph.microsoft.com/v1.0/me?$select=userPrincipalName,mail,displayName";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PkcePair {
    pub verifier: String,
    pub challenge: String,
}

#[derive(Debug, Clone)]
pub struct OAuthTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub account_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteVaultFile {
    pub name: String,
    /// Full path for Dropbox (`/KeePassZ/Personal.kdbx`), file ID for Google Drive / OneDrive.
    pub path_or_id: String,
    /// Optional human-readable folder path (used by OneDrive / Dropbox).
    pub display_path: Option<String>,
    pub size: Option<u64>,
    pub modified: Option<String>,
}

/// Entry shown in the interactive remote folder browser (folders and `.kdbx` files).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBrowserItem {
    pub name: String,
    pub is_folder: bool,
    /// Full path for Dropbox (`/Docs/Vault.kdbx`), or Graph item ID for OneDrive.
    pub path_or_id: String,
    /// Human-readable full path from the drive root (e.g. `/Docs` or `/Docs/Vault.kdbx`).
    pub display_path: String,
    pub size: Option<u64>,
    pub modified: Option<String>,
}

pub fn default_dropbox_app_key() -> String {
    std::env::var("KEEPASSZ_DROPBOX_APP_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| option_env!("KEEPASSZ_DROPBOX_APP_KEY").map(String::from))
        .unwrap_or_else(|| BUILTIN_DROPBOX_APP_KEY.to_string())
}

pub fn default_google_client_id() -> String {
    std::env::var("KEEPASSZ_GOOGLE_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| option_env!("KEEPASSZ_GOOGLE_CLIENT_ID").map(String::from))
        .unwrap_or_else(builtin_google_client_id)
}

pub fn default_google_client_secret() -> String {
    std::env::var("KEEPASSZ_GOOGLE_CLIENT_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| option_env!("KEEPASSZ_GOOGLE_CLIENT_SECRET").map(String::from))
        .unwrap_or_else(builtin_google_client_secret)
}

pub fn default_onedrive_client_id() -> String {
    std::env::var("KEEPASSZ_ONEDRIVE_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| option_env!("KEEPASSZ_ONEDRIVE_CLIENT_ID").map(String::from))
        .unwrap_or_else(|| BUILTIN_ONEDRIVE_CLIENT_ID.to_string())
}

pub fn generate_pkce() -> PkcePair {
    let mut random_bytes = [0u8; 32];
    getrandom::fill(&mut random_bytes).expect("OS CSPRNG failure");
    let verifier = URL_SAFE_NO_PAD.encode(random_bytes);
    let mut hasher = Sha256::new();
    hasher.update(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(hasher.finalize());
    PkcePair {
        verifier,
        challenge,
    }
}

pub fn generate_state() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS CSPRNG failure");
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn open_in_browser(url: &str) -> SyncResultVal<()> {
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| SyncError::Protocol(format!("Failed to open browser: {e}")))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/open")
            .arg(url)
            .spawn()
            .map_err(|e| SyncError::Protocol(format!("Failed to open browser: {e}")))?;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{HSTRING, PCWSTR, w};

        let target = HSTRING::from(url);
        let res = unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(target.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        if (res.0 as usize) <= 32 {
            return Err(SyncError::Protocol(format!(
                "Failed to open browser (ShellExecuteW code {})",
                res.0 as isize
            )));
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = url;
        Err(SyncError::Protocol(
            "Opening browser is not supported on this platform".into(),
        ))
    }
}

pub fn build_dropbox_auth_url(
    app_key: &str,
    pkce: &PkcePair,
    state: &str,
    redirect_uri: &str,
) -> SyncResultVal<String> {
    let mut url = Url::parse(DROPBOX_AUTH_URL).map_err(|e| SyncError::Protocol(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_id", app_key)
        .append_pair("response_type", "code")
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("token_access_type", "offline")
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state);
    Ok(url.into())
}

pub fn build_google_auth_url(
    client_id: &str,
    pkce: &PkcePair,
    state: &str,
    redirect_uri: &str,
    trigger_picker: bool,
) -> SyncResultVal<String> {
    let mut url = Url::parse(GOOGLE_AUTH_URL).map_err(|e| SyncError::Protocol(e.to_string()))?;
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("client_id", client_id)
            .append_pair("response_type", "code")
            .append_pair("scope", GOOGLE_DRIVE_SCOPE)
            .append_pair("code_challenge", &pkce.challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", state);
        if trigger_picker {
            q.append_pair("trigger_onepick", "true");
        }
    }
    Ok(url.into())
}

pub fn build_onedrive_auth_url(
    client_id: &str,
    pkce: &PkcePair,
    state: &str,
    redirect_uri: &str,
) -> SyncResultVal<String> {
    let mut url = Url::parse(ONEDRIVE_AUTH_URL).map_err(|e| SyncError::Protocol(e.to_string()))?;
    url.query_pairs_mut()
        .append_pair("client_id", client_id)
        .append_pair("response_type", "code")
        .append_pair("response_mode", "query")
        .append_pair("scope", ONEDRIVE_SCOPES)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("state", state);
    Ok(url.into())
}

/// Bind a loopback HTTP listener on `127.0.0.1:<port>`, wait for the OAuth2 redirect callback,
/// validate `state`, return the authorization `code`, and serve a clean confirmation page.
pub fn wait_for_oauth_callback(
    listener: TcpListener,
    expected_path: &str,
    expected_state: &str,
    timeout: Duration,
) -> SyncResultVal<String> {
    let never = AtomicBool::new(false);
    wait_for_oauth_callback_cancellable(listener, expected_path, expected_state, timeout, &never)
}

/// Cancellable variant of [`wait_for_oauth_callback`]. Returns `Err(SyncError::Cancelled)` promptly
/// when `cancel` is set to `true`, dropping `listener` so the loopback port is freed immediately.
pub fn wait_for_oauth_callback_cancellable(
    listener: TcpListener,
    expected_path: &str,
    expected_state: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> SyncResultVal<String> {
    listener
        .set_nonblocking(true)
        .map_err(|e| SyncError::Network(e.to_string()))?;
    let deadline = Instant::now() + timeout;

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(SyncError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(SyncError::AuthFailed(
                "Timed out waiting for browser authorization".into(),
            ));
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut reader = BufReader::new(stream);
                let mut first_line = String::new();
                if reader.read_line(&mut first_line).unwrap_or(0) == 0 {
                    continue;
                }
                // Drain remaining request headers.
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0
                        || line == "\r\n"
                        || line == "\n"
                    {
                        break;
                    }
                }
                let raw_target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let parsed = Url::parse(&format!("http://127.0.0.1{raw_target}"))
                    .map_err(|e| SyncError::Protocol(e.to_string()))?;

                let mut stream = reader.into_inner();
                if parsed.path() != expected_path {
                    send_html_response(
                        &mut stream,
                        404,
                        "Not Found",
                        "<h2>Not Found</h2><p>Unexpected callback path.</p>",
                    );
                    continue;
                }

                let mut code = None;
                let mut state = None;
                let mut error = None;
                for (k, v) in parsed.query_pairs() {
                    match k.as_ref() {
                        "code" => code = Some(v.into_owned()),
                        "state" => state = Some(v.into_owned()),
                        "error" => error = Some(v.into_owned()),
                        _ => {}
                    }
                }

                if let Some(err) = error {
                    send_html_response(
                        &mut stream,
                        200,
                        "Authorization Cancelled",
                        "<h2>Authorization cancelled</h2><p>You can close this tab and return to KeePassZ.</p>",
                    );
                    return Err(SyncError::AuthFailed(format!(
                        "OAuth authorization denied: {err}"
                    )));
                }

                if state.as_deref() != Some(expected_state) {
                    send_html_response(
                        &mut stream,
                        400,
                        "Invalid State",
                        "<h2>Invalid OAuth state</h2><p>Please retry sign-in from KeePassZ.</p>",
                    );
                    return Err(SyncError::AuthFailed("OAuth state mismatch".into()));
                }

                let Some(auth_code) = code else {
                    send_html_response(
                        &mut stream,
                        400,
                        "Missing Code",
                        "<h2>Missing authorization code</h2>",
                    );
                    return Err(SyncError::AuthFailed(
                        "OAuth callback did not contain a code".into(),
                    ));
                };

                send_html_response(
                    &mut stream,
                    200,
                    "Connected to KeePassZ",
                    "<h2>Connected to KeePassZ</h2><p>Authorization succeeded. You can close this tab and return to KeePassZ.</p>",
                );
                return Ok(auth_code);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(SyncError::Network(e.to_string())),
        }
    }
}

fn send_html_response(stream: &mut std::net::TcpStream, status: u16, title: &str, body_html: &str) {
    let html = format!(
        "<!doctype html><html><head><meta charset='utf-8'><title>{title}</title>\
        <style>body{{font-family:system-ui,sans-serif;max-width:460px;margin:80px auto;padding:24px;\
        border-radius:12px;border:1px solid #e5e7eb;color:#111827;text-align:center;}}</style></head>\
        <body>{body_html}</body></html>"
    );
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Status",
    };
    let resp = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

#[derive(Debug, Deserialize)]
struct TokenExchangeResp {
    access_token: String,
    #[serde(default)]
    refresh_token: String,
}

#[derive(Debug, Deserialize)]
struct DropboxAccountResp {
    #[serde(default)]
    email: String,
    #[serde(default)]
    name: Option<DropboxAccountName>,
}

#[derive(Debug, Deserialize)]
struct DropboxAccountName {
    #[serde(default)]
    display_name: String,
}

#[derive(Debug, Deserialize)]
struct GoogleAboutResp {
    #[serde(default)]
    user: Option<GoogleAboutUser>,
}

#[derive(Debug, Deserialize)]
struct GoogleAboutUser {
    #[serde(default, rename = "emailAddress")]
    email_address: String,
}

#[derive(Debug, Deserialize)]
struct OneDriveProfileResp {
    #[serde(default)]
    mail: Option<String>,
    #[serde(default, rename = "userPrincipalName")]
    user_principal_name: Option<String>,
    #[serde(default, rename = "displayName")]
    display_name: Option<String>,
}

pub fn exchange_dropbox_code(
    token_url: &str,
    account_url: &str,
    app_key: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> SyncResultVal<OAuthTokens> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    let agent = ureq::Agent::new_with_config(config);

    let mut resp = agent
        .post(token_url)
        .send_form([
            ("code", code),
            ("grant_type", "authorization_code"),
            ("client_id", app_key),
            ("code_verifier", code_verifier),
            ("redirect_uri", redirect_uri),
        ])
        .map_err(|e| SyncError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    if !(200..=299).contains(&status) {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(SyncError::AuthFailed(format!(
            "Dropbox token exchange failed (HTTP {status}): {body}"
        )));
    }
    let tokens: TokenExchangeResp = resp
        .body_mut()
        .read_json()
        .map_err(|e| SyncError::Protocol(e.to_string()))?;

    // Best-effort account email/name lookup.
    let mut account_label = String::new();
    if let Ok(mut acc_resp) = agent
        .post(account_url)
        .header("Authorization", &format!("Bearer {}", tokens.access_token))
        .send_empty()
        && (200..=299).contains(&acc_resp.status().as_u16())
        && let Ok(acc) = acc_resp.body_mut().read_json::<DropboxAccountResp>()
    {
        account_label = if !acc.email.is_empty() {
            acc.email
        } else {
            acc.name.map(|n| n.display_name).unwrap_or_default()
        };
    }

    Ok(OAuthTokens {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        account_label,
    })
}

pub fn exchange_google_code(
    token_url: &str,
    userinfo_url: &str,
    client_id: &str,
    client_secret: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> SyncResultVal<OAuthTokens> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    let agent = ureq::Agent::new_with_config(config);

    let mut form: Vec<(&str, &str)> = vec![
        ("code", code),
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("code_verifier", code_verifier),
        ("redirect_uri", redirect_uri),
    ];
    if !client_secret.trim().is_empty() {
        form.push(("client_secret", client_secret.trim()));
    }

    let mut resp = agent
        .post(token_url)
        .send_form(form)
        .map_err(|e| SyncError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    if !(200..=299).contains(&status) {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(SyncError::AuthFailed(format!(
            "Google token exchange failed (HTTP {status}): {body}"
        )));
    }
    let tokens: TokenExchangeResp = resp
        .body_mut()
        .read_json()
        .map_err(|e| SyncError::Protocol(e.to_string()))?;

    let mut account_label = String::new();
    if let Ok(mut about_resp) = agent
        .get(userinfo_url)
        .header("Authorization", &format!("Bearer {}", tokens.access_token))
        .call()
        && (200..=299).contains(&about_resp.status().as_u16())
        && let Ok(about) = about_resp.body_mut().read_json::<GoogleAboutResp>()
        && let Some(user) = about.user
    {
        account_label = user.email_address;
    }

    Ok(OAuthTokens {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        account_label,
    })
}

pub fn exchange_onedrive_code(
    token_url: &str,
    profile_url: &str,
    client_id: &str,
    code: &str,
    code_verifier: &str,
    redirect_uri: &str,
) -> SyncResultVal<OAuthTokens> {
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build();
    let agent = ureq::Agent::new_with_config(config);

    let mut resp = agent
        .post(token_url)
        .send_form([
            ("code", code),
            ("grant_type", "authorization_code"),
            ("client_id", client_id),
            ("code_verifier", code_verifier),
            ("redirect_uri", redirect_uri),
            ("scope", ONEDRIVE_SCOPES),
        ])
        .map_err(|e| SyncError::Network(e.to_string()))?;

    let status = resp.status().as_u16();
    if !(200..=299).contains(&status) {
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(SyncError::AuthFailed(format!(
            "OneDrive token exchange failed (HTTP {status}): {body}"
        )));
    }
    let tokens: TokenExchangeResp = resp
        .body_mut()
        .read_json()
        .map_err(|e| SyncError::Protocol(e.to_string()))?;

    let mut account_label = String::new();
    if let Ok(mut prof_resp) = agent
        .get(profile_url)
        .header("Authorization", &format!("Bearer {}", tokens.access_token))
        .call()
        && (200..=299).contains(&prof_resp.status().as_u16())
        && let Ok(prof) = prof_resp.body_mut().read_json::<OneDriveProfileResp>()
    {
        account_label = prof
            .mail
            .filter(|s| !s.trim().is_empty())
            .or_else(|| prof.user_principal_name.filter(|s| !s.trim().is_empty()))
            .or_else(|| prof.display_name.filter(|s| !s.trim().is_empty()))
            .unwrap_or_default();
    }

    Ok(OAuthTokens {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        account_label,
    })
}

/// Interactive browser OAuth2 PKCE flow, split so the caller can open the authorization URL
/// itself. GUI callers should open [`PendingOAuth::auth_url`] through the toolkit (gpui's
/// `cx.open_url` passes an `xdg_activation_v1` token on Wayland, so compositors focus the browser
/// instead of keeping KeePassZ in front), then run [`PendingOAuth::finish`] on a background thread.
pub struct PendingOAuth {
    provider: OAuthProvider,
    listener: TcpListener,
    pkce: PkcePair,
    state: String,
    redirect_uri: String,
    auth_url: String,
}

enum OAuthProvider {
    Dropbox {
        app_key: String,
    },
    Google {
        client_id: String,
        client_secret: String,
    },
    OneDrive {
        client_id: String,
    },
}

impl PendingOAuth {
    /// Authorization URL to open in the user's browser.
    pub fn auth_url(&self) -> &str {
        &self.auth_url
    }

    /// Waits for the loopback redirect (up to 3 minutes, or until `cancel` is set) and exchanges
    /// the authorization code for tokens. Blocking: call from a background thread.
    pub fn finish(self, cancel: &AtomicBool) -> SyncResultVal<OAuthTokens> {
        let callback_path = match self.provider {
            OAuthProvider::Dropbox { .. } => "/oauth/dropbox/callback",
            OAuthProvider::Google { .. } => "/oauth/google/callback",
            OAuthProvider::OneDrive { .. } => "/oauth/onedrive/callback",
        };
        let code = wait_for_oauth_callback_cancellable(
            self.listener,
            callback_path,
            &self.state,
            Duration::from_secs(180),
            cancel,
        )?;
        let verifier = &self.pkce.verifier;
        let redirect_uri = &self.redirect_uri;
        match &self.provider {
            OAuthProvider::Dropbox { app_key } => exchange_dropbox_code(
                DROPBOX_TOKEN_URL,
                DROPBOX_ACCOUNT_URL,
                app_key,
                &code,
                verifier,
                redirect_uri,
            ),
            OAuthProvider::Google {
                client_id,
                client_secret,
            } => exchange_google_code(
                GOOGLE_TOKEN_URL,
                GOOGLE_ABOUT_URL,
                client_id,
                client_secret,
                &code,
                verifier,
                redirect_uri,
            ),
            OAuthProvider::OneDrive { client_id } => exchange_onedrive_code(
                ONEDRIVE_TOKEN_URL,
                ONEDRIVE_PROFILE_URL,
                client_id,
                &code,
                verifier,
                redirect_uri,
            ),
        }
    }

    /// Opens the authorization URL with the platform launcher (no activation token on Wayland)
    /// and completes the flow. Blocking.
    fn open_and_finish(self, cancel: &AtomicBool) -> SyncResultVal<OAuthTokens> {
        open_in_browser(&self.auth_url)?;
        self.finish(cancel)
    }
}

/// Binds an OS-assigned ephemeral loopback port (`127.0.0.1:0`) for RFC 8252-compliant providers
/// (Google Drive, OneDrive) that accept any loopback port dynamically.
fn bind_ephemeral_oauth_listener() -> SyncResultVal<(TcpListener, u16)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| SyncError::Network(format!("Failed to bind local OAuth callback: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| SyncError::Network(e.to_string()))?
        .port();
    Ok((listener, port))
}

/// Tries to bind each candidate loopback port in order, falling back across both `AddrInUse` and
/// OS-level restrictions such as Windows Hyper-V excluded port ranges (`PermissionDenied`).
///
/// If every candidate fails and at least one failed with `AddrInUse`, retries briefly so cancelling
/// and immediately restarting a single-port custom Dropbox flow waits for the previous background
/// thread to drop its listener.
fn bind_oauth_listener_from_ports(ports: &[u16]) -> SyncResultVal<(TcpListener, u16)> {
    let mut last_err = None;
    let max_rounds = 8;
    for round in 0..max_rounds {
        let mut saw_addr_in_use = false;
        for &port in ports {
            match TcpListener::bind(("127.0.0.1", port)) {
                Ok(listener) => {
                    let bound_port = listener
                        .local_addr()
                        .map_err(|e| SyncError::Network(e.to_string()))?
                        .port();
                    return Ok((listener, bound_port));
                }
                Err(e) => {
                    if e.kind() == std::io::ErrorKind::AddrInUse {
                        saw_addr_in_use = true;
                    }
                    last_err = Some((port, e));
                }
            }
        }
        if saw_addr_in_use && round + 1 < max_rounds {
            std::thread::sleep(Duration::from_millis(25));
        } else {
            break;
        }
    }
    let detail = match last_err {
        Some((port, e)) => format!("last tried port {port}: {e}"),
        None => "no callback ports configured".into(),
    };
    Err(SyncError::Network(format!(
        "Failed to bind local OAuth callback port ({detail})"
    )))
}

/// Prepares the Dropbox OAuth2 PKCE flow (binds the loopback callback; non-blocking).
pub fn begin_dropbox_oauth(app_key: &str) -> SyncResultVal<PendingOAuth> {
    let app_key = app_key.trim();
    if app_key.is_empty() {
        return Err(SyncError::InvalidConfig(
            "Enter your Dropbox App Key first (register redirect URI http://127.0.0.1:53682/oauth/dropbox/callback in Dropbox App Console)".into(),
        ));
    }
    let ports: &[u16] = if app_key == BUILTIN_DROPBOX_APP_KEY {
        DROPBOX_OAUTH_PORTS
    } else {
        &[DEFAULT_OAUTH_PORT]
    };
    let (listener, port) = bind_oauth_listener_from_ports(ports)?;
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth/dropbox/callback");
    let pkce = generate_pkce();
    let state = generate_state();
    let auth_url = build_dropbox_auth_url(app_key, &pkce, &state, &redirect_uri)?;
    Ok(PendingOAuth {
        provider: OAuthProvider::Dropbox {
            app_key: app_key.to_string(),
        },
        listener,
        pkce,
        state,
        redirect_uri,
        auth_url,
    })
}

/// Prepares the Google Drive OAuth2 PKCE flow (`drive.file` scope; non-blocking).
/// Set `trigger_picker = true` when linking an existing `.kdbx` file so Google opens
/// its hosted file picker during sign-in.
pub fn begin_google_oauth(
    client_id: &str,
    client_secret: &str,
    trigger_picker: bool,
) -> SyncResultVal<PendingOAuth> {
    let client_id = client_id.trim();
    if client_id.is_empty() {
        return Err(SyncError::InvalidConfig(
            "Enter a Google OAuth Desktop Client ID in Advanced settings (or set KEEPASSZ_GOOGLE_CLIENT_ID)".into(),
        ));
    }
    let (listener, port) = bind_ephemeral_oauth_listener()?;
    let redirect_uri = format!("http://127.0.0.1:{port}/oauth/google/callback");
    let pkce = generate_pkce();
    let state = generate_state();
    let auth_url = build_google_auth_url(client_id, &pkce, &state, &redirect_uri, trigger_picker)?;
    Ok(PendingOAuth {
        provider: OAuthProvider::Google {
            client_id: client_id.to_string(),
            client_secret: client_secret.to_string(),
        },
        listener,
        pkce,
        state,
        redirect_uri,
        auth_url,
    })
}

/// Prepares the personal OneDrive (Microsoft Account) OAuth2 PKCE flow (non-blocking).
pub fn begin_onedrive_oauth(client_id: &str) -> SyncResultVal<PendingOAuth> {
    let client_id = client_id.trim();
    if client_id.is_empty() {
        return Err(SyncError::InvalidConfig(
            "Enter a OneDrive (Microsoft Entra ID) Client ID in Advanced settings (or set KEEPASSZ_ONEDRIVE_CLIENT_ID)".into(),
        ));
    }
    let (listener, port) = bind_ephemeral_oauth_listener()?;
    let redirect_uri = format!("http://localhost:{port}/oauth/onedrive/callback");
    let pkce = generate_pkce();
    let state = generate_state();
    let auth_url = build_onedrive_auth_url(client_id, &pkce, &state, &redirect_uri)?;
    Ok(PendingOAuth {
        provider: OAuthProvider::OneDrive {
            client_id: client_id.to_string(),
        },
        listener,
        pkce,
        state,
        redirect_uri,
        auth_url,
    })
}

/// Interactive browser OAuth2 PKCE flow for Dropbox (blocking; opens the browser itself).
pub fn run_dropbox_oauth(app_key: &str) -> SyncResultVal<OAuthTokens> {
    let never = AtomicBool::new(false);
    run_dropbox_oauth_cancellable(app_key, &never)
}

/// Cancellable variant of [`run_dropbox_oauth`].
pub fn run_dropbox_oauth_cancellable(
    app_key: &str,
    cancel: &AtomicBool,
) -> SyncResultVal<OAuthTokens> {
    begin_dropbox_oauth(app_key)?.open_and_finish(cancel)
}

/// Interactive browser OAuth2 PKCE flow for Google Drive (blocking; opens the browser itself).
pub fn run_google_oauth(
    client_id: &str,
    client_secret: &str,
    trigger_picker: bool,
) -> SyncResultVal<OAuthTokens> {
    let never = AtomicBool::new(false);
    run_google_oauth_cancellable(client_id, client_secret, trigger_picker, &never)
}

/// Cancellable variant of [`run_google_oauth`].
pub fn run_google_oauth_cancellable(
    client_id: &str,
    client_secret: &str,
    trigger_picker: bool,
    cancel: &AtomicBool,
) -> SyncResultVal<OAuthTokens> {
    begin_google_oauth(client_id, client_secret, trigger_picker)?.open_and_finish(cancel)
}

/// Interactive browser OAuth2 PKCE flow for personal OneDrive (blocking; opens the browser).
pub fn run_onedrive_oauth(client_id: &str) -> SyncResultVal<OAuthTokens> {
    let never = AtomicBool::new(false);
    run_onedrive_oauth_cancellable(client_id, &never)
}

/// Cancellable variant of [`run_onedrive_oauth`].
pub fn run_onedrive_oauth_cancellable(
    client_id: &str,
    cancel: &AtomicBool,
) -> SyncResultVal<OAuthTokens> {
    begin_onedrive_oauth(client_id)?.open_and_finish(cancel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_google_credentials_decode() {
        let id = builtin_google_client_id();
        assert!(id.ends_with(".apps.googleusercontent.com"));
        assert!(id.is_ascii() && !id.contains(char::is_whitespace));
        let secret = builtin_google_client_secret();
        assert!(secret.starts_with("GOCSPX-"));
        assert!(secret.is_ascii() && !secret.contains(char::is_whitespace));
    }

    #[test]
    fn bind_oauth_listener_falls_back_to_next_port_when_busy() {
        let occupied = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let busy_port = occupied.local_addr().unwrap().port();
        let free_port = {
            let probe = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            probe.local_addr().unwrap().port()
        };

        let (_listener, bound_port) =
            bind_oauth_listener_from_ports(&[busy_port, free_port]).unwrap();
        assert_eq!(bound_port, free_port);
        drop(occupied);
    }

    #[test]
    fn bind_oauth_listener_errors_when_all_ports_busy() {
        let a = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let b = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let pa = a.local_addr().unwrap().port();
        let pb = b.local_addr().unwrap().port();

        let err = bind_oauth_listener_from_ports(&[pa, pb]).unwrap_err();
        assert!(matches!(err, SyncError::Network(_)));
        drop((a, b));
    }

    #[test]
    fn dropbox_builtin_falls_back_across_registered_ports() {
        let first = begin_dropbox_oauth(BUILTIN_DROPBOX_APP_KEY).unwrap();
        let second = begin_dropbox_oauth(BUILTIN_DROPBOX_APP_KEY).unwrap();

        let first_port = first.listener.local_addr().unwrap().port();
        let second_port = second.listener.local_addr().unwrap().port();
        assert!(DROPBOX_OAUTH_PORTS.contains(&first_port));
        assert!(DROPBOX_OAUTH_PORTS.contains(&second_port));
        assert_ne!(first_port, second_port);

        for (pending, port) in [(&first, first_port), (&second, second_port)] {
            let expected = format!("http://127.0.0.1:{port}/oauth/dropbox/callback");
            assert_eq!(pending.redirect_uri, expected);
            let parsed = Url::parse(pending.auth_url()).unwrap();
            let redirect_param = parsed
                .query_pairs()
                .find(|(k, _)| k == "redirect_uri")
                .map(|(_, v)| v.into_owned());
            assert_eq!(redirect_param.as_deref(), Some(expected.as_str()));
        }
    }

    #[test]
    fn google_and_onedrive_use_independent_ephemeral_ports() {
        let g1 = begin_google_oauth("test-client", "", false).unwrap();
        let g2 = begin_google_oauth("test-client", "", false).unwrap();
        let o1 = begin_onedrive_oauth("test-client").unwrap();
        let o2 = begin_onedrive_oauth("test-client").unwrap();

        let ports = [
            g1.listener.local_addr().unwrap().port(),
            g2.listener.local_addr().unwrap().port(),
            o1.listener.local_addr().unwrap().port(),
            o2.listener.local_addr().unwrap().port(),
        ];
        let unique: std::collections::HashSet<u16> = ports.into_iter().collect();
        assert_eq!(unique.len(), 4);
        assert!(g1.redirect_uri.starts_with("http://127.0.0.1:"));
        assert!(o1.redirect_uri.starts_with("http://localhost:"));
    }
}
