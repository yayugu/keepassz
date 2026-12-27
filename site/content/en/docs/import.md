---
title: Import & Migration
description: "Move your logins, 2FA codes, cards, notes, and passkeys into KeePassZ from another KeePass app, 1Password, Bitwarden, web browsers, Apple Passwords, or any CSV export."
eyebrow: Docs
---

# Import & Migration

**Already using another KeePass app?** You don't need to import anything — open your existing `.kdbx` vault directly.

**Coming from 1Password, Bitwarden, a web browser, or Apple Passwords?** Export a file below and import it straight into KeePassZ.

**Using another password manager (or a spreadsheet)?** Import a `.csv` file directly for logins, 2FA codes, and notes, or convert structured items into `.kdbx` — see [From Other Password Managers](#from-other-password-managers).

---

## From KeePass Apps

KeePassXC, KeePassium, Strongbox, KeePassDX, Keepass2Android, and other KeePass-compatible apps all use the same `.kdbx` vault file as KeePassZ.

Open KeePassZ, click **I already have a vault**, and pick your `.kdbx` file (or connect your cloud storage). You can keep using KeePassZ alongside those apps on the same vault.

---

## From 1Password, Bitwarden & Browsers

Open your vault in KeePassZ, go to **Settings → Vault → Import** (or choose **Import** right after creating a new vault), and select the file exported below. KeePassZ detects the format automatically, skips exact duplicates, and saves the imported items to your vault.

### 1Password

1. Open the **1Password** desktop app (1Password only supports exporting from its desktop apps, not the web).
2. Choose **File → Export** on Mac, or **`⋮` → Export** on Windows and Linux, then pick the account or vault you want to move.
3. Choose **1PUX (.1pux)**, save the file, and import it into KeePassZ.

### Bitwarden

1. Open Bitwarden (web or desktop) and go to **Tools → Export Vault**.
2. Choose **`.zip`** if it's available — it includes file attachments (only available for personal vaults on paid Bitwarden plans). Otherwise, choose the unencrypted **`.json`** option — not **`.json (Encrypted)`**.
3. Download the file and import it into KeePassZ.

### Chrome, Edge & Chromium Browsers

1. Open your browser's password manager settings (such as `chrome://password-manager/settings` in Chrome or `edge://wallet/passwords` in Edge).
2. Export your passwords to a `.csv` file and import it into KeePassZ.

### Firefox

1. Open `about:logins` in Firefox.
2. Click the **`⋯`** menu in the top right and choose **Export Logins…**.
3. Save the `.csv` file and import it into KeePassZ.

### Apple Passwords

1. On Mac, open the **Passwords** app (or **System Settings → Passwords** on older macOS).
2. Choose **File → Export All Passwords to File…** from the menu bar.
3. Save the `.csv` file and import it into KeePassZ.

---

## From Other Password Managers

### Import via CSV

Most password managers (such as LastPass, NordPass, Dashlane, Keeper, and Proton Pass) can export an unencrypted `.csv` file. Select that `.csv` file in **Settings → Vault → Import** (or **Import** when creating a new vault).

- **What imports:** Website logins (title, URL, username or email, password), 2FA secrets (`otpauth://` URIs or Base32 keys), notes, and folders or categories (imported as tags).
- **Custom CSV files:** Any UTF-8 `.csv` with a header row works as long as it includes a `password` column and at least one of `url`, `username`, or `title` (for example: `title,url,username,password,totp,notes,tags`).
- **What CSV leaves out:** Most CSV exports omit or flatten credit cards, identities, passkeys, file attachments, and custom fields. Check any non-login items before deleting your old vault.

### Full Migration via `.kdbx`

If your export includes cards, custom fields, or another format (such as JSON) that CSV doesn't cover:

- **Convert to `.kdbx` locally:** Because KeePassZ uses the standard `.kdbx` format, you can convert any export into a `.kdbx` vault with a local script or CLI tool and open it directly in KeePassZ. See **[`kdbx-format.txt`](https://keepassz.yayugu.net/kdbx-format.txt)** for KeePassZ's complete KDBX 4 field, template, tag, TOTP, and passkey specification in a single plain-text file.
- **Request native support:** Feel free to [open an issue on GitHub](https://github.com/yayugu/keepassz/issues) if you'd like built-in import support for your password manager.

---

## After Importing

- **Delete the exported file:** Exported files aren't encrypted. Once you've confirmed everything looks right in KeePassZ (including any non-login items if you imported via CSV), delete the exported file and empty your Trash / Recycle Bin.
- **Passkeys:** Most password managers don't include passkeys when exporting files (except Bitwarden). Your existing passkeys keep working as usual — whenever you sign in to one of those sites, you can add a new passkey in its account settings to save it in KeePassZ, then remove the old one when you're ready.
