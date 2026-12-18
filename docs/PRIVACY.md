# KeePassZ Privacy Policy

*Last updated: 2026*

KeePassZ is an open-source, offline-first password manager. Your privacy and security are fundamental to how KeePassZ is designed: **KeePassZ collects no telemetry, analytics, crash reports, or personal data, and operates no backend servers.**

This Privacy Policy explains what data KeePassZ accesses on your device and when you optionally connect a third-party cloud storage provider for vault synchronization.

---

## 1. Local-First Design & Zero Telemetry

- **No developer servers**: KeePassZ runs entirely on your computer. It does not send your passwords, vault files, usage statistics, IP address, or device identifiers to the developer or any third party.
- **Local encryption**: Your vault is stored in the standard **KDBX 4** (`.kdbx`) format and is encrypted locally with your master password (and optional keyfile) before it is written to disk or uploaded to any sync destination. Your master password, keyfile, and decrypted vault entries are never transmitted over the network.
- **No network activity by default**: If you do not configure built-in cloud or WebDAV sync, KeePassZ makes no external network requests.

---

## 2. Optional Cloud Synchronization

KeePassZ offers optional built-in synchronization with Google Drive, Dropbox, OneDrive, and WebDAV. When you explicitly connect a cloud provider in KeePassZ, the application communicates **directly from your device** to that provider's API — never through an intermediary server operated by KeePassZ.

### Google Drive

- **Scope requested**: `https://www.googleapis.com/auth/drive.file` (non-sensitive, single-file access).
- **Data accessed**:
  - Only the specific encrypted `.kdbx` vault file that you explicitly create through KeePassZ or select using Google Picker. KeePassZ cannot list, read, or modify any other files in your Google Drive.
  - Your Google account email address (via the Google Drive `about` endpoint), used solely to display which account is connected in **Settings → Sync**.
- **Google API Services User Data Policy**: KeePassZ's use and transfer to any other app of information received from Google APIs will adhere to the [Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy), including the Limited Use requirements.

### Dropbox

- **Access level**: Full Dropbox access (`account_info.read`, `files.metadata.read`, `files.content.read`, `files.content.write`), required so you can share and synchronize a single `.kdbx` file with other KeePass-compatible apps across devices.
- **Data accessed**:
  - Your Dropbox account display information (name or email), used solely to display the connected account in **Settings → Sync**.
  - Folder and `.kdbx` file listings when you browse your Dropbox to select a vault.
  - Read and write access to the encrypted `.kdbx` vault file you choose to synchronize.

### OneDrive (Personal Microsoft Accounts)

- **Scopes requested**: `Files.ReadWrite`, `User.Read`, and `offline_access` (Microsoft Graph).
- **Data accessed**:
  - Your basic Microsoft account profile information (`userPrincipalName`, `mail`, `displayName`), used solely to display the connected account in **Settings → Sync**.
  - Folder and `.kdbx` file listings when you browse your OneDrive to select a vault.
  - Read and write access to the encrypted `.kdbx` vault file you choose to synchronize.

### WebDAV

- Connects directly to the server URL you specify using the credentials you provide, solely to read and write your encrypted `.kdbx` vault file.

---

## 3. How Data Is Used, Stored, and Shared

- **Purpose limitation**: Data obtained from cloud storage APIs is used solely to synchronize your encrypted `.kdbx` vault and display connection status inside KeePassZ.
- **Local storage**: OAuth access tokens, refresh tokens, sync profile metadata (such as the connected account label and remote file path/ID), and WebDAV settings are stored locally on your device in KeePassZ's configuration file (`config.json` in your operating system's standard application configuration directory).
- **No third-party sharing, advertising, or AI training**: KeePassZ does not sell, rent, share, or disclose your data to any third party, does not use your data for advertising or profiling, and does not use data obtained from Google, Dropbox, Microsoft, or your local vault to train generalized AI or machine learning models.

---

## 4. Browser Extension & Local Features (Quick Unlock)

- **Browser extension**: The KeePassZ browser extension inspects web page login/passkey forms and active tab URLs strictly locally in your browser so it can offer autofill, passkeys, and credential saving. It communicates exclusively with your local KeePassZ desktop application over encrypted Native Messaging on your own device. The extension makes **no external network requests** and stores only its local settings and temporary session state in browser storage.
- **KeePassXC-Browser compatibility**: KeePassZ also supports local IPC communication with the KeePassXC-Browser extension strictly on your device. No browser data is transmitted over the internet.
- **Quick Unlock**: Fingerprint, Touch ID, and Windows Hello features rely on your operating system's native authentication and keystore mechanisms. Biometric data never leaves your device and is never accessible to KeePassZ.

---

## 5. Data Retention, Deletion, and Revoking Access

Because KeePassZ does not store any user data on external servers, you remain in full control of retention and deletion:

- **Disconnect sync**: Removing a sync connection in **Settings → Sync** deletes the associated tokens and sync configuration from your local `config.json`.
- **Revoke cloud permissions**: You may revoke KeePassZ's OAuth access at any time through your cloud provider's account settings:
  - Google: [Google Account Third-Party Connections](https://myaccount.google.com/connections)
  - Dropbox: [Dropbox Connected Apps](https://www.dropbox.com/account/connected_apps)
  - Microsoft: [Microsoft Account App Permissions](https://account.live.com/consent/Manage)
- **Delete local data**: You can delete your local `.kdbx` vault files, `.keepassz-backups/` directory, and KeePassZ configuration directory directly from your device at any time.

---

## 6. Changes to This Policy

Updates to this Privacy Policy will be published transparently in the KeePassZ repository. Material changes will be reflected in the "Last updated" date above.

---

## 7. Contact

If you have questions or privacy concerns regarding KeePassZ, please open an issue on GitHub:

- **GitHub Issues**: <https://github.com/yayugu/keepassz/issues>
