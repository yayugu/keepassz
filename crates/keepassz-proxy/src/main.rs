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
const APP_DIR: &str = "org.keepassz.KeePassZ";
const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

fn socket_path() -> PathBuf {
    if let Some(p) = std::env::var_os("KEEPASSZ_BROWSER_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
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

/// Best-effort name of the browser that spawned us (walks up the process tree on Linux).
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

#[cfg(not(unix))]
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
