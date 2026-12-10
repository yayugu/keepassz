use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=locales");
    if let Ok(entries) = fs::read_dir("locales") {
        for entry in entries.flatten() {
            println!("cargo:rerun-if-changed={}", entry.path().display());
        }
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icons_dir = manifest_dir.join("../../data/icons/windows");
    let light_ico = icons_dir.join("keepassz-light.ico");
    let dark_ico = icons_dir.join("keepassz-dark.ico");

    println!("cargo:rerun-if-changed={}", light_ico.display());
    println!("cargo:rerun-if-changed={}", dark_ico.display());

    assert!(
        light_ico.is_file(),
        "Missing Windows light icon: {}",
        light_ico.display()
    );
    assert!(
        dark_ico.is_file(),
        "Missing Windows dark icon: {}",
        dark_ico.display()
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let rc_path = out_dir.join("keepassz_icons.rc");
    let res_path = out_dir.join("keepassz_icons.res");

    let light_rc = rc_escape_path(&light_ico);
    let dark_rc = rc_escape_path(&dark_ico);
    // Resource ID 1 is the default executable & GPUI window-class icon (Light palette, legible
    // on both light and dark backgrounds when unlaunched). Resource ID 2 is the Dark taskbar
    // variant applied at runtime via WM_SETICON when SystemUsesLightTheme == 0.
    let rc_content = format!("1 ICON \"{light_rc}\"\n2 ICON \"{dark_rc}\"\n");
    fs::write(&rc_path, rc_content).expect("failed to write keepassz_icons.rc");

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "gnu" {
        compile_with_windres(&rc_path, &res_path);
        // Match macOS/Linux's 8 MiB default main-thread stack (Windows defaults to 1 MiB,
        // which unoptimized GPUI render/layout trees can overflow in debug builds).
        println!("cargo:rustc-link-arg=-Wl,--stack,8388608");
    } else {
        compile_with_windows_rc(&rc_path, &res_path);
        // Match macOS/Linux's 8 MiB default main-thread stack (Windows defaults to 1 MiB,
        // which unoptimized GPUI render/layout trees can overflow in debug builds).
        println!("cargo:rustc-link-arg=/STACK:8388608");
        // Skip PDB emission in `dev` builds (`[profile.dev] debug = 0`) so incremental
        // `cargo run` does not spend link time merging std/runtime debug info into a PDB.
        if env::var("PROFILE").as_deref() == Ok("debug") {
            println!("cargo:rustc-link-arg=/DEBUG:NONE");
        }
    }

    println!("cargo:rustc-link-arg-bin=keepassz={}", res_path.display());
}

fn rc_escape_path(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy();
    let trimmed = s.strip_prefix(r"\\?\").unwrap_or(&s);
    trimmed.replace('\\', "/")
}

fn compile_with_windows_rc(rc_path: &Path, res_path: &Path) {
    let rc_exe = find_windows_sdk_rc().unwrap_or_else(|| PathBuf::from("rc.exe"));
    let status = Command::new(&rc_exe)
        .args(["/nologo", "/fo"])
        .arg(res_path)
        .arg(rc_path)
        .status()
        .unwrap_or_else(|err| panic!("failed to run {}: {err}", rc_exe.display()));
    assert!(
        status.success(),
        "Windows resource compiler {} failed with status {status}",
        rc_exe.display()
    );
}

fn compile_with_windres(rc_path: &Path, res_path: &Path) {
    let status = Command::new("windres")
        .arg(rc_path)
        .args(["-O", "coff", "-o"])
        .arg(res_path)
        .status()
        .expect("failed to run windres");
    assert!(status.success(), "windres failed with status {status}");
}

/// Prefer the newest Microsoft Windows SDK `rc.exe` over PATH so third-party tools
/// (e.g. Borland/Embarcadero `rc.exe`) cannot shadow the MSVC resource compiler.
fn find_windows_sdk_rc() -> Option<PathBuf> {
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    let mut roots = Vec::new();
    if let Ok(sdk) = env::var("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk).join("bin"));
    }
    if let Ok(pf86) = env::var("ProgramFiles(x86)") {
        roots.push(PathBuf::from(pf86).join(r"Windows Kits\10\bin"));
    }
    if let Ok(pf) = env::var("ProgramFiles") {
        roots.push(PathBuf::from(pf).join(r"Windows Kits\10\bin"));
    }

    let mut candidates = Vec::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.path().join(arch).join("rc.exe");
            if candidate.is_file() {
                candidates.push(candidate);
            }
        }
    }
    candidates.sort();
    candidates.pop()
}
