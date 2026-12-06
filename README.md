# KeePassZ

A fast, modern, open-source, and free password manager built in Rust.

KeePassZ aims to deliver a password manager that anyone can use effortlessly — combining the openness and interoperability of the KeePass (KDBX) ecosystem with a clean, modern desktop experience and built-in multi-device synchronization.

## Goals & Principles

- **Good Enough UI**: A clean, modern, and intuitive desktop interface with no unnecessary quirks. Designed so people coming from mainstream password managers like 1Password or Enpass feel right at home immediately.
- **Built-in Sync**: Native synchronization out of the box (something KeePassXC intentionally leaves to external tools). Supports **Google Drive** (recommended — single-file `drive.file` access), **Dropbox**, **OneDrive**, and **WebDAV** — plus automatic detection and live reload for locally synced folders (Dropbox, OneDrive, iCloud Drive, Google Drive, Syncthing, Nextcloud). See [docs/SYNC_GUIDE.md](docs/SYNC_GUIDE.md).
- **Low Memory & Fast**: Implemented natively in Rust with GPU-accelerated rendering, keeping memory consumption minimal and startup/interaction snappy even on older hardware.
- **100% Open Source & Free**: MIT-licensed, zero paywalls, zero vendor lock-in, built on the standard KDBX format.

## Initial Scope & Ecosystem

KeePassZ starts by focusing deeply on a great **desktop application** (Linux, macOS, Windows), while cooperating cleanly with the best existing tools in the KeePass ecosystem:

- **Browser Extension**: Use the [KeePassXC-Browser](https://github.com/keepassxreboot/keepassxc-browser) extension. KeePassZ speaks the KeePassXC-Browser native messaging protocol (enable it in Settings → Browser, then click Connect in the extension), so browser autofill and passkeys work without maintaining yet another extension. Browser connections and passkeys are stored exactly like KeePassXC stores them, so the same vault works with either app.
- **System authentication**: After the first master-password unlock, Quick Unlock re-opens the vault with your fingerprint (Linux: right on the lock screen via fprintd, plus polkit's dialog for face / security key / login password), Touch ID (macOS), or Windows Hello until the app quits. Websites that require passkey user verification use the same prompt. On Linux, install the polkit policy once: `sudo install -m 644 data/polkit/org.keepassz.KeePassZ.policy /usr/share/polkit-1/actions/`.
- **Smartphones**: Use [KeePassium](https://keepassium.com/) or [Strongbox](https://strongboxsafe.com/) on iOS, and [Keepass2Android](https://github.com/PhilippC/keepass2android) (built-in cloud API sync) or [KeePassDX](https://www.keepassdx.com/) (offline + Syncthing / FolderSync) on Android. KeePassZ merges standard KDBX 4 vaults cleanly alongside them — see [docs/SYNC_GUIDE.md](docs/SYNC_GUIDE.md) for setup details.

## Tech Stack

- **Language**: [Rust](https://www.rust-lang.org/)
- **KeePass / KDBX Engine**: [`keepass`](https://github.com/sseemayer/keepass-rs) (`keepass-rs`)
- **UI Framework**: [`gpui-kit`](https://github.com/longbridge/gpui-kit) ([GPUI Kit](https://gpui-kit.com) — built on Zed's GPU-accelerated GPUI with styled desktop components, AccessKit accessibility, and headless UI integration tests)

## Architecture & Development Policy

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the design direction, KDBX compatibility & sync strategy, UI layout guidelines, security practices, and milestone roadmap.

Rust sources are kept `rustfmt`-clean (`cargo fmt --all`). Enable the pre-commit check once per clone with `git config core.hooksPath .githooks`.

## Status

KeePassZ is in early pre-alpha setup. Core design, tooling, and documentation are being prepared before initial implementation.

## License

MIT License — Copyright (c) 2026 [yayugu](https://github.com/yayugu). See [LICENSE](LICENSE) for details.
