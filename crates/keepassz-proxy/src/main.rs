//! `keepassz-proxy` — native messaging host for the KeePassXC-Browser extension.
//!
//! The browser spawns this process (via the `org.keepassxc.keepassxc_browser` host manifest)
//! and talks length-prefixed JSON over stdin/stdout. We relay those frames unchanged to the
//! running KeePassZ app over a Unix domain socket, and relay replies (plus unsolicited
//! `database-locked`/`database-unlocked` broadcasts) back. All protocol logic, encryption,
//! and user prompts live in the app; this binary is a dependency-free byte pump.
//!
//! Exits non-zero immediately when KeePassZ is not running unless the first frame from the
//! extension explicitly asks to launch the app (`kpz-launch-app`).

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

/// Must match `keepassz_core::browser::server::{SOCKET_NAME, socket_path}`.
const SOCKET_NAME: &str = "org.keepassz.KeePassZ.BrowserServer";
#[cfg(not(any(windows, target_os = "macos")))]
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
    #[cfg(target_os = "macos")]
    {
        if let Some(tmpdir) = std::env::var_os("TMPDIR").filter(|p| !p.is_empty()) {
            return PathBuf::from(tmpdir).join(SOCKET_NAME);
        }
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        std::env::temp_dir()
            .join(format!("keepassz-{user}"))
            .join(SOCKET_NAME)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()) {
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

fn is_launch_app_frame(body: &[u8]) -> bool {
    let Ok(s) = std::str::from_utf8(body) else {
        return false;
    };
    let compact: String = s.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    compact.contains("\"action\":\"kpz-launch-app\"")
}

fn app_binary_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let name = if cfg!(windows) {
        "keepassz.exe"
    } else {
        "keepassz"
    };
    let candidate = exe.parent()?.join(name);
    candidate.is_file().then_some(candidate)
}

fn spawn_keepassz_detached() -> io::Result<()> {
    let bin = app_binary_path().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "KeePassZ executable not found next to keepassz-proxy",
        )
    })?;
    let mut cmd = Command::new(bin);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn().map(|_| ())
}

fn send_launch_reply(launched: bool, error: Option<&str>) {
    let msg = match error {
        Some(err) => format!(
            "{{\"action\":\"kpz-launch-app\",\"launched\":{launched},\"error\":\"{}\"}}",
            json_escape(err)
        ),
        None => format!("{{\"action\":\"kpz-launch-app\",\"launched\":{launched}}}"),
    };
    let mut out = io::stdout().lock();
    let _ = write_frame(&mut out, msg.as_bytes());
}

const LAUNCH_WAIT_TIMEOUT: Duration = Duration::from_secs(6);
const LAUNCH_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Map a process name to a friendly browser label.
fn browser_label(comm: &str) -> Option<&'static str> {
    let c = comm.to_ascii_lowercase();
    let table: [(&str, &str); 14] = [
        ("librewolf", "LibreWolf"),
        ("firefox", "Firefox"),
        ("floorp", "Floorp"),
        ("zen", "Zen"),
        ("brave", "Brave"),
        ("vivaldi", "Vivaldi"),
        ("msedge", "Microsoft Edge"),
        ("microsoft-edge", "Microsoft Edge"),
        ("microsoft edge", "Microsoft Edge"),
        ("chromium", "Chromium"),
        ("google-chrome", "Google Chrome"),
        ("google chrome", "Google Chrome"),
        ("chrome", "Google Chrome"),
        ("thorium", "Thorium"),
    ];
    table
        .iter()
        .find(|(needle, _)| c.contains(needle))
        .map(|(_, label)| *label)
}

/// The extension that launched us, as the browser reports it: Chromium passes the caller
/// origin (`chrome-extension://<id>/`, plus `--parent-window=` on Windows), Firefox the
/// manifest path followed by the add-on id.
fn caller_extension(args: &[String]) -> String {
    if let Some(origin) = args.iter().find(|a| a.starts_with("chrome-extension://")) {
        return origin.clone();
    }
    match args {
        [manifest, id, ..] if manifest.to_ascii_lowercase().ends_with(".json") => id.clone(),
        _ => String::new(),
    }
}

fn hello_frame(args: &[String]) -> String {
    format!(
        "{{\"action\":\"keepassz-proxy-hello\",\"browser\":\"{}\",\"extension\":\"{}\",\"proxyVersion\":\"{}\"}}",
        json_escape(&detect_browser(args)),
        json_escape(&caller_extension(args)),
        env!("CARGO_PKG_VERSION")
    )
}

/// Best-effort name of the browser that spawned us (walks up the process tree on Linux/macOS/Windows).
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
    #[cfg(target_os = "macos")]
    {
        if let Some(label) = mac_proc::detect_parent_browser() {
            return label.to_string();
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

#[cfg(target_os = "macos")]
mod mac_proc {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::mem::{MaybeUninit, size_of};

    use super::browser_label;

    const PROC_PIDTBSDINFO: c_int = 3;
    const MAXCOMLEN: usize = 16;

    /// Matches `struct proc_bsdinfo` in `<sys/proc_info.h>`.
    #[repr(C)]
    struct ProcBsdInfo {
        pbi_flags: u32,
        pbi_status: u32,
        pbi_xstatus: u32,
        pbi_pid: u32,
        pbi_ppid: u32,
        pbi_uid: u32,
        pbi_gid: u32,
        pbi_ruid: u32,
        pbi_rgid: u32,
        pbi_svuid: u32,
        pbi_svgid: u32,
        rfu_1: u32,
        pbi_comm: [c_char; MAXCOMLEN],
        pbi_name: [c_char; 2 * MAXCOMLEN],
        pbi_nfiles: u32,
        pbi_pgid: u32,
        pbi_pjobc: u32,
        e_tdev: u32,
        e_tpgid: u32,
        pbi_nice: i32,
        pbi_start_tvsec: u64,
        pbi_start_tvusec: u64,
    }

    unsafe extern "C" {
        fn proc_pidinfo(
            pid: c_int,
            flavor: c_int,
            arg: u64,
            buffer: *mut c_void,
            buffersize: c_int,
        ) -> c_int;
    }

    fn c_buf_str(buf: &[c_char]) -> &str {
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) };
        std::str::from_utf8(bytes).unwrap_or_else(|_| {
            // Fallback for any non-UTF-8 byte; NUL-safe because we bounded by `len`.
            let _ = CStr::from_bytes_until_nul;
            ""
        })
    }

    pub(super) fn detect_parent_browser() -> Option<&'static str> {
        let mut pid = std::process::id() as c_int;
        for _ in 0..8 {
            let mut info = MaybeUninit::<ProcBsdInfo>::zeroed();
            let sz = size_of::<ProcBsdInfo>() as c_int;
            let got = unsafe {
                proc_pidinfo(
                    pid,
                    PROC_PIDTBSDINFO,
                    0,
                    info.as_mut_ptr().cast::<c_void>(),
                    sz,
                )
            };
            if got != sz {
                break;
            }
            let info = unsafe { info.assume_init() };
            let name = c_buf_str(&info.pbi_name);
            if !name.is_empty()
                && let Some(label) = browser_label(name)
            {
                return Some(label);
            }
            let comm = c_buf_str(&info.pbi_comm);
            if !comm.is_empty()
                && let Some(label) = browser_label(comm)
            {
                return Some(label);
            }
            let ppid = info.pbi_ppid as c_int;
            if ppid <= 1 || ppid == pid {
                break;
            }
            pid = ppid;
        }
        None
    }
}

#[cfg(unix)]
fn connect_unix_with_optional_launch(
    path: &std::path::Path,
) -> Result<(std::os::unix::net::UnixStream, Option<Vec<u8>>), ExitCode> {
    use std::os::unix::net::UnixStream;

    if let Ok(s) = UnixStream::connect(path) {
        return Ok((s, None));
    }
    let mut input = io::stdin().lock();
    let Ok(Some(first_frame)) = read_frame(&mut input) else {
        return Err(ExitCode::from(1));
    };
    if !is_launch_app_frame(&first_frame) {
        eprintln!(
            "keepassz-proxy: KeePassZ is not running or browser integration is disabled ({})",
            path.display()
        );
        return Err(ExitCode::from(1));
    }
    if let Err(err) = spawn_keepassz_detached() {
        send_launch_reply(false, Some(&err.to_string()));
        return Err(ExitCode::from(1));
    }
    let deadline = Instant::now() + LAUNCH_WAIT_TIMEOUT;
    loop {
        if let Ok(s) = UnixStream::connect(path) {
            return Ok((s, Some(first_frame)));
        }
        if Instant::now() >= deadline {
            send_launch_reply(false, Some("Timed out waiting for KeePassZ browser server"));
            return Err(ExitCode::from(1));
        }
        std::thread::sleep(LAUNCH_POLL_INTERVAL);
    }
}

#[cfg(unix)]
fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = socket_path();
    let (mut stream, consumed_launch) = match connect_unix_with_optional_launch(&path) {
        Ok(pair) => pair,
        Err(code) => return code,
    };

    let hello = hello_frame(&args);
    if write_frame(&mut stream, hello.as_bytes()).is_err() {
        return ExitCode::from(1);
    }
    if consumed_launch.is_some() {
        send_launch_reply(true, None);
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
        if consumed_launch.is_none() && is_launch_app_frame(&body) {
            send_launch_reply(true, None);
            continue;
        }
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
fn connect_windows_with_optional_launch(
    path: &std::path::Path,
) -> Result<(win_pipe::PipeReader, win_pipe::PipeWriter, bool), ExitCode> {
    if let Ok(pair) = win_pipe::connect(path) {
        return Ok((pair.0, pair.1, false));
    }
    let mut input = io::stdin().lock();
    let Ok(Some(first_frame)) = read_frame(&mut input) else {
        return Err(ExitCode::from(1));
    };
    if !is_launch_app_frame(&first_frame) {
        eprintln!(
            "keepassz-proxy: KeePassZ is not running or browser integration is disabled ({})",
            path.display()
        );
        return Err(ExitCode::from(1));
    }
    if let Err(err) = spawn_keepassz_detached() {
        send_launch_reply(false, Some(&err.to_string()));
        return Err(ExitCode::from(1));
    }
    let deadline = Instant::now() + LAUNCH_WAIT_TIMEOUT;
    loop {
        if let Ok(pair) = win_pipe::connect(path) {
            return Ok((pair.0, pair.1, true));
        }
        if Instant::now() >= deadline {
            send_launch_reply(false, Some("Timed out waiting for KeePassZ browser server"));
            return Err(ExitCode::from(1));
        }
        std::thread::sleep(LAUNCH_POLL_INTERVAL);
    }
}

#[cfg(windows)]
fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = socket_path();
    let (mut from_app, mut to_app, consumed_launch) =
        match connect_windows_with_optional_launch(&path) {
            Ok(res) => res,
            Err(code) => return code,
        };

    let hello = hello_frame(&args);
    if write_frame(&mut to_app, hello.as_bytes()).is_err() {
        return ExitCode::from(1);
    }
    if consumed_launch {
        send_launch_reply(true, None);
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
                if !consumed_launch && is_launch_app_frame(&body) {
                    send_launch_reply(true, None);
                    continue;
                }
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

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn caller_extension_from_browser_args() {
        assert_eq!(
            caller_extension(&strings(&["chrome-extension://abcdefghijklmnop/"])),
            "chrome-extension://abcdefghijklmnop/"
        );
        assert_eq!(
            caller_extension(&strings(&[
                "chrome-extension://abcdefghijklmnop/",
                "--parent-window=0"
            ])),
            "chrome-extension://abcdefghijklmnop/"
        );
        assert_eq!(
            caller_extension(&strings(&[
                "/home/u/.mozilla/native-messaging-hosts/org.keepassz.keepassz_browser.json",
                "keepassz-browser@keepassz.org"
            ])),
            "keepassz-browser@keepassz.org"
        );
        assert_eq!(caller_extension(&[]), "");
    }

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
        assert_eq!(browser_label("Google Chrome"), Some("Google Chrome"));
        assert_eq!(browser_label("Microsoft Edge"), Some("Microsoft Edge"));
        assert_eq!(browser_label("Brave Browser"), Some("Brave"));
        assert_eq!(browser_label("python3"), None);
        assert_eq!(json_escape("a\"b\\c"), "a\\\"b\\\\c");
    }

    #[test]
    fn detects_launch_app_frame() {
        assert!(is_launch_app_frame(br#"{"action":"kpz-launch-app"}"#));
        assert!(is_launch_app_frame(br#"{ "action" : "kpz-launch-app" }"#));
        assert!(!is_launch_app_frame(br#"{"action":"change-public-keys"}"#));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_socket_path_fits_sun_path_limit() {
        // macOS sockaddr_un.sun_path is 104 bytes including the trailing NUL.
        let path = socket_path();
        assert!(
            path.as_os_str().len() < 104,
            "socket path too long for macOS sun_path: {} ({} bytes)",
            path.display(),
            path.as_os_str().len()
        );
    }
}
