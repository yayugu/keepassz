<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="data/icons/src/keepassz-dark.svg" />
    <img src="data/icons/src/keepassz-light.svg" width="84" height="84" alt="KeePassZ" />
  </picture>

  <h1>KeePassZ</h1>

  <p><strong>A modern password manager for desktop and browser.<br />No subscriptions. No accounts. Pure MIT.</strong></p>

  <p>
    <a href="https://keepassz.yayugu.net">Website</a>
    &nbsp;·&nbsp;
    <a href="https://keepassz.yayugu.net/docs">Docs</a>
    &nbsp;·&nbsp;
    <a href="https://keepassz.yayugu.net/#download">Download</a>
    &nbsp;·&nbsp;
    <a href="https://github.com/yayugu/keepassz/releases">Releases</a>
    &nbsp;·&nbsp;
    <a href="LICENSE">MIT License</a>
  </p>
</div>

<br />

<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/public/assets/hero-dark.webp" />
    <img src="site/public/assets/hero-light.webp" width="860" alt="KeePassZ desktop app and browser autofill extension" />
  </picture>
</div>

---

KeePassZ pairs a native desktop app ([**Windows, macOS, Linux**](https://github.com/yayugu/keepassz/releases/latest)) with a browser extension ([**Chrome**](https://chromewebstore.google.com/detail/keepassz-password-manager/lmadjbefhiocnmhpcjaboejkcdjcfmmh), [**Firefox**](https://addons.mozilla.org/firefox/addon/keepassz-password-manager/), and Chromium browsers) — delivering the UI polish and everyday convenience of a flagship commercial password manager, completely free and local-first.

### Crafted Native UI, Lightweight by Nature

Desktop software shouldn't force a choice between a refined interface and a lean native binary.

- **Uncompromising GUI craft:** Built in Rust on GPU-accelerated [GPUI](https://www.gpui.rs/), KeePassZ combines fluid motion, crisp typography, keyboard-first navigation, and platform-native window chrome across Windows, macOS, and Linux (Wayland & X11) — all in a fraction of the memory footprint of an Electron app.
- **Native biometrics everywhere:** Unlock instantly with **Touch ID** (backed by Secure Enclave across restarts) on macOS, **Windows Hello** + TPM 2.0 on Windows, and native **`fprintd`** / **`polkit`** PAM authentication on Linux.

### Autofill Tuned on the Real Web

A password manager is only as good as its browser extension on messy, real-world login flows.

- **Benchmarked across ~3,000 pages from the world's top websites:** Field detection, autofill, and credential capture are continuously tested against a multilingual corpus of live-rendered DOMs crawled from the web's most popular sites — handling multi-step sign-ins, Shadow DOM, iframes, and OTP fields while staying quiet on search bars and non-login forms.
- **Complete browser workflow:** Inline autofill, login saving & password updates, TOTP autofill, WebAuthn passkeys, password generation, and HTTP Basic Auth.
- **Zero-config local pairing:** The extension talks exclusively to the desktop app on your machine over encrypted Native Messaging, connecting automatically as soon as you unlock your vault.

### Sync Your Way — Open Format, Zero Servers

Keep every device in sync using storage you already trust, without creating an account with us or maintaining a self-hosted server:

- **Direct Cloud, WebDAV & Synced Folders:** Connect directly to **Google Drive**, **Dropbox**, **OneDrive**, or **WebDAV** (Nextcloud, Synology, or any NAS), or simply open a vault inside an existing synced folder (iCloud Drive, Dropbox, Syncthing). Edits across multiple computers and phones merge cleanly at the entry level without overwriting the file.
- **Open `.kdbx` vault, zero lock-in:** Under the hood, your vault is a standard `.kdbx` file. Pair it with established **iOS** and **Android** apps over the same cloud storage, or run **KeePassXC** side by side on the same vault whenever you want CLI or `ssh-agent` tooling.

### Free Without Asterisks

- **Every feature is standard:** TOTP (2FA codes), passkeys, cloud sync, and biometric unlock are built right in — no paid tiers, no trials, no upsells.
- **No accounts, zero telemetry:** KeePassZ operates no backend servers. Your vault is encrypted locally before it ever touches disk or your cloud drive.
- **100% MIT-licensed:** Every line of both the desktop app and the browser extension is released under the permissive MIT License — no proprietary modules, no open-core split.

---

## FAQ

### Why build this?

Because personal password managers shouldn't require a subscription anymore. 1Password is a great product — truly — but in a world where top-tier software is free across almost every category, everyday users shouldn't have to pay a monthly fee forever just to store and autofill their own logins.

### Doesn't KeePassXC already exist?

KeePassXC is awesome! It's a bit like GIMP compared to Photoshop: rock-solid and capable of virtually anything, though the interface can feel overwhelming if you're coming from modern consumer password managers. On top of that, KeePassXC intentionally leaves cloud sync out of scope, whereas for most people today, effortless sync across computers and phones is essential.

KeePassZ builds cloud sync right in, supporting Google Drive, Dropbox, OneDrive, and WebDAV out of the box.

### Is KeePassZ meant to replace KeePassXC?

Nope. Both read and write the exact same `.kdbx` vault file, so you can open and edit your vault from either app without friction. KeePassZ focuses on a clean everyday experience, while KeePassXC shines at specialized power-user workflows like `keepassxc-cli` and `ssh-agent` that KeePassZ doesn't try to replicate. Installing and using both works great — that's how I use them myself.

### What about Bitwarden?

Bitwarden is the standard free recommendation, though its app UI isn't exactly best-in-class. Beyond look and feel, Bitwarden is fundamentally server-based: you either sign up for a Bitwarden cloud account or host and maintain a server yourself.

Its "open source" label also comes with caveats. The repository mixes open-source code with proprietary modules, and its licensing setup means you can't simply fork Bitwarden and ship your own build to the iOS App Store.

And most practically: **Bitwarden locks built-in TOTP (2FA codes) behind a paid plan.** In KeePassZ, TOTP is free — just like everything else.

### Can I trust this software?

You should be skeptical of any password manager. Every official KeePassZ release — both the desktop binaries and the browser extensions — is compiled and published automatically by GitHub Actions ([`build.yml`](.github/workflows/build.yml), [`extension.yml`](.github/workflows/extension.yml)) straight from this repository, never uploaded from a developer machine. [Building from source](docs/build.md) is also straightforward on Windows, macOS, and Linux if you prefer to run your own build.

### Is there an iOS or Android app?

Not yet. Because your vault is a standard `.kdbx` file, you can pair KeePassZ with mature KeePass-compatible apps on iOS and Android over the exact same cloud service or WebDAV server. That's the beauty of an open format — your vault isn't tied to a single vendor's apps.

### Who's behind KeePassZ, and is it sustainable?

I'm Yuya ([@yayugu](https://github.com/yayugu)), an independent software engineer.

People naturally wonder whether one person can sustain a password manager long-term. Until recently, doing it solo really was brutal: maintaining native apps across Windows, macOS, and Linux *plus* browser extensions for Chrome and Firefox practically required a company. Between a great cross-platform UI framework like GPUI and the kind of tooling a solo developer has access to today, it simply doesn't take a massive team anymore — making it completely realistic to sustain without subscription revenue.

### How well are Windows, macOS, Linux, Chrome, and Firefox actually supported?

First-class across the board. Plenty of "cross-platform" apps are built by developers who live exclusively on macOS and treat Windows or Linux as second-class citizens.

My own setup happens to cover all of them: I daily-drive **Linux** for development, use **macOS** all week at my day job, and run **Windows** every day for gaming — with both **Chrome** and **Firefox** in constant rotation. Every platform gets dogfooded every single day.

### Can I contribute?

Anything goes — if you can put a PR together, just send it over! Feature requests are super welcome too. Open an issue and let me know what you'd like to see or what's giving you trouble.

### Can I fork it?

More than welcome! Modify it however you like and distribute your own version freely.

---

## License

[MIT](LICENSE)
