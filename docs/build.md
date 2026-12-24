# Build

Requires Rust. Always build `keepassz` and `keepassz-proxy` together so both binaries sit in the same output directory:

```bash
cargo build --release --locked -p keepassz -p keepassz-proxy
```

## macOS

macOS requires an `.app` bundle (`KeePassZ.app`) rather than running the raw `target/` binary directly.

```bash
# Build, bundle, sign, and launch (add --release for a release build)
scripts/run-macos-app.sh

# Package target/release binaries into KeePassZ.app + .dmg in target/dist/
scripts/build-macos-app.sh
```

### Code Signing & Touch ID

Without signing credentials, the scripts use ad-hoc signing (`-`), which runs normally and supports session-only Touch ID.

**Keep after restart** (persistent Touch ID backed by the Secure Enclave / Data Protection Keychain) requires signing with an Apple Development or Developer ID certificate and a provisioning profile:

1. Copy `data/macos/Signing.env.example` to `data/macos/Signing.local.env` and set `MACOS_TEAM_ID` and `CODESIGN_IDENTITY`.
2. Run `scripts/macos-fetch-profile.sh` (uses Xcode to fetch and save `data/macos/KeePassZ.provisionprofile`).
3. Run `scripts/run-macos-app.sh` or `scripts/build-macos-app.sh` (pass `--unsigned` to force ad-hoc signing instead).

## Linux

Requires `pkg-config`, `fontconfig`, `freetype`, `libxcb`, `libxkbcommon` (`-x11`), and `wayland` development headers.

```bash
# Optional: package target/release binaries into an AppImage in target/dist/
scripts/build-appimage.sh

# Optional: install desktop entry and icons (~/.local/share, or set PREFIX=/usr/local)
scripts/install-linux-desktop.sh

# Optional: install polkit policy for Quick Unlock and passkey verification
sudo install -Dm644 data/polkit/org.keepassz.KeePassZ.policy \
  /usr/share/polkit-1/actions/org.keepassz.KeePassZ.policy
```

## Windows

Requires Visual Studio C++ Build Tools. Keep `keepassz.exe` and `keepassz-proxy.exe` in the same folder.

## Browser Extension

See [`extension/README.md`](../extension/README.md).
