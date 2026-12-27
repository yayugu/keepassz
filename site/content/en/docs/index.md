---
title: Getting Started
description: "Install KeePassZ on Windows, macOS, or Linux, and create or open your password vault."
eyebrow: Docs
---

# Getting Started

KeePassZ needs no account or sign-up. Install the desktop app, create a vault (or open one you already have), and add the browser extension.

---

## 1. Install the Desktop App

Download the package for your system from [**GitHub Releases**](https://github.com/yayugu/keepassz/releases/latest).

### macOS

1. Download **`KeePassZ-<version>-macos-arm64.dmg`**.
2. Open the `.dmg`, drag **KeePassZ** into **Applications**, and launch it.

### Windows

1. Download **`KeePassZ-<version>-windows-x64.zip`**.
2. Extract the whole folder somewhere permanent (for example, `C:\Users\<you>\Apps\KeePassZ`).
3. Open **`keepassz.exe`**.

> **Keep the folder intact:** Leave `keepassz.exe` and `keepassz-proxy.exe` side by side in the same folder — the browser extension uses `keepassz-proxy.exe` to talk to the app.

### Linux

1. Download **`KeePassZ-<version>-linux-x86_64.AppImage`** (or **`linux-aarch64.AppImage`** on ARM64).
2. Make it executable and run it:

```bash
chmod +x KeePassZ-*.AppImage && ./KeePassZ-*.AppImage
```

---

## 2. Create or Open a Vault

On first launch, KeePassZ asks whether you want to start fresh or open an existing vault:

![Welcome to KeePassZ screen with Create a new vault and I already have a vault](/assets/docs/first-vault.webp)

### Create a New Vault

1. Click **Create a new vault**.
2. Give your vault a name (such as `Personal`) and choose where to save the `.kdbx` file.
3. Set a strong **master password** (and optionally add a keyfile).

> **Don't lose your master password:** KeePassZ has no servers and no account recovery. Nobody can reset a forgotten master password for you.

### Open an Existing Vault

If you're setting up a second computer — or coming from another KeePass-compatible app on desktop or mobile:

1. Click **I already have a vault**.
2. Pick a `.kdbx` file on your computer, **or** sign in directly to **Google Drive**, **Dropbox**, **OneDrive**, or **WebDAV** to download and sync your cloud vault in one step.

---

## 3. Next Steps

- **[Import & Migration](/docs/import)** — Move your logins, 2FA codes, cards, notes, and passkeys from another KeePass app, 1Password, Bitwarden, web browsers, Apple Passwords, or any CSV export.
- **[Browser Extension](/docs/browser)** — Connect Chrome or Firefox in one click to autofill passwords, 2FA codes, and passkeys.
- **[Cloud & WebDAV Sync](/docs/sync)** — Sync your vault across computers, iPhone, and Android.
- **[Biometrics & Quick Unlock](/docs/biometrics)** — Unlock with Touch ID, Windows Hello, or your fingerprint on Linux.
- **[Security](/docs/security)** — How KeePassZ protects your vault, biometric keys, browser connection, and cloud sync.
