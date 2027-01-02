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

**Because the era of paid password managers is over.** 1Password is genuinely great software, but in an age where great tools are free across almost every category, why should individuals keep paying a subscription forever?

### Doesn't KeePassXC already exist?

KeePassXC is awesome! Still, it's a bit like GIMP compared to Photoshop: it does everything you need, but **the UI feels worlds apart** from modern password managers, and by project policy **it has no sync**. Not many people want a password manager that's awkward to sync with their phone.

KeePassZ **builds cloud sync right in**, supporting Google Drive, Dropbox, OneDrive, or your own NAS via WebDAV.

### Is KeePassZ meant to replace KeePassXC?

Nope. Both apps **open and edit the exact same `.kdbx` vault** without any issues. KeePassZ focuses on everyday use, while KeePassXC has plenty of features KeePassZ doesn't, like `keepassxc-cli` and `ssh-agent`. **Installing and using both works great.** That's what I do.

### What about Bitwarden?

Fair point. Though Bitwarden's app UI is… well, let's just say it isn't quite best-in-class. It's also **server-based**, so you either **create a Bitwarden account or stand up a server yourself**. Kind of a hassle, right?

Its "open source" label comes with caveats too: **proprietary code is mixed in**, and GPL licensing can't go on the iOS App Store, so **you can't fork it and distribute your own app**. Is that really free?

And most importantly: **Bitwarden charges for TOTP** (one-time passwords). In KeePassZ, of course it's **free**.

### Can I trust this software?

Fair question. Every release is built from a clean checkout of the public repository in **stateless CI** ([`build.yml`](.github/workflows/build.yml), [`extension.yml`](.github/workflows/extension.yml)), with **no hidden build state** outside the repo. Releases are **immutable** and include **build provenance attestations**, and it's **easy to [build from source](docs/build.md)** if you'd rather build and run it yourself.

### Is there an iOS or Android app?

Not yet. Because your vault is a standard `.kdbx` file, you can **pair KeePassZ with mature KeePass-compatible apps on iOS and Android** (such as KeePassium, Strongbox, KeePassDX, or Keepass2Android) over the same cloud service or WebDAV server. That's the beauty of an open format: **your vault isn't tied to a single vendor's apps**.

### Who's behind KeePassZ, and is it sustainable?

I'm Yuya ([@yayugu](https://github.com/yayugu)), an independent software engineer.

Supporting Windows, macOS, and Linux *plus* browser extensions used to be way too much for one person to take on. Today, with a great cross-platform UI library ([GPUI](https://www.gpui.rs/)) and modern tooling, **it doesn't take massive effort to keep going**.

### How well are Windows, macOS, Linux, Chrome, and Firefox actually supported?

**First-class across the board.** Plenty of "cross-platform" apps are built by developers who live exclusively on macOS and treat Windows or Linux as second-class citizens.

My own setup happens to cover all of them: I daily-drive **Linux** for development, use **macOS** all week at my day job, and run **Windows** every day for gaming, with both **Chrome** and **Firefox** in constant rotation. **Every platform gets dogfooded every single day.**

### Can I contribute?

**Anything's welcome!** If you write a PR, **send it right over**. Feature requests are super welcome too. Open an issue anytime and tell me what you'd like to see or what's giving you trouble.

### Can I fork it?

**More than welcome.** Modify it freely and ship your own version however you like.

---

## License

[MIT](LICENSE)
