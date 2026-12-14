# Windows Development & Verification

Windows-specific pitfalls, sandboxing, and verification commands for KeePassZ.

## 1. PowerShell 5.1 Pitfalls

- **Non-interactive `PATH`**: Prepend `"$env:USERPROFILE\.cargo\bin"` to `$env:PATH` if `cargo` is missing.
- **`stderr` handling**: `cargo` writes progress to `stderr`, which throws `NativeCommandError` under `$ErrorActionPreference = "Stop"`. Switch to `"Continue"` around native commands and check `$LASTEXITCODE` explicitly.
- **UTF-8 BOM trap**: `Set-Content -Encoding UTF8` writes a BOM (`EF BB BF`) that `serde_json` rejects, causing `AppConfig::load()` to silently fall back to defaults. Always write JSON without BOM:
  ```powershell
  [System.IO.File]::WriteAllText($path, $json, [System.Text.UTF8Encoding]::new($false))
  ```

## 2. Sandboxed Testing

Never test against the user's real `%APPDATA%\keepassz\config.json`, vaults, or browser registry keys. Isolate runs with:

| Variable | Effect on Windows |
| --- | --- |
| `APPDATA` | Redirects `AppConfig::default_path()` (`%APPDATA%\keepassz\config.json`) and single-instance IPC derivation. |
| `KEEPASSZ_BROWSER_REG_PREFIX` | Redirects HKCU native messaging registry keys (e.g. `Software\KeePassZDevSandbox`). |
| `KEEPASSZ_BROWSER_HOME` | Overrides `LOCALAPPDATA` / `APPDATA` for browser manifest JSON directories. |
| `KEEPASSZ_BROWSER_SOCKET` | Overrides the Named Pipe path (e.g. `\\.\pipe\keepassz-win-verify`). |
| `KEEPASSZ_AUTH_MOCK` | Debug-only Windows Hello mock (`allow` \| `deny` \| `cancel` \| `off`). |
| `KEEPASSZ_ICON_THEME` | Debug-only taskbar icon override (`light` \| `dark`; otherwise reads `SystemUsesLightTheme`). |

For pure UI tests, set `"browser_integration": false` in the sandbox `config.json`. See `crates/keepassz/src/debug_launch.rs` for `KEEPASSZ_DEBUG_*` auto-unlock / view overrides.

## 3. Win32 Frameless Titlebar Constraints

Implementation lives in [`crates/keepassz/src/window_chrome.rs`](../crates/keepassz/src/window_chrome.rs). Keep these Win32 invariants when editing headers or windows:

- **Keep `title: Some("KeePassZ".into())`**: Always use `window_chrome::titlebar_options()`. `gpui_kit::component::TitleBar::title_bar_options()` sets `title: None`, leaving the Taskbar and Alt-Tab label blank.
- **Never wrap interactive controls (`Button`, `Input`) inside `WindowControlArea::Drag`**: `gpui-component` buttons call `window.prevent_default()` instead of `cx.stop_propagation()`, so `WM_NCLBUTTONDOWN(HTCAPTION)` turns clicks into window drags. Apply `window_chrome::with_window_drag(...)` only to spacers and non-interactive title blocks.
- **Do not attach `on_click` + `stop_propagation` to Windows caption buttons**: `gpui_platform_windows` handles `HTMINBUTTON` / `HTMAXBUTTON` / `HTCLOSE` natively (including Windows 11 Snap Layouts).

## 4. Verification Commands

```powershell
# Full sandboxed build, WM_NCHITTEST check, and Light/Dark screenshots (.dev\win-shots\)
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Build -Theme both -Mode all

# Quick single-theme pass without rebuilding
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Theme dark -Mode quick

# Manual Windows Hello probe on the current machine
cargo run -p keepassz-auth --example auth_probe
```
