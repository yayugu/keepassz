---
title: Browser Extension
description: "Connect the KeePassZ extension in Chrome or Firefox to autofill logins, 2FA codes, and passkeys."
eyebrow: Docs
---

# Browser Extension

The KeePassZ browser extension fills passwords, 2FA codes, and passkeys, generates strong passwords on sign-up forms, and saves new logins straight to your vault. It communicates strictly with the KeePassZ app on your computer — never over the internet.

---

## 1. Install & Pair

1. Install the extension for [**Chrome**](https://chromewebstore.google.com/detail/keepassz-password-manager/lmadjbefhiocnmhpcjaboejkcdjcfmmh) or [**Firefox**](https://addons.mozilla.org/firefox/addon/keepassz-password-manager/).
2. Open the **KeePassZ** desktop app and unlock your vault.
3. Click the **KeePassZ** icon in your browser toolbar, then click **Connect** when KeePassZ asks **Pair browser extension?**.

![Approving the Pair browser extension prompt in KeePassZ](/assets/docs/browser-pairing.webp)

That's a one-time setup — the pairing is saved inside your vault.

---

## 2. Everyday Autofill, Saving & Passkeys

![Autofilling a login from the in-field KeePassZ menu in the browser](/assets/docs/browser-autofill.webp)

### Filling Logins & 2FA Codes

- Click any username, password, or verification-code field (or click the **KeePassZ icon** inside the field) to pick an account for the current website.
- Multi-step sign-in pages (where email, password, and 2FA appear on separate screens) are handled automatically step by step.
- You can also click the toolbar icon at any time to search your vault, copy a field, or fill the active tab.

### Generating & Saving Passwords

- When signing up for a new account, open the inline menu or toolbar popup to generate a random password or memorable passphrase and fill it right into the form.
- After you sign in to a site that isn't in your vault yet — or change an existing password — KeePassZ offers to **Save** or **Update** it in one click.

### Passkeys

- When a website offers to create or sign in with a **passkey**, KeePassZ handles the prompt in your browser and stores the passkey directly inside your vault item — so your passkeys sync across your devices right alongside your passwords.

---

## Troubleshooting

- **Browser says KeePassZ isn't connected:** Make sure the desktop app is open (or running in the menu bar / system tray) and check **Settings → Browser** to confirm **Browser integration** is enabled.
- **Windows:** Check that `keepassz.exe` and `keepassz-proxy.exe` are still together in the same folder. If you moved the folder, unlock your vault once in the desktop app so KeePassZ updates the location automatically.
- **Linux Flatpak / Snap browsers:** Sandboxed browser packages can block connections to local desktop apps. Standard system packages (`.deb`, `.rpm`, Arch packages, official tarballs) work out of the box.
