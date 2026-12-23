# KeePassZ

A fast, open-source KDBX4 desktop password manager built in Rust.

## Highlights

- **Modern Desktop UI**: Clean, familiar interface like mainstream password managers, across Linux, macOS, and Windows.
- **Built-in Sync**: Native Google Drive, Dropbox, OneDrive, and WebDAV sync with conflict-safe KDBX merging, plus live reload for locally synced folders. See [docs/SYNC_GUIDE.md](docs/SYNC_GUIDE.md).
- **Fast & Lightweight**: Native Rust with GPU-accelerated rendering and low memory usage.
- **Quick Unlock**: Fingerprint, Touch ID, and Windows Hello support after initial unlock. On Windows with TPM 2.0, Windows Hello keeps working after a restart.
- **Open & Interoperable**: MIT-licensed, standard KDBX4 format, zero vendor lock-in.

## Ecosystem

- **Browser Extension**: Official **KeePassZ Password Manager** extension for autofill, 2FA codes, cards, and passkeys — available on the [Chrome Web Store](https://chromewebstore.google.com/detail/keepassz-password-manager/lmadjbefhiocnmhpcjaboejkcdjcfmmh) (Chrome, Edge, Brave, Vivaldi, Chromium) and [Firefox Add-ons](https://addons.mozilla.org/firefox/addon/keepassz-password-manager/) (Firefox, LibreWolf).
- **Smartphones**: Uses standard KDBX4 vaults, so you can pair it with any KDBX-compatible mobile app (e.g., KeePassium or Strongbox on iOS, Keepass2Android or KeePassDX on Android).

## Tech Stack

- **Language**: [Rust](https://www.rust-lang.org/)
- **KDBX Engine**: [`keepass-rs`](https://github.com/sseemayer/keepass-rs)
- **UI Framework**: [`gpui-kit`](https://github.com/longbridge/gpui-kit)

## License

MIT License — Copyright (c) 2026 [yayugu](https://github.com/yayugu). See [LICENSE](LICENSE) for details.
