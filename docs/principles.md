# Product & Documentation Principles

These principles guide product design, engineering decisions, UI copy, and documentation across KeePassZ.

## Core Principles

1. **User experience comes first.**
   Every design, implementation, and documentation decision starts from making daily use calm and effortless.

2. **Zero-learning-curve UX.**
   Anyone familiar with other password managers should be able to use KeePassZ comfortably without reading a manual.

3. **Don't overdo it.**
   Do not impose friction, extra steps, or restrictions that other password managers do not generally impose on their users.

4. **Don't scare or intimidate the user.**
   Commercial password managers often exaggerate risks or stage security theater to justify subscription fees. KeePassZ does not do this. Communicate security calmly, clearly, and factually.

5. **No bloat, no filler.**
   Keep features, settings, UI copy, and documentation minimal. Every option, control, and sentence must earn its place by serving a real purpose.

## What "Other Password Managers" Means

When this repository refers to **other password managers**, it always means mainstream password managers **other than KeePassXC** — such as 1Password, Bitwarden, LastPass, Dashlane, NordPass, and Enpass (not limited to these).

KeePassZ maintains full KDBX4 interoperability with the KeePass ecosystem at the file-format level, while holding its UX to the standard of modern mainstream password managers.

## Documentation Conventions

- **`docs/`**: Developer and contributor documentation only, written in English.
- **`site/content/`**: User-facing documentation (guides, privacy policy, terms), authored in Markdown under locale directories (starting with `en/`) and built into the website.
- **Filenames**: Use lowercase `kebab-case.md` for all Markdown files except standard repository root files (`README.md`, `LICENSE`, `AGENTS.md`).
