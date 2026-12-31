# Shell roadmap

See the [suite roadmap](roadmap.md) for cross-app work. Source review through v0.2.6 (`b7c28fe`) plus local changes on 2026-12-30.
The order below is proposed. Done indicates an implementation. Live checks (multi-monitor reconnect, mixed DPI, VM recovery) are tracked separately.

## What "replace" means

The goal is a session where `explorer.exe` does not run as the shell and the user opens no Windows desktop app in a normal day.
Windows stays underneath: kernel, drivers, services, window manager, sign-in.

These stay with Windows for good. No program may replace them safely, or there is nothing to gain:

* Sign-in screen, Windows Hello, Ctrl+Alt+Del and the elevation prompt (secure desktop).
* Windows Update, Windows Security, BitLocker, the firewall engine and the driver installer. Admin can manage firewall profiles and rules.
* The print dialog, the credential dialog and the pickers that packaged apps show.
* Screen reader, magnifier, on-screen keyboard, handwriting and speech. We must work with them and start them.
* Microsoft Store. Apps are installed through winget where possible.

## How to read the tables

| State | Meaning |
|---|---|
| Done | In the suite, on the kit |
| Partly | Some of the requested behavior is available |
| Port | Works in the inherited shell (`crates/rf-app`), switched off in the suite. The interface moves to the kit |
| Base | The part that talks to Windows exists in `crates/rf-win` or another crate. The interface is missing |
| New | Nothing exists |

Size compares the parts with each other: S is one panel or less, M is several views or a new source of data, L is an app or a
subsystem of its own.

## The scaffold

The 16 prototypes include some features already shipped. They have skeletons in `crates/parts`, on the kit and `crates/suite`. `cargo run -p parts` lists them,
`cargo run -p parts -- clips` opens one, and `--list` prints each with its rows and what it will stand on. A skeleton has its window,
its actions with their risk, and its texts. It reads from Windows where `rf-win` already can; what is missing says so on screen, and
no data is made up. None is installed.

| Folder | Parts |
|---|---|
| `shell` | search, start, clips, jumps, inputs, bar |
| `windows` | shortcuts, desktops, shot, record, emoji, displays, commands |
| `desktop` | icons, session, autoplay |

Work with no interface of its own has none: 0.1, 0.2, 0.5, 5.2, 5.5, 5.6, 5.7 and 5.9. A test reads this file and fails when an open
row has no part. A panel that is ready moves to the dock and an app gets a program in `crates/apps`; then its row becomes Done.

The division follows smooth's (decisions apart from Windows, one module per view, one list of actions). No code was taken from it.

## Phase 0: one shell process

These decisions shape every later phase, so they come first.

| # | Part | State | Size | Work |
|---|---|---|---|---|
| 0.1 | One dock, not two | Done | M | `crates/apps/src/bin/dock` is the sole active dock. Zero new features added to the inherited `crates/rf-app/src/dock` (kept off) |
| 0.2 | The suite's dock as shell host | Done | L | `rf-shellguard` defaults to `%APPDATA%\Aversum` and launches `Aversum Dock.exe --shell`, which wires `shellhost` (`workarea`, `shellhook`, `minimized`, `appcmd`), signals `ready`, and keeps the fallback to Explorer |
| 0.3 | Panels that share a frame | Done | S | `toggle_panel` shows one panel at a time; `hint::quiet` makes a window that is only looked at, for names, the volume and what plays |
| 0.4 | One list of shortcuts | Done | M | `apps::shortcuts` snapshot (`shortcuts-status.json`), runtime conflict/fallback tracking in `dock/keys.rs` & `dock/bar.rs`, and badges in `settings/dock.rs` |
| 0.5 | A test machine | New | S | A virtual machine with a snapshot. The shell is never switched on the development PC by a test |

Done when: the suite's dock starts under the guard in the virtual machine, is killed, and comes back; after repeated crashes
Explorer returns.

## Phase 1: the taskbar's work

After this phase Windows' taskbar can stay hidden all day, with Explorer still running.

| # | Part | Stands in for | State | Base | Size |
|---|---|---|---|---|---|
| 1.1 | Dock: pins, running apps, clock, status | Taskbar | Done | `apps/src/bin/dock` | |
| 1.2 | Launcher: apps, settings, power, commands, files, web | Start, search | Done | `launcher.rs` | |
| 1.3 | Quick settings, Wi-Fi, appearance | Quick settings | Done | `quick.rs`, `wifi.rs`, `look.rs` | |
| 1.4 | Timer in the launcher (sums and commands are there) | Search, Run | Done | `apps::ring::start_timer` + PT-BR/EN `parse_timer` (up to 24 h) in `launcher.rs` | S |
| 1.5 | Tray icons with overflow | Notification area | Done | `dock/tray.rs` on `trayhost`: Windows keeps its own icons too, and the dock can leave them alone. A test dock shows made-up ones | |
| 1.5a | Styles of the dock: floating, full-width bar, islands, any edge, size, names, when it shows | Taskbar | Done | `apps::dock` holds the choice and the plan of what stands where; `dock/edge.rs` places it; page Dock of the settings | A place is kept free of maximised windows only at the bottom and at the right |
| 1.6 | Notification centre, do not disturb | Notifications | Done | `notices.rs` on `toasts`. The banners stay Windows': only there can a notice be answered. Ours come with the shell of our own (0.2) | |
| 1.7 | Volume and media popup | On-screen display | Done | `dock/glance.rs`, on the keys that `winkey` takes. Brightness stays with Windows, which shows its own while Explorer runs | |
| 1.8 | Sound output, input and volume per app | Volume mixer | Done | `dock/sound.rs`, behind the arrow beside the volume | |
| 1.9 | Bluetooth panel, with pairing | Bluetooth flyout | Done | `apps/src/bluetooth_list.rs`, in the dock and in the settings, on `sysstatus/bluetooth`, `btaudio` and `pairing` | |
| 1.10 | Calendar and agenda on the clock | Calendar flyout | Done | `dock/notices.rs`. What is planned is `apps/src/plan.rs`, `words.rs` and `ics.rs` | |
| 1.11 | Clipboard history | Win+V | Done | `dock/clips.rs` | M |
| 1.12 | Jump lists, badges (live previews and attention are there, and `Tile` shows a count) | Taskbar buttons | Done | `dock/menu.rs` (`jumplists::read`), `dock/tray.rs` (`badges::set_enabled`), `dock/bar.rs` overlay badges; previews: `dock/peek.rs` | M |
| 1.13 | A dock on every monitor | Taskbar on all displays | Done | `all_monitors` & `apps_per_monitor` in `apps::dock::Dock`, `settings/dock.rs`, `dock/win.rs`, `dock/bar.rs` (`monitors::reconcile`), `dock/main.rs` | M |
| 1.14 | Auto-hide, and out of the way of full-screen apps | Taskbar settings | Done | `dock/bar.rs` handles Hide, Dodge and full-screen windows | M |
| 1.15 | Keyboard layout, microphone and camera in use, safe removal | Tray system icons | Done | `dock/inputs.rs` (`inputlang`, `sysstatus::inuse`, `device_eject`) + 2 s polled status button in `dock/bar.rs` | S |
| 1.16 | Pinned apps, folders and all apps | Start's grid | Done | `dock/launcher.rs` on `dock/startpins` (`start-pins.json`, `Fixados`/`Todos os apps` toggle, folders, context menus) | M |
| 1.17 | File search over whole disks as you type | Windows Search | Done | `dock/launcher.rs` background non-elevated `nameindex` per fixed drive (`nameindex-<LETTER>.bin`), queried before `wsearch` | M |

Done when: a week of use without opening Windows' taskbar, Start, quick settings or notification centre.

## Phase 2: windows and keyboard

| # | Part | Stands in for | State | Base | Size |
|---|---|---|---|---|---|
| 2.1 | Tiling | Snap layouts, in part | Done | `tiler.rs`, `apps/src/tiling.rs` | |
| 2.2 | Windows key opens the launcher; Win with S, Q, A, N, I, E, P, X, R, Shift+S, PrintScreen and 1 to 9 | Start, shell shortcuts | Done | `keys.rs` on `winkey` (independent `Win+P`, `Win+X`, `Win+R`, `Win+Shift+S`, `PrintScreen`, plus `Win+D` and `Win+Space` in `--shell` mode) | |
| 2.3 | Window switcher | Alt+Tab | Done | `switcher.rs` in the dock, on `rf_win::switcher` | |
| 2.4 | Snapping by drag and by Win+arrows, for the usual window mode | Snap Assist | Done | `snapper.rs`, `apps/src/snap.rs`. It does not yet offer the other windows for the free half | |
| 2.5 | Overview of all windows | Win+Tab | Done | `switcher.rs`, opened to stay | |
| 2.6 | Virtual desktops | Win+Ctrl+D and arrows | Done | `apps::desktops` (`hidden-desktops.json` recovery) + `dock/desktops.rs` (`ShowWindowAsync`) + `dock/switcher.rs` overview bar (dock-managed groups) | L |
| 2.7 | Screenshot with marking up | Snipping Tool | Done | `capture/main.rs` integrates `apps::marks` annotation (pencil, marker, arrow, box, hide, undo/redo/clear, `flatten_marks`), scrolled stitching (`capture/stitch.rs`), and Drawing handoff | M |
| 2.8 | Screen recording with sound | Snipping Tool, Game Bar | Done | `capture/record.rs` mixes system and microphone audio | M |
| 2.9 | Emoji and symbols | Win+. | Done | `dock/emoji.rs` | S |
| 2.10 | Displays: duplicate, extend, one only | Win+P | Done | `dock/displays.rs` on `SetDisplayConfig` and `winkey` `Combo::Displays` | |
| 2.11 | Command menu | Win+X | Done | `dock/commands.rs` on `winkey` `Combo::SystemMenu`; opens our tools, `admin` pages and `settings` shortcuts | |

Virtual desktops need a choice. **Recommended:** groups of windows of our own, hidden and shown by the dock, because they do not
break with a Windows update. Windows' own desktops stay reachable while Explorer runs.

Items `2.7` and `2.8` consolidate into one unified `capture` app (screenshot, screen recording, OCR, and color picker): see
[windows-utilities-roadmap.md](windows-utilities-roadmap.md).

Done when: every row of the key table in `design/shell-gaps.md` has an answer of ours or a written reason for not having one.

## Phase 3: system utilities

Changing some values needs administrator rights. That goes through `crates/rf-elevate`, one request per action, and never by
running a whole app elevated.

| # | Utility | Stands in for | State | Base | Size |
|---|---|---|---|---|---|
| 3.1 | Task manager: processes, performance, services | Task Manager | Done | `tasks`, on `rf_win::tasks`. Not there: priority, affinity, details of a service | |
| 3.2 | Startup apps | Task Manager, Startup | Done | A page of `tasks`. Store apps' entries have no documented list | |
| 3.3 | Settings app: frame, search, links to Windows for the rest | Settings | Done | `settings` on `rf-win/control`. It finds by name what Windows can set and opens it there | |
| 3.3a | Display: resolution, scale, refresh rate, arrangement, night light | | Done | `control/display`. A resolution not kept in 15 s goes back. Arrangement and night light stay with Windows | |
| 3.3b | Sound | | Done | `sysstatus/audio`, `appvolume`: devices and the volume of each app | |
| 3.3c | Network: Wi-Fi, cable, VPN, proxy | | Done | The dock's Wi-Fi list. Cable, VPN and proxy stay with Windows | |
| 3.3d | Bluetooth and devices: pairing, mouse, touchpad, keyboard | | Done | `control/input`, `bluetooth_list.rs`. The touchpad stays with Windows | |
| 3.3e | Personalisation: wallpaper, light and dark, accent, lock screen, sounds | | Done | `control/picture`, `kit::style`. Lock screen and sounds stay with Windows | |
| 3.3f | Power and battery (including lock screen timeout) | | Done | `control/power` | |
| 3.3g | Date, language and keyboard layouts | | Done | Shown; changing them stays with Windows, which asks for an administrator | |
| 3.3h | Notifications: do not disturb, and choices per app | | Done | `toasts/mute`, `control/notices` | |
| 3.3i | About this PC, storage | | Done | `control/this_pc`, `drives` | |
| 3.4 | Installed apps: list, uninstall, update, install | Installed apps, part of the Store | Done | A page of `settings`, on `control/programs` and `control/winget` | |
| 3.5 | Default apps | Default apps | Done | A page of `settings`. Windows lets only the user choose, in its own page | |
| 3.6 | Disk usage and duplicates | Storage cleaner | Done | `rf-app/src/disk_usage.rs`, `disk_dupes.rs` | |
| 3.7 | Printers and queue | Print queue | Done | A page of `settings`, on `control/printers` | |
| 3.8 | Accessibility: text size, contrast, less motion, start Windows' tools | Accessibility settings | Done | Contrast stays with Windows | |

Classic Control Panel (`*.cpl`) parity in `settings`, `resmon`/`services.msc` expansion in `tasks`, and small absorptions into `fonts`,
`planner`, `dock`, and `suitefiles` are documented in [windows-utilities-roadmap.md](windows-utilities-roadmap.md).

Done when: a month of use where Windows' Settings opens only for the areas that stay with Windows.

## Phase 4: everyday apps

| # | App | Stands in for | State | Base | Size |
|---|---|---|---|---|---|
| 4.1 | File manager | File Explorer | Done | `rf-app` | |
| 4.2 | Open and save dialogs | Common file dialog | Done | `rf-dialog`. 32-bit and elevated programs keep Windows' | |
| 4.3 | Archives | Compressed folders | Done | `rf-archive` | |
| 4.4 | Browser | Edge | Done | `apps/src/bin/browser`, on Windows' WebView2: tabs, history, bookmarks, vault, sync. `setup.exe on` offers it for links; the user picks it in Windows | |
| 4.5 | Terminal | Windows Terminal | Done | `apps/src/bin/terminal` | |
| 4.6 | Notes | Sticky Notes | Done | `notes.rs` | |
| 4.7 | Image viewer | Photos, viewing | Done | `apps/src/bin/viewer` | |
| 4.8 | Image editing: rotate, crop, adjust | Photos, editing | Done | `apps/src/bin/viewer/edit.rs`. Marking up is 2.7 | |
| 4.9 | Text editor: tabs, encodings, find and replace, large files | Notepad | Done | `apps/src/bin/editor`. Over 2 MB it opens to read | |
| 4.10 | Video and music player | Media Player | Done | `apps/src/bin/player`: `rf-player`, and Windows' own player for films past 1080p at 60 frames and kinds ours does not read. Subtitles from `.srt` and `.vtt` beside the film | |
| 4.11 | Documentos: PDF, Markdown, Office, notebooks and more | Edge | Done | `apps/src/bin/pdf` and `crates/docs`. For PDF, Windows' engine draws, `apps::pdf_text` reads, and its letters are read from the picture when a page is one. Forms are filled in in the browser | |
| 4.12 | Calculator with history and units | Calculator | Done | `calculator.rs`, on `apps::calc` | |
| 4.13 | Clock: alarms, timer, stopwatch, focus | Clock | Done | `apps/src/bin/clock` on `apps::ring`, which the dock keeps too: alarms ring with the clock closed. They do not wake a sleeping PC | |
| 4.14 | Calendar and tasks | Calendar, To Do | Done | `apps/src/bin/planner.rs`. Signing in to Google or Microsoft: not done, their `.ics` addresses are followed | |
| 4.15 | Sound recorder | Sound Recorder | Done | `apps/src/bin/recorder.rs`, `rf-win/src/capture.rs`, which 2.8 shares | |
| 4.16 | Camera | Camera | Done | `apps/src/bin/camera.rs`, `rf-win/src/camera.rs`. `film.rs` writes the MP4, which 2.8 can share | |
| 4.17 | Drawing | Paint | Done | `apps/src/bin/draw.rs` on `marks.rs`, which 2.7 can share | |
| 4.18 | Fonts: preview, install, remove | Fonts folder | Done | `apps/src/bin/fonts.rs`, `rf-win/src/fonts.rs` | |
| 4.19 | Send to nearby devices | Nearby sharing | Done | `apps/src/bin/nearby.rs` on `rf-nearby`. It works while its window is open | |
| 4.20 | Downloads and torrents | | Done | `apps/src/bin/downloads`: searches many sources at once, by definitions the user brings or by Torznab (`seek.rs`, `find.rs`, `sources.rs`); files from the web on `ureq`, large ones over four connections; a folder for each category (`sort.rs`); the user's own files shared without being changed (`share.rs`); torrents on `librqbit`, with a tree of files to choose from, a map of the pieces, the player on a film that is still coming, and notices. It goes on with its window closed. `setup.exe on` offers it for `.torrent` and magnet links | |
| 4.21 | Installer: choose programs, replace Windows' own one by one, remove them | Installed apps | Done | `apps/src/bin/setup`. Removing is off by default, per user, without an administrator, with its risk told, and noted in `removed.json` before it is done; what was only inside the app is lost. `Devolver` registers the package again when Windows still keeps it, else opens its page in the Store. Explorer, Edge with WebView2, the Store, Settings and Security are not offered. Release manifests are signed separately from Windows executable signing. On a PC with the suite it is the window of its programs, which also brings new versions: `docs/updates.md` | |

Mail, chat, office and maps are not part of a desktop environment. Any app or web page serves.

Done when: `setup on` offers one of ours for every common kind of file, and none sends the user back to Windows' app.

## Phase 5: without Explorer

Opt-in, and only after phases 1 and 2 have been used daily for weeks. The facts of the first trials are in
`design/shell-gaps.md`.

| # | Part | State | Base | Size |
|---|---|---|---|---|
| 5.1 | Desktop: wallpaper, icons, menu, drag and drop | Done | `dock/desktop.rs` on `rf-win/src/desktop` (`transfer_entry` move/copy/rename, internal drag & drop with `Ctrl`/`Esc`, `ExternalPaths` drop, `HWND_BOTTOM`, wallpaper, icon grid, sorting, context menu, `--desktop-preview`) | |
| 5.2 | Tray without Explorer's window behind it | Done | `dock/tray.rs` standalone `trayhost` (`standalone: true` in `--shell` mode, safe Explorer fallback in Beside mode) | |
| 5.3 | Startup programs at sign-in | Done | `dock/startup.rs` on `rf-win/src/startup` (once per logon, skips `Aversum Dock` and `suitefiles-shellguard`) | |
| 5.4 | Work area, minimized windows, media keys | Done | `dock/shell.rs` on `rf-win/src/shellhost` (`workarea`, `minimized`, `shellhook`, `appcmd`, `ready`) | |
| 5.5 | File operations without the shell's engine | Base | `fastrecycle.rs`, `recycle.rs`, `fastcopy.rs`. What is left is below | S |
| 5.6 | Starting packaged apps | Base | `activate.rs`. Never run for real | S |
| 5.7 | Notifications when nothing of Windows shows them | Base | 1.6. Whether the listener still answers has to be tried | M |
| 5.8 | AutoPlay, "show in folder", `explorer.exe` called by other programs | Base | `autoplay`, `shell_window` | M |
| 5.9 | Windows' settings pages and flyouts that need Explorer | New | Try each link of ours and replace those that fail | M |
| 5.10 | Lock, sleep, sign out, shut down | Done | `quick.rs`. The lock screen is `lock.rs`; Windows keeps the sign-in | |
| 5.11 | The switch itself: `setup shell on`, `setup shell off`, opt-in toggle and safe uninstall | Done | `rf-win/src/shell_switch.rs`, `setup shell on/off`, opt-in toggle in Agorel Central and `settings/dock.rs` (Windows 11 22H2+ `ShellAppRuntime.exe`), mandatory `undo_shell` in `off` and `uninstall` | |

5.5 in detail. With no shell window these are plain file calls of our own: recycling on a fixed NTFS drive, undoing a delete,
restoring and deleting from the bin's page, copying into the same folder. A name that is taken becomes "name (2)". They are tested on
temporary folders with the missing shell simulated; none was run without Explorer yet. Still refused without a shell:

| Refused | Way out |
|---|---|
| First use of the bin on a drive, a full bin, files only in the cloud, files in use | Ask: delete for good, or cancel. Never delete for good by itself |
| Removable and network drives | They have no bin. Ask, as Windows does |
| Dragging, or cutting and pasting, an item out of the bin into another folder | The same rename, into that folder |

WinRust restores and deletes in the bin by plain file calls too, but recycles through Windows' engine with its windows silenced
(`FOF_SILENT`). Whether that ends without a shell window is worth one test in the virtual machine; our trial that hung was a
rename without that flag.

Done when, in the virtual machine and then on a real PC:

1. Two weeks without Explorer and without a file operation refused.
2. The shell is killed twenty times and comes back each time; a crash loop ends in Explorer.
3. Monitors plugged and unplugged, sleep, remote session, second user and elevated windows were all tried.
4. Shift at sign-in and `setup shell off` give Explorer back.
5. A Windows feature update was installed with the shell on.

## Phase 6: administration tools, optional

Done, in one app: `admin`, on `rf_win::admin`.

Used rarely and able to do damage. Windows' own can be opened from the launcher, so none of these blocks the goal.

| Tool | Stands in for | State / scope |
|---|---|---|
| Disks | Disk Management, Optimize Drives | Disk information and TRIM. Proposed extensions include drive letters, removable formatting and BitLocker/Storage Spaces status |
| Devices | Device Manager | Device list, details and enable/disable |
| Events | Event Viewer, Reliability Monitor | Filters and reliability timeline |
| Registry | Registry Editor | Read, search, write and undo |
| Scheduled tasks | Task Scheduler | List, enable and run |
| System & Environment | System Properties, System Information | PATH editor and system report. PC rename, pagefile, boot configuration and restore points remain proposals |
| Network & Firewall | Windows Firewall, hosts | Profiles, rules and hosts editor. SMB shares, routes and broader DNS administration remain proposals |
| Credentials | Credential Manager | Generic and network credential management |
| Certificates | Certificate Manager | Store inspection, expiry and certificate operations |
| Users & Groups | Local Users and Groups | Local accounts and groups |
| Remote help and remote desktop | Quick Assist, Remote Desktop | Leave to Windows |

Full breakdown and delivery order: [windows-utilities-roadmap.md](windows-utilities-roadmap.md).

## In every phase

* Keyboard, screen reader names and less motion for each new surface. The kit gives the first two.
* Nothing waits on the interface thread.
* Memory and processor use at rest are measured before and after each phase, on the same PC.
* Every change to Windows is written down before it is made, and `setup off` takes it back.
* Windows' tools are never blocked or redirected for the whole machine. Ours are offered beside them.

## Proposed order

Implemented through 2026-12-30: dock/shortcut consolidation (`0.1`, `0.4`), launcher additions (`1.4`, `1.16`, `1.17`), jump lists/badges/multi-monitor/inputs (`1.12`, `1.13`, `1.15`), dock-managed virtual desktops (`2.6`), desktop drag & drop (`5.1`), and integrated Capture annotation/stitching (`2.7`).

Remaining order (requires a disposable Windows VM and real multi-monitor hardware):

1. Prepare the disposable VM (`0.5`), verify crash/Explorer recovery (`0.2`, `5.11`), and record live results for `5.5` through `5.9` (including the `ms-settings:` URI inventory in [design/shell-gaps.md](design/shell-gaps.md)).
2. Complete live multi-monitor reconnect, mixed-DPI, sticky-header scrolling capture, and unprivileged whole-disk search validation on real hardware.

## Code from other projects

Any code taken needs its own review and a credit in `THIRD-PARTY-NOTICES.md`.

| Project | Licence | Use |
|---|---|---|
| [HyperTask](https://github.com/gelenmedya/hypertask) | MIT | Base for 3.1. Same interface toolkit at another revision, about 32,000 lines. Its look goes to the kit |
| [hypersnip](https://github.com/gelenmedya/hypersnip) | MIT | Marking up for 2.7, grown from the `snip` we have |
| [WinRust](https://github.com/HuhDept/WinRust) | MIT or Apache-2.0 | Screen recording for 2.8 (`plugins/topbar/src/rec`) and joining a scrolled capture (`clip/stitch.rs`). Its authors ask that Anthropic not train on their work |
| [smooth](https://github.com/fursonek/smooth) | GPL-3.0; three drawing libraries MIT or Apache-2.0 | Ideas only for the program: `deny.toml` allows no GPL. A capture that waits to be dragged, events in plain language, sign-in codes to copy |

Not taken: exclusions in the antivirus, turning off memory integrity, blocking Windows Search, removing Windows' apps for good,
replacing Windows' tools for every user, and an updater that runs as SYSTEM.
