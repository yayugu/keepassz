---
title: Cloud & WebDAV Sync
description: "Sync your encrypted vault across computers, iPhone, and Android using Google Drive, Dropbox, OneDrive, WebDAV, or any synced folder."
eyebrow: Docs
---

# Cloud & WebDAV Sync

KeePassZ lets you sync your vault across computers and phones using your own cloud storage — without creating a KeePassZ account or running a server.

Your vault is **encrypted on your device with your master password before it is saved or uploaded anywhere**, so your cloud provider can never read your passwords.

---

## Before You Pick: Check What Your Other Devices Support

The best sync method depends on **which devices and apps need to open your vault**:

- **Syncing with an iPhone or Android phone:** Pick whichever KeePass-compatible app you prefer and choose a cloud service it supports:
  - **iOS** (e.g. *KeePassium*, *Strongbox*): works well with **iCloud Drive**, **Google Drive**, **Dropbox**, **OneDrive**, and **WebDAV**.
  - **Android**: depends on the app — for example, *KeePassDX* works smoothly with **Google Drive** (or a local folder synced with tools like Syncthing), while *Keepass2Android* includes built-in support for **Google Drive**, **Dropbox**, **OneDrive**, and **WebDAV**.
- **Syncing between computers only:** Any built-in cloud service, WebDAV server, or folder-syncing tool works.

![Sync settings in KeePassZ showing Google Drive, Dropbox, OneDrive, WebDAV, and Synced Folder tip](/assets/docs/sync-settings.webp)

---

## Way 1: Use Any Synced Folder on Your Computer

If you already have a folder on your computer that syncs across your devices (using iCloud Drive, a cloud provider's desktop app, Syncthing, or any other folder-syncing tool):

1. Save or move your `.kdbx` vault file into that synced folder.
2. Open that file in KeePassZ.

You don't need to sign in under **Settings → Sync**. KeePassZ watches the file on disk and automatically reloads updates when another device saves a change.

---

## Way 2: Built-in Google Drive, Dropbox, or OneDrive Sync

If you don't have (or don't want) a cloud provider's desktop sync app installed on a computer, KeePassZ can sync directly:

1. Open **Settings → Sync** (or choose **I already have a vault** on first launch).
2. Choose **Google Drive**, **Dropbox**, or **OneDrive** and sign in once in your browser.
3. Pick an existing `.kdbx` vault to link, or upload your current vault as a new file.

> **Google Drive privacy:** When you connect Google Drive, KeePassZ only receives permission to access the single `.kdbx` file you pick or create — never any other files in your Drive.

---

## Way 3: WebDAV (NAS & Nextcloud)

If you run your own NAS or Nextcloud / ownCloud server:

1. Open **Settings → Sync → WebDAV**.
2. Enter the full file URL ending in `.kdbx`, for example:
   - **Nextcloud / ownCloud:** `https://cloud.example.com/remote.php/dav/files/<user>/Personal.kdbx`
   - **NAS / WebDAV:** `https://nas.example.com/webdav/Personal.kdbx`
3. Enter your username and password (if 2FA is enabled on your server, create an **app password** in your server's settings).
4. Click **Connect & Sync**.

---

## Editing on Multiple Devices at Once

You don't have to worry about closing your vault on one device before editing on another. If two devices save changes before syncing, KeePassZ combines the updated items from both sides automatically instead of overwriting the whole file — and saves a local backup copy in `.keepassz-backups/` next to your vault beforehand.
