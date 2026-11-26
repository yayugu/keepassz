//! `keepassz-proxy` — native messaging host for the KeePassXC-Browser extension.
//!
//! The browser spawns this process (via the `org.keepassxc.keepassxc_browser` host manifest)
//! and talks length-prefixed JSON over stdin/stdout. We relay those frames unchanged to the
//! running KeePassZ app over a Unix domain socket, and relay replies (plus unsolicited
//! `database-locked`/`database-unlocked` broadcasts) back. All protocol logic, encryption,
//! and user prompts live in the app; this binary is a dependency-free byte pump.
//!
//! Exits non-zero immediately when KeePassZ is not running, so the extension shows
//! "not connected" and retries on its own schedule.

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

/// Must match `keepassz_core::browser::server::{SOCKET_NAME, socket_path}`.
const SOCKET_NAME: &str = "org.keepassz.KeePassZ.BrowserServer";
#[cfg(not(windows))]
const APP_DIR: &str = "org.keepassz.KeePassZ";
const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("KEEPASSZ_BROWSER_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    #[cfg(windows)]
    {
        let raw_user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
        let user: String = raw_user
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let user = if user.is_empty() { "user" } else { &user };
        PathBuf::from(format!(r"\\.\pipe\{SOCKET_NAME}.{user}"))
    }
    #[cfg(not(windows))]
    {
        if cfg!(not(target_os = "macos"))
            && let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty())
        {
            return PathBuf::from(rt)
                .join("app")
                .join(APP_DIR)
                .join(SOCKET_NAME);
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        std::env::temp_dir()
            .join(format!("keepassz-{user}"))
            .join(SOCKET_NAME)
    }
}

fn read_frame(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    Ok(Some(body))
}

fn write_frame(w: &mut impl Write, body: &[u8]) -> io::Result<()> {
    let mut buf = Vec::with_capacity(body.len() + 4);
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(body);
    w.write_all(&buf)?;
    w.flush()
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Map a process name to a friendly browser label.
fn browser_label(comm: &str) -> Option<&'static str> {
    let c = comm.to_ascii_lowercase();
    let table: [(&str, &str); 12] = [
        ("librewolf", "LibreWolf"),
        ("firefox", "Firefox"),
        ("floorp", "Floorp"),
        ("zen", "Zen"),
        ("brave", "Brave"),
        ("vivaldi", "Vivaldi"),
        ("msedge", "Microsoft Edge"),
        ("microsoft-edge", "Microsoft Edge"),
        ("chromium", "Chromium"),
        ("google-chrome", "Google Chrome"),
        ("chrome", "Google Chrome"),
        ("thorium", "Thorium"),
    ];
    table
        .iter()
        .find(|(needle, _)| c.contains(needle))
        .map(|(_, label)| *label)
}

/// Best-effort name of the browser that spawned us (walks up the process tree on Linux/Windows).
fn detect_browser(args: &[String]) -> String {
    #[cfg(target_os = "linux")]
    {
        let mut pid = std::process::id();
        for _ in 0..8 {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                break;
            };
            let Some(close) = stat.rfind(')') else {
                break;
            };
            let comm = stat
                .find('(')
                .map(|open| &stat[open + 1..close])
                .unwrap_or_default();
            if let Some(label) = browser_label(comm) {
                return label.to_string();
            }
            let ppid = stat[close + 1..]
                .split_whitespace()
                .nth(1)
                .and_then(|p| p.parse::<u32>().ok())
                .unwrap_or(0);
            if ppid <= 1 {
                break;
            }
            pid = ppid;
        }
    }
    #[cfg(windows)]
    {
        if let Some(label) = win_pipe::detect_parent_browser() {
            return label.to_string();
        }
    }
    // Chromium passes the caller origin, Firefox the manifest path + extension id.
    if args.iter().any(|a| a.starts_with("chrome-extension://")) {
        return "Chromium-based browser".into();
    }
    if args.iter().any(|a| a.contains('@')) {
        return "Firefox-based browser".into();
    }
    String::new()
}

#[cfg(unix)]
fn run() -> ExitCode {
    use std::os::unix::net::UnixStream;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = socket_path();
    let mut stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!(
                "keepassz-proxy: KeePassZ is not running or browser integration is disabled ({}: {err})",
                path.display()
            );
            return ExitCode::from(1);
        }
    };

    let hello = format!(
        "{{\"action\":\"keepassz-proxy-hello\",\"browser\":\"{}\",\"proxyVersion\":\"{}\"}}",
        json_escape(&detect_browser(&args)),
        env!("CARGO_PKG_VERSION")
    );
    if write_frame(&mut stream, hello.as_bytes()).is_err() {
        return ExitCode::from(1);
    }

    // App → browser
    let mut from_app = match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return ExitCode::from(1),
    };
    std::thread::spawn(move || {
        let mut out = io::stdout().lock();
        while let Ok(Some(body)) = read_frame(&mut from_app) {
            if write_frame(&mut out, &body).is_err() {
                break;
            }
        }
        // App went away (quit or integration disabled): end the native messaging port.
        std::process::exit(0);
    });

    // Browser → app
    let mut input = io::stdin().lock();
    while let Ok(Some(body)) = read_frame(&mut input) {
        if write_frame(&mut stream, &body).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    ExitCode::SUCCESS
}

#[cfg(windows)]
mod win_pipe {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Path;
    use std::sync::Arc;

    type Handle = *mut c_void;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const ERROR_IO_PENDING: u32 = 997;
    const ERROR_BROKEN_PIPE: u32 = 109;
    const ERROR_PIPE_BUSY: u32 = 231;
    const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
    const ERROR_OPERATION_ABORTED: u32 = 995;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

    #[repr(C)]
    #[derive(Default)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: Handle,
    }

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: Handle,
        ) -> Handle;
        fn WaitNamedPipeW(lp_named_pipe_name: *const u16, n_time_out: u32) -> i32;
        fn ReadFile(
            h_file: Handle,
            lp_buffer: *mut u8,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        fn WriteFile(
            h_file: Handle,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        fn GetOverlappedResult(
            h_file: Handle,
            lp_overlapped: *const Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: i32,
        ) -> i32;
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> Handle;
        fn ResetEvent(h_event: Handle) -> i32;
        fn CancelIoEx(h_file: Handle, lp_overlapped: *const Overlapped) -> i32;
        fn CloseHandle(h_object: Handle) -> i32;
        fn GetLastError() -> u32;
        fn GetCurrentProcessId() -> u32;
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> Handle;
        fn Process32FirstW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
    }

    pub struct OwnedHandle(Handle);
    unsafe impl Send for OwnedHandle {}
    unsafe impl Sync for OwnedHandle {}

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    fn create_event() -> io::Result<OwnedHandle> {
        let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle(h))
    }

    pub fn detect_parent_browser() -> Option<&'static str> {
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let _snap = OwnedHandle(snap);
        let mut entry = ProcessEntry32W {
            dw_size: std::mem::size_of::<ProcessEntry32W>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0u16; 260],
        };
        let mut procs: HashMap<u32, (u32, String)> = HashMap::new();
        let mut ok = unsafe { Process32FirstW(snap, &mut entry) };
        while ok != 0 {
            let len = entry
                .sz_exe_file
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.sz_exe_file.len());
            let name = String::from_utf16_lossy(&entry.sz_exe_file[..len]);
            procs.insert(entry.th32_process_id, (entry.th32_parent_process_id, name));
            ok = unsafe { Process32NextW(snap, &mut entry) };
        }
        let mut pid = unsafe { GetCurrentProcessId() };
        for _ in 0..8 {
            let Some((ppid, name)) = procs.get(&pid) else {
                break;
            };
            if let Some(label) = browser_label(name) {
                return Some(label);
            }
            if *ppid == 0 || *ppid == pid {
                break;
            }
            pid = *ppid;
        }
        None
    }

    pub struct PipeReader {
        pipe: Arc<OwnedHandle>,
        event: OwnedHandle,
    }

    pub struct PipeWriter {
        pipe: Arc<OwnedHandle>,
        event: OwnedHandle,
    }

    impl PipeWriter {
        pub fn shutdown(&self) {
            unsafe {
                CancelIoEx(self.pipe.0, std::ptr::null());
            }
        }
    }

    pub fn connect(path: &Path) -> io::Result<(PipeReader, PipeWriter)> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let mut handle = INVALID_HANDLE_VALUE;
        for _ in 0..5 {
            handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE {
                break;
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                unsafe {
                    WaitNamedPipeW(wide.as_ptr(), 2000);
                }
                continue;
            }
            return Err(io::Error::from_raw_os_error(err as i32));
        }
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let pipe = Arc::new(OwnedHandle(handle));
        let reader = PipeReader {
            pipe: pipe.clone(),
            event: create_event()?,
        };
        let writer = PipeWriter {
            pipe,
            event: create_event()?,
        };
        Ok((reader, writer))
    }

    impl Read for PipeReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            unsafe {
                ResetEvent(self.event.0);
            }
            let mut ov = Overlapped {
                h_event: self.event.0,
                ..Default::default()
            };
            let len = buf.len().min(u32::MAX as usize) as u32;
            let ok = unsafe {
                ReadFile(
                    self.pipe.0,
                    buf.as_mut_ptr(),
                    len,
                    std::ptr::null_mut(),
                    &mut ov,
                )
            };
            if ok != 0 {
                let mut transferred = 0u32;
                let res = unsafe { GetOverlappedResult(self.pipe.0, &ov, &mut transferred, 1) };
                if res != 0 {
                    return Ok(transferred as usize);
                }
                let err = unsafe { GetLastError() };
                if matches!(
                    err,
                    ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED
                ) {
                    return Ok(0);
                }
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let mut transferred = 0u32;
                let res = unsafe { GetOverlappedResult(self.pipe.0, &ov, &mut transferred, 1) };
                if res != 0 {
                    return Ok(transferred as usize);
                }
                let err = unsafe { GetLastError() };
                if matches!(
                    err,
                    ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED
                ) {
                    return Ok(0);
                }
                return Err(io::Error::from_raw_os_error(err as i32));
            }
            if matches!(
                err,
                ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_OPERATION_ABORTED
            ) {
                return Ok(0);
            }
            Err(io::Error::from_raw_os_error(err as i32))
        }
    }

    impl Write for PipeWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            unsafe {
                ResetEvent(self.event.0);
            }
            let mut ov = Overlapped {
                h_event: self.event.0,
                ..Default::default()
            };
            let len = buf.len().min(u32::MAX as usize) as u32;
            let ok = unsafe {
                WriteFile(
                    self.pipe.0,
                    buf.as_ptr(),
                    len,
                    std::ptr::null_mut(),
                    &mut ov,
                )
            };
            if ok != 0 {
                let mut transferred = 0u32;
                let res = unsafe { GetOverlappedResult(self.pipe.0, &ov, &mut transferred, 1) };
                if res != 0 {
                    return Ok(transferred as usize);
                }
                return Err(io::Error::last_os_error());
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                let mut transferred = 0u32;
                let res = unsafe { GetOverlappedResult(self.pipe.0, &ov, &mut transferred, 1) };
                if res != 0 {
                    return Ok(transferred as usize);
                }
                return Err(io::Error::last_os_error());
            }
            Err(io::Error::from_raw_os_error(err as i32))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(windows)]
fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = socket_path();
    let (mut from_app, mut to_app) = match win_pipe::connect(&path) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!(
                "keepassz-proxy: KeePassZ is not running or browser integration is disabled ({}: {err})",
                path.display()
            );
            return ExitCode::from(1);
        }
    };

    let hello = format!(
        "{{\"action\":\"keepassz-proxy-hello\",\"browser\":\"{}\",\"proxyVersion\":\"{}\"}}",
        json_escape(&detect_browser(&args)),
        env!("CARGO_PKG_VERSION")
    );
    if write_frame(&mut to_app, hello.as_bytes()).is_err() {
        return ExitCode::from(1);
    }

    // App → browser
    std::thread::spawn(move || {
        let mut out = io::stdout().lock();
        loop {
            match read_frame(&mut from_app) {
                Ok(Some(body)) => {
                    if write_frame(&mut out, &body).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    eprintln!("keepassz-proxy: pipe read error: {err}");
                    break;
                }
            }
        }
        std::process::exit(0);
    });

    // Browser → app
    let mut input = io::stdin().lock();
    loop {
        match read_frame(&mut input) {
            Ok(Some(body)) => {
                if let Err(err) = write_frame(&mut to_app, &body) {
                    eprintln!("keepassz-proxy: pipe write error: {err}");
                    break;
                }
            }
            Ok(None) => break,
            Err(err) => {
                eprintln!("keepassz-proxy: stdin read error: {err}");
                break;
            }
        }
    }
    to_app.shutdown();
    ExitCode::SUCCESS
}

#[cfg(not(any(unix, windows)))]
fn run() -> ExitCode {
    eprintln!("keepassz-proxy: this platform is not supported yet");
    ExitCode::from(1)
}

fn main() -> ExitCode {
    run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_roundtrip() {
        let mut buf = Vec::new();
        write_frame(&mut buf, b"{\"a\":1}").unwrap();
        assert_eq!(&buf[..4], &7u32.to_le_bytes());
        let mut cur = io::Cursor::new(buf);
        assert_eq!(read_frame(&mut cur).unwrap().unwrap(), b"{\"a\":1}");
        assert!(read_frame(&mut cur).unwrap().is_none());
    }

    #[test]
    fn labels_and_escaping() {
        assert_eq!(browser_label("chromium"), Some("Chromium"));
        assert_eq!(browser_label("firefox-bin"), Some("Firefox"));
        assert_eq!(browser_label("python3"), None);
        assert_eq!(json_escape("a\"b\\c"), "a\\\"b\\\\c");
    }
}
