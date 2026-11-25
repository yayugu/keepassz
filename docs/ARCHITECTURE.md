# KeePassZ Architecture & Development Policy

This document describes the architecture, design guidelines, KDBX4 interoperability conventions, and current development phase of KeePassZ.

## UI Design Guidelines ("Good Enough UI")

- **Three-pane master-detail workspace** (always-visible, user-resizable panes inspired by 1Password and Enpass):
  - **Left Sidebar**: Vault identity & sync status with vertical `⋮` app menu, smart filters (`All Items`, `Favorites`), `Groups` (with inline creation), `Tags`, and conditional `Archive` / `Trash` (hidden when empty).
  - **Unified Content Top Bar**: Scope-aware search bar (`Search in <Scope>...` reflecting the active sidebar selection) + single prominent `+ New Item` button.
  - **Middle List**: Scoped item count, sort cycle (`A-Z`, `Z-A`, `Recent`), virtualized `uniform_list` rows with readable initials/avatar badges, title, subtitle preview, and TOTP indicator.
  - **Right Detail / Editor Pane**: Clean headerless Enpass-style layout — entry title hero with right-aligned large icon-only actions (`Edit`, `Star`, `More ⋯`, tooltips on hover), card-grouped populated fields (username, password with subtle strength indicator, live TOTP with countdown bar, website, custom fields plain & protected, notes, tags) with generous 32×32px icon-only row actions, and collapsible column-aligned local timestamps.
- **Focused Lock / Unlock Experience**:
  - Once a vault is configured, launch directly into a serene password-first `QuickUnlock` screen (two-tone horizontal horizon + high-DPI GPUI vector keyhole emblem).
  - Non-blocking background KDF decryption with rotating gradient sweep ring, followed by a twin vault-door split reveal directly over the live workspace.
- **Dedicated Settings View**: Full-page categorized settings (General, Security, Sync, About) rather than cramped drawers.
- **Keyboard-first ergonomics**: Instant search (`Ctrl+F` / `Ctrl+K`), new item (`Ctrl+N`), password generator modal (`Ctrl+G`), settings (`Ctrl+,`), lock (`Ctrl+L`), save (`Ctrl+S`), sync (`Ctrl+Shift+S`), list navigation (`Up`/`Down`), dismiss (`Escape`).
- Avoid exposing raw KDBX internals (XML paths, cryptic technical dialogs) while preserving full KDBX4 fidelity underneath.

## Module & Crate Structure

KeePassZ uses a **2-crate Cargo workspace** separating UI-independent domain logic from the GPUI desktop app:

```text
keepassz/
└── crates/
    ├── keepassz-core/          # UI-independent domain logic & tests
    │   ├── src/vault.rs        # KDBX4 CRUD, Archive/Trash, Custom Fields, TOTP, search/filter
    │   ├── src/password.rs     # Random & passphrase generator, strength estimation
    │   ├── src/config.rs       # App preferences, recent vaults, per-vault sync profiles
    │   ├── src/sync/           # SyncEngine (entry-level KDBX merge, rotating backups)
    │   │                       # + Dropbox, Google Drive, WebDAV, SFTP, Local Folder backends
    │   └── examples/gen_fixture.rs  # Synthetic KDBX4 fixture generator (50–500+ entries)
    └── keepassz/               # Desktop GUI application built with gpui-kit
        ├── src/main.rs         # Window setup, keybindings, ExtraIcons, twin vault-door reveal
        ├── src/theme.rs        # Charcoal Dark & crisp Light themes (ThemeTokens synced)
        ├── src/unlock.rs       # QuickUnlock, vector keyhole emblem, Create/Open/Cloud setup
        ├── src/workspace.rs    # Resizable 3-pane workspace, Detail/Editor, Menus, Toasts
        ├── src/settings_view.rs# Dedicated Settings screen (General, Security, Sync, About)
        ├── src/generator.rs    # Interactive Password Generator modal
        └── src/ui_helpers.rs   # Avatars, strength indicator, shared UI helpers
```

- Keeping `keepassz-core` free of `gpui-kit` keeps core unit & sync integration tests fast without linking GPU/windowing dependencies.
- When implementing KeePassXC-Browser integration, add a lightweight third binary crate (`keepassz-proxy`) for the browser native messaging host without linking GPUI.

## KDBX4 Interoperability Conventions

KeePassZ vaults are standard KDBX4 files compatible with **KeePassXC**, **KeePassium**, and **KeePassDX**:

- **Archive**: Implemented as a standard top-level KDBX4 group named `Archive` with `<EnableSearching>false</EnableSearching>`, `<EnableAutoType>false</EnableAutoType>`, and `custom_data["keepassz.role"] = "archive"`. Archived entries record their original group UUID in `entry.custom_data["keepassz.archived_from"]` so `Unarchive` restores them cleanly, while other KeePass clients automatically exclude them from search and auto-type.
- **Recycle Bin (Trash)**: Uses standard KDBX4 `recycle_bin_uuid` / `recycle_bin_enabled`.
- **Custom Fields**: Preserves arbitrary KDBX4 `<String>` custom fields (both plain and `Protected="True"`), round-tripping seamlessly with other clients.
- **TOTP**: Supports standard `otp` (`otpauth://totp/...`) and legacy `TOTP Seed` fields, percent-encoding special characters like `#` in issuer/account labels.

## Synchronization Strategy

Built-in synchronization is a core differentiator of KeePassZ. Because mobile companions (**KeePassium**, **KeePassDX**) sync directly with the same cloud files, KeePassZ uses conflict-safe KDBX merging:

- **Storage Abstraction (`SyncBackend`)**: Uniform trait (`stat`, `download`, `upload`) implemented for **Dropbox**, **Google Drive**, **WebDAV**, **SFTP**, and **Local Folder** (future: OneDrive, S3-compatible).
- **Conflict-Safe Merging**:
  - Local `.kdbx` cache + `SyncState` (`last_local_sha256`, `last_remote_rev`, `last_synced_at`) ensures offline read/write always works.
  - Detects remote divergence before pushing, downloads remote, runs entry-level KDBX merge (`keepass-rs` `_merge`), re-encrypts, and writes a rotating local backup before every overwrite.
  - Auto-syncs on unlock and after saves when enabled, with manual sync available from the app menu (`Ctrl+Shift+S`) and Settings.
- **Cloud OAuth & Credentials TODO**:
  - Dropbox currently ships with a development public PKCE App Key (`Full Dropbox` access); submit for Dropbox Production approval before public release and consider an optional `App Folder Only` mode (mirroring KeePassium's two-scope pattern).
  - Register official public OAuth apps for Google Drive and OneDrive.
  - Migrate stored OAuth tokens / sync credentials from `chmod 0600` config into the OS keyring (Linux Secret Service / macOS Keychain / Windows Credential Manager).

## Browser Integration (KeePassXC-Browser Compatibility)

Rather than building a custom browser extension, KeePassZ targets the **KeePassXC-Browser** protocol:

- Lightweight native messaging proxy binary (`keepassz-proxy`) + local IPC socket (Unix domain socket on Linux/macOS, named pipe on Windows) talking to the running KeePassZ desktop app.
- NaCl (`crypto_box` / `x25519-xsalsa20-poly1305`) encrypted session handshake and per-vault key association persisted in KDBX custom data.
- Target operations: `get-databasehash`, `associate`, `test-associate`, `get-logins`, `set-login`, `generate-password`, `get-totp`, `lock-database`.

## Security, Memory & Performance Hygiene

- **Zeroization**: Master passwords and secrets are held in `secrecy::SecretString` / `zeroize` types; locking drops `VaultWorkspace` and releases the decrypted vault from memory.
- **Auto-Lock & Clipboard Hygiene**: Configurable idle auto-lock and sensitive clipboard auto-clear (only clearing if the clipboard still matches the copied secret).
- **Atomic Local Saves**: Write `.kdbx` to a temp file in the same directory, flush, and atomically rename over the target.
- **Fast Crypto in Dev & Release**: ARMv8 AES (`aes_armv8`) / x86 AES-NI plus `[profile.dev.package.*] opt-level = 3` for Argon2/AES/XML crates keep KDBX unlock responsive (~35–50ms), executed off the UI thread on GPUI's background executor.

## Phased Roadmap

### Phase 1 — Foundation & Tooling (Complete)
- Cargo workspace, MIT license, `gpui-kit` + `keepass-rs` integration, fast crypto build profile, and automated desktop visual verification workflow.

### Phase 2 — Local KDBX4 Desktop MVP & UI Craft (Complete)
- Create, open, QuickUnlock (password + keyfile + twin vault-door reveal), lock, and atomic KDBX4 save.
- Resizable 3-pane UI, scoped search, virtualized list (`uniform_list`), Custom Fields, KDBX4-compatible Archive & conditional Trash, live TOTP, Password Generator modal, dedicated Settings view, Dark/Light themes, clipboard auto-clear, and idle auto-lock.

### Phase 3 — Built-in Cloud & Protocol Sync (Core Complete / Production OAuth Pending)
- Entry-level KDBX merge engine, rotating backups, and Local Folder / WebDAV / SFTP / Dropbox (PKCE) / Google Drive (PKCE) backends with Open-from-Cloud & auto-sync.
- **Remaining**: OS Keyring credential storage, production Dropbox/Google/OneDrive OAuth app keys, and SFTP UI polish.

### Phase 4 — Browser Integration, Power Features & Packaging (Current / Next)
- **KeePassXC-Browser protocol** (`keepassz-proxy` native messaging host + IPC server + browser association UI).
- **Password Health / Audit views** (weak, reused, expired passwords, missing 2FA).
- **Rich KDBX4 features**: File attachments, entry history viewer & diff/restore, custom icons / opt-in favicons, CSV / 1PUX / Bitwarden import, group management (rename/delete/drag-move).
- **Headless UI tests & Packaging**: `gpui-kit` `test-support` automated UI tests, system sleep/screen-lock auto-lock hooks, and cross-platform packaging (Arch/AUR, Flatpak/AppImage, macOS `.app`/`.dmg`, Windows installer).
