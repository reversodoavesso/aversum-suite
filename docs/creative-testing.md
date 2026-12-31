# Windows validation & benchmarks

## Visual MCP verification, 2026-12-30

Windows x86-64, local checkout over `b7c28fe`, Cargo 1.101.0. The fast build of the agent and eight editors passed. Run from the repository root with a Windows desktop available.

```powershell
cargo build --profile fast -p apps --bin agent --bin glifora --bin ignera --bin cromel --bin kadrel --bin plandra --bin skendor --bin tablen --bin ondel -j 4
scripts/test-creative-mcp.ps1
```

All eight editors passed in one run. The script starts a new agent and editor with an isolated `SUITE_DATA_DIR`, addresses the editor by PID and changes only the test copy of `agents.json`. It checks all 37 private command listings with contents denied, actual document and preview refusals, advertised approval for file commands, allowed PNG capture with pixel variation, unavailable window rejection and disabled app rejection. It never approves a file request. Native approval and cancellation of an agent request still need a human test.

The fast-profile run of `apps` and `suite` libraries, `agent` and the eight editor test targets passed 193 tests before the Skendor startup fix. The separate `rf-win` missing-window test passed.

### Native file dialogs

`scripts/test-creative-files.ps1` now starts the picker in a temporary project. The first automation attempt had accepted the Windows default file name instead of the requested path. The generated rectangle was verified and moved into the test folder. The picker helper now replaces the file-name selection and checks the resulting path before clicking.

Glifora, Plandra, Tablen, Cromel, Ondel and Kadrel passed Save As, copy, hash equality, close, open and restart. Skendor initially treated its recovered scene as unsaved when the project's main scene was absent. After allowing a verified session link to replace a provisional path, the isolated rerun with `-Only skendor` passed the same checks.

The seven document editors returned decodable PNGs and preserved state on read. The test exercised the six batch commands, one Ondel track edit and undo. Glifora rejected a disjoint preview crop before committing, then restored the original path ID after undoing each of `remove-path`, `remove-layer` and `clear`. These reversible operations retain the approved `change` level. Ignera rejected a missing selection and rendered a staged vector by ID.

## Original Creative milestone

The results below predate the [visual MCP work](creative-status.md#visual-mcp-work-in-progress). See [current follow-ups](creative-infrastructure-progress.md#remaining-follow-ups) for outstanding checks.

All tests ran on Windows with nightly Rust (`1.102.0-nightly`), `--profile fast` and `--release`, local `GPUI_SHADERS_DIR=target/gpui-shaders`, and isolated temporary `SUITE_DATA_DIR` folders.

## Automated & functional test results

- **Localization catalogs:** `cargo +nightly test --profile fast -p lang --test words` — **passed** (all 85 `crates/lang/words/*.json` catalogs synced, including 107 Stage 3 keys + `Pico`).
- **8-editor fast build:** `cargo +nightly build --profile fast -p apps --bin skendor --bin cromel --bin glifora --bin ondel --bin kadrel --bin plandra --bin tablen --bin ignera -j 5` — **exit 0** (16.62s incremental).
- **8-editor release build:** `cargo +nightly build --release -p apps --bin skendor --bin cromel --bin glifora --bin ondel --bin kadrel --bin plandra --bin tablen --bin ignera -j 5` — **exit 0** (943.1s; binary sizes 30.66–32.44 MB).
- **Full 8-crate regression suite:** `cargo +nightly test --profile fast -p lang -p apps -p kit -p suite -p parts -p rf-ui -p rf-i18n -p creative --no-fail-fast -j 5` — **852 passed, 0 failed, 11 ignored across 59 test targets** (exit 0; full log `../av-stage3-regression.log`).
- **Post-polish verification:** `glifora` (**3 passed, 0 failed**), `ondel` (**4 passed, 0 failed**), `cromel` (**5 passed, 0 failed**, zero unused-import warnings), `skendor` (**3 passed, 0 failed**), `lang --test words` (**passed**).
- **`kit` contrast & UI tests:** `cargo +nightly test --profile fast -p kit` — **33 passed, 0 failed** (including WCAG AA opaque/accent/glass contrast tests).
- **`setup` installer tests:** `cargo +nightly test --profile fast -p apps --bin setup` — **15 passed, 0 failed** (all 8 creative apps cataloged in `GROUPS[5]` `Criação`).
- **Draft recovery UI test:** `./scripts/test-creative-drafts.ps1 -Build target/fast` — **passed** (Glifora, Plandra, Tablen formula `= 36`, Ondel, Kadrel, Cromel, plus malformed draft preserved).
- **Crash recovery UI test:** `./scripts/test-creative-crash.ps1 -Build target/fast` — **passed** (hard `Stop-Process -Force` recovery + stale `.aversum-tmp-*` cleanup on `glifora`, `plandra`, `ondel`, `kadrel`).
- **File dialog UI test:** `./scripts/test-creative-files.ps1 -Build target/fast` — **passed** across all 7 document editors (`glifora`, `plandra`, `tablen`, `cromel`, `ondel`, `kadrel`, `skendor`) with strict SHA-256 copy equality.
- **Live handoff & UI checks (`scripts/test-creative-infrastructure.ps1 -Build target/fast`):** **passed** (`Creative window checks passed`).
  - `Skendor -> Glifora` SVG handoff: `status=completed`, editable shape loaded (`transfer.png`).
  - `Plandra -> Skendor` floorplan reference handoff: `status=completed`, `hall.plan.json` persisted in `.aversum/drafts/skendor.json` (`asset_id` bound).
  - `Tablen -> Kadrel` dialogue reference handoff: `status=completed`, `Captain · Land ahead.` loaded and persisted.
- **`cargo +nightly xtask check`:**
  - `ok` Locked versions: `Cargo.lock` is complete
  - `ok` Licences that go with the programs: `crates/apps/libraries.txt` (919 KB) fits `Cargo.lock`
  - `ok` Licences that go with Reelioz: `reelioz/LIBRARIES.txt` (630 KB) fits `Cargo.lock`
  - `FAIL` `cargo-deny` is missing (not installed globally)
  - `FAIL` `cargo-vet` is missing (not installed globally)

## Stress & scale benchmarks

### Mixed-media 500-file stress test (`creative --test infrastructure real_media_stress`)
- 500 real PNG/SVG/WAV/plan/codex files
- `scan+save`: **66.51 ms**
- `build1` (cold incremental): **1.31 s** (`compiled=200`, `errors=0`)
- `build2` (warm incremental): **145.80 ms** (`compiled=0`, `skipped=500`)
- Exit code: **0**

### Headless 3,000-asset fixture (`creative --test infrastructure scale -- --ignored --nocapture`)
- `scan+save`: **154.17 ms**
- `open`: **12.29 ms**
- `index`: **1.53 ms**
- `100 queries`: **2.30 ms**
- Exit code: **0**

### UI 3,000-SVG fixture (`scripts/measure-creative-library.ps1 -Count 3000`)

| Run | Launch | Scan to rows | Working set | Peak working set | 8 thumbnails | Search | Menu |
|---|---:|---:|---:|---:|---:|---:|---:|
| Baseline (`fast`) | 241 ms | 26,094 ms | 77,135,872 B | 87,486,464 B | 74 ms | 57 ms | 31 ms |
| Single-pass scan (`fast`) | 543 ms | 9,702 ms | 155,099,136 B | 160,456,704 B | 43 ms | 39 ms | 29 ms |
| Stage 3 (`fast`, `v3` cache + `notify`) | **164 ms** | **560 ms** | **93,577,216 B** | **98,279,424 B** | **38 ms** | **4 ms** | **36 ms** |
| **Stage 4 (`release`, cold run)** | **553 ms** | **2,694 ms** | **109,043,712 B** | **110,878,720 B** | **2,036 ms** | **2,038 ms** | **2,047 ms** |

## Gravora Engine scene validation (`../av-reader`)

- `auriga_scene::Scene::load` & `auriga_scene::validate::validate`: **`ok=true erros=0 avisos=0 diagnosticos=0`** (`AV_READER_EXIT=0`).

## Visual evidence (solid surface, zero glass bleed)

- [Skendor Studio](creative-evidence/skendor.png)
- [Cromel Surface](creative-evidence/cromel.png)
- [Glifora Vector (wrapped toolbar)](creative-evidence/glifora.png)
- [Ondel Audio (`Peak` meter)](creative-evidence/ondel.png)
- [Kadrel Motion](creative-evidence/kadrel.png)
- [Plandra CAD](creative-evidence/plandra.png)
- [Tablen Codex](creative-evidence/tablen.png)
- [Ignera Muse](creative-evidence/ignera.png)
- [Arabic RTL layout (Glifora)](creative-evidence/rtl-mode.png)
- [Asset Browser](creative-evidence/library.png)
- [File menu](creative-evidence/file.png)
- [SVG handoff receiver](creative-evidence/transfer.png)
