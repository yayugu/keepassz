use async_channel::{Receiver, Sender};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanType {
    Press,
    Swipe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reader {
    pub name: String,
    pub scan_type: ScanType,
}

impl Reader {
    // Asahi Linux exposes the Apple Silicon Touch ID sensor with an "Apple " prefix.
    pub fn is_touch_id(&self) -> bool {
        self.name.starts_with("Apple ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryHint {
    Rescan,
    TooShort,
    NotCentered,
    RemoveFinger,
    TooFast,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Match,
    NoMatch,
    PasswordRequired,
    LidClosed,
    Cancelled,
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Retry(RetryHint),
    Done(Outcome),
}

pub fn reader() -> Option<Reader> {
    #[cfg(all(debug_assertions, target_os = "linux"))]
    if let Some(name) = mock::reader_name() {
        let scan_type = if name.contains("swipe") {
            ScanType::Swipe
        } else {
            ScanType::Press
        };
        return Some(Reader { name, scan_type });
    }
    #[cfg(target_os = "linux")]
    {
        imp::reader()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub async fn verify(events: Sender<Event>, cancel: Receiver<()>) {
    #[cfg(all(debug_assertions, target_os = "linux"))]
    if let Some(mode) = mock::mode() {
        let outcome = mock::verify(&mode, &events, &cancel).await;
        let _ = events.send(Event::Done(outcome)).await;
        return;
    }
    #[cfg(target_os = "linux")]
    let outcome = imp::verify(&events, &cancel).await;
    #[cfg(not(target_os = "linux"))]
    let outcome = {
        let _ = &cancel;
        Outcome::Unavailable("In-app fingerprint verification needs fprintd (Linux).".into())
    };
    let _ = events.send(Event::Done(outcome)).await;
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
enum Status {
    Retry(RetryHint),
    Final(Outcome),
    Unknown,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn classify(result: &str) -> Status {
    match result {
        "verify-match" => Status::Final(Outcome::Match),
        "verify-no-match" => Status::Final(Outcome::NoMatch),
        "verify-retry-scan" => Status::Retry(RetryHint::Rescan),
        "verify-swipe-too-short" => Status::Retry(RetryHint::TooShort),
        "verify-finger-not-centered" => Status::Retry(RetryHint::NotCentered),
        "verify-remove-and-retry" => Status::Retry(RetryHint::RemoveFinger),
        "verify-too-fast" => Status::Retry(RetryHint::TooFast),
        // Older fprintd builds report Touch ID lockout as "verify-unknown-error".
        "verify-lockout" | "verify-unknown-error" => Status::Final(Outcome::PasswordRequired),
        "verify-disconnected" => Status::Final(Outcome::Unavailable(
            "The fingerprint reader was disconnected.".into(),
        )),
        _ => Status::Unknown,
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use async_channel::{Receiver, Sender};
    use futures_lite::StreamExt as _;
    use zbus::proxy::CacheProperties;
    use zbus::{Connection, OwnedObjectPath, Proxy};

    use super::{Event, Outcome, Reader, ScanType, Status, classify};

    const DEST: &str = "net.reactivated.Fprint";
    const MANAGER_PATH: &str = "/net/reactivated/Fprint/Manager";
    const MANAGER_IFACE: &str = "net.reactivated.Fprint.Manager";
    const DEVICE_IFACE: &str = "net.reactivated.Fprint.Device";
    const CURRENT_USER: &str = "";
    const ANY_FINGER: &str = "any";

    enum ScanStep {
        Restart,
        Done(Outcome),
    }

    pub(super) fn reader() -> Option<Reader> {
        zbus::block_on(reader_async())
    }

    async fn reader_async() -> Option<Reader> {
        let conn = Connection::system().await.ok()?;
        let manager = Proxy::new(&conn, DEST, MANAGER_PATH, MANAGER_IFACE)
            .await
            .ok()?;
        let path: OwnedObjectPath = manager.call("GetDefaultDevice", &()).await.ok()?;
        let device = Proxy::new(&conn, DEST, path, DEVICE_IFACE).await.ok()?;
        let name: String = device.get_property("name").await.ok()?;
        let scan: String = device.get_property("scan-type").await.unwrap_or_default();
        Some(Reader {
            name,
            scan_type: if scan == "swipe" {
                ScanType::Swipe
            } else {
                ScanType::Press
            },
        })
    }

    async fn uncached_proxy(
        conn: &Connection,
        path: OwnedObjectPath,
        iface: &'static str,
    ) -> zbus::Result<Proxy<'static>> {
        zbus::proxy::Builder::new(conn)
            .destination(DEST)
            .path(path)
            .interface(iface)
            .cache_properties(CacheProperties::No)
            .build()
            .await
    }

    async fn default_device(conn: &Connection) -> zbus::Result<Proxy<'static>> {
        let manager = uncached_proxy(
            conn,
            OwnedObjectPath::try_from(MANAGER_PATH)?,
            MANAGER_IFACE,
        )
        .await?;
        let path: OwnedObjectPath = manager.call("GetDefaultDevice", &()).await?;
        uncached_proxy(conn, path, DEVICE_IFACE).await
    }

    async fn lid_closed(conn: &Connection) -> bool {
        let Ok(login1) = Proxy::new(
            conn,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await
        else {
            return false;
        };
        login1
            .get_property::<bool>("LidClosed")
            .await
            .unwrap_or(false)
    }

    fn error_text(err: &zbus::Error) -> String {
        match err {
            zbus::Error::MethodError(name, msg, _) => match name.as_str() {
                "net.reactivated.Fprint.Error.AlreadyInUse" => {
                    "The fingerprint reader is in use by another program.".into()
                }
                "net.reactivated.Fprint.Error.NoEnrolledPrints" => {
                    "No fingerprints are enrolled.".into()
                }
                "net.reactivated.Fprint.Error.PermissionDenied" => {
                    "Not allowed to use the fingerprint reader in this session.".into()
                }
                _ => msg.clone().unwrap_or_else(|| name.to_string()),
            },
            other => other.to_string(),
        }
    }

    async fn handle_verify_status(
        result: &str,
        done: bool,
        events: &Sender<Event>,
    ) -> Option<ScanStep> {
        match classify(result) {
            Status::Retry(hint) => {
                let _ = events.send(Event::Retry(hint)).await;
                done.then_some(ScanStep::Restart)
            }
            Status::Final(outcome) => Some(ScanStep::Done(outcome)),
            Status::Unknown if done => Some(ScanStep::Done(Outcome::Unavailable(format!(
                "Unexpected fingerprint reader status: {result}"
            )))),
            Status::Unknown => None,
        }
    }

    pub(super) async fn verify(events: &Sender<Event>, cancel: &Receiver<()>) -> Outcome {
        let conn = match Connection::system().await {
            Ok(conn) => conn,
            Err(e) => {
                return Outcome::Unavailable(format!("The system D-Bus is not reachable: {e}"));
            }
        };
        if lid_closed(&conn).await {
            return Outcome::LidClosed;
        }
        let device = match default_device(&conn).await {
            Ok(device) => device,
            Err(e) => return Outcome::Unavailable(error_text(&e)),
        };
        // Subscribe before VerifyStart so early VerifyStatus signals are not missed.
        let mut statuses = match device.receive_signal("VerifyStatus").await {
            Ok(stream) => stream,
            Err(e) => return Outcome::Unavailable(error_text(&e)),
        };
        if let Err(e) = device.call_method("Claim", &(CURRENT_USER)).await {
            return Outcome::Unavailable(error_text(&e));
        }

        let outcome = loop {
            if let Err(e) = device.call_method("VerifyStart", &(ANY_FINGER)).await {
                break Outcome::Unavailable(error_text(&e));
            }
            let wait = async {
                while let Some(msg) = statuses.next().await {
                    let Ok((result, done)) = msg.body().deserialize::<(String, bool)>() else {
                        continue;
                    };
                    if let Some(step) = handle_verify_status(&result, done, events).await {
                        return step;
                    }
                }
                ScanStep::Done(Outcome::Unavailable("fprintd stopped.".into()))
            };
            let cancelled = async {
                let _ = cancel.recv().await;
                ScanStep::Done(Outcome::Cancelled)
            };
            let step = futures_lite::future::or(wait, cancelled).await;
            // fprintd requires VerifyStop after every VerifyStart, even on completion or cancel.
            let _ = device.call_method("VerifyStop", &()).await;
            if let ScanStep::Done(outcome) = step {
                break outcome;
            }
        };
        let _ = device.call_method("Release", &()).await;
        outcome
    }
}

#[cfg(all(debug_assertions, target_os = "linux"))]
mod mock {
    use std::time::Duration;

    use async_channel::{Receiver, Sender};

    use super::{Event, Outcome, RetryHint};

    const DEFAULT_MOCK_DELAY_MS: u64 = 1500;

    fn env(name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.is_empty())
    }

    pub(super) fn mode() -> Option<String> {
        env("KEEPASSZ_FPRINT_MOCK").or_else(|| env("KEEPASSZ_AUTH_MOCK").map(|_| "wait".into()))
    }

    pub(super) fn reader_name() -> Option<String> {
        mode()?;
        Some(env("KEEPASSZ_FPRINT_MOCK_READER").unwrap_or_else(|| "Mock fingerprint sensor".into()))
    }

    pub(super) async fn verify(
        mode: &str,
        events: &Sender<Event>,
        cancel: &Receiver<()>,
    ) -> Outcome {
        let (kind, ms) = mode.split_once(':').unwrap_or((mode, ""));
        let delay = Duration::from_millis(ms.parse().unwrap_or(DEFAULT_MOCK_DELAY_MS));
        let after = |outcome: Outcome| async move {
            async_io::Timer::after(delay).await;
            outcome
        };
        let cancelled = async {
            let _ = cancel.recv().await;
            Outcome::Cancelled
        };
        match kind {
            "match" => futures_lite::future::or(after(Outcome::Match), cancelled).await,
            "nomatch" => futures_lite::future::or(after(Outcome::NoMatch), cancelled).await,
            "retry" => {
                let hint = async {
                    async_io::Timer::after(delay).await;
                    let _ = events.send(Event::Retry(RetryHint::NotCentered)).await;
                    std::future::pending::<Outcome>().await
                };
                futures_lite::future::or(hint, cancelled).await
            }
            "password" => Outcome::PasswordRequired,
            "lid" => Outcome::LidClosed,
            "busy" => Outcome::Unavailable("Mock: the reader is busy.".into()),
            _ => cancelled.await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_fprintd_statuses() {
        assert_eq!(classify("verify-match"), Status::Final(Outcome::Match));
        assert_eq!(classify("verify-no-match"), Status::Final(Outcome::NoMatch));
        assert_eq!(
            classify("verify-finger-not-centered"),
            Status::Retry(RetryHint::NotCentered)
        );
        assert_eq!(
            classify("verify-unknown-error"),
            Status::Final(Outcome::PasswordRequired)
        );
        assert_eq!(
            classify("verify-lockout"),
            Status::Final(Outcome::PasswordRequired)
        );
        assert!(matches!(
            classify("verify-disconnected"),
            Status::Final(Outcome::Unavailable(_))
        ));
        assert_eq!(classify("verify-finger-selected"), Status::Unknown);
    }

    #[test]
    fn touch_id_reader() {
        let reader = Reader {
            name: "Apple secure enclave fingerprint sensor".into(),
            scan_type: ScanType::Press,
        };
        assert!(reader.is_touch_id());
        let other = Reader {
            name: "Synaptics Sensors".into(),
            scan_type: ScanType::Press,
        };
        assert!(!other.is_touch_id());
    }
}
