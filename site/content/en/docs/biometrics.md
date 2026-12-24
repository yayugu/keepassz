---
title: Biometrics & Quick Unlock
description: "Unlock KeePassZ with Touch ID on macOS, Windows Hello on Windows, or your fingerprint on Linux."
eyebrow: Docs
---

# Biometrics & Quick Unlock

Quick Unlock lets you re-open a locked vault — and confirm passkey sign-ins — with your fingerprint, face, or Apple Watch instead of typing your master password every time.

---

## Enabling Quick Unlock

![Quick Unlock settings in KeePassZ under Settings → Security](/assets/docs/biometrics-security.webp)

Open **Settings → Security** and turn on **Unlock with Touch ID**, **Unlock with Windows Hello**, or **Unlock with Fingerprint**.

- **During a session (all platforms):** Unlock once with your master password when you open KeePassZ. Until you quit the app, biometrics can unlock your vault whenever it auto-locks.
- **Keep after restart (macOS & Windows):** Turn on **Keep after restart** right below it so Touch ID or Windows Hello works immediately even after quitting KeePassZ or rebooting your computer. Your key is protected by your device's security chip (**Secure Enclave** on Mac, **TPM 2.0** on Windows).

---

## Setup by Platform

### macOS (Touch ID & Apple Watch)

Works on any Mac with Touch ID (or a paired Apple Watch). Turn on **Unlock with Touch ID** — and optionally **Keep after restart** — in **Settings → Security**.

### Windows (Windows Hello)

Requires Windows Hello (fingerprint, facial recognition, or PIN) set up in Windows Settings on a PC with **TPM 2.0**.

Turn on **Unlock with Windows Hello** in **Settings → Security**. When you enable **Keep after restart**, Windows Hello will ask you to verify once to create the hardware-protected key.

### Linux (Fingerprint & System Authentication)

On Linux, KeePassZ uses **`fprintd`** to read your fingerprint sensor directly on the lock screen (with no extra popup dialog), and **`polkit`** for PAM system authentication and passkey verification.

#### 1. Install the System Authentication Policy

Run this command once so Linux allows KeePassZ to request system authentication:

```bash
curl -fsSL https://raw.githubusercontent.com/yayugu/keepassz/main/data/polkit/org.keepassz.KeePassZ.policy \
  | sudo tee /usr/share/polkit-1/actions/org.keepassz.KeePassZ.policy >/dev/null
```

#### 2. Set Up Your Fingerprint Reader (Optional)

If your Linux machine has a fingerprint reader:

1. Install `fprintd` from your distro's package manager (for example: `sudo pacman -S fprintd` on Arch, `sudo apt install fprintd libpam-fprintd` on Ubuntu/Debian, or `sudo dnf install fprintd fprintd-pam` on Fedora).
2. Enroll your fingerprint if you haven't already:

```bash
fprintd-enroll
```

3. Make sure fingerprint authentication (`pam_fprintd.so`) is enabled for `polkit-1` in your system's PAM settings.
4. Enable **Unlock with Fingerprint** in **Settings → Security**. Next time your vault locks, just touch the sensor directly from the KeePassZ lock screen.
