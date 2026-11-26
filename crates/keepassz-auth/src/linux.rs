//! polkit-based authentication. polkit asks the session's authentication agent, which runs
//! the `polkit-1` PAM stack (fingerprint through `pam_fprintd` when configured).

use std::collections::HashMap;

use zbus::blocking::Connection;
use zbus::zvariant::Value;

use crate::{AuthError, Availability, Method, Purpose};

const POLKIT_DEST: &str = "org.freedesktop.PolicyKit1";
const POLKIT_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const POLKIT_IFACE: &str = "org.freedesktop.PolicyKit1.Authority";

pub const ACTION_UNLOCK: &str = "org.keepassz.KeePassZ.unlockDatabase";
pub const ACTION_VERIFY: &str = "org.keepassz.KeePassZ.verifyUser";

/// `CheckAuthorizationFlags.AllowUserInteraction`
const ALLOW_USER_INTERACTION: u32 = 1;

fn action_for(purpose: Purpose) -> &'static str {
    match purpose {
        Purpose::Unlock => ACTION_UNLOCK,
        Purpose::VerifyUser => ACTION_VERIFY,
    }
}

const NOT_INSTALLED: &str = "Install the KeePassZ polkit policy (org.keepassz.KeePassZ.policy in /usr/share/polkit-1/actions) to use system authentication.";

type ActionDescription = (
    String,
    String,
    String,
    String,
    String,
    String,
    u32,
    u32,
    u32,
    HashMap<String, String>,
);

pub fn availability() -> Availability {
    let Ok(conn) = Connection::system() else {
        return Availability::Unavailable("The system D-Bus is not reachable.".into());
    };
    let actions = conn.call_method(
        Some(POLKIT_DEST),
        POLKIT_PATH,
        Some(POLKIT_IFACE),
        "EnumerateActions",
        &(""),
    );
    let installed = match actions {
        Ok(reply) => reply
            .body()
            .deserialize::<Vec<ActionDescription>>()
            .map(|list| {
                let has = |id: &str| list.iter().any(|a| a.0 == id);
                has(ACTION_UNLOCK) && has(ACTION_VERIFY)
            })
            .unwrap_or(false),
        Err(_) => {
            return Availability::Unavailable(
                "polkit is not running, so system authentication is unavailable.".into(),
            );
        }
    };
    if !installed {
        return Availability::Unavailable(NOT_INSTALLED.into());
    }
    if fingerprint_enrolled(&conn) && pam_uses_fprintd() {
        Availability::Available(Method::Fingerprint)
    } else {
        Availability::Available(Method::SystemPassword)
    }
}

/// fprintd: does the default reader have prints for the current user?
fn fingerprint_enrolled(conn: &Connection) -> bool {
    let Ok(reply) = conn.call_method(
        Some("net.reactivated.Fprint"),
        "/net/reactivated/Fprint/Manager",
        Some("net.reactivated.Fprint.Manager"),
        "GetDefaultDevice",
        &(),
    ) else {
        return false;
    };
    let Ok(device) = reply
        .body()
        .deserialize::<zbus::zvariant::OwnedObjectPath>()
    else {
        return false;
    };
    // An empty user name means the caller.
    conn.call_method(
        Some("net.reactivated.Fprint"),
        device.as_str(),
        Some("net.reactivated.Fprint.Device"),
        "ListEnrolledFingers",
        &(""),
    )
    .ok()
    .and_then(|r| r.body().deserialize::<Vec<String>>().ok())
    .is_some_and(|fingers| !fingers.is_empty())
}

/// Heuristic: the `polkit-1` PAM service (or a file it includes) loads `pam_fprintd`.
fn pam_uses_fprintd() -> bool {
    fn mentions(name: &str, depth: u8) -> bool {
        let Ok(text) = std::fs::read_to_string(format!("/etc/pam.d/{name}")) else {
            return false;
        };
        text.lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .any(|line| {
                if line.contains("pam_fprintd") {
                    return true;
                }
                let words: Vec<&str> = line.split_whitespace().collect();
                let included = match words.as_slice() {
                    [kind, "include" | "substack", file, ..] if kind.starts_with("auth") => {
                        Some(*file)
                    }
                    [w, file, ..] if *w == "@include" => Some(*file),
                    _ => None,
                };
                depth > 0 && included.is_some_and(|f| !f.contains('/') && mentions(f, depth - 1))
            })
    }
    mentions("polkit-1", 2) || !std::path::Path::new("/etc/pam.d/polkit-1").exists()
}

pub fn authenticate(purpose: Purpose, _reason: &str) -> Result<(), AuthError> {
    let conn = Connection::system()
        .map_err(|e| AuthError::Unavailable(format!("The system D-Bus is not reachable: {e}")))?;
    let unique = conn
        .unique_name()
        .map(|n| n.to_string())
        .ok_or_else(|| AuthError::Failed("no D-Bus unique name".into()))?;

    // Identify ourselves by bus name: polkit resolves it to our pid/uid race-free.
    let mut subject_details: HashMap<&str, Value> = HashMap::new();
    subject_details.insert("name", Value::from(unique.as_str()));
    let subject = ("system-bus-name", subject_details);
    let details: HashMap<&str, &str> = HashMap::new();
    let cancellation_id = format!("keepassz-{}", std::process::id());

    let reply = conn
        .call_method(
            Some(POLKIT_DEST),
            POLKIT_PATH,
            Some(POLKIT_IFACE),
            "CheckAuthorization",
            &(
                subject,
                action_for(purpose),
                details,
                ALLOW_USER_INTERACTION,
                cancellation_id.as_str(),
            ),
        )
        .map_err(|e| match &e {
            zbus::Error::MethodError(name, msg, _)
                if name.as_str() == "org.freedesktop.PolicyKit1.Error.Failed"
                    && msg.as_deref().is_some_and(|m| m.contains("not registered")) =>
            {
                AuthError::Unavailable(NOT_INSTALLED.into())
            }
            zbus::Error::MethodError(name, _, _)
                if name.as_str() == "org.freedesktop.PolicyKit1.Error.Cancelled" =>
            {
                AuthError::Cancelled
            }
            _ => AuthError::Failed(e.to_string()),
        })?;

    let (authorized, challenge, result_details): (bool, bool, HashMap<String, String>) = reply
        .body()
        .deserialize()
        .map_err(|e| AuthError::Failed(e.to_string()))?;
    if authorized {
        return Ok(());
    }
    if result_details
        .get("polkit.dismissed")
        .is_some_and(|v| !v.is_empty())
    {
        return Err(AuthError::Cancelled);
    }
    if challenge {
        // Interaction was allowed, so a challenge means nobody could ask the user.
        return Err(AuthError::Unavailable(
            "No polkit authentication agent is running in this session.".into(),
        ));
    }
    Err(AuthError::Denied)
}
