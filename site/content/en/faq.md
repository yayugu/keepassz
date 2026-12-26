---
title: FAQ
description: "Why KeePassZ exists, how it compares to 1Password, KeePassXC, and Bitwarden, and how it stays free and sustainable."
eyebrow: Frequently Asked Questions
nav: faq
---

# Frequently Asked Questions

Straight answers on why KeePassZ exists, how it compares to other password managers, and what to expect across platforms.

---

## Why build this?

Because personal password managers shouldn't require a subscription anymore. 1Password is a great product — truly — but in a world where top-tier software is free across almost every category, everyday users shouldn't have to pay a monthly fee forever just to store and autofill their own logins.

## Doesn't KeePassXC already exist?

KeePassXC is awesome! It's a bit like GIMP compared to Photoshop: rock-solid and capable of virtually anything, though the interface can feel overwhelming if you're coming from modern consumer password managers. On top of that, KeePassXC intentionally leaves cloud sync out of scope, whereas for most people today, effortless sync across computers and phones is essential.

KeePassZ builds cloud sync right in, supporting **Google Drive**, **Dropbox**, **OneDrive**, and **WebDAV** out of the box.

## Is KeePassZ meant to replace KeePassXC?

Nope. Both read and write the exact same `.kdbx` vault file, so you can open and edit your vault from either app without friction. KeePassZ focuses on a clean everyday experience across desktop and browser, while KeePassXC shines at specialized power-user workflows like `keepassxc-cli` and `ssh-agent` that KeePassZ doesn't try to replicate.

Installing and using both works great — that's how I use them myself.

## What about Bitwarden?

Bitwarden is the standard free recommendation, though its app UI isn't exactly best-in-class. Beyond look and feel, Bitwarden is fundamentally server-based: you either sign up for a Bitwarden cloud account or host and maintain a server yourself.

Its "open source" label also comes with caveats. The repository mixes open-source code with proprietary modules, and its licensing setup means you can't simply fork Bitwarden and ship your own build to the iOS App Store.

And most practically: **Bitwarden locks built-in TOTP (2FA codes) behind a paid plan.** In KeePassZ, TOTP is free — just like everything else.

## Can I trust this software?

You should be skeptical of any password manager. Every official KeePassZ release — both the desktop binaries and the browser extensions — is compiled and published automatically by GitHub Actions ([`build.yml`](https://github.com/yayugu/keepassz/blob/main/.github/workflows/build.yml) and [`extension.yml`](https://github.com/yayugu/keepassz/blob/main/.github/workflows/extension.yml)) straight from the public repository, never uploaded from a developer machine.

[Building from source](https://github.com/yayugu/keepassz/blob/main/docs/build.md) is also kept intentionally straightforward on Windows, macOS, and Linux if you prefer to audit and run your own build.

## Is there an iOS or Android app?

Not yet. Because your vault is a standard `.kdbx` file, you can pair KeePassZ with whichever mature KeePass-compatible app you like on iOS and Android (such as KeePassium, Strongbox, KeePassDX, or Keepass2Android) over the same cloud service or WebDAV server. That's the beauty of an open format — your vault isn't tied to a single vendor's apps.

## Who's behind KeePassZ, and is it sustainable?

I'm Yuya ([@yayugu](https://github.com/yayugu)), an independent software engineer.

People naturally wonder whether one person can sustain a password manager long-term. Until recently, doing it solo really was brutal: maintaining native apps across Windows, macOS, and Linux *plus* browser extensions for Chrome and Firefox practically required a company. Between a great cross-platform UI framework like [GPUI](https://www.gpui.rs/) and the kind of tooling a solo developer has access to today, it simply doesn't take a massive team anymore — making it completely realistic to sustain without subscription revenue.

## How well are Windows, macOS, Linux, Chrome, and Firefox actually supported?

First-class across the board. Plenty of "cross-platform" apps are built by developers who live exclusively on macOS and treat Windows or Linux as second-class citizens.

My own setup happens to cover all of them: I daily-drive **Linux** for development, use **macOS** all week at my day job, and run **Windows** every day for gaming — with both **Chrome** and **Firefox** in constant rotation. Every platform gets dogfooded every single day.

## Can I contribute?

Anything goes — if you can put a PR together, just send it over! Feature requests are super welcome too. Open an issue and let me know what you'd like to see or what's giving you trouble.

## Can I fork it?

More than welcome! Modify it however you like and distribute your own version freely.
