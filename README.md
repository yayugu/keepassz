# KeePassZ

A fast, open-source KDBX4 password manager built in Rust.

## Highlights

- **Modern Desktop UI**: Clean, familiar interface across Linux, macOS, and Windows.
- **Browser Extension**: Autofill logins, 2FA codes, cards, and passkeys with the KeePassZ extension ([Chrome Web Store](https://chromewebstore.google.com/detail/keepassz-password-manager/lmadjbefhiocnmhpcjaboejkcdjcfmmh) / [Firefox Add-ons](https://addons.mozilla.org/firefox/addon/keepassz-password-manager/)).
- **Built-in Sync**: Native Google Drive, Dropbox, OneDrive, and WebDAV sync with conflict-safe KDBX merging, plus live reload for locally synced folders. See the [Sync Guide](https://keepassz.yayugu.net/sync).
- **Fast & Lightweight**: Native Rust with GPU-accelerated rendering and low memory usage.
- **Quick Unlock**: Fingerprint, Touch ID, and Windows Hello support. On macOS and Windows, Touch ID and Windows Hello keep working across restarts.
- **Open & Interoperable**: MIT-licensed, standard KDBX4 format with zero vendor lock-in — pairs cleanly with mobile KeePass apps (KeePassium, Strongbox, Keepass2Android, KeePassDX).

## Tech Stack

- **Language**: [Rust](https://www.rust-lang.org/)
- **KDBX Engine**: [`keepass-rs`](https://github.com/sseemayer/keepass-rs)
- **UI Framework**: [`gpui-kit`](https://github.com/longbridge/gpui-kit)

## License

MIT License — Copyright (c) 2026 [yayugu](https://github.com/yayugu). See [LICENSE](LICENSE) for details.
