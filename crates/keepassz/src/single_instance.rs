//! Single-instance guard and activation IPC.
//!
//! Ensures only one KeePassZ process runs per configuration directory. Launching a second
//! instance forwards an [`InstanceCommand`] to the running primary process and exits
//! immediately — activating the window on normal launch, or exiting silently on `--minimized`.
//!
//! The IPC endpoint is derived from [`AppConfig::default_path`] (or `KEEPASSZ_INSTANCE_SOCKET`
//! when explicitly set), so isolated test runs with a custom `XDG_CONFIG_HOME` never collide
//! with a user's live KeePassZ instance.

use std::io;
use std::path::{Path, PathBuf};

use keepassz_core::{AppConfig, sync::sha256_hex};
use serde::{Deserialize, Serialize};

/// Command sent from a secondary launch to the running primary instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum InstanceCommand {
    /// Bring the existing window to the foreground (or reopen it from the tray).
    Activate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        vault_path: Option<PathBuf>,
    },
    /// Secondary was started with `--minimized`; primary is already running, do nothing.
    Noop,
}

/// Outcome of [`SingleInstance::acquire`].
pub enum AcquireOutcome {
    /// This process is the primary instance; listen on `rx` for commands from later launches.
    Primary {
        guard: SingleInstance,
        rx: async_channel::Receiver<InstanceCommand>,
    },
    /// Another instance was already running and received our command; this process should exit.
    Forwarded,
}

/// Resolve the per-config-dir IPC endpoint path.
pub fn endpoint_path() -> PathBuf {
    if let Some(override_path) =
        std::env::var_os("KEEPASSZ_INSTANCE_SOCKET").filter(|v| !v.is_empty())
    {
        return PathBuf::from(override_path);
    }
    let scope_key = AppConfig::default_path()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "default".to_string());
    let hash = &sha256_hex(scope_key.as_bytes())[..16];

    #[cfg(windows)]
    {
        PathBuf::from(format!(r"\\.\pipe\keepassz-instance-{hash}"))
    }
    #[cfg(target_os = "macos")]
    {
        // On macOS `$TMPDIR` is already a per-user `0700` directory (~49 chars); keep the
        // socket name compact so the full path stays well under macOS's 104-byte `sun_path` limit.
        if let Some(tmpdir) = std::env::var_os("TMPDIR").filter(|v| !v.is_empty()) {
            return PathBuf::from(tmpdir).join(format!("keepassz-{hash}.sock"));
        }
        let uid = current_uid();
        std::env::temp_dir()
            .join(format!("keepassz-{uid}"))
            .join(format!("instance-{hash}.sock"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let uid = current_uid();
                std::env::temp_dir().join(format!("keepassz-{uid}"))
            });
        let dir = if base
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("keepassz"))
        {
            base
        } else {
            base.join("keepassz")
        };
        dir.join(format!("instance-{hash}.sock"))
    }
}

#[cfg(unix)]
fn current_uid() -> u32 {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    unsafe { getuid() }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    pub struct SingleInstance {
        path: PathBuf,
        stopped: Arc<AtomicBool>,
    }

    impl SingleInstance {
        pub fn acquire_at(path: &Path, command: &InstanceCommand) -> io::Result<AcquireOutcome> {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
                if dir.file_name().is_some_and(|n| {
                    n == "keepassz" || n.to_string_lossy().starts_with("keepassz-")
                }) {
                    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
                }
            }

            if try_forward(path, command) {
                return Ok(AcquireOutcome::Forwarded);
            }

            // Stale socket left behind by a crash: remove and bind cleanly.
            if path.exists() {
                let _ = std::fs::remove_file(path);
            }

            let listener = match UnixListener::bind(path) {
                Ok(l) => l,
                Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                    // Lost a startup race to another process: forward to the winner.
                    if try_forward(path, command) {
                        return Ok(AcquireOutcome::Forwarded);
                    }
                    return Err(e);
                }
                Err(e) => return Err(e),
            };
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));

            let (tx, rx) = async_channel::unbounded();
            let stopped = Arc::new(AtomicBool::new(false));
            let stopped_bg = Arc::clone(&stopped);
            let _ = thread::Builder::new()
                .name("kpz-single-instance".into())
                .spawn(move || {
                    for stream in listener.incoming() {
                        if stopped_bg.load(Ordering::Relaxed) {
                            break;
                        }
                        let Ok(stream) = stream else {
                            continue;
                        };
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut reader = BufReader::new(stream);
                        let mut line = String::new();
                        if reader.read_line(&mut line).is_ok()
                            && !line.trim().is_empty()
                            && let Ok(cmd) = serde_json::from_str::<InstanceCommand>(line.trim())
                        {
                            let _ = tx.send_blocking(cmd);
                        }
                    }
                });

            Ok(AcquireOutcome::Primary {
                guard: Self {
                    path: path.to_path_buf(),
                    stopped,
                },
                rx,
            })
        }

        pub fn shutdown(&mut self) {
            if self.stopped.swap(true, Ordering::Relaxed) {
                return;
            }
            // Poke our own listener so `incoming()` exits promptly, then remove the socket.
            let _ = UnixStream::connect(&self.path);
            let _ = std::fs::remove_file(&self.path);
        }
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            self.shutdown();
        }
    }

    fn try_forward(path: &Path, command: &InstanceCommand) -> bool {
        let Ok(mut stream) = UnixStream::connect(path) else {
            return false;
        };
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let Ok(mut body) = serde_json::to_vec(command) else {
            return false;
        };
        body.push(b'\n');
        stream.write_all(&body).is_ok() && stream.flush().is_ok()
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
        GENERIC_WRITE, GetLastError, HANDLE,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
        ReadFile, WriteFile,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT, WaitNamedPipeW,
    };
    use windows::core::PCWSTR;

    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;

    fn wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    struct OwnedHandle(HANDLE);
    unsafe impl Send for OwnedHandle {}
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    /// Create the pipe, failing with [`io::ErrorKind::AddrInUse`] while another instance has it.
    fn create_pipe(wide_name: &[u16]) -> io::Result<OwnedHandle> {
        let open_mode =
            PIPE_ACCESS_DUPLEX | FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAG_FIRST_PIPE_INSTANCE);
        let handle = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide_name.as_ptr()),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                None,
            )
        };
        if handle.is_invalid() {
            let err = unsafe { GetLastError() };
            if err == ERROR_ACCESS_DENIED || err == ERROR_PIPE_BUSY {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "another KeePassZ instance is running",
                ));
            }
            return Err(io::Error::from_raw_os_error(err.0 as i32));
        }
        Ok(OwnedHandle(handle))
    }

    fn try_forward(wide_name: &[u16], command: &InstanceCommand) -> bool {
        let Ok(mut body) = serde_json::to_vec(command) else {
            return false;
        };
        body.push(b'\n');

        for _ in 0..5 {
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide_name.as_ptr()),
                    GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                )
            };
            match handle {
                Ok(h) => {
                    let _guard = OwnedHandle(h);
                    let mut written = 0u32;
                    return unsafe { WriteFile(h, Some(&body), Some(&mut written), None) }.is_ok();
                }
                Err(_) => {
                    let err = unsafe { GetLastError() };
                    if err == ERROR_PIPE_BUSY {
                        let _ = unsafe { WaitNamedPipeW(PCWSTR(wide_name.as_ptr()), 500) };
                        continue;
                    }
                    return false;
                }
            }
        }
        false
    }

    pub struct SingleInstance {
        wide_name: Vec<u16>,
        stopped: Arc<AtomicBool>,
    }

    impl SingleInstance {
        pub fn acquire_at(path: &Path, command: &InstanceCommand) -> io::Result<AcquireOutcome> {
            let wide_name = wide_null(&path.to_string_lossy());
            let pipe = match create_pipe(&wide_name) {
                Ok(h) => h,
                Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                    if try_forward(&wide_name, command) {
                        return Ok(AcquireOutcome::Forwarded);
                    }
                    return Err(e);
                }
                Err(e) => return Err(e),
            };

            let (tx, rx) = async_channel::unbounded();
            let stopped = Arc::new(AtomicBool::new(false));
            let stopped_bg = Arc::clone(&stopped);
            let _ = thread::Builder::new()
                .name("kpz-single-instance".into())
                .spawn(move || {
                    // Capture the `Send` wrapper, not just the raw handle in it.
                    let pipe = pipe;
                    // One pipe serves every client: closing it between clients would free the
                    // name, letting a launch at that moment become a second primary.
                    while !stopped_bg.load(Ordering::Relaxed) {
                        match unsafe { ConnectNamedPipe(pipe.0, None) } {
                            Ok(()) => {}
                            // The client got here first. With `ERROR_NO_DATA` it has already
                            // written its command and closed; the command is still readable.
                            Err(e)
                                if e.code() == ERROR_PIPE_CONNECTED.to_hresult()
                                    || e.code() == ERROR_NO_DATA.to_hresult() => {}
                            Err(e) => {
                                eprintln!("keepassz: single-instance listener stopped: {e}");
                                break;
                            }
                        }
                        if stopped_bg.load(Ordering::Relaxed) {
                            let _ = unsafe { DisconnectNamedPipe(pipe.0) };
                            break;
                        }
                        let mut buf = [0u8; 4096];
                        let mut read = 0u32;
                        if unsafe { ReadFile(pipe.0, Some(&mut buf), Some(&mut read), None) }
                            .is_ok()
                            && read > 0
                            && let Ok(text) = std::str::from_utf8(&buf[..read as usize])
                            && let Ok(cmd) = serde_json::from_str::<InstanceCommand>(text.trim())
                        {
                            let _ = tx.send_blocking(cmd);
                        }
                        let _ = unsafe { DisconnectNamedPipe(pipe.0) };
                    }
                });

            Ok(AcquireOutcome::Primary {
                guard: Self { wide_name, stopped },
                rx,
            })
        }

        pub fn shutdown(&mut self) {
            if self.stopped.swap(true, Ordering::Relaxed) {
                return;
            }
            // Connect once to unblock `ConnectNamedPipe` so the listener thread exits cleanly.
            let _ = try_forward(&self.wide_name, &InstanceCommand::Noop);
        }
    }

    impl Drop for SingleInstance {
        fn drop(&mut self) {
            self.shutdown();
        }
    }
}

pub use imp::SingleInstance;

impl SingleInstance {
    /// Acquire the primary lock for the current config directory, or forward `command` to the
    /// already-running instance.
    pub fn acquire(command: &InstanceCommand) -> io::Result<AcquireOutcome> {
        let path = endpoint_path();
        Self::acquire_at(&path, command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    fn unique_test_endpoint(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        #[cfg(windows)]
        {
            PathBuf::from(format!(
                r"\\.\pipe\keepassz-test-{name}-{}-{nanos}",
                std::process::id()
            ))
        }
        #[cfg(unix)]
        {
            std::env::temp_dir().join(format!(
                "kpz-si-test-{name}-{}-{nanos}.sock",
                std::process::id()
            ))
        }
    }

    /// The next command, failing instead of hanging when it was lost.
    fn recv(rx: &async_channel::Receiver<InstanceCommand>) -> InstanceCommand {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match rx.try_recv() {
                Ok(cmd) => return cmd,
                Err(err) if Instant::now() >= deadline => panic!("no command received: {err}"),
                Err(_) => std::thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    #[test]
    fn secondary_forwards_activate_and_noop_to_primary() {
        let path = unique_test_endpoint("forward");
        let primary = SingleInstance::acquire_at(&path, &InstanceCommand::Noop).unwrap();
        let AcquireOutcome::Primary { mut guard, rx } = primary else {
            panic!("expected primary");
        };

        let second = SingleInstance::acquire_at(
            &path,
            &InstanceCommand::Activate {
                vault_path: Some(PathBuf::from("/tmp/example.kdbx")),
            },
        )
        .unwrap();
        assert!(matches!(second, AcquireOutcome::Forwarded));

        let cmd = recv(&rx);
        assert_eq!(
            cmd,
            InstanceCommand::Activate {
                vault_path: Some(PathBuf::from("/tmp/example.kdbx")),
            }
        );

        let third = SingleInstance::acquire_at(&path, &InstanceCommand::Noop).unwrap();
        assert!(matches!(third, AcquireOutcome::Forwarded));
        assert_eq!(recv(&rx), InstanceCommand::Noop);

        guard.shutdown();
        #[cfg(unix)]
        assert!(!path.exists());
    }

    /// Launches racing the listener (not started yet, or between two clients) neither lose their
    /// command nor become a second primary.
    #[test]
    fn rapid_launches_all_reach_the_one_primary() {
        for round in 0..50 {
            let path = unique_test_endpoint(&format!("rapid{round}"));
            let primary = SingleInstance::acquire_at(&path, &InstanceCommand::Noop).unwrap();
            let AcquireOutcome::Primary { mut guard, rx } = primary else {
                panic!("expected primary");
            };
            for launch in 0..5 {
                let command = InstanceCommand::Activate {
                    vault_path: Some(PathBuf::from(format!("/tmp/{launch}.kdbx"))),
                };
                let outcome = SingleInstance::acquire_at(&path, &command).unwrap();
                assert!(matches!(outcome, AcquireOutcome::Forwarded));
                assert_eq!(recv(&rx), command);
            }
            guard.shutdown();
        }
    }

    #[cfg(unix)]
    #[test]
    fn cleans_up_stale_socket_file() {
        let path = unique_test_endpoint("stale");
        std::fs::write(&path, b"stale").unwrap();
        let outcome = SingleInstance::acquire_at(&path, &InstanceCommand::Noop).unwrap();
        let AcquireOutcome::Primary { mut guard, .. } = outcome else {
            panic!("expected stale socket to be replaced");
        };
        guard.shutdown();
        std::thread::sleep(Duration::from_millis(10));
        assert!(!path.exists());
    }
}
