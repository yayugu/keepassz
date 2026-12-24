# Core & Platform Notes

## Core Invariants

- **`keepassz-core`**: Must stay free of `gpui-kit` so core/sync tests run without GPU/windowing dependencies.
- **`keepassz-proxy`**: **Must depend only on `std`** (zero third-party crates) because browsers spawn it per extension connection.
- **KDF policy**: New and upgraded vaults use Argon2id 32 MiB / 3 passes / 2 lanes — 32 MiB fits iOS AutoFill memory limits in KeePassium / Strongbox. Keep existing KDBX 4.1 KDFs.
- **`CustomData` binary trap**: `keepass-rs` parses base64-looking `CustomData` values (e.g. `"true"`, keys) as binary. Always read via `custom_data_str`.

## Windows

- **PowerShell 5.1 pitfalls**:
  - Prepend `"$env:USERPROFILE\.cargo\bin"` to `$env:PATH` if `cargo` is missing in non-interactive shells.
  - `cargo` writes progress to `stderr`, throwing `NativeCommandError` under `$ErrorActionPreference = "Stop"`. Set `"Continue"` around native commands and check `$LASTEXITCODE`.
  - `Set-Content -Encoding UTF8` writes a BOM that `serde_json` rejects (silent fallback to defaults). Write JSON with `[System.IO.File]::WriteAllText($path, $json, [System.Text.UTF8Encoding]::new($false))`.
- **Sandboxed testing**: Isolate from `%APPDATA%\keepassz\config.json` and HKCU browser keys via `APPDATA`, `KEEPASSZ_BROWSER_REG_PREFIX`, `KEEPASSZ_BROWSER_HOME`, and `KEEPASSZ_BROWSER_SOCKET` (set `"browser_integration": false` for pure UI tests).
- **Verification**:
  ```powershell
  powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\win-verify.ps1 -Build -Theme both -Mode all
  ```

## macOS

- **Sandboxed testing**: Isolate from `~/Library/Application Support/KeePassZ/` and browser manifests via `XDG_CONFIG_HOME`, `KEEPASSZ_BROWSER_HOME`, `KEEPASSZ_BROWSER_SOCKET`, and `KEEPASSZ_INSTANCE_SOCKET` (set `"browser_integration": false` for pure UI tests).
- **Commands**:
  ```bash
  scripts/run-macos-app.sh                                     # build, sign, launch dev .app
  scripts/build-macos-app.sh target/release target/dist        # package .app + .dmg
  scripts/macos-verify.sh --build --theme both                 # sandboxed Light/Dark verification
  ```
