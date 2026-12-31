# Windows utilities & classic Control Panel roadmap

See the [suite roadmap](roadmap.md) for validation work and proposals. Status describes source coverage through v0.2.6.

This plan consolidates the remaining worthwhile Windows 11 inbox apps, classic Control Panel items (`*.cpl` / canonical names), and Windows Tools (`Administrative Tools` / `*.msc`) into Aversum. It complements [shell-roadmap.md](shell-roadmap.md) without modifying its numbered rows.

## Design principle: consolidate, do not duplicate

Do **not** create a separate "Control Panel" app or dozens of tiny standalone executables. Having two competing configuration apps (Settings vs. Control Panel) is the exact usability flaw we are replacing.

Instead, every worthwhile Windows utility lands in one of three places:

1. **One new standalone app (`capture`)** — screenshots, recording, OCR and color sampling.
2. **Three expanded system hubs** — `settings` (everyday Control Panel parity), `admin` (technical Control Panel & Windows Tools / `compmgmt.msc`), and `tasks` (live runtime monitoring / `resmon.exe` + `services.msc`).
3. **Small absorptions into existing apps** — `dock`, `fonts`, `planner`, and `suitefiles`.

---

## 1. New standalone app: `capture`

Unifies screenshot capture, screen recording, OCR, and color picking into a single tool matching the role of the modern Snipping Tool and Game Bar recording.

| Feature | Status | Replaces in Windows | Existing base in repo |
|---|---|---|---|
| Region, window and full-screen capture | Done | Snipping Tool (`Microsoft.ScreenSketch`, `Win+Shift+S`) | `capture/main.rs` opens Drawing for markup |
| Scrolled capture and annotation inside Capture | Done | Extended snipping workflow | `capture/stitch.rs` (sticky header/footer detection + overlap matching) and integrated `apps::marks` annotation (`Pencil`/`Marker`/`Arrow`/`Box`/`Hide`, undo/redo/clear, `flatten_marks`) in `capture/main.rs`; unit-tested (`capture` 11 passed). Live multi-DPI/sticky-header validation stays separate |
| Screen recording with system and microphone audio (MP4) | Done | Snipping Tool recording, Xbox Game Bar | `crates/apps/src/bin/capture/record.rs` |
| Copy text from screen (OCR) | Done | PowerToys Text Extractor / Snipping Tool OCR | `rf-win/src/ocr.rs` (`Windows.Media.Ocr`) |
| Screen color picker (HEX / RGB copy) | Done | PowerToys Color Picker | Overlay on top of the capture surface |

`capture` now handles `Win+Shift+S` via `dock/keys.rs` (`rf-win/src/winkey/layer.rs` `snip_on`), and `Microsoft.ScreenSketch` is registered in `NATIVES` in `crates/apps/src/bin/setup/catalog.rs` linked to `Some("capture")`.

---

## 2. Expanded `settings` (`crates/apps/src/bin/settings`)

Everyday Control Panel (`*.cpl`) parity, organized into the existing pages of `settings`.

| Page | Status | Classic Control Panel / tool | Additions & notes | Windows APIs / repo base |
|---|---|---|---|---|
| `network` | Done | `ncpa.cpl`, `inetcpl.cpl` (Proxy only) | All adapters listed (Ethernet, Wi-Fi, VPN, virtual), enable/disable (`netsh.exe` elevated), DNS/static IP, saved Wi-Fi networks with forget, system proxy | IP Helper / `netsh` / `wlanapi` / `WinINet` proxy |
| `power` | Done | `powercfg.cpl` | Power plan selection, lid-close & power/sleep button actions, hibernation toggle (`powercfg.exe /h on|off` elevated), screen-off, sleep, and lock-screen timeout (`Aversum.scr`) | `powrprof.dll` / `powercfg` |
| `sound` | Done (core) | `mmsys.cpl` | Default communications output & input devices (`eCommunications`) and shortcut to Windows system sound scheme (`mmsys.cpl,,2`). Sample-rate format selector and disabled-device toggle remain optional follow-ups | Core Audio (`MMDevice` / `IPolicyConfig`), `rundll32` |
| `display` | Done (core) | `desk.cpl`, **Color Management** | **Per-monitor ICC/ICM color profiles** listed alongside existing display controls; full visual multi-monitor arrangement and Night Light schedule stay optional follow-ups | `mscms.dll` (`WcsGetDefaultColorProfile`) |
| `about` (Storage) | Done | `cleanmgr.exe` / Storage Sense | Temp files, caches, and Recycle Bin cleanup (`rf-win/src/control/cleanup.rs`) | Reuse `rf-app/src/disk_usage.rs` and `disk_dupes.rs` |
| `devices` | Done | **AutoPlay**, `joy.cpl` | AutoPlay defaults (`rf-win/src/autoplay.rs`) and live **XInput game controller tester** (buttons, triggers, sticks, zero extra crates) | `rf-win/src/autoplay.rs`, `rf-win/src/control/gamepad.rs` |
| `language` | Done (core) | `timedate.cpl`, `intl.cpl` | Time zone selector (`tzutil.exe` elevated) and NTP sync trigger (`w32tm.exe /resync` elevated). Regional date/currency format customization stays optional | `rf-win/src/control/time.rs` |
| `apps` | Done | `appwiz.cpl` (Optional Features) | **Windows Optional Features** tab: non-elevated read (`Win32_OptionalFeature` / CBS registry fallback) and per-action elevated `dism.exe` toggle | `rf-win/src/control/features.rs` |

---

## 3. Expanded `admin` (`crates/apps/src/bin/admin`)

The technical Control Panel and Windows Tools hub (replacing `compmgmt.msc` and the everyday `*.msc` / `*.cpl` consoles).

| Page | Status | Classic tool replaced | Scope & notes |
|---|---|---|---|
| `devices` | Done | `devmgmt.msc` | Existing list & enable/disable; extended with driver details |
| `disks` | Done | `diskmgmt.msc`, `dfrgui.exe` | **Optimize Drives / TRIM** (`MSFT_Volume`) added alongside existing disk management |
| `events` | Done | `eventvwr.msc`, `perfmon /rel` | **Reliability Monitor** timeline summarizing app crashes, Windows failures, and updates from Windows Event Log |
| `registry` | Done | `regedit.exe` | Existing read/search/write with backup & undo |
| `schedule` | Done | `taskschd.msc` | Existing read/enable/run |
| `system` | Done | `sysdm.cpl`, `msinfo32.exe`, `msconfig.exe`, `dxdiag.exe` | **Environment Variables** (`PATH` list editor with broken-path checks and undo) and system/hardware info report |
| `firewall` | Done | `Firewall.cpl`, `WF.msc`, `hosts` | Windows Defender Firewall profile toggles & rules and safe `hosts` editor with backup/undo |
| `credentials` | Done | **Credential Manager** | List, add, and remove Windows generic and network credentials (`CredEnumerateW` / `CredWriteW` / `CredDeleteW`) without exposing protected passwords |
| `certificates` | Done | `certmgr.msc`, `certlm.msc` | Inspect certificate stores, expiry dates, and thumbprints; import/remove user (or machine via `rf-elevate`) certificates |
| `users` | Done | `lusrmgr.msc` | Local user accounts, groups, account type (Admin/Standard), enable/disable via NetAPI32 (passwords and Microsoft accounts stay with Windows) |

---

## 4. Expanded `tasks` (`crates/apps/src/bin/tasks`)

Live runtime monitoring and service management.

| Page | Status | Replaces in Windows | Scope |
|---|---|---|---|
| `processes` | Done | Task Manager (Details) | Process details including parent/child info, priority, command line, and modules |
| `performance` | Done | Task Manager (Performance) | Live meters for CPU, memory, disk, and network |
| `startup` | Done | Task Manager (Startup) | Existing list & enable/disable |
| `services` | Done | `services.msc` | Full management: startup type (Automatic / Delayed / Manual / Disabled), dependencies, and service controls |
| `resources` | Done | `resmon.exe` (Resource Monitor) | Live TCP/UDP connections & listening ports per process and resource inspection |

---

## 5. Small utilities absorbed into existing apps

| Existing app | Status | Absorbed Windows utility | Scope |
|---|---|---|---|
| `dock` | Done | `Win+V` Clipboard, `Win+.` Emoji, `Win+P` Project, `Win+X` Menu, `Win+R` Run, **Weather** (`Microsoft.BingWeather`) | Completed `clips`, `emoji`, `displays`, `commands`, `Win+R`, and lightweight **Weather card** (`dock/weather.rs` on `rf-win/src/weather.rs` & `weather_location.rs`, off UI thread); linked `Microsoft.BingWeather` -> `Some("dock")` |
| `fonts` | Done | `charmap.exe` (Character Map) | Segmented `Amostra` / `Mapa de caracteres` view with 11 Unicode blocks, search by name or `U+XXXX`, clickable glyph grid, enlarged preview, and 1-click char/code copy |
| `planner` | Done | `Microsoft.Todos` | Named task lists, subtasks, daily/weekly/monthly recurrence, important/priority toggle, backward-compatible `plan.json`, calendar integration; linked `Microsoft.Todos` -> `Some("planner")` |
| `suitefiles` | Done | Media/image converter, Checksums | Context-menu quick conversion (`crates/rf-convert`) and single-file checksum verification (`Properties → Hashes`) + background one-click SHA-256 copy (`rf-win/src/hash.rs`) |

---

## 6. Explicitly kept with Windows or dropped

### Kept with Windows (status/links only)
- Sign-in screen, Windows Hello, `Ctrl+Alt+Del`, and UAC secure desktop.
- Windows Update, Windows Security / Defender (`wscui.cpl`), SmartScreen, and BitLocker encryption/recovery-key wizard.
- Storage Spaces pool creation/repair, Recovery / WinRE, Memory Diagnostics (`mdsched.exe`), and Recovery Drive.
- Protected system dialogs: Print dialog, Credential prompt, packaged-app privacy pickers, and Microsoft Store (apps install via `winget`).
- Accessibility engines: Narrator, Magnifier, and On-Screen Keyboard (ensure UIA compatibility and launch shortcuts).

### Dropped (legacy or enterprise-only)
- **Control Panel legacy:** Phone and Modem, Sync Center (Offline Files), Work Folders, Backup and Restore (Windows 7), File History, RemoteApp and Desktop Connections, legacy Troubleshooting, Internet Options (except Proxy), `hdwwiz.cpl`, `irprops.cpl`, `telephon.cpl`, `TabletPC.cpl`.
- **Windows Tools / MMC niche:** Component Services (`comexp.msc`), iSCSI Initiator, ODBC Data Sources (32/64-bit), Security Configuration Management (`secpol.msc`), Group Policy (`gpedit.msc`), `rsop.msc`, `azman.msc`, `tpm.msc`, `WmiMgmt.msc`.

---

## 7. Delivery order & engineering rules

| Phase | Status | Scope | Primary value |
|---|---|---|---|
| **A — Daily gap** | Done | Unified `capture` app (screenshot, scrolled stitch, integrated annotation, record, OCR, color picker) + `dock` panels (`Win+V`, `Win+.`, `Win+P`, `Win+X`, Weather) | Implemented; live multi-DPI/sticky-header checks remain tracked separately |
| **B — Settings parity** | Done | `settings`: `ncpa.cpl`, `powercfg.cpl`, `cleanmgr.exe`, Color Management (ICC), `mmsys.cpl`, `AutoPlay`, `timedate`/`intl` | Covers everyday classic Control Panel flows without opening `control.exe` |
| **C — Runtime & Tools** | Done | `tasks`: `resmon.exe` + full `services.msc` + process details; `admin`: `system` (`PATH`/`msinfo32`/`msconfig`), `firewall` (`WF.msc`/`hosts`), `disks` (`TRIM`) | Replaces the core technical Windows Tools |
| **D — Power-user polish** | Done | `admin`: `credentials`, `certificates`, `users`, `Reliability`; `fonts`: `charmap`; `planner`: `To Do`; `settings`: `joy.cpl`, Optional Features | Closes remaining edge-case classic applets |

Engineering rules (aligned with `AGENTS.md` and `shell-roadmap.md`):
- Never run a whole app elevated: send one UAC request per privileged mutation through `crates/rf-elevate`.
- Back up previous state and offer undo before modifying system values (`PATH`, `hosts`, firewall rules, registry, services).
- Keep all disk, shell, WMI, COM, and network work off the UI thread.
- Write UI strings in Brazilian Portuguese inside `t!`, `tf!`, `tn!`, or `m!` and add keys to every file in `crates/lang/words/`.
- Keep `settings`, `admin`, and `tasks` actions consistent with `crates/apps/commands.txt` (agent access levels require user approval before changing).
