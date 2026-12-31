# Aversum suite roadmap

Baseline: v0.2.6 (`b7c28fe`) plus local work reviewed on 2026-12-30. This index covers the installed suite and its development tools. [Acervel Mídia](../reelioz/FORK_NOTES.md) is a separate source distribution.

**Implemented** means the code exists. **In progress** describes local changes outside the baseline. **Verify** identifies missing evidence. **Proposed** identifies a choice or extension without a delivery commitment. The original design notes also describe inherited components that are disabled in the suite.

## Delivered since the Creative checkpoint

| Baseline | What changed | Where to check |
|---|---|---|
| v0.2.3 | Capture, clipboard, emoji, display and tools panels, weather, Settings, Tasks, Admin, character map, planner and file checksums | [Windows utilities](windows-utilities-roadmap.md) |
| v0.2.4 | Opt-in shell host, desktop, tray, startup, recovery, taskbar switching and default-app reporting | [Shell](shell-roadmap.md), [startup](shell-startup.md) |
| v0.2.5 | App update indicators, release links and optional suite updates through Agorel Central | [Updates](updates.md) |
| v0.2.6 | Documentos, shared document parsing, cached packaging and reuse of earlier release assets | [Document engine](../crates/docs/src/lib.rs), [release workflow](updates.md) |

## Open work

### Shell and Windows utilities

The [numbered shell plan](shell-roadmap.md) has 77 implemented rows and 6 open rows (`0.5`, `5.5`–`5.9`). The counts exclude unnumbered administration proposals. A prototype under `crates/parts` can coexist with a shipped feature.

| Rows | Status / remaining work | Evidence for closure |
|---|---|---|
| 0.1, 0.4 | Implemented — `crates/apps/src/bin/dock` is the sole active dock (zero new features in inherited `rf-app/src/dock`); `apps::shortcuts` tracks conflicts/fallbacks in `shortcuts-status.json` and `settings/dock.rs` | Unit-tested; live shortcut collision check remains on hardware |
| 0.5 | Open — prepare a disposable Windows VM with snapshot | Recorded recovery and crash-loop test |
| 1.4, 1.12, 1.13, 1.15–1.17 | Implemented — launcher timer (`apps::ring::start_timer`), jump lists & live overlay badges, multi-monitor docks (`all_monitors`/`apps_per_monitor`), `dock/inputs.rs` (layout, mic/cam, safe eject), Start pins/folders (`startpins`), and background non-elevated `nameindex` | Unit-tested; live keyboard nav, monitor reconnect, mixed DPI, and multi-drive indexing remain to verify on hardware |
| 2.6 | Implemented — dock-managed window groups (`apps::desktops` with `hidden-desktops.json` recovery, `dock/desktops.rs`, `dock/switcher.rs` overview bar) | Unit-tested; live switching/restoration across displays remains to verify |
| 5.1 | Implemented — desktop internal drag & drop (`transfer_entry`, `Ctrl` copy, `Esc` cancel) and `ExternalPaths` drop in `dock/desktop.rs` | Unit-tested; live drag/cancel/refresh test in shell mode remains to verify |
| 5.5–5.9 | Open — file operations, packaged apps, notifications, AutoPlay, folder requests and Settings links without Explorer | Record results in an isolated VM using the [gap analysis](design/shell-gaps.md) (`ms-settings:` URI inventory collected). Include fallback after a host failure |

The [utilities plan](windows-utilities-roadmap.md) now implements scrolled capture (`capture/stitch.rs`) and integrated annotation (`capture/main.rs` on `apps::marks`) in phase A; live multi-DPI and sticky-header checks remain tracked separately. Phases B–D cover the listed scope. Broader disk, boot and network administration proposals remain in shell phase 6.

### Creative and agents

- **In progress** — [80 new MCP command names across eight editors](creative-status.md#visual-mcp-work-in-progress). The contents switch now covers 37 commands and Creative window captures. All eight editors passed [live Windows checks](creative-testing.md#visual-mcp-verification-2026-12-30). Human approval dialogs and native Linux coverage remain on the [checklist](creative-infrastructure-progress.md#remaining-follow-ups).
- **Implemented (2026-12-30)** — Kadrel MP4 export (`encode_mp4` on `system::film::Film`, with Linux stub in `crates/system/src/linux/film.rs`) and Cromel PSD import (strict zero-dep `creative::psd` parser: 8-bit RGB/RGBA, Raw + PackBits RLE). AI and EPS import for Glifora were evaluated and deferred (no zero-dep decoder; see [format matrix](creative-formats.md)).
- **Verify** — native language review, the MinGW manifest warning and release-candidate checks. [Historical benchmarks](creative-testing.md) cover the earlier milestone. `lang --test words` now passes across all 85 catalogs (2026-12-30).

### Documentos and Files

- **Implemented** — Documentos retains the `pdf` binary name. Its [reader](../crates/apps/src/bin/pdf/main.rs) supports PDF and additional formats including Markdown, EPUB, notebooks, Office documents, spreadsheets, slides and comics. Files' [Markdown preview](../crates/rf-app/src/look/viewers/markdown.rs) was upgraded (2026-12-30) to render tables, embedded/relative images, inline math, lists/tasks, quotes, GitHub alerts, footnotes, and YAML frontmatter off the UI thread.
- **Verify** — `docs` malformed-input and large-sheet (`MAX_SHEET_ROWS = 5000`) tests and `pdf/slides_view.rs` edge-case tests passed (2026-12-30). Live visual comparison across both Markdown views and isolated file-association checks remain to verify.

### Development kit and platforms

- **Implemented (2026-12-30)** — `suite` and `parts` now include shortcut metadata (`Command::shortcut`), `--do` CLI parsing (`parse_cli_do`), and machine-readable JSON schemas (`Command::schema`, `Info::schema`, `--commands-json`). `terminal` gained Unix shell discovery (`shells.rs`) and `/proc/<pid>/stat` process walking (`running.rs`); `system::linux::film` stub was added.
- **Proposed** — [kit steps 7–9](dev-kit.md#7-order) measure Direct3D 11, Direct3D 12 and Vulkan in the gallery, condition automatic selection on measured gains and investigate shared textures for glass and video. Baseline collected on this PC (NVIDIA GeForce RTX 4050 Laptop GPU, driver `32.0.16.1062`, ~4 GiB VRAM, `1920x1080 @ 165 Hz`). Implementation requires a custom `rf-gpui` fork.
- **Verify** — native Linux build and X11/Wayland screenshots for Creative and `terminal` (see [systems.md](systems.md)).
- **In progress** — local build maintenance: `scripts/clean-target.ps1` (preview first, `-Apply` to delete) keeps the two newest build units (`target\fast\build\<crate>\<hash>`) and incremental caches of each target plus anything written in the last 24 hours, and does nothing while Cargo holds the profile's locks or a rustc session holds a cache. The post-commit hook runs it in the background. Hook activation is local to each checkout (copy `.githooks/post-commit` to `.git/hooks`). Its first run on 2026-12-30 took `target\fast` from 91.5 GB to 31.7 GB.

### Distribution

- **Verify** — isolated `setup` sandbox tests passed (2026-12-30) and `cargo xtask check` passed all six checks on this checkout. Repeat both on the tagged release candidate. The earlier signed 0.2.3-to-0.2.6 upgrade trial also passed, including cancellation and retry.
- **Open** — the three [local setup executables](updates.md#recovery-and-validation) lacked Windows Authenticode signatures. A Windows publisher signing identity is needed separately from the signed Ed25519 manifest; **SignPath Foundation** (free open-source Authenticode signing via GitHub Actions) is mapped in [updates.md](updates.md#recovery-and-validation) for later evaluation. The inherited file manager updater stays disabled. Suite update preferences belong to Agorel Central.

## Windows verification log

2026-12-30, local changes over `b7c28fe`, Cargo 1.101.0 (`rustc 1.101.0`), Windows x86-64. This checkout is not a tagged release candidate.

- `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/test-clean-target.ps1` passed (exit 0; keep-newest-two per target, 24-hour window, Cargo and per-cache lock guards verified on a synthetic tree). Concurrent live builds remain untested.
- `cargo run --profile fast -p rf-win --example shell_gaps_probe` passed (exit 0; `shell window exists: true`, `Explorer`, hide bit `Some(true)`, no-shell rename `546µs`, permanent delete `1.4473ms`, RecycleDelete safely refused, activation error `0x80073CF1` in `68.0525ms`).
- `cargo test --profile fast -p rf-win --lib` passed **3,118 tests** (0 failed, 61 ignored).
- `cargo test --profile fast -p apps --bin setup -- --test-threads=1` with fresh `SETUP_SANDBOX` and `SUITE_DATA_DIR` passed **20 tests** (0 failed, 1 ignored).
- `cargo test --profile fast -p lang -p apps -p kit -p suite -p parts -p rf-ui -p rf-i18n -p creative -p docs --no-fail-fast` passed **939 tests** (0 failed, 12 ignored): `apps` 431 (5 ignored, incl. `portable` 1, `dock` 38, `capture` 11, `settings` 6, `setup` 20, `terminal` 22, `kadrel` 7, `cromel` 6), `creative` 309 (2 ignored), `docs` 8, `kit` 33, `lang` 14 (incl. `test words` 1 across all 85 catalogs), `parts` 4 (incl. `every_open_row_of_the_roadmap_has_a_part`), `rf-i18n` 7, `rf-ui` 110, `suite` 20, doc-tests 3 (5 ignored).
- `cargo test --profile fast -p rf-app --lib look::viewers::markdown` passed **9 tests** (0 failed).
- `cargo run --profile fast -p parts -- --commands-json` exited 0 (20,843 bytes of valid JSON).
- `cargo xtask check` passed all **6 checks** (`Cargo.lock`, `cargo-deny`, `cargo-vet` 152 fully audited / 4 partially audited / 931 exempted, `crates/apps/libraries.txt`, Reelioz `cargo-deny`, `reelioz/LIBRARIES.txt`). Pre-existing warnings remain for ignored Linux-only `zbus`/`zvariant` advisories and 2 Reelioz `advisory-not-detected` entries. Repeat on the actual release candidate.

## Maintaining the plan

Update the detailed row and this index together when scope changes. Keep implementation and live validation separate. Record the tested version, environment and result before closing a verification item. Run `cargo test --profile fast -p parts --lib every_open_row_of_the_roadmap_has_a_part` after changing numbered rows.
