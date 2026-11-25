# KeePassZ Architecture & Development Policy

This document outlines the technical direction, design principles, and phased roadmap for KeePassZ before implementation begins.

## UI Design Guidelines ("Good Enough UI")

- Adopt a clean three-pane master-detail layout proven by modern password managers (e.g., 1Password, Enpass):
  - **Left Sidebar**: Vault switcher, smart views (All Items, Favorites, Audit/Health), Categories/Groups, Tags, and Trash/Archive.
  - **Middle List**: Instant search/filter, sort controls, compact scannable rows (icon, title, username/subtitle).
  - **Right Detail / Editor Pane**: Clean card-grouped fields (username, password with strength indicator & one-click copy/reveal, TOTP code with live countdown, URLs, custom fields, notes, tags, attachments, history/timestamps), plus an inline/modal password generator.
- Keyboard-first workflows alongside mouse ergonomics: instant search focus (`Ctrl/Cmd+K` or `Ctrl/Cmd+F`), quick new item (`Ctrl/Cmd+N`), quick copy username/password/TOTP, quick lock (`Ctrl/Cmd+L`).
- Avoid exposing raw KDBX internals (XML paths, cryptic technical dialogs) in everyday flows while still preserving full KDBX fidelity underneath.

## Module & Crate Structure

Start with a minimal **2-crate Cargo workspace** separating UI from core logic:

```text
keepassz/
└── crates/
    ├── keepassz-core/   # UI-independent domain logic: KDBX (keepass-rs), search/filter,
    │                    # password generator, TOTP, audit, and sync engine
    └── keepassz/        # Desktop GUI application built with gpui-kit
```

- Keeping `keepassz-core` free of `gpui-kit` lets core unit tests build and run rapidly without linking GPU/windowing dependencies, and enforces a clean dependency boundary.
- When implementing KeePassXC-Browser integration later, add a small third binary crate (e.g., `keepassz-proxy`) for the browser native messaging host so it stays lightweight without linking GPUI.

## Synchronization Strategy

Built-in synchronization is a core differentiator of KeePassZ. Because mobile companions (**KeePassium**, **KeePassDX**) sync directly with the same cloud files, KeePassZ must be a polite, conflict-safe KDBX citizen:

- **Storage Abstraction**: Uniform async backend trait (`stat` / `etag` / `mtime`, `download`, `upload_atomic` with conditional write or temp-file + rename where supported).
  - Initial backends: Local filesystem (for external sync folders), WebDAV, SFTP, Dropbox, Google Drive.
  - Future backends: OneDrive, iCloud Drive (via local path on macOS), S3-compatible storage.
- **Safe Conflict Handling (No Silent Data Loss)**:
  - Keep a local cached copy of the `.kdbx` file + last synced remote revision/ETag/hash so offline read/write always works.
  - Before pushing local changes, fetch remote metadata; if remote changed since last sync, download remote, perform **entry-level KDBX merge** (comparing UUIDs + `LastModificationTime`, preserving history entries, and keeping conflicted duplicates if needed), re-encrypt, and upload atomically.
  - Maintain automatic local rotating backups before every merge/overwrite.
- **OAuth & Credentials**:
  - Store cloud OAuth tokens / sync credentials in the OS keyring (Linux Secret Service / macOS Keychain / Windows Credential Manager) or an encrypted local config, never in plaintext.
  - **Cloud OAuth Production TODO**:
    - Dropbox currently ships with a development public PKCE App Key (`Full Dropbox` access) for early testing; submit for Dropbox Production approval before public release, and consider offering an optional `App Folder Only` second App Key (mirroring KeePassium's two-scope pattern).
    - Register official public OAuth apps for Google Drive and OneDrive, and migrate stored OAuth tokens / sync passwords from `chmod 0600` config into OS Keyring.

## Browser Integration (KeePassXC-Browser Compatibility)

Rather than building a custom browser extension, KeePassZ implements the **KeePassXC-Browser** protocol:

- Native messaging proxy binary + local IPC socket (Unix domain socket on Linux/macOS, named pipe on Windows) talking to the running KeePassZ desktop app.
- NaCl (`crypto_box` / `x25519-xsalsa20-poly1305`) encrypted session handshake and key association persisted per vault (compatible with `KeePassXC-Browser Settings` custom data where appropriate).
- Supported operations: `get-databasehash`, `associate`, `test-associate`, `get-logins`, `set-login`, `generate-password`, `get-totp`, `lock-database`.

## Security & Memory Hygiene

- **Zeroization**: Wrap master keys, derived credentials, and plaintext secrets in `secrecy` / `zeroize` types so sensitive bytes are wiped on drop.
- **Auto-Lock**: Configurable idle timeout, lock on system sleep/screen lock, and manual lock shortcut; locking drops the decrypted vault from memory completely.
- **Clipboard Hygiene**: Automatic clipboard clear after a configurable timeout (e.g., 30 seconds), only clearing if the clipboard still contains the copied secret; mark sensitive copies appropriately where the OS/display server supports it.
- **Atomic Local Saves**: Write updated `.kdbx` to a temporary file in the same directory, `fsync`, and atomically rename over the target (with optional `.bak` backup) to prevent corruption on crash or power loss.
- **Performance Tuning**: Enable CPU-accelerated AES (`aes_armv8` on aarch64, AES-NI on x86_64) in `.cargo/config.toml` for fast Argon2/AES KDBX unlock.

## UI Framework Notes (`gpui-kit`)

- Single crate dependency: `gpui-kit` (currently `0.11.x`), re-exporting `gpui`, `gpui-base`, `gpui-component`, and default icon assets.
- Use `gpui-kit`'s `Root`, semantic `Theme` (supporting light & dark modes), `Input`, `Button`, `VirtualList`, `Dialog`, `Sheet`, `Popover`, `Notification`, and `Dropdown`/`Select` components.
- Leverage `gpui-kit`'s `test-support` feature for automated headless UI integration tests (focus, typing, selection, keyboard shortcuts, and AccessKit accessibility assertions) alongside real desktop visual verification.

## Phased Roadmap

### Foundation & Tooling (Current)
- Repository setup, MIT license, README, architecture & policy docs.
- Rust toolchain, GPUI Kit & `keepass-rs` build environment verification.
- GUI inspection/testing workflow and reference analysis (1Password, Enpass).

### Local KDBX Desktop MVP
- Create, open, unlock (password + keyfile), lock, and atomically save KDBX 4 vaults.
- Three-pane UI: sidebar (groups/categories, favorites, tags, trash), searchable item list, detail viewer & inline editor.
- Password generator (random & passphrase) and live TOTP viewer.
- Clipboard copy with auto-clear and idle auto-lock.

### Built-in Cloud & Protocol Sync
- Local cache + remote change detection + entry-level KDBX merge + rotating backups.
- Sync backends: WebDAV, SFTP, Dropbox, Google Drive.
- Clear sync status indicator, manual sync trigger, and conflict/error recovery UI.

### Browser Integration & Polish
- KeePassXC-Browser native messaging protocol support (Linux, macOS, Windows).
- Password health / audit views (weak, reused, expired, TOTP missing).
- Attachments, custom icons / favicon fetching (opt-in), entry history viewer, CSV/1PUX import.
- Cross-platform packaging (Arch/AUR, Flatpak/AppImage, macOS `.app`/`.dmg`, Windows installer).
