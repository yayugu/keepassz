---
title: Sync Guide
description: "How to sync your encrypted KDBX vault across devices with synced folders, Google Drive, Dropbox, OneDrive, or WebDAV."
nav: sync
---

# KeePassZ Sync Guide

KeePassZ stores your passwords in a standard encrypted **KDBX 4** file (`.kdbx`). Your vault is always encrypted locally with your master password (and optional keyfile) before it is written to disk or uploaded — cloud providers only ever see the encrypted blob.

Because KeePassZ uses conflict-safe entry-level merging, you can safely edit your vault across multiple computers and phones without losing changes.

---

## Choosing a Sync Method

| Approach | Best for | Setup effort | Cloud API permissions |
|---|---|---|---|
| **Synced Folder** (Dropbox, OneDrive, iCloud Drive, Google Drive, Syncthing, Nextcloud) | You already run a desktop sync client | **Easiest** — just open the `.kdbx` file in that folder | **None** |
| **Built-in Cloud API** (Google Drive, Dropbox, OneDrive) | You don't have a desktop sync client installed on this machine | **Easy** — sign in once in Settings → Sync | Provider-dependent (see below) |
| **WebDAV** | Self-hosted servers, NAS, or WebDAV-compatible cloud storage | **Manual** — enter file URL and credentials | Server credentials only |

---

## Option 1: Using an Existing Synced Folder (Recommended if You Already Have One)

If your computer already syncs a folder via **Dropbox**, **OneDrive**, **iCloud Drive**, **Google Drive for Desktop**, **Syncthing**, **Nextcloud**, **ownCloud**, **Proton Drive**, or **pCloud**:

1. Place your `.kdbx` file inside that synced folder.
2. Open it in KeePassZ (**This computer** in the setup wizard, or **Switch vault** from the lock screen).
3. You're done — **no Settings → Sync configuration is needed.**

KeePassZ automatically detects well-known synced folders (showing e.g. `Dropbox folder` or `Syncthing folder` in the sidebar and in **Settings → Sync**):

- **Automatic reload on external updates**: When another device syncs an updated `.kdbx` file into the folder, KeePassZ detects the disk change and reloads it automatically.
- **Conflict-safe saves**: If the file on disk changed while you were editing, KeePassZ backs up the previous file to `.keepassz-backups/`, merges both versions at the entry level, and saves the combined vault.

---

## Option 2: Built-in Cloud API Sync

If you don't have a desktop sync client installed on this machine (or prefer not to sync your entire cloud drive locally), connect KeePassZ directly in **Settings → Sync** (or during first-run setup).

When connecting an existing local vault in **Settings → Sync**, your local `.kdbx` file path always stays unchanged:

- **Google Drive (`drive.file`, recommended)**: Click **Sign in & Pick .kdbx** (opens Google Picker so you select an existing `.kdbx` to merge) or **Sign in & Upload** (creates a new `.kdbx` copy in Google Drive).
- **Dropbox & OneDrive**: Sign in, then click **Merge** on an existing `.kdbx` file or click **Upload & Sync** to upload a copy at a new path.

### Google Drive (Recommended)
- **Permissions (`drive.file` single-file access)**: Recommended for built-in API sync because KeePassZ strictly uses Google's non-sensitive `drive.file` scope, granting access only to the single `.kdbx` file rather than your entire drive.
  - When linking an existing vault, Google opens its hosted file picker so you choose the exact `.kdbx` file to share with KeePassZ.
  - When uploading a new vault, KeePassZ creates a new `.kdbx` file and only accesses that file.
  - KeePassZ **cannot** list or read any other files in your Google Drive, while still interoperating seamlessly with `.kdbx` files created by other KeePass apps.

### Dropbox
- **Permissions**: Dropbox API only offers *App Folder* (`/Apps/<AppName>/`) or *Full Dropbox*. Because each KeePass app receives a different app-specific folder name, sharing a single `.kdbx` file across different apps (such as KeePassZ and KeePassium or Keepass2Android) requires **Full Dropbox** permission.
- If you prefer not to grant full permission, use another sync method (such as **Google Drive** above or a **Synced Folder**) or a separate empty cloud drive.

### OneDrive
- **Accounts**: Supports personal Microsoft accounts (`@outlook.com`, `@hotmail.com`, `@live.com`, etc.).
- **Permissions**: Uses `Files.ReadWrite` (full OneDrive access) so KeePassZ can share the same `.kdbx` file with other KeePass apps. If you prefer not to grant full permission, use another sync method or a separate empty cloud drive.
- **Unverified publisher notice**: Because KeePassZ is an independent open-source project without a corporate Microsoft Partner registration, Microsoft's sign-in prompt may display an "Unverified" publisher notice. This is expected; you can safely proceed if you downloaded KeePassZ from the official release channel.

---

## Option 3: WebDAV

If you self-host (Nextcloud, ownCloud, Synology/QNAP NAS, etc.) or use a WebDAV-enabled storage provider (such as Koofr, Hetzner Storage Box, or InfiniCLOUD), select **WebDAV** in **Settings → Sync** and enter the full URL to your `.kdbx` file along with your username and password (or app password if your server uses 2FA).

---

## Companion Mobile Apps

KeePassZ is designed to share standard KDBX 4 vaults cleanly with mobile KeePass clients:

### iOS / iPadOS
- **[KeePassium](https://keepassium.com/)**: Recommended for direct cloud sync. Supports **Google Drive**, **Dropbox**, **OneDrive**, and **WebDAV** via Direct Connection (more reliable than iOS Files app providers). If syncing via Dropbox with KeePassZ, choose the **Full Access** Dropbox option in KeePassium (not *App Folder Only*) so both apps can open the exact same `.kdbx` path.
- **[Strongbox](https://strongboxsafe.com/)**: Also supports native sync with **Google Drive**, **Dropbox**, **OneDrive**, **iCloud Drive**, and **WebDAV**.

### Android
- **[Keepass2Android](https://github.com/PhilippC/keepass2android)**: Recommended if you want built-in direct cloud API sync on Android (**Google Drive**, **Dropbox**, **OneDrive**, **WebDAV**).
- **[KeePassDX](https://www.keepassdx.com/)**: Strictly offline by design (no internet permission). Pair it with an external sync app such as **Syncthing**, **FolderSync**, or **Round Sync** (works especially well alongside KeePassZ's synced-folder mode).
- **[Keyguard](https://github.com/AChep/keyguard-app)**: Supports KeePass vaults with **Google Drive**, **WebDAV**, and **S3**.

---

## Conflict Resolution, Backups & Master Password Changes

- **Offline first**: KeePassZ always keeps a local copy of your `.kdbx` vault, so unlocking, searching, autofilling, and editing work even when offline.
- **Entry-level merging**: If you edit your vault on your phone and your computer before syncing, KeePassZ merges both versions instead of overwriting one side. For any entry modified on both devices, the newest edit wins and the previous version is preserved in the entry's **History**. Moves to Trash/Archive and permanent deletions are also preserved.
- **Rotating local backups**: Before any merge or remote overwrite, KeePassZ saves a timestamped copy to `.keepassz-backups/` next to your local vault (keeping up to 10 recent backups).
- **Changing your master password**: Sync all of your devices *before* changing your master password so remote changes aren't left encrypted under the old password. After updating the password in **Settings → Vault**, run **Sync Now** (`Ctrl+Shift+S`), then unlock with the new password on your other devices.
