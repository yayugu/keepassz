---
title: Import & Migration
description: "Move your logins, 2FA codes, cards, notes, and passkeys into KeePassZ from another KeePass app, 1Password, Bitwarden, Chrome, Firefox, Apple Passwords, or any other password manager."
eyebrow: Docs
---

# Import & Migration

**Already using another KeePass app?** You don't need to import anything — just open your existing `.kdbx` vault directly.

**Coming from 1Password, Bitwarden, Chrome, Firefox, or Apple Passwords?** Export a file from your current app and import it straight into KeePassZ.

**Using another password manager?** There are still ways to bring your data over — see [For Others](#for-others) below.

---

## From KeePass Apps

KeePassXC, KeePassium, Strongbox, KeePassDX, Keepass2Android, and other KeePass-compatible apps all use the same `.kdbx` vault file as KeePassZ.

Open KeePassZ, click **I already have a vault**, and pick your `.kdbx` file (or connect your cloud storage). You can keep using KeePassZ alongside those apps on the same vault.

---

## From 1Password, Bitwarden, Chrome, Firefox & Apple Passwords

Open your vault in KeePassZ, go to **Settings → Vault → Import** (or choose **Import** right after creating a new vault), and select the file you exported below. KeePassZ detects the format automatically, skips exact duplicates, and saves the imported items to your vault.

### 1Password

1. Open the **1Password** desktop app (1Password only supports exporting from its desktop apps, not the web).
2. Choose **File → Export** on Mac, or **`⋮` → Export** on Windows and Linux, then pick the account or vault you want to move.
3. Choose **1PUX (.1pux)**, save the file, and import it into KeePassZ.

### Bitwarden

1. Open Bitwarden (web or desktop) and go to **Tools → Export Vault**.
2. Choose **`.zip`** if it's available — it includes file attachments (only available for personal vaults on paid Bitwarden plans). Otherwise, choose the unencrypted **`.json`** option — not **`.json (Encrypted)`**.
3. Download the file and import it into KeePassZ.

### Google Chrome

1. Open `chrome://password-manager/settings` in Chrome.
2. Next to **Export passwords**, click **Download file**.
3. Save the `.csv` file and import it into KeePassZ.

### Firefox

1. Open `about:logins` in Firefox.
2. Click the **`⋯`** menu in the top right and choose **Export Logins…**.
3. Save the `.csv` file and import it into KeePassZ.

### Apple Passwords

1. On Mac, open the **Passwords** app (or **System Settings → Passwords** on older macOS).
2. Choose **File → Export All Passwords to File…** from the menu bar.
3. Save the `.csv` file and import it into KeePassZ.

### After Importing

- **Delete the exported file:** Exported files aren't encrypted. Once everything looks right in KeePassZ, delete the file and empty your Trash / Recycle Bin.
- **Passkeys:** Bitwarden's `.zip` and `.json` exports include passkeys, while most other exports don't. Usually the simplest option is to register a new passkey on each site in KeePassZ (for non-system password managers, the [For Others](#for-others) approach can sometimes extract them).

---

## For Others

If your password manager isn't listed above (such as Enpass, LastPass, Dashlane, NordPass, or Proton Pass) — or if something didn't import the way you expected — feel free to [open an issue on GitHub](https://github.com/yayugu/keepassz/issues) to request support.

In the meantime, because KeePassZ uses the open `.kdbx` format, another option is to ask an AI tool that can work on local files to convert your export — or, for non-system password managers, sometimes pull items that exports leave out (like passkeys) — into a KeePassZ vault. If you already use a coding agent or a paid desktop AI app, use whatever you have; if not, free options like the **Gemini** desktop app (Task Mode) or the **ChatGPT** desktop app on Mac and Windows can work on local folders too.

### Steps

1. Put your exported file into a temporary folder. If you're adding to an existing KeePassZ vault, put a copy of your `.kdbx` file in that folder too.
2. Save your vault's master password in a text file named `master_password.txt` inside the same folder.
3. Open that folder in your AI app and paste the prompt below, filling in the bracketed parts.
4. Open the resulting `.kdbx` file in KeePassZ to check your items. Once everything looks right, delete the temporary folder.

```text
Migrate my passwords in this folder into a KeePassZ vault (.kdbx).

- Source: [e.g. "export.json from Enpass", or "I already imported into vault.kdbx, but passkeys from 1Password are missing — please extract them from my local 1Password data and add them to vault.kdbx"]
- Output: [e.g. "create migrated.kdbx" or "update vault.kdbx"]
- Master password: ./master_password.txt
- Privacy: read the source file and master_password.txt only from local scripts — never open them directly with a file-read tool or print passwords, TOTP secrets, or private keys in chat.
- Follow the KeePassZ vault format guide at https://keepassz.yayugu.net/kdbx-format.txt
- Install any missing tools or libraries you need (such as curl, Python, pykeepass, or keepassxc-cli), and clean up temporary scripts when done.

Verify that the vault opens cleanly with master_password.txt and summarize what was imported without showing any secrets.
```
