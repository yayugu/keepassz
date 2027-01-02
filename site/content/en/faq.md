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

**Because the era of paid password managers is over.** 1Password is genuinely great software, but in an age where great tools are free across almost every category, why should individuals keep paying a subscription forever?

## Doesn't KeePassXC already exist?

KeePassXC is awesome! Still, it's a bit like GIMP compared to Photoshop: it does everything you need, but **the UI feels worlds apart** from modern password managers, and by project policy **it has no sync**. Not many people want a password manager that's awkward to sync with their phone.

KeePassZ **builds cloud sync right in**, supporting Google Drive, Dropbox, OneDrive, or your own NAS via WebDAV.

## Is KeePassZ meant to replace KeePassXC?

Nope. Both apps **open and edit the exact same `.kdbx` vault** without any issues. KeePassZ focuses on everyday use, while KeePassXC has plenty of features KeePassZ doesn't, like `keepassxc-cli` and `ssh-agent`. **Installing and using both works great.** That's what I do.

## What about Bitwarden?

Fair point. Though Bitwarden's app UI is… well, let's just say it isn't quite best-in-class. It's also **server-based**, so you either **create a Bitwarden account or stand up a server yourself**. Kind of a hassle, right?

Its "open source" label comes with caveats too: **proprietary code is mixed in**, and GPL licensing can't go on the iOS App Store, so **you can't fork it and distribute your own app**. Is that really free?

And most importantly: **Bitwarden charges for TOTP** (one-time passwords). In KeePassZ, of course it's **free**.

## Can I trust this software?

Fair question. Every release is built from a clean checkout of the public repository in **stateless CI** ([`build.yml`](https://github.com/yayugu/keepassz/blob/main/.github/workflows/build.yml), [`extension.yml`](https://github.com/yayugu/keepassz/blob/main/.github/workflows/extension.yml)), with **no hidden build state** outside the repo. Releases are **immutable** and include **build provenance attestations**, and it's **easy to [build from source](https://github.com/yayugu/keepassz/blob/main/docs/build.md)** if you'd rather build and run it yourself.

## Is there an iOS or Android app?

Not yet. Because your vault is a standard `.kdbx` file, you can **pair KeePassZ with mature KeePass-compatible apps on iOS and Android** (such as KeePassium, Strongbox, KeePassDX, or Keepass2Android) over the same cloud service or WebDAV server. That's the beauty of an open format: **your vault isn't tied to a single vendor's apps**.

## Who's behind KeePassZ, and is it sustainable?

I'm Yuya ([@yayugu](https://github.com/yayugu)), an independent software engineer.

Supporting Windows, macOS, and Linux *plus* browser extensions used to be way too much for one person to take on. Today, with a great cross-platform UI library ([GPUI](https://www.gpui.rs/)) and modern tooling, **it doesn't take massive effort to keep going**.

## How well are Windows, macOS, Linux, Chrome, and Firefox actually supported?

**First-class across the board.** Plenty of "cross-platform" apps are built by developers who live exclusively on macOS and treat Windows or Linux as second-class citizens.

My own setup happens to cover all of them: I daily-drive **Linux** for development, use **macOS** all week at my day job, and run **Windows** every day for gaming, with both **Chrome** and **Firefox** in constant rotation. **Every platform gets dogfooded every single day.**

## Can I contribute?

**Anything's welcome!** If you write a PR, **send it right over**. Feature requests are super welcome too. Open an issue anytime and tell me what you'd like to see or what's giving you trouble.

## Can I fork it?

**More than welcome.** Modify it freely and ship your own version however you like.
