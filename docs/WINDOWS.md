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
| `LOCALAPPDATA` | Redirects Quick Unlock's saved master password (`%LOCALAPPDATA%\keepassz\quick-unlock.json`, written when **Keep after restart** is on). |
| `KEEPASSZ_BROWSER_REG_PREFIX` | Redirects HKCU native messaging registry keys (e.g. `Software\KeePassZDevSandbox`). |
| `KEEPASSZ_BROWSER_HOME` | Overrides `LOCALAPPDATA` / `APPDATA` for browser manifest JSON directories. |
| `KEEPASSZ_BROWSER_SOCKET` | Overrides the Named Pipe path (e.g. `\\.\pipe\keepassz-win-verify`). |
| `KEEPASSZ_AUTH_MOCK` | Debug-only Windows Hello mock (`allow` \| `deny` \| `cancel` \| `off`). Also mocks the Windows Hello key behind **Keep after restart**, so the real per-user credential `KeePassZ Quick Unlock` is never touched. Pair with `KEEPASSZ_AUTH_MOCK_METHOD=windows-hello` to show the Windows labels. |
| `KEEPASSZ_AUTH_MOCK_KEY` | Debug-only: `lost` makes opening the saved master password fail as if Windows Hello or the TPM had been reset. |
| `KEEPASSZ_ICON_THEME` | Debug-only taskbar icon override (`light` \| `dark`; otherwise reads `SystemUsesLightTheme`). |

For pure UI tests, set `"browser_integration": false` in the sandbox `config.json`. See `crates/keepassz/src/debug_launch.rs` for `KEEPASSZ_DEBUG_*` auto-unlock / view overrides.

## 3. Win32 Frameless Titlebar Constraints

Implementation lives in [`crates/keepassz/src/window_chrome.rs`](../crates/keepassz/src/window_chrome.rs). Keep these Win32 invariants when editing headers or windows:

- **Keep `title: Some("KeePassZ".into())`**: Always use `window_chrome::titlebar_options()`. `gpui_kit::component::TitleBar::title_bar_options()` sets `title: None`, leaving the Taskbar and Alt-Tab label blank.
- **Never wrap interactive controls (`Button`, `Input`) inside `WindowControlArea::Drag`**: `gpui-component` buttons call `window.prevent_default()` instead of `cx.stop_propagation()`, so `WM_NCLBUTTONDOWN(HTCAPTION)` turns clicks into window drags. Apply `window_chrome::with_window_drag(...)` only to spacers and non-interactive title blocks.
- **Do not attach `on_click` + `stop_propagation` to Windows caption buttons**: `gpui-pre-windows` handles `HTMINBUTTON` / `HTMAXBUTTON` / `HTCLOSE` natively (including Windows 11 Snap Layouts).

## 4. Verification Commands

```powershell
# Full sandboxed build, WM_NCHITTEST check, and Light/Dark screenshots (.dev\win-shots\)
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Build -Theme both -Mode all

# Quick single-theme pass without rebuilding
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Theme dark -Mode quick

# Manual Windows Hello probe on the current machine
cargo run -p keepassz-auth --example auth_probe

# Keep after restart: create the Windows Hello key, seal a test secret, open it again
cargo run -p keepassz-auth --example auth_probe persist
# ...and delete that key (the per-user credential "KeePassZ Quick Unlock")
cargo run -p keepassz-auth --example auth_probe forget
```

## 5. Quick Unlock: Keep after restart

Settings → Security → **Unlock with Windows Hello** needs TPM 2.0 and Windows Hello (PIN, face, or fingerprint) together; both are checked as one condition (`keepassz_auth::windows::availability`: UserConsentVerifier, `KeyCredentialManager::IsSupportedAsync`, and `Tbsi_GetDeviceInfo` reporting TPM 2.0). Without them the whole item is disabled with a fixed explanation.

**Keep after restart** (on by default) saves the master password of the one vault last unlocked, so Windows Hello also works right after launch. Implementation: [`keepassz_auth::persist`](../crates/keepassz-auth/src/persist.rs) and [`quick_unlock_store`](../crates/keepassz/src/quick_unlock_store.rs).

- A Windows Hello key (`KeyCredentialManager`, RSA-2048 in the TPM) signs a random 32-byte challenge. SHA-256 of that signature wraps an X25519 secret key; the master password is sealed to the matching public key, so re-saving it after a password change needs no prompt.
- The key is created lazily, on the first Windows Hello unlock after Keep after restart is turned on. Turning Quick Unlock or Keep after restart off deletes the file and the key.
- If Windows Hello or the TPM was reset (`KeyCredentialStatus::NotFound`), KeePassZ forgets the saved password and asks for the master password once.
