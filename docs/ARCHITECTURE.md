# KeePassZ Architecture & Development Policy

This document describes the architecture, design guidelines, KDBX4 interoperability conventions, and current development phase of KeePassZ. For GPUI / `gpui-kit` rendering and layout caveats, see [GPUI_GOTCHAS.md](GPUI_GOTCHAS.md); for Windows-specific development, integrated titlebar internals, and automated GUI verification workflows, see [WINDOWS.md](WINDOWS.md).

## UI Design Guidelines ("Good Enough UI")

- **Three-pane master-detail workspace** (always-visible, user-resizable panes inspired by 1Password and Enpass):
  - **Left Sidebar**: Vault identity & sync status with vertical `⋮` app menu, smart filters (`All Items`, `Favorites`), `Groups` (with inline creation), `Tags`, and conditional `Archive` / `Trash` (hidden when empty).
  - **Unified Content Top Bar**: Scope-aware search bar (`Search in <Scope>...` reflecting the active sidebar selection) + single prominent `+ New Item` button.
  - **Middle List**: Scoped item count, sort cycle (`A-Z`, `Z-A`, `Recent`), virtualized `uniform_list` rows with readable initials/avatar badges, title, subtitle preview, and TOTP indicator.
  - **Right Detail / Editor Pane**: Clean headerless Enpass-style layout — entry title hero with right-aligned large icon-only actions (`Edit`, `Star`, `More ⋯`, tooltips on hover), card-grouped populated fields (username, password with subtle strength indicator, live TOTP with countdown bar, website, custom fields plain & protected, notes, tags) with generous 32×32px icon-only row actions, and collapsible column-aligned local timestamps.
- **Focused Lock / Unlock & Onboarding Experience**:
  - Once a vault is configured, launch directly into a serene single-axis `QuickUnlock` screen centered on the KeePassZ padlock mark, symmetric master-password column, and quiet bottom footer (`Use keyfile` · `Switch vault`).
  - First-run setup uses a separate multi-step wizard starting with a clear choice (`Create a new vault` vs `I already have a vault` → local or cloud source).
  - After a master-password unlock, the lock screen offers `Unlock with Fingerprint` / `Touch ID` / `Windows Hello` (button, or `Enter` in the empty password field). The OS prompt is never opened automatically.
  - Non-blocking background KDF decryption runs the padlock's mechanical unlock sequence immediately (stiction, spring-release pop with body recoil, metallic stopper micro-bounce, and 3D right-leg swing — snapping back physically on error); once open, the intact lock screen sweeps briskly upward over the live workspace without overlapping the rotation.
- **Dedicated Settings View**: Full-page categorized settings (General, Vault, Sync, Browser, Security, About) rather than cramped drawers.
- **System Tray Residency, Startup & Single-Instance**: On Linux (`ksni` StatusNotifierItem over D-Bus, no GTK dependency) and Windows (`Shell_NotifyIconW` on a dedicated hidden message window), KeePassZ stays running in the system tray by default when the window is closed (`close_to_tray`, toggleable in Settings → General) so browser integration, periodic sync, and idle auto-lock continue working in the background. **Single-instance IPC** (config-dir-scoped Unix socket / Windows Named Pipe) ensures a second launch activates the existing window instead of spawning a duplicate (or exits silently on `--minimized`). **Start at login** (Settings → General → Startup & System Tray) registers KeePassZ with `--minimized` via XDG Autostart (`$XDG_CONFIG_HOME/autostart/org.keepassz.KeePassZ.desktop`, honoring `$APPIMAGE`), Windows `HKCU\...\Run`, or macOS LaunchAgent; on desktops without a system tray host, `--minimized` automatically falls back to opening the window and closing it quits cleanly. Clicking the tray icon reopens or activates the window; right-click offers `Open KeePassZ` / `Quit KeePassZ` (also `Ctrl+Q` / `⋮ → Quit KeePassZ`). Tray icons support `Color` (default on Windows/Linux) or `Monochrome` (default on macOS) with `System` (live OS theme tracking via `org.freedesktop.portal.Settings` on Linux and `SystemUsesLightTheme` / `WM_SETTINGCHANGE` on Windows), `Light`, or `Dark` variants. Main-window size and maximized state persist across tray reopens and restarts (plus screen position on Windows with off-screen monitor validation).
- **Browser prompts (rare by design)**: an associated browser is trusted, so filling, saving/updating logins (already confirmed in the extension's banner), creating groups, and passkeys never ask. Only connecting a new browser, the extension-UI-less delete request, the passkey account chooser (several passkeys for one site; `Up`/`Down`), and master-password verification (UV-required passkeys without OS authentication) show a modal above every screen (workspace or Settings), answered with `Enter` / `Escape`.
- **Username / email suggestions** (like 1Password's username dropdown): in the editor, the Username field and unprotected email custom fields (`Email`, `Recovery Email`, `メールアドレス`, ...) offer the usernames / email addresses already used in active entries (Trash and Archive excluded), most used first; matching is case-insensitive (prefix → start of a part after `@ . + _ -` → substring), email fields only offer email addresses. The dropdown opens on focusing an empty field and while typing, `↓`/`↑` + `Enter` or a click fills it in (`Ctrl+Z` undoes it), and `Esc` closes only the dropdown. New items are never prefilled.
- **Keyboard-first ergonomics**: Instant search (`Ctrl+F` / `Ctrl+K`), new item (`Ctrl+N`), password generator modal (`Ctrl+G`), settings (`Ctrl+,`), lock (`Ctrl+L`), save (`Ctrl+S`), sync (`Ctrl+Shift+S`), list navigation (`Up`/`Down`), dismiss (`Escape`).
- Avoid exposing raw KDBX internals (XML paths, cryptic technical dialogs) while preserving full KDBX4 fidelity underneath.

## Module & Crate Structure

KeePassZ uses a **4-crate Cargo workspace** separating UI-independent domain logic from the GPUI desktop app, the browser native messaging host, and OS authentication bindings:

```text
keepassz/
└── crates/
    ├── keepassz-core/          # UI-independent domain logic & tests
    │   ├── src/vault.rs        # KDBX4 CRUD, Archive/Trash, Custom Fields, TOTP, search/filter
    │   │                       # (+ vault/suggest.rs: username / email suggestions for the editor)
    │   ├── src/password.rs     # Random & passphrase generator, strength estimation
    │   ├── src/config.rs       # App preferences, recent vaults, per-vault sync profiles
    │   ├── src/sync/           # SyncEngine (entry-level KDBX merge, rotating backups)
    │   │                       # + Google Drive (drive.file), Dropbox, OneDrive, WebDAV backends
    │   │                       # + well-known synced-folder detection (detected.rs)
    │   ├── src/browser/        # KeePassXC-Browser protocol: NaCl crypto, IPC server & session,
    │   │                       # KeePassXC-compatible URL matching, manifest installer, Vault ops
    │   ├── src/passkey.rs      # Passkeys: WebAuthn option validation, P-256/Ed25519/RSA keys,
    │   │                       # CBOR attestation, assertions, KeePassXC-compatible KDBX storage
    │   ├── examples/gen_fixture.rs   # Synthetic KDBX4 fixture generator (50–500+ entries)
    │   └── examples/browser_host.rs  # Headless browser host (protocol testing without the GUI)
    ├── keepassz-proxy/         # Dependency-free native messaging host (stdio ⇄ Unix socket)
    ├── keepassz-auth/          # OS user authentication: polkit/fprintd (Linux), LocalAuthentication
    │                           # (macOS), Windows Hello; SealedSecret for Quick Unlock
    │                           # (examples/auth_probe.rs: manual check on a machine)
    └── keepassz/               # Desktop GUI application built with gpui-kit
        ├── src/main.rs         # App lifecycle (KeePassZApp), window reopen, keybindings, ExtraIcons, unlock reveal
        ├── src/single_instance.rs # Per-config-dir single-instance lock & activation IPC (Unix socket / Named Pipe)
        ├── src/autostart.rs    # OS login autostart (Linux XDG Autostart, Windows HKCU Run, macOS LaunchAgent)
        ├── src/tray/           # System tray residency: Linux SNI (`ksni`), Windows `Shell_NotifyIconW`, stub fallback
        ├── src/brand_icon.rs   # Purpose-built padlock brand mark variants (hero, sidebar, outline)
        ├── src/window_chrome.rs# Integrated Windows frameless titlebar drag regions & caption controls
        ├── src/theme.rs        # Charcoal Dark & crisp Light themes with teal accent (ThemeTokens synced)
        ├── src/unlock.rs       # QuickUnlock lock screen & multi-step onboarding wizard
        ├── src/workspace.rs    # Resizable 3-pane workspace, Detail/Editor, Menus, Toasts
        ├── src/settings_view.rs# Dedicated Settings screen (General, Vault, Sync, Browser, Security, About)
        ├── src/browser.rs      # IPC ⇄ GPUI bridge, browser prompts (connect, delete, passkey chooser, verify)
        ├── src/os_auth.rs      # Async wrappers running keepassz-auth on a dedicated thread
        ├── src/workspace/browser_ops.rs # Vault-side handling of browser requests
        ├── src/workspace/identity_suggest.rs # Username / email suggestion dropdown in the editor
        ├── src/generator.rs    # Interactive Password Generator modal
        └── src/ui_helpers.rs   # Avatars, strength indicator, shared UI helpers
```

- Keeping `keepassz-core` free of `gpui-kit` keeps core unit & sync integration tests fast without linking GPU/windowing dependencies.
- `keepassz-auth` is separate so its platform bindings can be cross-checked alone (`cargo check -p keepassz-auth --target aarch64-apple-darwin` / `x86_64-pc-windows-msvc`).
- `keepassz-proxy` links nothing but `std`: browsers spawn it for every extension connection, so it must start instantly and never pull in GPUI or the KDBX/crypto stack.

## KDBX4 Interoperability Conventions

KeePassZ vaults are standard KDBX4 files compatible with **KeePassXC**, **KeePassium**, and **KeePassDX**:

- **Archive**: Implemented as a standard top-level KDBX4 group named `Archive` with `<EnableSearching>false</EnableSearching>`, `<EnableAutoType>false</EnableAutoType>`, and `custom_data["keepassz.role"] = "archive"`. Archived entries record their original group UUID in `entry.custom_data["keepassz.archived_from"]` so `Unarchive` restores them cleanly, while other KeePass clients automatically exclude them from search and auto-type.
- **Recycle Bin (Trash)**: Uses standard KDBX4 `recycle_bin_uuid` / `recycle_bin_enabled`.
- **Format version**: `keepass-rs` only writes KDBX 4.1. KDBX 4.0 files (KeePassXC's default) are upgraded silently in memory on open. KDBX 3.x files are also upgraded to 4.1 in memory on open, and the first save automatically backs up the original KDBX 3.x file into `.keepassz-backups/` and notifies the user. KeePass 1 (`.kdb`) and newer KDBX 4.2+ files are never silently overwritten or downgraded. Saves keep the existing file permissions (new vaults are `0600`).
- **KDF**: new vaults and vaults upgraded from KDBX 3.x / 4.0 always use Argon2id with 32 MiB memory, 3 passes, and 2 lanes (`vault::default_kdf_config`), replacing whatever KDF the file had (e.g. legacy AES-KDF). 32 MiB fits iOS AutoFill memory limits (KeePassium / Strongbox) while still making each guess cost 32 MiB on a GPU. 3 passes keeps unlock well under a second on low-end phones (Snapdragon 680 class). Existing KDBX 4.1 files keep their KDF.
- **CustomData values**: `keepass-rs` parses any base64-looking value (browser keys, `"true"`) as binary; always read custom data through `custom_data_str`, which restores the original text.
- **Browser integration data** (identical to KeePassXC, so one vault works with either app): associations in `Meta/CustomData["KPXC_BROWSER_<name>"]` (+ `_CREATED_<name>`), extra URLs in `KP2A_URL*` fields, and `Browser*` entry/group options (`BrowserHideEntry`, `BrowserSkipAutoSubmit`, `BrowserOnlyHttpAuth`, `BrowserNotHttpAuth`, `BrowserOmitWww`, `BrowserRestrictKey`). KeePassXC's per-entry `"KeePassXC-Browser Settings"` Allow/Deny data is preserved but ignored (KeePassZ never asks per site).
- **Passkeys**: KeePassXC/KeePassXC-Browser string fields `KPEX_PASSKEY_USERNAME`, `KPEX_PASSKEY_CREDENTIAL_ID` (protected, base64url), `KPEX_PASSKEY_PRIVATE_KEY_PEM` (protected, PKCS#8 PEM), `KPEX_PASSKEY_RELYING_PARTY`, `KPEX_PASSKEY_USER_HANDLE` (protected), `KPEX_PASSKEY_FLAG_BE/BS`, plus the `Passkey` tag; Strongbox's `KPEX_PASSKEY_GENERATED_USER_ID` / `KPXC_PASSKEY_USERNAME` are read too. These fields are hidden from custom fields and survive entry edits. Verified both ways against KeePassXC 2.8 (each app signs with keys the other created).
- **Custom Fields**: Preserves arbitrary KDBX4 `<String>` custom fields (both plain and `Protected="True"`), round-tripping seamlessly with other clients.
- **TOTP**: Supports standard `otp` (`otpauth://totp/...`) and legacy `TOTP Seed` fields, percent-encoding special characters like `#` in issuer/account labels.

## Synchronization Strategy

Built-in synchronization is a core differentiator of KeePassZ. Because mobile companions (**KeePassium**, **Strongbox**, **Keepass2Android**, **KeePassDX** + Syncthing/FolderSync) share the same cloud or synced `.kdbx` files, KeePassZ uses conflict-safe KDBX merging (user guide: [SYNC_GUIDE.md](SYNC_GUIDE.md)):

- **Storage Abstraction (`SyncBackend`)**: Uniform trait (`stat`, `download`, `upload`) implemented for **Google Drive** (recommended — non-sensitive `drive.file` single-file scope with Google Picker `trigger_onepick=true` for linking existing vaults), **Dropbox** (Full Dropbox PKCE), **OneDrive** (personal Microsoft accounts via Microsoft Graph PKCE + `eTag` / `If-Match` + refresh-token rotation), and **WebDAV**.
- **Synced Folder Awareness & External Disk Reload**: `detect_synced_folder` detects when a vault already lives inside a well-known desktop sync directory (Dropbox via `info.json` or `~/Dropbox`, OneDrive via `%OneDrive*` / `Library/CloudStorage`, iCloud Drive, Google Drive, Syncthing `.stfolder`, Nextcloud/ownCloud `.sync_*.db`, Proton Drive, pCloud). When detected and no cloud API sync is configured, the sidebar and Settings → Sync surface that it is already synced via the folder. While unlocked, the workspace cheaply monitors disk `(mtime, size)` on window activation and periodically every 5 seconds, automatically reloading and merging external updates from sync clients or other KeePass apps.
- **Simple Cloud Setup & Always-On Auto-Sync**: In Settings → Sync, Google Drive (`drive.file`, listed first) explicitly splits **Link existing file** (Google Picker) vs **Upload as new file**, while Dropbox and OneDrive use a single flow (pick an existing `.kdbx` to merge or enter a new path to upload); local `.kdbx` paths never change. Connected vaults always auto-sync (on unlock, focus, save, and periodically) without a separate auto-sync toggle, and `Change…` switches to any provider without disconnecting the active sync first.
- **Conflict-Safe Merging**:
  - Local `.kdbx` cache + `SyncState` (`last_local_sha256`, `last_remote_rev`, `last_synced_at`) ensures offline read/write always works.
  - Detects remote divergence before pushing, downloads remote, runs entry-level KDBX merge (`keepass-rs` `_merge`), re-encrypts, and writes a rotating local backup before every overwrite.
  - Auto-syncs on unlock, focus, after saves, and periodically whenever a sync profile is connected, with manual sync available from the app menu (`Ctrl+Shift+S`) and Settings.
- **Saves never clobber other apps** (KeePassXC on the same file, a phone syncing it through Syncthing / Dropbox / OneDrive clients, a second KeePassZ): the workspace remembers the SHA-256 of the file as it last saw it (`UnlockedVault::disk_sha256`, refreshed by unlock, saves, and syncs that rewrite the file). `Vault::save_file_merging` re-reads the file first; if it changed, it backs it up to `.keepassz-backups/`, merges it into the vault being saved, writes the result, and the UI switches to the merged vault ("merged changes from another app"). The hash is checked again right before the atomic rename and the merge repeats if the file changed during encryption. A changed file that can't be decrypted (master password changed elsewhere) is never overwritten. Every save path (edits, master password change, usage-count flush on lock / exit) goes through it.
- **Merge rules** (`Vault::merge_from`, on top of `keepass-rs` 0.18 `_merge` from the `keepassz-merge-fixes` branch of the [yayugu/keepass-rs](https://github.com/yayugu/keepass-rs) fork via `[patch.crates-io]` until its fixes are upstream; tested in `vault/merge_tests.rs` with scenarios plus proptest-generated concurrent histories checked for no loss, newest-wins with the older version in history, convergence, idempotence, and KDBX round-trip, and in `tests/keepassxc_interop.rs` against `keepassxc-cli` when installed):
  - Every move (Trash, Archive, Restore, group change, group deletion) stamps `LocationChanged`, and permanent deletions (entries, groups) record `DeletedObjects`; merges in KeePassZ, KeePassXC, and KeePassDX only apply a move with a newer `LocationChanged`, and only delete with a deletion record.
  - A group deleted on one side survives if it was changed afterwards or still holds anything once the rest is merged (an entry / subgroup changed, moved, or added there concurrently), as in KeePassXC; otherwise it is removed once emptied (fork fix: upstream deletes it with everything in it, and the outcome depends on the merge direction).
  - An entry's replaced version is filed in its history once, by modification time (fork fix: upstream loses it when there is no history, and files it again out of order when the other side edited the entry more than once).
  - `Meta` (`keepass-rs` 0.18): name / description / default username / color / recycle bin take the side with the newer `*Changed` time; `CustomData` (browser associations) is merged per key, newest item wins, removals don't propagate (KeePassXC never removes `KPXC_BROWSER_*` keys in a merge either). Deletion records for objects gone after the merge are carried over. `UsageCount` / `LastAccessTime` take the higher / later value (KeePassZ).
  - Recycle Bin / Archive: if only the other side has a bin, it is adopted (else its entries would leave Trash); if both sides created their own bin or Archive before syncing, the older one (ties: smaller UUID) keeps everything and the other is deleted. KeePassXC's own merge doesn't carry over which group is the Recycle Bin, so a bin created elsewhere becomes a plain "Recycle Bin" group in a KeePassXC-merged copy.
- **Cloud OAuth & Credentials TODO**:
  - Submit Dropbox public PKCE App Key (`Full Dropbox`) for Dropbox Production approval before public release.
  - Register official public OAuth Desktop Client IDs for Google Drive (`drive.file` — brand verification only, no CASA audit) and OneDrive (personal Microsoft accounts).
  - Migrate stored OAuth tokens / sync credentials from `chmod 0600` config into the OS keyring (Linux Secret Service / macOS Keychain / Windows Credential Manager).

## Browser Integration (KeePassXC-Browser Compatibility)

Rather than building a custom browser extension, KeePassZ speaks the **KeePassXC-Browser** protocol:

```text
KeePassXC-Browser ⇄ native messaging (stdio) ⇄ keepassz-proxy ⇄ Unix socket ⇄ BrowserServer ⇄ GPUI ⇄ Vault
```

- **Host manifest**: the extension always connects to `org.keepassxc.keepassxc_browser`. Integration is on by default: browsers are grouped into independent OS manifest slots (`BrowserSlot` — on Windows, Chrome/Brave/Vivaldi share one `"chrome"` HKCU registry slot and Firefox/LibreWolf share one `"firefox"` Mozilla registry slot; on Linux/macOS each browser has its own manifest dir, with Linux detection ignoring stub `NativeMessagingHosts`-only dirs and supporting Firefox 147+ `$XDG_CONFIG_HOME/mozilla/firefox` profiles). Whenever the server starts, detected slots without a manifest (and not explicitly disabled in `AppConfig`) get one pointing at `keepassz-proxy`, and stale KeePassZ manifests are repointed. Unclaimed manifests owned by KeePassXC Desktop app are only replaced on explicit request in Settings → Browser and are kept as `*.keepassz-backup` (restored when disabled or when integration is turned off). Because KeePassXC Desktop app overwrites any existing manifest on launch (`UpdateBinaryPath`), KeePassZ monitors enabled slots while running and automatically restores them when `browser_auto_restore` is enabled (on by default). `$KEEPASSZ_BROWSER_HOME` overrides `$HOME` for manifest locations (tests / dev sandbox).
- **Proxy**: `keepassz-proxy` relays length-prefixed frames unchanged, sends a `keepassz-proxy-hello` frame naming the parent browser (used to prefill the connection name), and exits when the app is not running so the extension shows "not connected".
- **IPC**: `$XDG_RUNTIME_DIR/app/org.keepassz.KeePassZ/org.keepassz.KeePassZ.BrowserServer` (`0600` socket in a `0700` dir; `$TMPDIR/keepassz-$USER/` elsewhere; `$KEEPASSZ_BROWSER_SOCKET` overrides). A second KeePassZ instance never steals a live socket. The name differs from KeePassXC's, so both apps can be installed.
- **Session crypto**: per-connection X25519 + XSalsa20-Poly1305 (`crypto_box`, TweetNaCl-compatible), replies use the request nonce incremented by one; errors are plain `{action, errorCode, error}` like KeePassXC. We report version `2.7.10` so the extension enables the TOTP and password generator paths.
- **Threading & on-demand unlock**: each connection has a reader thread; key exchange runs inline, every other request on its own worker so status polling keeps working while a prompt is open. Workers block on the GPUI thread (`async-channel` + reply channel); locking the vault drops pending prompts, which answers them as cancelled. Explicit user requests (`triggerUnlock: "true"`, `associate`, `passkeys-get`, `passkeys-register`) arriving while locked open/activate the unlock window with a browser hint and hold the reply until unlock completes (cancelling immediately if the window is closed); if the window was opened from the system tray solely for that request and unlocked within 30s without manual navigation or follow-up prompts, it automatically tucks back into the tray. Lock/unlock are broadcast as `database-locked` / `database-unlocked`.
- **Database hash**: hex SHA-256 of the root group UUID (32 lowercase hex chars), byte-identical to KeePassXC.
- **Supported actions**: `change-public-keys`, `get-databasehash`, `associate` (prompt), `test-associate`, `get-logins` (every match, no per-site prompt), `set-login` (adds or updates immediately; updates keep history), `generate-password` (answered immediately with the default generator), `get-totp`, `lock-database`, `get-database-groups`, `create-new-group`, `delete-entry` (prompt, moves to Trash), `passkeys-register` / `passkeys-get`. `get-database-entries` is denied (KeePassXC default) and global auto-type is declined (KeePassZ has no auto-type).
- **Passkey flow**: origins must be `https://` or `localhost`; the RP ID must be a registrable suffix of the origin host (or the origin listed in the RP's related origins). Algorithms: first of ES256 / EdDSA / RS256 in the RP's order. "none" attestation, signature counter 0, BE/BS set, own AAGUID `40ffbd27-bae5-43ea-95d4-1c80985effaa`, `credProps` reported. Registration reuses the entry already holding a passkey for the same user handle, else attaches to a login with the same site + username, else creates an entry (in the extension's passkey group if set). `excludeCredentials` is honored. UV is reported because the vault is unlocked; for `userVerification: "required"` the app verifies the user first (OS authentication, else the master password in a prompt; cancel → `RequestCanceled`), and core refuses such requests without `verified`. When several passkeys match a sign-in, an account chooser picks one. Passkeys can be removed from an entry (item menu → Remove Passkey; history keeps the old version).
- **Matching**: matches by registrable ("base") domain (`eTLD+1` via the Public Suffix List, keeping multi-tenant suffixes like `github.io` isolated), allows one-way `http` → `https` scheme upgrade (never downgrading `https` → `http`), checks explicit ports, supports wildcard / quoted exact `KP2A_URL*` entries, and sorts exact URL / exact host / parent-domain matches ahead of sibling subdomains. Archive, Trash, expired, and hidden entries are never offered.
- **Testing**: `cargo run -p keepassz-core --example browser_host -- <vault> <password> --socket <path>` serves a vault headlessly; core unit tests cover crypto known-answer vectors, the full session flow with a fake extension, the socket server, manifest install/takeover/restore, and passkey registration + assertion signatures for all three algorithms.

## System Authentication & Quick Unlock

- **Platforms** (`keepassz-auth`): Linux uses polkit `CheckAuthorization` (subject = our system-bus name, `AllowUserInteraction`) on `org.keepassz.KeePassZ.unlockDatabase` / `.verifyUser` (`auth_self`, never `_keep`, so every request authenticates). polkit runs the `polkit-1` PAM stack, so `pam_fprintd` offers the fingerprint first; fprintd is only queried to label the button. The actions ship in `data/polkit/org.keepassz.KeePassZ.policy` (packages install it to `/usr/share/polkit-1/actions/`); without it, Quick Unlock is unavailable and passkey verification falls back to the master password. macOS uses `LAPolicyDeviceOwnerAuthentication` (Touch ID / Face ID / Optic ID, password fallback); Windows uses `UserConsentVerifier`. macOS and Windows are compile-checked only so far.
- **Quick Unlock**: on lock, the master password is sealed with XSalsa20-Poly1305 under a random per-seal key (memory hygiene: no plaintext while locked) together with the vault path and keyfile path. It is never written to disk and ends when the app quits, the setting is turned off, or the credentials stop opening the vault. Settings → Security → `Unlock with <method>` (on by default when available).
- **Debug-only mock**: `KEEPASSZ_AUTH_MOCK=allow|deny|cancel|off` replaces the OS authenticator in debug builds for GUI automation (compiled out of release builds).

## Security, Memory & Performance Hygiene

- **Zeroization**: Master passwords and secrets are held in `secrecy::SecretString` / `zeroize` types; locking drops `VaultWorkspace` and releases the decrypted vault from memory.
- **Auto-Lock & Clipboard Hygiene**: Configurable idle auto-lock and sensitive clipboard auto-clear (only clearing if the clipboard still matches the copied secret). On Windows, secrets are written with the `ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory = 0` and `CanUploadToCloudClipboard = 0` formats so they stay out of Clipboard History (Win+V) and cloud clipboard sync (`secret_clipboard.rs`).
- **Atomic Local Saves**: Write `.kdbx` to a temp file in the same directory, flush, and atomically rename over the target (after merging in any change another app made to it; see *Saves never clobber other apps*).
- **Fast Crypto in Dev & Release**: ARMv8 AES (`aes_armv8`) / x86 AES-NI plus `[profile.dev.package.*] opt-level = 3` for Argon2/AES/XML crates keep KDBX unlock responsive (~35–50ms), executed off the UI thread on GPUI's background executor.
