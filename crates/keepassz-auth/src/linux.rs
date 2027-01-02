use std::collections::HashMap;

use zbus::{Connection, Variant};

use crate::{AuthError, Availability, DialogMethods, Method, Purpose};

const POLKIT_DEST: &str = "org.freedesktop.PolicyKit1";
const POLKIT_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const POLKIT_IFACE: &str = "org.freedesktop.PolicyKit1.Authority";
const POLKIT_FLAG_ALLOW_USER_INTERACTION: u32 = 1;
const CURRENT_USER: &str = "";
const PAM_SEARCH_DIRS: &[&str] = &["/etc/pam.d", "/usr/lib/pam.d", "/usr/share/pam.d"];
const MAX_PAM_INCLUDE_DEPTH: u8 = 3;

pub const ACTION_UNLOCK: &str = "org.keepassz.KeePassZ.unlockDatabase";
pub const ACTION_VERIFY: &str = "org.keepassz.KeePassZ.verifyUser";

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
    zbus::block_on(availability_async())
}

async fn polkit_actions_installed(conn: &Connection) -> Result<bool, zbus::Error> {
    let reply = conn
        .call_method(
            Some(POLKIT_DEST),
            POLKIT_PATH,
            Some(POLKIT_IFACE),
            "EnumerateActions",
            &(""),
        )
        .await?;
    Ok(reply
        .body()
        .deserialize::<Vec<ActionDescription>>()
        .map(|list| {
            let has = |id: &str| list.iter().any(|a| a.0 == id);
            has(ACTION_UNLOCK) && has(ACTION_VERIFY)
        })
        .unwrap_or(false))
}

async fn availability_async() -> Availability {
    let Ok(conn) = Connection::system().await else {
        return Availability::Unavailable("The system D-Bus is not reachable.".into());
    };
    let installed = match polkit_actions_installed(&conn).await {
        Ok(installed) => installed,
        Err(_) => {
            return Availability::Unavailable(
                "polkit is not running, so system authentication is unavailable.".into(),
            );
        }
    };
    if !installed {
        return Availability::Unavailable(NOT_INSTALLED.into());
    }
    if fingerprint_enrolled(&conn).await && pam_uses_fprintd() {
        Availability::Available(Method::Fingerprint)
    } else {
        Availability::Available(Method::SystemPassword)
    }
}

async fn fingerprint_enrolled(conn: &Connection) -> bool {
    let Ok(reply) = conn
        .call_method(
            Some("net.reactivated.Fprint"),
            "/net/reactivated/Fprint/Manager",
            Some("net.reactivated.Fprint.Manager"),
            "GetDefaultDevice",
            &(),
        )
        .await
    else {
        return false;
    };
    let Ok(device) = reply.body().deserialize::<zbus::OwnedObjectPath>() else {
        return false;
    };
    conn.call_method(
        Some("net.reactivated.Fprint"),
        device.as_str(),
        Some("net.reactivated.Fprint.Device"),
        "ListEnrolledFingers",
        &(CURRENT_USER),
    )
    .await
    .ok()
    .and_then(|r| r.body().deserialize::<Vec<String>>().ok())
    .is_some_and(|fingers| !fingers.is_empty())
}

// Assume pam_fprintd is enabled when the PAM config is unreadable (common distro default).
fn pam_uses_fprintd() -> bool {
    pam_auth_lines("polkit-1", &read_pam_service).is_none_or(|lines| uses_fprintd(&lines))
}

pub fn dialog_methods() -> DialogMethods {
    pam_auth_lines("polkit-1", &read_pam_service)
        .map(|lines| methods_in(&lines))
        .unwrap_or_default()
}

fn uses_fprintd(lines: &[String]) -> bool {
    lines.iter().any(|l| module_name(l).contains("pam_fprintd"))
}

fn methods_in(lines: &[String]) -> DialogMethods {
    DialogMethods {
        // Howdy 3 uses pam_howdy.so; Howdy 2 runs via pam_python.so .../howdy/pam.py.
        face: lines
            .iter()
            .any(|l| l.contains("howdy") || module_name(l).contains("face")),
        security_key: lines.iter().any(|l| module_name(l).contains("pam_u2f")),
    }
}

fn module_name(line: &str) -> &str {
    let path = line.split_whitespace().next().unwrap_or("");
    path.rsplit('/').next().unwrap_or(path)
}

fn read_pam_service(name: &str) -> Option<String> {
    PAM_SEARCH_DIRS
        .iter()
        .find_map(|dir| std::fs::read_to_string(format!("{dir}/{name}")).ok())
}

fn strip_pam_control<'a>(tokens: &'a [&'a str]) -> &'a [&'a str] {
    let module_start = match tokens.first() {
        Some(w) if w.starts_with('[') => tokens
            .iter()
            .position(|w| w.ends_with(']'))
            .map_or(tokens.len(), |i| i + 1),
        Some(_) => 1,
        None => 0,
    };
    &tokens[module_start.min(tokens.len())..]
}

fn pam_auth_lines(service: &str, read: &dyn Fn(&str) -> Option<String>) -> Option<Vec<String>> {
    fn walk(
        name: &str,
        read: &dyn Fn(&str) -> Option<String>,
        depth: u8,
        out: &mut Vec<String>,
    ) -> bool {
        let Some(text) = read(name) else {
            return false;
        };
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let words: Vec<&str> = line.split_whitespace().collect();
            let include = |file: &str, out: &mut Vec<String>| {
                if depth > 0 && !file.contains('/') {
                    walk(file, read, depth - 1, out);
                }
            };
            match words.as_slice() {
                ["@include", file, ..] => include(file, out),
                [kind, rest @ ..] if kind.trim_start_matches('-') == "auth" => {
                    let Some(&control) = rest.first() else {
                        continue;
                    };
                    let module = strip_pam_control(rest);
                    match (control, module.first()) {
                        ("include" | "substack", Some(file)) => include(file, out),
                        (_, Some(_)) => out.push(module.join(" ")),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        true
    }
    let mut out = Vec::new();
    walk(service, read, MAX_PAM_INCLUDE_DEPTH, &mut out).then_some(out)
}

pub fn authenticate(purpose: Purpose, _reason: &str) -> Result<(), AuthError> {
    zbus::block_on(authenticate_async(purpose))
}

fn map_polkit_error(err: zbus::Error) -> AuthError {
    match &err {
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
        _ => AuthError::Failed(err.to_string()),
    }
}

async fn authenticate_async(purpose: Purpose) -> Result<(), AuthError> {
    let conn = Connection::system()
        .await
        .map_err(|e| AuthError::Unavailable(format!("The system D-Bus is not reachable: {e}")))?;
    let unique = conn
        .unique_name()
        .map(|n| n.to_string())
        .ok_or_else(|| AuthError::Failed("no D-Bus unique name".into()))?;

    // Identify by unique bus name so polkit resolves pid/uid without a PID race.
    let mut subject_details: HashMap<&str, Variant> = HashMap::new();
    subject_details.insert("name", Variant::from(unique.as_str()));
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
                POLKIT_FLAG_ALLOW_USER_INTERACTION,
                cancellation_id.as_str(),
            ),
        )
        .await
        .map_err(map_polkit_error)?;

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
        // A challenge despite AllowUserInteraction means no polkit auth agent is running.
        return Err(AuthError::Unavailable(
            "No polkit authentication agent is running in this session.".into(),
        ));
    }
    Err(AuthError::Denied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            list.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, t)| t.to_string())
        }
    }

    #[test]
    fn follows_includes_and_bracketed_controls() {
        let read = files(&[
            (
                "polkit-1",
                "auth [success=1 default=ignore] pam_exec.so quiet /usr/bin/lid-closed\n\
                 auth sufficient pam_fprintd.so\n\
                 auth include system-auth\n\
                 -auth optional pam_aurora_touchid.so\n\
                 account include system-auth\n",
            ),
            (
                "system-auth",
                "#%PAM-1.0\n\
                 auth required pam_faillock.so preauth\n\
                 auth [success=2 default=ignore] pam_unix.so try_first_pass nullok\n",
            ),
        ]);
        let lines = pam_auth_lines("polkit-1", &read).unwrap();
        let modules: Vec<&str> = lines.iter().map(|l| module_name(l)).collect();
        assert_eq!(
            modules,
            [
                "pam_exec.so",
                "pam_fprintd.so",
                "pam_faillock.so",
                "pam_unix.so",
                "pam_aurora_touchid.so"
            ]
        );
        assert!(uses_fprintd(&lines));
        assert_eq!(methods_in(&lines), DialogMethods::default());
    }

    #[test]
    fn detects_face_and_security_keys() {
        let read = files(&[
            (
                "polkit-1",
                "@include common-auth\n\
                 auth sufficient /usr/lib/security/pam_u2f.so cue\n",
            ),
            (
                "common-auth",
                "auth sufficient pam_python.so /lib/security/howdy/pam.py\n\
                 auth [success=1 default=ignore] pam_unix.so nullok\n",
            ),
        ]);
        let lines = pam_auth_lines("polkit-1", &read).unwrap();
        assert!(!uses_fprintd(&lines));
        assert_eq!(
            methods_in(&lines),
            DialogMethods {
                face: true,
                security_key: true
            }
        );
    }

    #[test]
    fn missing_service_is_none() {
        let read = files(&[]);
        assert!(pam_auth_lines("polkit-1", &read).is_none());
    }
}
