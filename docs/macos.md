# macOS Development & Verification

macOS-specific architecture, sandboxing, packaging, and verification commands for KeePassZ.

## 1. Sandboxed Testing

Never test against the user's real `~/Library/Application Support/KeePassZ/config.json`, vaults, or browser manifests under `~/Library/Application Support/`. Isolate runs with:

| Variable | Effect on macOS |
| --- | --- |
| `XDG_CONFIG_HOME` | Redirects `AppConfig::default_path()` (`$XDG_CONFIG_HOME/keepassz/config.json`) and single-instance socket derivation. |
| `KEEPASSZ_BROWSER_HOME` | Overrides `$HOME` for `~/Library/Application Support/.../NativeMessagingHosts/` browser detection and manifests. |
| `KEEPASSZ_BROWSER_SOCKET` | Overrides the browser IPC Unix socket path (default: `$TMPDIR/org.keepassz.KeePassZ.BrowserServer`). |
| `KEEPASSZ_INSTANCE_SOCKET` | Overrides the single-instance Unix socket path (default: `$TMPDIR/keepassz-<hash>.sock`). |
| `KEEPASSZ_AUTH_MOCK` | Debug-only LocalAuthentication mock (`allow` \| `deny` \| `cancel` \| `off`). |
| `KEEPASSZ_TRAY_MOCK` | Debug-only menu bar tray mock (`off` simulates unavailable tray). |

For pure UI runs, set `"browser_integration": false` in the sandbox `config.json`. See `crates/keepassz/src/debug_launch.rs` for `KEEPASSZ_DEBUG_*` auto-unlock / view overrides.

## 2. macOS-Specific Invariants

- **Integrated transparent titlebar, appearance sync & traffic lights**: Implemented in [`crates/keepassz/src/window_chrome.rs`](../crates/keepassz/src/window_chrome.rs) and [`crates/keepassz/src/theme.rs`](../crates/keepassz/src/theme.rs).
  - Always pass `app_owns_titlebar_drag: window_chrome::app_owns_titlebar_drag()` (`true` on macOS) so AppKit does not hijack header button clicks or double-handle titlebar double-clicks.
  - Keep `traffic_light_position: None` so AppKit places traffic lights at their native corner-concentric position (`(9, 9)` on macOS 27 Tahoe) and renders them natively. Every screen uses `window_chrome::leading_controls_top_strip(window, cx)` (shared with Linux left-aligned CSD layouts) so leading navigation (`KeePassZ`, `Back to Vault`, `Back to Unlock`) sits cleanly on the row below.
  - Modal and popover headers use `window_chrome::closable_header(cx, title, close_btn)` so close (`×`) buttons sit on the left on macOS (and left-close Linux desktops).
  - Always sync `cx.set_window_appearance(...)` (`None` for `System`, `Some(Light|Dark)` for explicit overrides) so native Liquid Glass traffic lights, window borders, and dialogs match KeePassZ's active theme. Because `NSApplication.appearance` may be overridden, menu bar tray detection (`tray/macos.rs`) and Dark Dock icon detection (`app_icon.rs`) read the OS setting from `NSUserDefaults` (`AppleInterfaceStyle`), never `NSApp.effectiveAppearance`.
  - Dock visibility follows window visibility via `app_icon::set_dock_visible`: closing the window with menu-bar mode enabled switches `NSApplicationActivationPolicy` to `Accessory` (menu bar only); reopening switches back to `Regular`.
  - Apply `window_chrome::with_window_drag(...)` only to spacers and non-interactive title blocks, never wrapping `Button` or `Input`.
- **Unix socket `sun_path` limit (104 bytes)**: macOS `$TMPDIR` (`/var/folders/.../T/`) is already ~49 bytes and `0700` per-user. Keep socket paths directly inside `$TMPDIR` without extra `keepassz-$USER` nesting so long usernames never overflow `sockaddr_un.sun_path`.
- **Clipboard hygiene**: Secrets are written through [`crates/keepassz/src/secret_clipboard.rs`](../crates/keepassz/src/secret_clipboard.rs) with `org.nspasteboard.ConcealedType` and `org.nspasteboard.TransientType` in a single `NSPasteboardItem`, preventing clipboard managers and Universal Clipboard / Handoff from recording or syncing passwords.
- **Quick Unlock (Inline Touch ID & Secure Enclave)**:
  - The lock screen embeds a native `LAAuthenticationView` (`LocalAuthenticationEmbeddedUI`, 64×64 pt `NSControlSize::Regular`, implemented in [`crates/keepassz/src/embedded_touch_id.rs`](../crates/keepassz/src/embedded_touch_id.rs)) directly in the window when the window is active and Touch ID / Apple Watch is available, letting the user rest a finger on Touch ID with no floating system dialog. It disarms immediately on window deactivation, vault switcher open, master-password switch, or view teardown, and falls back to the standard `LocalAuthentication` button when biometry/Watch is unavailable (e.g., clamshell mode or lockout).
  - For Secure Enclave persistent unlock, `LAAuthenticationView`'s `LAContext` evaluates `SecAccessControl` (`PrivateKeyUsage | UserPresence`) with `LAAccessControlOperation::UseKeyKeyExchange` (matching EC P-256 ECIES decryption) and passes that already-authenticated `LAContext` into `SecItemCopyMatching` (`kSecUseAuthenticationContext`) + `SecKeyCreateDecryptedData` so no second prompt appears.
  - When signed with an Apple Development or Developer ID certificate and a macOS Provisioning Profile carrying Data Protection Keychain entitlements (`keychain-access-groups`, `com.apple.application-identifier`), **Settings → Security → Keep after restart (Secure Enclave)** activates automatically (`keepassz_auth::persist::supported()` probes Data Protection Keychain non-interactively at runtime). The master password is sealed to an X25519 key pair whose secret half is encrypted with a Secure Enclave EC P-256 key (`kSecAttrTokenIDSecureEnclave`, `kSecAccessControlPrivateKeyUsage | kSecAccessControlUserPresence`) so Touch ID continues working across app and macOS restarts.
  - Unsigned / ad-hoc builds (such as `cargo run` or CI builds without signing secrets) gracefully fall back to session-only Quick Unlock (`SealedSecret` in memory).
- **Bundle, signing & provisioning**:
  - `keepassz` and `keepassz-proxy` must stay side-by-side in `KeePassZ.app/Contents/MacOS/`.
  - For local signed builds, copy `data/macos/Signing.env.example` to `data/macos/Signing.local.env` (gitignored), run `scripts/macos-fetch-profile.sh` once to obtain `data/macos/KeePassZ.provisionprofile`, and run `scripts/build-macos-app.sh`.
  - Pass `--unsigned` (or leave `CODESIGN_IDENTITY=-`) for ad-hoc signing (`codesign --force --deep --sign -`), required on Apple Silicon.

## 3. Packaging & Verification Commands

```bash
# Run full workspace tests (including macOS NSPasteboard, browser install, and sun_path tests)
cargo test --workspace

# Probe Touch ID / LocalAuthentication availability on this Mac
cargo run -p keepassz-auth --example auth_probe

# Build, sign, and launch KeePassZ.app in one shot (debug build -> target/dev/KeePassZ.app; add --release for release, --fg for terminal logs)
scripts/run-macos-app.sh

# Build release binaries and package KeePassZ.app + .dmg
cargo build --release --locked -p keepassz -p keepassz-proxy
scripts/build-macos-app.sh target/release target/dist

# Build a local .app bundle only (skipping DMG creation)
scripts/build-macos-app.sh --app-only target/release target/dist

# Build an unsigned (ad-hoc) .app bundle (ignoring Signing.local.env)
scripts/build-macos-app.sh --app-only --unsigned target/release target/dist

# Sandboxed Light/Dark GUI verification & screenshots (.dev/macos-shots/)
scripts/macos-verify.sh --build --theme both
```

## 4. GitHub Actions Signing & Security Scope

[`.github/workflows/build.yml`](../.github/workflows/build.yml) runs only on pushes to `main`, release tags (`v*`), and manual `workflow_dispatch` (never `pull_request` or `pull_request_target`). The `macos` job additionally gates on `refs/heads/main` / `refs/tags/v*` and isolates all Apple credentials inside the `macos-signing` GitHub Environment:

1. In GitHub repository **Settings → Environments**, create an environment named `macos-signing` and restrict **Deployment branches and tags** to `main` and `v*` (optionally add required reviewers).
2. Add the following **Environment secrets** (and optional variable) to `macos-signing`:

| Name | Kind | Required | Description |
| --- | --- | --- | --- |
| `MACOS_CERT_P12_BASE64` | Secret | For signing | Base64-encoded `.p12` containing either a **Developer ID Application** certificate (for distribution to any Mac + Gatekeeper notarization) or an **Apple Development** certificate (for registered Macs only). Omit to fall back to ad-hoc signing. |
| `MACOS_CERT_P12_PASSWORD` | Secret | When `.p12` set | Export password for the `.p12` archive. |
| `MACOS_PROVISIONING_PROFILE_BASE64` | Secret | For Touch ID persist | Base64-encoded macOS `.provisionprofile` authorizing `keychain-access-groups` / `com.apple.application-identifier` (Developer ID profile for distribution, or Mac Development profile for personal Macs). |
| `MACOS_BUNDLE_ID` | Variable (or Secret) | Optional | Bundle ID matching the provisioning profile (defaults to `org.keepassz.KeePassZ`, e.g. `com.example.keepassz`). |
| `MACOS_NOTARY_API_KEY_BASE64` | Secret | Optional (Dev ID) | Base64-encoded App Store Connect API key (`.p8`) for `xcrun notarytool` + `stapler`. |
| `MACOS_NOTARY_KEY_ID` | Secret | Optional (Dev ID) | App Store Connect API Key ID. |
| `MACOS_NOTARY_ISSUER_ID` | Secret | Optional (Dev ID) | App Store Connect Issuer UUID. |

Key security properties in CI:
- `cargo build --release --locked` completes before any certificate is decoded or imported into a Keychain, preventing build scripts or proc-macros from accessing signing keys.
- All temporary signing material (`signing.keychain-db`, `.p12`, `.provisionprofile`, `.p8`) lives in `$RUNNER_TEMP` (outside `$GITHUB_WORKSPACE` and `Swatinem/rust-cache`) with `umask 077`, and is deleted in an `if: always()` cleanup step.
- `linux` and `windows` jobs do not declare the `macos-signing` environment and never receive macOS secrets.
