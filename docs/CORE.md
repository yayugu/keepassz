# Core Architecture & Invariants

Crate boundaries, KDBX4 compatibility contracts, and security/protocol invariants for KeePassZ (`keepassz-core`, `keepassz-proxy`, `keepassz-auth`). Keep this document limited to boundaries and rules that must not be broken — do not list source files or describe implemented features.

## Crate Boundaries

- **`keepassz-core`**: UI-independent domain logic (KDBX4 vault, sync, browser protocol, passkeys). Must stay free of `gpui-kit` so core and sync tests stay fast without GPU/windowing dependencies.
- **`keepassz-auth`**: OS authentication bindings (Linux polkit/fprintd, macOS LocalAuthentication, Windows Hello) and `SealedSecret`. Isolated so platform bindings can be cross-checked independently (`cargo check -p keepassz-auth --target ...`).
- **`keepassz-proxy`**: Native messaging host (`stdio` ⇄ IPC). **Must depend only on `std`** (zero third-party crates) because browsers spawn it per extension connection; never pull in GPUI or the KDBX/crypto stack.
- **`keepassz`**: Desktop GPUI application wiring the crates above.

## KDBX4 Interoperability Conventions

KeePassZ vaults are standard KDBX4 files shared with **KeePassXC**, **KeePassium**, **Strongbox**, and **KeePassDX**:

- **Archive & Recycle Bin**: Archive is a standard top-level KDBX4 group named `Archive` with `EnableSearching=false`, `EnableAutoType=false`, and `custom_data["keepassz.role"] = "archive"`; archived entries record their original group UUID in `entry.custom_data["keepassz.archived_from"]`. Trash uses standard KDBX4 `recycle_bin_uuid` / `recycle_bin_enabled`.
- **Format Version & File Permissions**: `keepass-rs` writes KDBX 4.1 only. KDBX 4.0 and 3.x vaults upgrade in memory on open; the first save of a KDBX 3.x vault must back up the original to `.keepassz-backups/` and notify the user. Never silently overwrite or downgrade KeePass 1 (`.kdb`) or KDBX 4.2+ files. Always preserve existing file permissions (new vaults use `0600`).
- **KDF Policy**: New vaults and vaults upgraded from KDBX 3.x / 4.0 use Argon2id with **32 MiB memory, 3 passes, 2 lanes** (`vault::default_kdf_config`). 32 MiB fits iOS AutoFill memory limits (KeePassium / Strongbox) while keeping unlocks sub-second on low-end phones. Existing KDBX 4.1 vaults keep their KDF.
- **`CustomData` Binary Trap**: `keepass-rs` parses any base64-looking `CustomData` value (browser keys, `"true"`, etc.) as binary. Always read custom data through `custom_data_str`.
- **Browser & Passkey Fields**: Keep KeePassXC-identical storage so one vault works in either app:
  - Browser associations in `Meta/CustomData["KPXC_BROWSER_<name>"]` (+ `_CREATED_<name>`), extra URLs in `KP2A_URL*`, and `Browser*` options (`BrowserHideEntry`, `BrowserSkipAutoSubmit`, `BrowserOnlyHttpAuth`, `BrowserNotHttpAuth`, `BrowserOmitWww`, `BrowserRestrictKey`). Preserve KeePassXC's `"KeePassXC-Browser Settings"` without deleting it.
  - Passkeys in `KPEX_PASSKEY_USERNAME`, `KPEX_PASSKEY_CREDENTIAL_ID` (protected, base64url), `KPEX_PASSKEY_PRIVATE_KEY_PEM` (protected, PKCS#8 PEM), `KPEX_PASSKEY_RELYING_PARTY`, `KPEX_PASSKEY_USER_HANDLE` (protected), `KPEX_PASSKEY_FLAG_BE/BS`, and the `Passkey` tag (also read Strongbox's `KPEX_PASSKEY_GENERATED_USER_ID` / `KPXC_PASSKEY_USERNAME`). Hide these from custom fields and preserve them across entry edits.
- **Custom Fields & TOTP**: Preserve arbitrary plain and `Protected="True"` `<String>` fields on round-trip. Support both `otp` (`otpauth://totp/...`) and legacy `TOTP Seed` (percent-encoding `#` etc. in issuer/account labels).

## Save & Merge Invariants

- **Never clobber external writes**: Every save path (entry edits, master password change, usage-count flush on lock/exit) must go through `Vault::save_file_merging`: re-read disk against `UnlockedVault::disk_sha256`, back up to `.keepassz-backups/` and merge if changed, re-check the hash right before atomic temp-file rename, and **never** overwrite a changed file that cannot be decrypted.
- **Change timestamps & tombstones**: Every move (Trash, Archive, Restore, group change, group deletion) must stamp `LocationChanged`, and every permanent deletion (entries, groups) must record `DeletedObjects`. Merges across KeePassZ, KeePassXC, and KeePassDX rely on both.
- **Conflict rules (`Vault::merge_from`)**:
  - A group deleted on one side survives if it was modified afterward or still contains any surviving entry/subgroup after merge.
  - A replaced entry version is filed into history once (ordered by modification time).
  - `CustomData` merges per key (newest wins) and does not propagate removals (matching KeePassXC).
  - `UsageCount` / `LastAccessTime` take the higher / later value.
  - Duplicate Recycle Bin or Archive groups resolve to the older one (tie-break: smaller UUID), moving entries over and deleting the duplicate.

## Browser Integration Invariants

- **Coexistence with KeePassXC**: Never reuse KeePassXC's IPC socket/pipe name. Never silently overwrite an unclaimed KeePassXC Desktop manifest — require explicit user consent and keep a `*.keepassz-backup` copy to restore when disabled.
- **Protocol & matching**:
  - Report version `2.7.10` so KeePassXC-Browser enables TOTP and password generation.
  - Database hash is the 32-char lowercase hex SHA-256 of the root group UUID (byte-identical to KeePassXC).
  - Never offer Archive, Trash, expired, or hidden entries. Allow `http` → `https` scheme upgrade, never `https` → `http` downgrade.
  - For `userVerification: "required"` passkeys, core must reject requests unless `verified` is true (verified via OS auth or master password prompt).
- **Headless testing**: `cargo run -p keepassz-core --example browser_host -- <vault> <password> --socket <path>`

## Authentication, Memory & Clipboard Security

- **OS auth (`keepassz-auth`)**:
  - Linux polkit actions must use `auth_self` (never `_keep`), so every unlock/verification prompts fresh authentication.
  - `fprintd` allows only one active claimant: release the reader on window focus loss and before launching polkit's dialog, or system lockscreen / `sudo` / polkit break.
- **Quick Unlock**: `SealedSecret` (master password sealed with XSalsa20-Poly1305 under an ephemeral key) must stay strictly in memory — never written to disk, and cleared on quit, setting off, or failed unlock. The only exception is Windows **Keep after restart** (`keepassz_auth::persist`, `quick_unlock_store`): there the master password of one vault is sealed to a key that only a Windows Hello signature from the TPM can recover, and saved to `%LOCALAPPDATA%\keepassz\quick-unlock.json`; turning either setting off deletes the file and the Windows Hello key. See [WINDOWS.md](WINDOWS.md#5-quick-unlock-keep-after-restart).
- **Zeroization**: Hold master passwords and secrets in `secrecy::SecretString` / `zeroize` types; locking must drop `VaultWorkspace`.
- **Clipboard hygiene**: Sensitive clipboard auto-clear must only clear if the clipboard still matches the copied secret. On Windows, always write secrets through `crates/keepassz/src/secret_clipboard.rs` so they are excluded from Clipboard History (Win+V) and Cloud Clipboard.
