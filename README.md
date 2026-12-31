# Aversum Suite

[Português](README.pt-BR.md)

Aversum brings together Windows utilities and eight creative apps in development. They share a Rust and GPUI interface kit.

![Agorel Central, where the programs are opened, installed, removed and updated](docs/preview/app-center.png)

**[Download the installer](https://github.com/reversodoavesso/aversum-suite/releases/latest/download/Setup.exe)** for Windows 11 on x64, or see
[every version](https://github.com/reversodoavesso/aversum-suite/releases). You choose which programs to install and which of them take the place of
Windows' own, and Agorel Central brings new versions when you ask for them.

> **Early days.** The programs have no publisher certificate, so Windows warns about the installer when you open it. The file manager moves and
> deletes real files, and the dock hides Windows' taskbar when you let it. Try both on something you can lose first.

## The programs

| | |
|---|---|
| **Files** | Tabs, two panes, previews, archives as folders, bulk rename, undo, Git, disk usage and duplicates |
| **Dock** | Pinned and open apps, launcher, quick settings, notices, window switcher, snapping and optional tiling |
| **Settings** | The settings of the PC that change often, installed programs, and the look of the suite |
| **Task manager** | What runs and what it costs, startup and services |
| **Administration** | Devices, disks, events, registry and scheduled tasks |
| **Terminal** | Tabs and split panes for PowerShell, Command Prompt, Git Bash and WSL |
| **Rumo** | A web browser on Microsoft's WebView2, with a Bitwarden vault and encrypted bookmark sync |
| **Text editor**, **Notes** | Plain text in tabs; notes that are kept as `.txt` files |
| **Calendar**, **Clock**, **Calculator** | Events typed in plain words and web calendars; alarms and timers; sums and conversions as text |
| **Images**, **Drawing**, **Capture** | Edit images, annotate screenshots, record the screen, recognize text and sample colors |
| **Documentos** | Read PDFs, Markdown, EPUB, Office files, spreadsheets, slides and comics |
| **Video and music**, **Sound recorder**, **Camera** | Play with subtitles, record the microphone or the PC, take photos and videos |
| **Downloads** | Searches many sources at once, downloads files and torrents into a folder for each category, and shares yours; a film can be watched while it comes |
| **Send nearby** | Files to devices on the same network, encrypted, with no server |
| **Fonts**, **Lock screen** | Preview and install fonts; a clock over your wallpaper when the PC is idle |
| **Creative tools** | Skendor Studio, Cromel Surface, Glifora Vector, Ondel Audio, Kadrel Motion, Plandra CAD, Tablen Codex and Ignera Muse. See [each editor’s scope](docs/brand-aversum.md). |
| **Agorel Central** | Opens, installs and removes these one by one, and updates them together |

What they share:

- **One look.** Theme, accent, material, corners, font and text size are chosen once and change in every open app.
- **86 languages.** Portuguese is the source. The others were made by a language model, and native speakers are welcome to correct them.
  The file manager has fewer, about 50.
- **Agents, when you allow them.** An AI agent can use the apps through [MCP](https://modelcontextprotocol.io). It is off for each app until
  you turn it on. What reaches further or cannot be undone needs your yes on the screen, which holds for that one time or, for what can be
  undone, until the app closes.
- **No telemetry and no account.** [PRIVACY.md](PRIVACY.md) lists every connection the programs can make.

## Build

It is made for Windows 11 on x64; Windows 10 and ARM64 are not tested. You need [Rust](https://rustup.rs) 1.100 or newer, git, and the Visual
Studio Build Tools with "Desktop development with C++" and a Windows SDK. `cargo xtask doctor` tells what is missing. Then:

```
cargo build --release -p rf-app -p rf-elevate -p rf-shellguard -p apps
scripts/install-suite.ps1 -Build target\release
```

The first build takes a good while. The script copies the programs to `%LOCALAPPDATA%\Programs\Aversum` and changes no Windows setting. From there:

- `setup.exe` opens Agorel Central, where you choose what opens in the place of Windows' own apps.
- `setup.exe on` does that for all of them, and `setup.exe off` gives Windows its place back. For links and kinds of file it only offers ours:
  the default is yours to choose in Windows' settings.
- "Uninstall everything", in Agorel Central, removes the programs and keeps your files and settings.

Ten of the programs, and the server for agents, also build and run on Linux, with `cargo build --release -p apps --no-default-features`. They were only tried on X11 by
automated tests: [docs/systems.md](docs/systems.md).

## Acervel Mídia

[reelioz/](reelioz) is a fork of [Reelix](https://github.com/demonzoned/Reelix) with our look: films, series, books and music in one library. It has a license of
its own, GPL-3.0-or-later, and is not part of what the suite installs: Downloads searches, downloads and shares. The source stays here for who wants to
build it: [reelioz/FORK_NOTES.md](reelioz/FORK_NOTES.md).

## Not done yet

- Programs signed with a certificate that Windows knows
- Virtual desktops, whole-disk search, a dock on every monitor and desktop drag and drop
- Validation of the optional shell in a session without Explorer

The [suite roadmap](docs/roadmap.md) covers the shell, Windows utilities, Creative, agents, Documentos, the development kit and distribution.

## Read next

- [CONTRIBUTING.md](CONTRIBUTING.md): how to help
- [AGENTS.md](AGENTS.md): the rules of the code, where things are, how to test
- [crates/kit/README.md](crates/kit/README.md): the graphic kit
- [docs/dev-kit.md](docs/dev-kit.md): how an app is made and how agents use it
- [docs/updates.md](docs/updates.md): how new versions are made and checked

## License and credits

Aversum is under the [MIT license](LICENSE). It began as a fork of [rustyfiles](https://github.com/gelenmedya/rustyfiles) by Özer Güzel, also MIT:
the file manager and much of what talks to Windows come from there. Aversum is a separate project, and problems with it belong here.

The folder `reelioz` is under the [GPL, version 3 or later](reelioz/LICENSE), and no program of the suite is linked with it.

Some parts have their own licenses, such as the terminal's engine from [Rio](https://github.com/raphamorim/rio), code from Alacritty
(Apache-2.0), the fonts (SIL OFL 1.1) and the [Lucide](https://lucide.dev) icons (ISC). [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)
names them; the Rust libraries are in `Cargo.lock`.
