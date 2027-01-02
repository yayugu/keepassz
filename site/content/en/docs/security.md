---
title: Security
description: "How KeePassZ protects your vault, keys, browser connection, and cloud sync."
eyebrow: Docs
---

# Security

KeePassZ runs entirely on your device — there are no KeePassZ servers, accounts, or telemetry. Everything is built around the standard **KDBX 4** vault format and your operating system's native security boundaries.

---

## Vault Encryption

Every vault is a standard **KDBX 4** file encrypted locally with **AES-256** and authenticated with **HMAC-SHA-256**, using a key derived via **Argon2id** from your master password.

Argon2id parameters are tuned to balance brute-force resistance with cross-device compatibility — keeping attacks memory-hard while ensuring the same vault unlocks comfortably within iOS AutoFill memory limits on mobile KeePass apps.

## Sync with Your Own Cloud

By default, KeePassZ makes no network requests. When you explicitly configure sync, KeePassZ connects directly from your device to Google Drive, Dropbox, OneDrive, or WebDAV and transfers only the encrypted `.kdbx` file — so your cloud provider can never read what's inside.

## Quick Unlock

Quick Unlock is optional — you can unlock strictly with your master password, or enable biometrics so you don't have to retype a long password all day. During a session, Quick Unlock holds your master password encrypted in memory, releases it after OS verification, and wipes it when you quit.

Optional persistence across restarts (**Keep after restart**) is available where dedicated hardware can protect the key: **Secure Enclave** on macOS and **TPM 2.0** with Windows Hello on Windows. On Linux, where desktops lack a standard hardware-backed keystore, Quick Unlock stays session-only rather than storing a software-only key on disk.

## Browser Connection

The browser extension communicates locally with the desktop app over the browser's **Native Messaging** channel and a local socket restricted to your OS user account.

Pairing requires one-time approval in the desktop app, each session is encrypted with **X25519 / XSalsa20-Poly1305**, and KeePassZ checks the website's domain before offering logins or passkeys.

## Release Builds

Official desktop binaries and browser extensions are built and published from a clean checkout of the public repository in stateless CI.

Published releases are **immutable** and include **SLSA build provenance attestations**. You can verify a downloaded file or release tag with:

```bash
gh attestation verify <downloaded-file> -R yayugu/keepassz
gh release verify <tag> -R yayugu/keepassz
```
