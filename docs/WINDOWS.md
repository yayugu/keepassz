# Windows Development & Verification Guide

This document collects Windows-specific implementation details, `gpui-kit` / Win32 nuances, and automated GUI verification workflows for KeePassZ so future Windows tasks can be developed and verified quickly without rediscovering platform pitfalls.

## 1. Environment & Toolchain Notes

- **Cargo on `PATH` in non-interactive shells**: Fresh PowerShell sessions launched by tools/CI may not include `%USERPROFILE%\.cargo\bin`. Prepend it before invoking `cargo`:
  ```powershell
  $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
  ```
- **PowerShell 5.1 stderr handling**: `cargo` writes normal build progress to `stderr`. Under Windows PowerShell 5.1 with `$ErrorActionPreference = "Stop"` or `2>&1`, stderr lines turn into `NativeCommandError` exceptions. Wrap native tool invocations with `$ErrorActionPreference = "Continue"` and check `$LASTEXITCODE` explicitly (see `Invoke-Native` in [`scripts/win-verify.ps1`](../scripts/win-verify.ps1)).
- **PowerShell 5.1 UTF-8 BOM trap**: `Set-Content -Encoding UTF8` in Windows PowerShell 5.1 writes a UTF-8 BOM (`EF BB BF`). `serde_json::from_str` rejects the BOM, which makes `AppConfig::load()` silently fall back to defaults (e.g., `dark_mode: false`). Always write UTF-8 JSON without BOM:
  ```powershell
  $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
  [System.IO.File]::WriteAllText($path, $json, $utf8NoBom)
  ```
- **Console subsystem**: `crates/keepassz/src/main.rs` sets `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]` so release binaries launch without a console window while debug builds retain terminal logs.
- **Main-thread stack reserve (8 MiB)**: Windows defaults to a 1 MiB stack (`0x100000`) vs. 8 MiB on macOS/Linux. `crates/keepassz/build.rs` passes `/STACK:8388608` (MSVC) / `-Wl,--stack,8388608` (GNU) so unoptimized GPUI debug frames cannot overflow the main thread stack.
- **Fast local dev builds**: Workspace `[profile.dev.package.*]` compiles KDBX crypto (`keepass`, `rust-argon2`, `aes`, `rsa`, etc.) at `opt-level = 3`, so dev builds unlock vaults in ~35–50ms and incremental UI rebuilds take only a few seconds.

## 2. Sandboxed Testing (Isolating User Data)

Never run GUI experiments against the user's real `%APPDATA%\keepassz\config.json`, vaults, or browser native messaging manifests. KeePassZ supports full Windows sandboxing via environment variables:

| Environment Variable | Purpose on Windows |
| --- | --- |
| `APPDATA` | Redirects `AppConfig::default_path()` (`%APPDATA%\keepassz\config.json`). |
| `KEEPASSZ_BROWSER_HOME` | Overrides `LOCALAPPDATA` / `APPDATA` for browser manifest JSON directories. |
| `KEEPASSZ_BROWSER_REG_PREFIX` | Redirects HKCU native messaging registry keys (e.g. `Software\KeePassZDevSandbox`). |
| `KEEPASSZ_BROWSER_SOCKET` | Overrides the Named Pipe path (e.g. `\\.\pipe\keepassz-win-verify`). |
| `KEEPASSZ_AUTH_MOCK` | Debug-only Windows Hello mock: `allow`, `deny`, `cancel`, or `off`. |
| `KEEPASSZ_ICON_THEME` | Debug-only taskbar icon theme override: `light` or `dark` (otherwise reads `SystemUsesLightTheme`). |

For pure UI verification, also set `"browser_integration": false` in the sandbox `config.json`.

Generate a realistic synthetic KDBX4 fixture vault (includes Japanese entries, TOTP, credit card custom fields, tags, and groups):

```powershell
cargo run -p keepassz-core --example gen_fixture -- "$env:TEMP\keepassz-win-sandbox\fixture.kdbx" 60 demo1234
```

## 3. Integrated Frameless Titlebar Architecture

Implemented in [`crates/keepassz/src/window_chrome.rs`](../crates/keepassz/src/window_chrome.rs) and integrated across `main.rs`, `workspace.rs`, `unlock.rs`, and `settings_view.rs`.

### How `gpui-kit` / `gpui-pre-windows` Handles Frameless Windows

- Passing `TitlebarOptions { title: Some("KeePassZ".into()), appears_transparent: true, .. }` sets `hide_title_bar = true` in `gpui-pre-windows`:
  - `WM_NCCALCSIZE` removes the OS top titlebar while preserving Windows 11 DWM rounded corners, drop shadow, resize edges (`HTTOP` / `HTTOPLEFT` / `HTTOPRIGHT`), and maximized inset compensation.
  - **Keep `title: Some("KeePassZ".into())`**: `gpui_kit::component::TitleBar::title_bar_options()` sets `title: None`, which leaves the Windows Taskbar and Alt-Tab label blank. Use `window_chrome::titlebar_options()` instead.
- `InteractiveElement::window_control_area(...)` maps directly to Win32 `WM_NCHITTEST` return codes:
  - `WindowControlArea::Drag` -> `HTCAPTION` (`2`): native Aero Snap, drag-to-move, double-click maximize/restore, right-click Windows system menu.
  - `WindowControlArea::Min` -> `HTMINBUTTON` (`8`): native minimize.
  - `WindowControlArea::Max` -> `HTMAXBUTTON` (`9`): native maximize/restore + **Windows 11 Snap Layouts flyout on hover**.
  - `WindowControlArea::Close` -> `HTCLOSE` (`20`): native `WM_CLOSE`.

### Critical Hit-Testing & Layout Rules

1. **Never wrap interactive controls (`Button`, `Input`) inside `WindowControlArea::Drag`**:
   `gpui-component` `Button` calls `window.prevent_default()` on mouse-down rather than `cx.stop_propagation()`. In `gpui-pre-windows`, `handle_nc_mouse_down_msg` checks `!propagate` — if propagation isn't stopped, `DefWindowProcW` intercepts `WM_NCLBUTTONDOWN(HTCAPTION)` and turns button clicks into window drags. Apply `window_chrome::with_window_drag(...)` only to non-interactive title blocks and flex spacers.
2. **Do not attach `on_click` with `stop_propagation` to Windows caption buttons**:
   `gpui-pre-windows` handles `HTMINBUTTON` / `HTMAXBUTTON` / `HTCLOSE` natively across `WM_NCLBUTTONDOWN` and `WM_NCLBUTTONUP` while still forwarding mouse hover/active styling to GPUI.
3. **Root-level caption controls with `.occlude()`**:
   `window_chrome::render_window_controls` renders at the root (`KeePassZRoot`, top-right, `46px × 3 = 138px`, `51px` tall — stopping 1px above the `52px` header bottom border) after screens, modals, and the twin vault-door reveal animation. `.occlude()` ensures underlying drag spacers or modal backdrops cannot hijack caption button hit-tests.
4. **Header reserve & state subscriptions**:
   - Every screen's `52px` (`TOP_BAR_HEIGHT`) top bar includes `window_chrome::trailing_controls_reserve(...)` so buttons never collide with the caption controls.
   - `KeePassZRoot` subscribes to `observe_window_activation` and `observe_window_bounds` so inactive-window icon dimming and the Maximize (`□`) / Restore (`❐`) glyph update immediately.
5. **Cross-platform safety**:
   `INTEGRATED_CHROME` is `cfg!(target_os = "windows")` (`const bool`), so Linux and macOS keep their native chrome unchanged while the compiler still type-checks the entire `window_chrome` module on every OS.

## 4. Automated Visual & Hit-Test Verification Script

Use [`scripts/win-verify.ps1`](../scripts/win-verify.ps1) to build, launch in an isolated sandbox, verify `WM_NCHITTEST` regions, and capture PNG screenshots of every major screen in both Dark and Light themes:

```powershell
# Build + verify Dark & Light themes across QuickUnlock, Setup, Workspace, Close hover, Settings, and Maximized
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Build -Theme both -Mode all

# Quick single-theme pass without rebuilding, saving to a custom folder
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Theme dark -Mode quick -OutDir .dev\shots
```

Screenshots default to `.dev\win-shots\` (git-ignored).

### Win32 GUI Automation Findings Built Into `scripts/win-verify.ps1`

- **Capturing GPUI DirectComposition windows**: GPUI sets `WS_EX_NOREDIRECTIONBITMAP` on Windows HWNDs. Classic `BitBlt` captures black, and `Graphics.CopyFromScreen` throws `Win32Exception: The handle is invalid` in background/non-interactive/locked sessions. Use `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT = 0x2)` and crop invisible DWM shadow margins with `DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS = 9)`.
- **Finding the window handle**: `.NET Process.MainWindowHandle` can remain `0` for custom GPUI window classes. Enumerate top-level windows with `EnumWindows` + `GetWindowThreadProcessId` + `IsWindowVisible`.
- **High-DPI coordinate scaling**: Windows displays commonly run at 125%–200% scaling (e.g. 175% renders a `1200×760` logical window at `2100×1330` physical pixels). Always call `SetProcessDpiAwareness(2)` and multiply logical coordinates by `GetDpiForWindow(hwnd) / 96.0`.
- **Driving UI input reliably**: `System.Windows.Forms.SendKeys` / global `SendInput` fails with `Access is denied` in restricted sessions. Sending `WM_MOUSEMOVE`, `WM_LBUTTONDOWN` / `WM_LBUTTONUP`, `WM_CHAR`, and `WM_KEYDOWN` / `WM_KEYUP` directly to the child process's `HWND` via `SendMessage` / `PostMessage` works reliably without elevated desktop input privileges.
- **Querying `WM_NCHITTEST` accurately**: GPUI's `on_hit_test_window_control` inspects `window.mouse_hit_test`, which is refreshed on `WM_MOUSEMOVE`. Send `WM_MOUSEMOVE(clientX, clientY)` to the `HWND` immediately before sending `WM_NCHITTEST(screenX, screenY)`.

## 5. Common Verification Commands

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"

# Core & workspace unit/integration tests
cargo test --workspace

# Lint check across all crates & targets
cargo clippy --workspace --all-targets

# Manual Windows Hello probe on the current machine
cargo run -p keepassz-auth --example auth_probe

# End-to-end sandboxed GUI & hit-test visual verification
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Build -Theme both -Mode all
```

## 6. Known Windows Follow-Ups

- **App theme vs. DWM outer frame**: `gpui-pre-windows` configures `DWMWA_USE_IMMERSIVE_DARK_MODE` from the OS theme at window creation; syncing it dynamically when toggling KeePassZ's theme independently of Windows OS mode is optional polish.
- **Application icon & packaging**: `crates/keepassz/build.rs` embeds `keepassz-light.ico` (resource ID `1`, default executable/pinned icon) and `keepassz-dark.ico` (resource ID `2`) into `keepassz.exe`, and `crates/keepassz/src/app_icon.rs` switches the live `HWND` icon via `WM_SETICON` based on `SystemUsesLightTheme` (reacting to `observe_window_appearance`). Future work: building an MSIX/NSIS installer with `altform-lightunplated` / `altform-unplated` assets.
- **Windows Hello foreground & cursor positioning**: Implemented in `crates/keepassz-auth/src/windows.rs` via a transient invisible `WS_EX_TOPMOST` anchor `HWND` passed to `IUserConsentVerifierInterop::RequestVerificationForWindowAsync`, plus initial-appearance detection of `Credential Dialog Xaml Host` to place the cursor horizontally centered and ~70% down from the top (over the PIN input / Face-PIN switcher / Cancel area), clamped to the active monitor's work area, and bring the dialog to the foreground regardless of KeePassZ's window state (including browser-extension Passkey prompts).
