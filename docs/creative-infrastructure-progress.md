# Infrastructure progress & audit

Stages 0–5 record the original development run. Later work is tracked under [Remaining follow-ups](#remaining-follow-ups).

## Stage 0 — Audit & preparation

- [x] Inspected repository layout, crates, existing creative sources, and docs.
- [x] Fetched `origin`; `creative-suite` and `origin/main` both at `2060b2f` (no new upstream commits).
- [x] Created recoverable pre-edit archives outside the checkout: `../aversum-before-2060b2f.tar` and `../aversum-before-final-pass.tar`.
- [x] Baseline `creative` and `lang` tests passed before edits.
- [x] Maintained this live tracking document without arbitrary completion percentages.

## Stage 1 — Shared document system

- [x] Shared `DocFiles`, `DocSession`, `DocApp`, `Format`, `History`, `DraftFile`, `DraftApp`, `DocumentStore`, and `StudioProject`.
- [x] Extended `DocumentInfo` (`_aversum`) with optional `created_unix`, `updated_unix`, `project_id`, and `touch()`, keeping legacy v1 headers readable.
- [x] `DocApp::validate()` and `DocApp::dependencies()` wired across all seven document editors; invalid documents refused on both read and write.
- [x] `updated_unix` updated only on real saves (`save && format == 0 && (was_none || dirty)`), keeping `Save As` and `Save a copy` of clean documents byte-identical.
- [x] Filename safety hardening in `write_bytes()` (rejects Windows reserved names, trailing dots/spaces, and control chars).
- [x] Standardized `.aversum-tmp-` temp prefix in `write_bytes()`, `DraftFile`, and `HandoffStore`, plus `cleanup_stale_temps()` preserving unknown files and symlinks.
- [x] File menu (`Page::File`) includes: New, Open, Recent, Save, Save All (`doc-save-all`), Save As, Save a Copy, Import, Export, Reload, History (`doc-history`), Recover Draft (`doc-recover`), Reveal, Transfers, Properties, Close Document, Quit.
- [x] Enriched Properties view with document state, native format/version, ID, project ID, created/updated timestamps, SHA-256 revision, and dependencies.
- [x] `document_window()` uses `focus.contains_focused(window, cx)` so `Ctrl+Z`/`Ctrl+Y`/`Ctrl+Shift+Z` work after clicking toolbar buttons while text inputs keep their own undo/redo.
- [x] Persistent history retention presets (`10`, `25`, `50`, `100`) via `suite::kept`/`suite::keep` (`AVERSUM_HISTORY_LIMIT` overrides), action-label origin attribution, and 120ms edit-coalescing debounce flushed on close.
- [x] Verified `test-creative-drafts.ps1` (6 editors + malformed draft preservation), `test-creative-crash.ps1` (`Stop-Process -Force` recovery on `glifora`, `plandra`, `ondel`, `kadrel`), and `test-creative-files.ps1` (all 7 document editors pass strict SHA-256 copy equality).

## Stage 2 — Central asset library

- [x] Expanded `classify_asset()` and added `classify_subtype()` covering all 28 asset categories.
- [x] `StudioProject::init()` creates standard `raw/`, `build/`, and `.aversum/` subdirectories without breaking `ProjectPaths` schema.
- [x] Added `scan_tracked()`, `reimport_asset()`, `reconnect_with_policy(allow_modified)`, `set_dependency()` with cycle and self-reference guards, `normalize_joined()`, SVG `<image href>` dependency extraction, and `Index::search_filtered()`.
- [x] Replaced polling in `Browser::monitor()` with OS event-driven `notify::RecommendedWatcher` (300ms debounce, self-write suppression via `last_stamp`, polling fallback).
- [x] Added bounded 64-entry LRU `PreviewCache` keyed by `(asset_id, content_key)`, `.cube` LUT swatch thumbnail generation, richer snippets for images/audio/`.codex.json`/`.xlsx`, and Lucide placeholder icons by `AssetKind`.
- [x] Asset Browser UI includes folder tree, grid/list, search, scope/kind/app/status filters, clickable tag/collection chips, sort field/order, keyboard navigation (`Up`/`Down`/`Enter`/`Escape`), reimport, license, notes, manual dep add, native missing-file relink picker, and expanded cross-app reference targets.
- [x] Added reusable `AssetPicker` / `picker_dialog` wired into Cromel (clickable PBR channels) and Skendor (Inspector node `asset_id` binding).
- [x] Upgraded `.aversum/index/build.json` to `aversum.build.v1` with `project_id`, `built_unix`, per-output `dependencies`, and structured `asset_errors`.
- [x] Updated `compile_scene()` to emit `config.camera` and `arquetipos` (`ASSETLESS`); validated in `../av-reader` (`auriga_scene::validate ok=true erros=0 avisos=0 diagnosticos=0`, exit 0).
- [x] Verified live handoffs: `Skendor -> Glifora` (SVG edit), `Plandra -> Skendor` (floorplan reference), `Tablen -> Kadrel` (dialogue script reference).
- [x] Verified 500-file mixed-media stress test (`real_media_stress`) and 3,000-asset headless/UI benchmarks.

## Stage 3 — Domain editing engines

- [x] **Skendor Studio:** software-projected 3D viewport (`viewport.rs`), orbit/pan/zoom, grid/axes, `.plan.json` blockout walls, hit-testing, Move/Rotate/Scale gizmo, camera presets, FOV/transform steppers, duplicate/remove, `.prefab.json`, `.gltf`/`.glb` metadata import.
- [x] **Cromel Surface:** raster paint/erase layers (`paint.rs`, `raster.rs`), anti-aliased stamps, layer stack controls, procedural PBR Material Sphere, `.material.json` round-trip.
- [x] **Glifora Vector:** `vector_edit` Select (multi-select + 8 handles), Node/Bezier editing, Pen, Text, Z-order, Align, stroke/opacity/vis/lock/duplicate; responsive wrapping toolbar.
- [x] **Ondel Audio:** dedicated playback thread (`playback.rs`, `wasapi_sink` + `NullSink` fallback), shared DSP chain (`solo`, trim, shelf EQ, gain, equal-power pan), `synth_cue()`, `Waveform::on_seek`, Peak/RMS meters, Normalize, Delete track.
- [x] **Kadrel Motion:** keyframe interpolation, `rf_player` video frame compositor + caption bar (`render.rs`), animated `.gif` & `.png` frame export, live off-thread preview, Play/Pause, Split/Delete/Keyframe steppers.
- [x] **Plandra CAD:** interactive 3D blockout orbit preview (`preview3d.rs`), full `plan_edit` tools, `door_swing` arcs, manual `dimension_geometry`, `room_to_walls`, parametric constraints, `detect_rooms`.
- [x] **Tablen Codex:** interactive Dialogue Graph (`graph.rs`) on `Canvas2D`, node inspector, inline `DialogueRunner` simulator, Shift-click range selection with live Sum/Count/Clear/Fill Down/Copy, full table row/col/sort management, XLSX/CSV toolbar, `validate_graph` badges.
- [x] **Ignera Muse:** deterministic local procedural generator for all 6 `ProposalKind`s + `AVERSUM_IGNERA_PROVIDER_CMD` hook (`provider.rs`), rich inline review preview (`inbox.rs`), `ig-import`, `ig-manifest` (`aversum.results.v1`), `ig-reveal`.

## Stage 4 — Release build, kit/setup checks & packaging audit

- [x] All 8 creative editors compiled cleanly in `--release` (`RELEASE_BUILD_EXIT=0`, 943.1s):
  - `skendor.exe`: 32,391,680 B (30.89 MB)
  - `cromel.exe`: 33,133,056 B (31.60 MB)
  - `glifora.exe`: 32,365,056 B (30.87 MB)
  - `ondel.exe`: 32,447,488 B (30.94 MB)
  - `kadrel.exe`: 32,330,240 B (30.83 MB)
  - `plandra.exe`: 32,407,040 B (30.91 MB)
  - `tablen.exe`: 34,015,232 B (32.44 MB)
  - `ignera.exe`: 32,146,944 B (30.66 MB)
- [x] `kit` tests (including WCAG AA contrast tests): **33 passed, 0 failed**.
- [x] `setup` tests (all 8 creative apps listed in `catalog::GROUPS[5]` `Criação`): **15 passed, 0 failed**.
- [x] Verified `--release` 3,000-SVG benchmark (`docs/creative-testing.md`).
- [x] Investigated MinGW `.rsrc merge failure: multiple non-default manifests` warning: `crates/apps/build.rs` embeds only `ICON` and `VERSIONINFO` (no manifest), so the warning originates upstream in GPUI/MinGW resource linking.
- [x] `cargo +nightly xtask licences` regenerated `crates/apps/libraries.txt` (919 KB) and `reelioz/LIBRARIES.txt` (630 KB).
- [ ] `cargo +nightly xtask check`: `Cargo.lock`, `crates/apps/libraries.txt`, and `reelioz/LIBRARIES.txt` pass; `cargo-deny` and `cargo-vet` are not installed globally.

## Stage 5 — Visual QA, localization & final documentation

- [x] Synced all 85 `crates/lang/words/*.json` catalogs including all 107 Stage 3 keys plus `Pico` (`lang --test words` passed, exit 0).
- [x] Captured and visually inspected solid-surface screenshots for all 8 editors plus Arabic RTL layout (`docs/creative-evidence/rtl-mode.png`).
- [x] Fixed Glifora toolbar clipping at 1280×800 (`.flex_wrap()`), localized Ondel top meter & bottom status bar `Peak` (`t!("Pico")`), removed unused import in `cromel/paint.rs`, and removed the misleading dark-mode `light-mode.png` capture.
- [x] Rebuilt & tested `glifora` (3/3), `ondel` (4/4), `cromel` (5/5, zero warnings), `skendor` (3/3), and `lang --test words`.
- [x] Fixed missing `-Dirty` flag on line 64 of `scripts/test-creative-infrastructure.ps1` (after `skendor` recovers the unsaved `plan-ref` draft); all 4 UI verification scripts pass end-to-end.
- [x] Updated all 8 documentation files in `docs/`.

## Remaining follow-ups

On 2026-12-30, Windows fast-profile tests on the local tree over `b7c28fe` passed both `apps::mcp_image` tests. The encoder rejects crops outside all four document edges and clips overlapping crops in scaled coordinates. The overlay test decodes the PNG and checks dimensions. Live editor access and state checks remain open.

- [ ] Repeat `cargo +nightly xtask check` on the release candidate and record the result. Both tools are now on the review PC's PATH; on 2026-12-30 the local checkout passed all 6 checks (`cargo-vet` 152 fully audited, 4 partially audited, 931 exempted, with pre-existing Linux-only `zbus`/`zvariant` warnings). Confirm CI availability separately.
- [x] Static comparison on 2026-12-30 against `b7c28fe`: 80 new command names and one existing command with a changed level appeared in the original 81 added lines. All eight editors passed the declaration checks after enabling the contents switch for 37 commands.
- [x] [Live dispatch on Windows](creative-testing.md#visual-mcp-verification-2026-12-30) checked content switches in all eight apps, including private command listings and actual read and screenshot refusals. Agent tests cover malformed window selectors and ambiguous targets.
- [ ] A person must verify accepting and declining an agent file request. Automated tests checked the advertised approval requirement only.
- [x] Windows fast-profile tests on 2026-12-30 exercised all seven document renderers with default and populated documents. Each decoded full and cropped PNGs, rejected an outside crop and compared document state before and after. Ignera tested missing artifacts and all six proposal kinds, including PNG decoding for raster and vector proposals and unchanged file bytes.
- [x] The six batch engines rejected empty and oversized batches and an unknown second operation. The seven document tests checked one history push, undo, redo and JSON save/reopen through a temporary studio project. These tests exercise the shared history and storage APIs directly.
- [x] Live batch dispatch, rejection, undo and Glifora failed preview rollback passed in the isolated MCP run.
- [x] Windows capture returned nonblank PNGs from all eight allowed editor windows and rejected an unavailable PID. The filtered `rf-win` test also passed for a missing window.
- [x] On 2026-12-30, synced all 85 `crates/lang/words/*.json` catalogs (`cargo test --profile fast -p lang --test words`: `1 passed; 0 failed`), implemented Kadrel MP4 export (`system::film::Film` + Linux stub `crates/system/src/linux/film.rs`), and implemented strict zero-dep PSD import in `creative::psd` / Cromel (`creative` 309 passed / 2 ignored, `kadrel` 7 passed, `cromel` 6 passed).
- [ ] Confirm native Linux behavior. The [unsupported stub test](systems.md#which-programs) ran on Windows only.
- [ ] Native review for non-PT/EN/ES/FR/DE/IT locale entries in `crates/lang/words/*.json`.
