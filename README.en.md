# notes

[Español](README.md) · **English**

Encrypted notes for macOS that an AI agent cannot read, not even while you have them open
in front of you.

> Status: in development ([latest version](https://github.com/Pipais/notes/releases/latest);
> what each one brings: [CHANGELOG.md](CHANGELOG.md), in Spanish).
> Available for **macOS** (12+, Apple Silicon and Intel) and, as a **preview**, for
> **Debian 13 (Trixie)** (`amd64` and `arm64`): on Linux, the desktop lets other programs
> log what you type and control the app, and `notes` cannot prevent it (see
> [On Debian 13](#on-debian-13-linux-preview)).
>
> The app speaks Spanish and English. To switch, use the **English** button below the
> lock screen card, or Settings → **Idioma / Language**.

## Why not another app?

Password-protected notes, like locked notes in Apple Notes, protect what is on disk. But
as soon as you open them, any program with screen recording or accessibility permission
(exactly what agents that control your computer ask for) can take a screenshot, read the
window's text or press ⌘A ⌘C for you.

`notes` is built for that moment: on macOS, with the note open, the window does not show
up in screenshots, does not expose its text, ignores keys and clicks that don't come from
your keyboard and mouse, and whatever you copy is cleared from the clipboard after a
minute.

![notes in dark mode with the Liquid Glass theme: folders and subfolders on the left, a note with a task list and two attachments on the right](docs/captura.png)

## What it protects and what it doesn't

An AI agent that controls your computer can read your files, take screenshots, read the
contents of windows, and click and type for you. `notes` is designed so that, even so, it
cannot read your notes.

### On macOS

| A program on your machine (e.g. an AI agent) that… | Can it read your notes? |
|---|---|
| reads files on disk | **No.** The vault is encrypted. |
| deletes or corrupts files on disk | **It can't read them, but it can make you lose them.** No program can stop another one with access to your files from deleting them: keep copies of the vault somewhere else (Settings → Vault… → Export copy…). Copies are encrypted just like the vault; if you keep them in the cloud, everything depends on the [password](docs/seguridad.md#10-contraseñas-fuertes-el-medidor-avisa-de-las-débiles). |
| lists the app's folder | **Only the names of your vaults**, not what's in them: they are the file names. |
| reads the app's memory, without being an administrator | **No.** The system prevents it. |
| launches `notes` with a library of its own inside (`DYLD_INSERT_LIBRARIES`) | **No**, when using `notes.app`: the hardened runtime doesn't load it. |
| takes screenshots or records the screen | **No.** The window is left out. |
| reads the window's contents through the system's accessibility | **No.** The app exposes nothing through accessibility. |
| sends keys or clicks to the window (e.g. Cmd+A and Cmd+C) | **No**, with the vault open: they are ignored. |
| controls the terminal it works in | **No.** `notes` has its own window. |
| reads the clipboard | **Only for one minute**, and only what you copy; then it's cleared. It doesn't travel to your other devices. |
| logs what you type (Input Monitoring permission) | **No**, while `notes` is in front: macOS secure input prevents it. |
| installs a virtual keyboard or mouse as a system extension | **Yes**: it arrives as if it were real. You have to approve it when it's installed. |
| has **root/administrator permissions while the vault is open** | **Yes.** No program can prevent it. |

### On Debian 13 (Linux): preview

On Debian 13, `notes` protects the vault on disk and the app's memory just like on macOS,
but **with the vault open it cannot protect what you type or the window**. This was
checked by attacking GNOME 48 and KDE Plasma 6.3 (the ones in Debian 13) from an ordinary
program in the session, the way an AI agent would:

- On both, the program received every key, password included, without anything showing:
  it only needs to pose as the Orca screen reader for a moment.
- On both, it typed and clicked in `notes` without asking for permission. On KDE it
  unlocked the vault, copied a note and read it from the clipboard.
- On GNOME, it started recording the screen without any dialog: only the orange
  indicator in the top bar shows up.

These are interfaces of the desktop itself that `notes` cannot close, and the app warns
about it with a yellow strip. On Linux, only use it if no programs you don't trust are
running while you type the password or have the vault open.

| A program on your machine (e.g. an AI agent) that… | On Wayland (GNOME, KDE) | On X11 / XWayland |
|---|---|---|
| reads files on disk | **No.** The vault is encrypted. | **No.** The vault is encrypted. |
| deletes or corrupts files on disk | **It can't read them, but it can make you lose them.** Keep encrypted copies somewhere else. | Same. |
| lists the app's folder (`~/.local/share/notes`) | **Only the names of your vaults.** | **Only the names of your vaults.** |
| reads the app's memory without being root | **No.** `PR_SET_DUMPABLE=0` and `RLIMIT_CORE=0` prevent it (beware of unencrypted swap). | **No.** Same. |
| reads the window's contents through accessibility (AT-SPI2) | **No.** The app exposes nothing through accessibility. | **No.** |
| logs what you type | **Yes**, password included: GNOME and KDE hand it to whoever poses as the screen reader. | **Yes.** |
| sends keys or clicks to the window | **Yes.** GNOME and KDE allow it without asking. | **Yes.** |
| takes screenshots or records the screen | **On GNOME, yes** (only with the orange indicator). On KDE, not checked. | **Yes.** |
| reads the clipboard | **Only for one minute**, and only what you copy; it never writes to `PRIMARY` and sets `x-kde-passwordManagerHint=secret`. | Same. |
| changes your `$HOME` before you open `notes` (`LD_PRELOAD`, a launcher in `~/.local/share/applications/`) | **Yes.** Linux has no hardened runtime for unprivileged programs. | **Yes.** |
| has **root permissions while the vault is open** | **Yes.** No program can prevent it. | **Yes.** |

With the vault **locked**, the only thing on your computer is the encrypted file: without
the password it can't be read, whatever permissions whoever tries has (on Linux, as long
as no program logged it while you typed it). Lock it when you're not using it; the app
does it by itself after a while without activity and when the computer goes to sleep or
the screen locks.

How each protection works, what it costs and what it doesn't cover:
[docs/seguridad.md](docs/seguridad.md) (in Spanish). What is encrypted and how:
[Cryptography](docs/seguridad.md#criptografía). Full Debian 13 guide (environments,
packaging and tests done): [docs/debian.md](docs/debian.md) (in Spanish).

## Install

Releases are built on GitHub, not on anyone's computer, with their SHA-256 and build
provenance attestation (`gh attestation verify`), which proves the package came from this
code and from `.github/workflows/release.yml`.

### macOS

Download it from [Releases](https://github.com/Pipais/notes/releases/latest): each version
comes with `notes-X.Y.Z-macos-universal.zip` (Apple Silicon and Intel) and its SHA-256. It
requires macOS 12 or later; so far it has only been tested on macOS 27 with Apple
Silicon.

1. Check that the file is the published one:
   ```sh
   shasum -a 256 notes-X.Y.Z-macos-universal.zip   # same as the release's
   gh attestation verify notes-X.Y.Z-macos-universal.zip --repo Pipais/notes
   ```
2. Unzip it and drag `notes.app` to Applications.
3. The first time, macOS will warn that it can't check the app: it is signed ad hoc (with
   the [hardened runtime](docs/seguridad.md#13-la-app-firmada-con-el-runtime-endurecido)),
   without an Apple developer account. Open it once and, in System Settings → Privacy &
   Security, click "Open Anyway". Only do it if step 1 went well: it's your decision to
   trust that file.
4. To check the signature once installed: `codesign -dv /Applications/notes.app` must say
   `flags=0x10002(adhoc,runtime)`.

For macOS not to warn, it would have to be signed with a Developer ID and notarized (see
`TODO.md`). Inside `notes.app` (`Contents/Resources`) are the `notes` license (`LICENSE`)
and the license of each library it includes (`LICENCIAS-TERCEROS.txt`).

### Debian 13 (Trixie)

Download from [Releases](https://github.com/Pipais/notes/releases/latest) the `.deb`
package for your architecture: `notes_X.Y.Z_amd64.deb` (`x86_64`) or
`notes_X.Y.Z_arm64.deb` (`aarch64`), along with its `.sha256`. It's a preview: before
using it, read [what it protects on Linux](#on-debian-13-linux-preview). It works on
Wayland (GNOME or KDE Plasma) and on X11.

1. Check that the package is the published one:
   ```sh
   sha256sum notes_X.Y.Z_amd64.deb   # same as the release's .sha256 (on macOS: shasum -a 256)
   gh attestation verify notes_X.Y.Z_amd64.deb --repo Pipais/notes
   ```
   (Replace `amd64` with `arm64` on ARM machines.)
2. Install it with `apt` (it pulls in the Vulkan and Wayland libraries automatically):
   ```sh
   sudo apt install ./notes_X.Y.Z_amd64.deb   # or ./notes_X.Y.Z_arm64.deb
   ```

The licenses of `notes` and all its Rust dependencies end up in
`/usr/share/doc/notes/copyright`. More about requirements, Vulkan and tests on Debian 13:
[docs/debian.md](docs/debian.md).

## What it does

- Its own Markdown editor on a single page with live preview (the first line is the big
  title; it supports `#`/`##`/`###` headings, **bold** `⌘B`, *italic* `⌘I`, `code` `⌘E`,
  ~~strikethrough~~ `⇧⌘X`, fenced code blocks ```` ``` ```` with a language tag, lists
  that continue automatically, clickable `- [ ]` checkboxes, quotes, separators, safe
  `[text](url)` links that only open with `⌘+click` / `Ctrl+click`, a collapsible
  formatting bar in the header and a "Show raw Markdown" mode in the `⋯` menu, with a
  centered reading column and buffer/undo in `Zeroizing`), saved encrypted as you type.
- Spanish or English interface (Settings → Idioma / Language, or the button below the
  lock screen card). It changes on the spot; the choice is stored in the `idioma` file
  next to the vaults.
- Several vaults, each with its own password: you pick which one to open on the lock
  screen, and the last one you opened is preselected. With the vault open, Settings →
  Vault… lets you rename or delete it ("Danger" zone: you have to type its name, and it
  goes to the system Trash, encrypted, where it can be recovered from).
- Backups: Settings → Vault… → Export copy… saves an encrypted copy wherever you like (a
  USB drive, the cloud…), which opens with the password the vault had when exported. To
  recover it, or to take your notes to another computer: on the lock screen, vault menu
  → Open a copy… (on macOS you can also double-click the `.vault` file in Finder; the app
  asks for confirmation before adding the encrypted copy).
- Attach files to a note (⋯ → Attach file…, by dragging them from the file manager, or
  by pasting an image from the clipboard with ⌘V / Ctrl+V straight into memory), up to
  50 MB each. They are stored encrypted; images are shown inside the app, and for the
  rest you can save a copy (unencrypted, with a warning).
- Share a note (⋯ → Share…): as an encrypted vault with a new password, which whoever
  receives it opens in `notes` with "Open a copy…" (or by double-clicking it in Finder on
  macOS), or as unencrypted Markdown, with a warning.
- Import notes from Markdown or text files (Settings → Import notes…): each file becomes a
  note (the title is its first `#` heading or the file name) and each chosen folder
  becomes a vault folder with the same subfolders. The originals are left untouched: they
  stay unencrypted on disk and the app reminds you to delete them.
- Folders and subfolders to organize them (⋯ → New subfolder), and a trash: deleted notes
  can be restored for 30 days; after that they are deleted forever. Notes can be dragged
  to a folder, to the trash or to the empty part of the list (no folder); dragging them
  out of the trash restores them. Folders can be dragged into another one or to the empty
  part of the list (top level), or moved with ⋯ → Move to; deleting one sends the notes
  in all its subfolders to the trash. Collapsed folders are remembered (encrypted, inside
  the vault) and the sidebar gets wider by dragging its edge (double-click: default
  width). The app doesn't ask before deleting: the bottom bar offers "Undo" for 10
  seconds (also when deleting forever or emptying the trash).
- Each note shows when it was changed ("5 min ago", "yesterday", "Dec 3"). Notes can be
  pinned to the top (⋯ → Pin to the top) and sorted by last modified, date created or
  title (Settings → Sort notes); the order is stored encrypted inside the vault.
- Search all notes (⇧⌘F / Ctrl+Shift+F), in title, text and attachment names, ignoring
  case and accents (single words or exact phrases in quotes `"…"`), also in the trash;
  and inside the open note (⌘F / Ctrl+F). Search happens in memory, on the open vault: no
  index is stored on disk.
- Keyboard shortcuts that can be changed in Settings → Keyboard shortcuts (with ⌘ on
  macOS and Ctrl on Linux): search all (⇧⌘F / Ctrl+Shift+F), find in note
  (⌘F / Ctrl+F), new note (⌘N / Ctrl+N), new folder (⇧⌘N / Ctrl+Shift+N), previous and
  next note (fn⌃↑ and fn⌃↓ / Ctrl+PgUp and Ctrl+PgDn), move the note to the trash
  (⇧⌘⌫ / Ctrl+Shift+Backspace), show or hide the sidebar (⌃⌘S / Ctrl+B) and lock
  (⌘L / Ctrl+L).
- Quick note from any app on macOS (⌃⌥N): opens a small window to jot something down,
  with the same protections as the main one; each time it's a new note, saved encrypted
  as you type. If the vault is locked, it asks for the password first. The shortcut
  doesn't listen to the keyboard or ask for permissions.
- Light, dark or system mode, visual themes in Settings → Theme (**Classic**, **Liquid
  Glass** with native `NSGlassEffectView` on macOS 26+, and **Paper**) and a 100% local
  spell checker with no autocorrect in Settings → Spelling (**Spanish and English** by
  default, **Spanish**, **English** or **Off**): it underlines possible mistakes with a
  wavy red line (skipping code, URLs, acronyms and `camelCase`) and shows suggestions and
  "Ignore this session" when you click or right-click the word.
- Optional check for new versions in Settings → Updates (**off by default**: it only
  connects to GitHub if you turn it on or click "Check now", once a day, without sending
  anything about your notes and without downloading or installing anything
  automatically).
- Settings → About notes… (on macOS also in the notes menu → About notes): the installed
  version, the `notes` license and the license notices of the libraries it includes.
- It locks by hand, after a while without activity (5 minutes unless you choose another
  time) and as soon as the computer goes to sleep or the screen locks. The password can
  be changed.
- When creating a vault or changing the password (at least 10 characters), a meter says
  how hard it is to guess and what's wrong. It uses
  [zxcvbn](https://github.com/shssoichiro/zxcvbn-rs) with the 30,000 most used Spanish
  words, so a phrase of three common words doesn't come out as "very good".
- Every change is saved whole or not at all (never halfway), with a `.bak` copy of the
  previous version: if the vault gets damaged, the lock screen offers to recover it from
  that copy. The same vault can't be opened in two windows at once.

## Development

- `crates/notes-core`: vault format and encryption. No UI or platform code.
- `crates/notes-app`: desktop app with [GPUI](https://www.gpui.rs) and gpui-kit.

```sh
cargo test --workspace
cargo run -p notes-app
./scripts/empaquetar-macos.sh              # macOS: creates target/release/notes.app
./scripts/empaquetar-macos.sh --instalar   # macOS: and copies it to /Applications
./scripts/empaquetar-macos.sh --universal  # macOS: for Apple Silicon and Intel
./scripts/empaquetar-debian.sh             # Debian 13: creates target/release/notes_<VER>_<ARCH>.deb
```

Packaging needs [cargo-about](https://github.com/EmbarkStudios/cargo-about), which
generates the license notices of the dependencies (`about.toml`):
`cargo install --locked cargo-about --version 0.9.3 --features cli`.

To use `notes` every day, install `notes.app` on macOS (the `cargo run` binary doesn't
have the [hardened runtime](docs/seguridad.md#13-la-app-firmada-con-el-runtime-endurecido))
or the `.deb` package on Debian 13. To try it without touching your vault, use
`NOTES_VAULT=/temporary/path.vault`. The rest of the development guide is in `AGENTS.md`
and the full process for Debian 13 (including developing from macOS with OrbStack and
Docker) in [docs/debian.md](docs/debian.md); both are in Spanish. The interface texts go
in the code in pairs, `tr("español", "English")` (see `crates/notes-app/src/i18n.rs`).

## Reporting a security issue

Privately, from the repository's **Security** tab → **Report a vulnerability**, never in a
public issue. What counts as an issue and what to include: `SECURITY.md`.

## License

[MIT](LICENSE). The licenses of the libraries it uses (and of the `es_ES` and `en_US`
spelling dictionaries and the list of frequent words for the password meter, taken from
Google Books Ngram under CC BY 3.0, which are embedded) are in `notes.app`
(`Contents/Resources/LICENCIAS-TERCEROS.txt`) and in the `.deb` package
(`/usr/share/doc/notes/copyright`), and can be read in the app itself (Settings → About
notes… → Third-party licenses).
