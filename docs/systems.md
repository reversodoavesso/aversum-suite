# More than one system

The suite is made for Windows. Part of it is written so that it can also be built for Linux.

**State:** on Windows all of it is built and tested. On Linux `.github/workflows/linux.yml` builds it, runs the tests and opens each
program on an X11 screen with no person in front. Nobody has used the programs there for a day, nor seen them on KDE, GNOME or Wayland.

## How it is divided

- `crates/system` is what a program asks of the system. On Windows it is `rf-win`. On Linux it is `rf-linux`, with what that lacks in
  `crates/system/src/linux`. Modules and functions have the same names on both.
- A program that is to run on more than one system names `system`, never `rf_win` or `windows`. `crates/apps/tests/portable.rs` checks it.
- What is chosen when the program is built: the system's crate, by target.
- What is chosen when the program runs: the parts that depend on the PC. `system::offers(Need::Quiet)` tells whether there is one, and the
  app leaves out its tab, tool or command. `SUITE_WITHOUT=quiet,letters,dock` takes them away on any PC, to see the app without them.
- Dates and languages are in `lang::dates`: from Windows, or from the locales of the C library.

## Which programs

| Runs on both, as written | Windows only |
|---|---|
| Calculator, clock, calendar, notes, text editor, drawing, image viewer, fonts, sending to nearby devices, downloads, server for agents | Dock, settings, task manager, administration, setup, lock screen, terminal, browser, camera, recorder, Documentos (`pdf`), Capture, video and music player |

The eight Creative binaries have no `windows-programs` requirement in `crates/apps/Cargo.toml`. The manual Linux workflow runs Creative and document engine tests and the X11 script checks for all eight Creative windows from the current run. MCP window capture (`crates/system/src/linux/window_capture.rs`) and MP4 encoding (`crates/system/src/linux/film.rs`, added on 2026-12-30) return unsupported errors on Linux.

On 2026-12-30 the Windows checkout over `b7c28fe` passed the source portability test (`apps --test portable`), Git Bash syntax validation of `scripts/try-linux.sh` and the standalone Linux capture stub test compiled with Windows rustc. No WSL distribution or Linux Rust target was installed. A native Linux build and X11 screenshots are still required.

Those of the second column carry `required-features = ["windows-programs"]` in `crates/apps/Cargo.toml`. The terminal now includes `#[cfg(unix)]` shell discovery (`shells.rs`) and `/proc/<pid>/stat` process walking (`running.rs`) added on 2026-12-30 (`terminal` 22 passed on Windows); it remains marked Windows-only until verified in a native Linux build and runtime. The dock, the settings and the administration are about Windows itself, and another system needs its own.

```
cargo build --release -p apps --no-default-features
```

## Known differences on Linux

| Part | There |
|---|---|
| Focus of the clock | Only on GNOME, through `gsettings`. Closing the clock ends it and gives the notices back, since no dock would. After a crash they stay held back until the clock is opened again and the time of the focus is over |
| Text on a drawing | None yet |
| Sounds | `canberra-gtk-play`, when it is installed |
| Pictures to the clipboard | `wl-copy` or `xclip` |
| Alarms with the clock closed | None: on Windows the dock rings them |
| Changes of the look from another app | Seen within a second |
| Reminders of the calendar | None: it is the dock that gives them |
| Downloads with the window closed | Closing minimises the window while something is coming, and closing again stops and ends. It does not end by itself: only Windows hides a window |
| Logins and keys of the sources of Downloads | Not kept: they are asked for again each time the program opens. Only Windows seals them for its user |
| Watching a torrent while it comes | Not offered: the player is only for Windows |
| Switches for agents | In a file that the user edits: see below |
| Glass | As on Windows, with the film of its acrylic made by us, where the desktop blurs: KDE with Wayland, or any with `SUITE_BLUR=1`. Nearly closed where it does not, so that the text can be read. Solid where it blends no windows |
| Title bar, corners and shadow | Ours. That of the desktop when it insists on drawing one |
| Interface font | Inal Sans, which comes with the programs. Windows' own is not to be had there |
| Names of months and days | English when the system has not made the locale of the language chosen (`locale-gen`) |
| Old encoding of a text | Windows-1252, whatever the language |

## Agents on Linux

There is no settings program there, so the user writes the switches in `agents.json`, in the suite's folder: `~/.config/Aversum/agents.json`, or
the one that `XDG_CONFIG_HOME` or `SUITE_DATA_DIR` leads to. A refusal names the file in full. Only the user edits it, never an agent.

```json
{
  "calculator": { "on": true },
  "notes": { "on": true, "contents": true }
}
```

- The names are the ids of the first column of `crates/apps/programs.txt`.
- `on` lets agents use the commands of the app. `contents` lets them also read what the user wrote or keeps in it.
- What is left out is off. A file that is missing or damaged allows nothing, and a damaged one is put aside as `agents.json.damaged`.
- What reaches further than the app, or cannot be put back, stays with the user: the question on screen needs to tell a hand from a program,
  which only Windows does.
- It counts from the next request on, with nothing to start again. What agents changed is in `agents.log`, in the same folder.

## To make a program portable

1. Change `rf_win::` to `system::`. What does not exist there goes in `crates/system/src/linux`, under the same name.
2. Where it can only do part of its work, add a `Need` and ask `offers` before showing it.
3. Take `required-features` from its entry in `crates/apps/Cargo.toml`. The test tells what was forgotten.
