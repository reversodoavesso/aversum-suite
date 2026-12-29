# Aversum Creative development checkpoint

The working branch is `creative-suite`, based on upstream `2060b2f` (no new commits on `origin/main` at fetch time). Windows development builds use nightly Rust, `--profile fast` and `--release`, and local GPUI shaders (`GPUI_SHADERS_DIR`). A pre-edit safety archive was saved outside the checkout at `../aversum-before-final-pass.tar` (alongside the earlier `../aversum-before-2060b2f.tar`).

## Infrastructure & editor documentation

- [Live checklist & audit](creative-infrastructure-progress.md)
- [Document lifecycle](creative-documents.md)
- [Format registry](creative-formats.md)
- [Project assets & library](creative-assets.md)
- [Draft recovery & versioning](creative-drafts.md)
- [Cross-app handoffs](creative-handoff.md)
- [Validation & benchmarks](creative-testing.md)

## Stage summary

| Stage | Scope | Status |
|---|---|---|
| **Stage 0** | Audit, git fetch, recoverable tar backups, baseline tests, tracking doc | Implemented and validated |
| **Stage 1** | Shared document system (`DocFiles`/`DocApp`/`DocumentInfo`), atomic writes, shortcuts, autosave/versioning, codecs | Implemented and validated |
| **Stage 2** | Central asset library (`studio.json`, `Index`, `notify`, LRU previews, `AssetPicker`, deps, handoffs, Gravora bridge) | Implemented and validated |
| **Stage 3** | Real interactive editing engines in all 8 editors + localization + crash/stress tests | Implemented and validated |
| **Stage 4** | `--release` builds of all 8 editors, binary sizes, `kit` contrast & `setup` tests, `xtask licences` (`crates/apps/libraries.txt` & `reelioz/LIBRARIES.txt`), MinGW manifest root cause | Implemented (`cargo-deny`/`cargo-vet` not installed globally) |
| **Stage 5** | Solid-surface visual QA (Dark + Arabic RTL), Glifora toolbar wrap & Ondel `Peak` localization polish, updated docs | Implemented and validated |

## Editor coverage (Stages 1–3)

| Editor | Stage 1 (Documents & Formats) | Stage 2 (Central Library & Handoff) | Stage 3 (Domain Editing Engine) |
|---|---|---|---|
| **Skendor Studio** | `DocApp` + `DraftApp`, `main.scene.json`, `.prefab.json`, `.scene.json`, `.gltf`/`.glb` metadata import, `compiled.json` export, `validate`/`dependencies`, `DocumentInfo` | Integrated Asset Browser, `AssetPicker` for node `asset_id`, `Plandra -> Skendor` floorplan handoff, `auriga-scene` v1 build manifest (`ok=true erros=0`) | Software-projected 3D perspective viewport on GPUI `canvas()`, orbit/pan/zoom, XZ grid, XYZ axes, shaded/wireframe boxes, cached `.plan.json` blockout walls, hit-testing, Move/Rotate/Scale gizmos, camera presets, FOV/transform steppers, duplicate/remove, build errors list |
| **Cromel Surface** | `DocApp` + `DraftApp`, `.surface.json`, PNG/JPEG/WebP/BMP codecs, `.cube` LUT export, `.material.json` round-trip, `validate`/`dependencies` | Integrated Asset Browser, clickable PBR channels with `AssetPicker`, texture `reference()` receiver | Interactive raster paint/erase on `SurfaceLayer`s, anti-aliased stamps, layer add/remove/visibility/reorder/opacity, procedural PBR Material Sphere preview |
| **Glifora Vector** | `DocApp` + `DraftApp`, `.vector.json`, SVG import/export, PNG rasterization via `resvg`, `validate` | Integrated Asset Browser, `Skendor -> Glifora` SVG handoff verified live, SVG `<image href>` dependency extraction | Full `creative::vector_edit` wiring: Select (multi-select + 8 resize handles), Node/Bezier editing (`Corner`/`Smooth`/`Symmetric`, anchor + handle drag, delete node), Pen click-to-draw, Text creation/editing, Z-order, Align, stroke/opacity/vis/lock/duplicate; responsive wrapping toolbar |
| **Ondel Audio** | `DocApp` + `DraftApp`, `.audio.json`, WAV/FLAC codecs, MP3/Ogg import via `rf-convert`, `.bank.json` export, `validate`/`dependencies` | Integrated Asset Browser, audio `reference()` decoding into tracks | Dedicated playback thread (`rf_player::wasapi_sink()` with `NullSink` fallback), shared DSP chain (`solo`, `trim_start_ms`/`trim_end_ms`, low/high shelf EQ, `gain_db`, `equal_power_pan`), `synth_cue()` (`Generate SFX`), Play/Pause/Stop, `Waveform::on_seek`, Peak/RMS meters, Normalize, Delete track |
| **Kadrel Motion** | `DocApp` + `DraftApp`, `.motion.json`, SRT/WebVTT codecs, `.cutscene.json` export, `validate`/`dependencies` | Integrated Asset Browser, `Tablen -> Kadrel` dialogue reference handoff verified live, audio/video `reference()` duration reading | Keyframe interpolation, compositor decoding real video frames via `rf_player` + caption bar, real animated `.gif` (`GifEncoder`) & `.png` frame export, live off-thread preview, Play/Pause timer, multitrack lanes, Split/Delete/Keyframe steppers |
| **Plandra CAD** | `DocApp` + `DraftApp`, `.plan.json`, DXF import/export, SVG export, `.blockout.json` export, `validate` | Integrated Asset Browser, `Plandra -> Skendor` floorplan reference handoff verified live | Interactive 3D blockout orbit preview (`compile_floorplan` walls with door/window cutouts), full `plan_edit` tools (`Select`/`Wall`/`Room`/`Door`/`Window`/`Dimension`/`Fixture` + `2D/3D` toggle), `door_swing` arcs, manual `dimension_geometry`, `room_to_walls`, parametric constraints, `detect_rooms` |
| **Tablen Codex** | `DocApp` + `DraftApp`, `.codex.json`, CSV/TSV/XLSX codecs, dialogue script/JSON/localisation CSV, `validate` | Integrated Asset Browser, `Tablen -> Kadrel` dialogue reference handoff verified live | Interactive Dialogue Graph on `Canvas2D` (`dialogue::layout`), node inspector, inline `DialogueRunner` simulator, Shift-click range selection (`A1:C2` + live Sum/Count + Clear/Fill Down/Copy), table row/col/sort management (`sheet::*`), direct XLSX/CSV toolbar buttons, `dialogue::validate_graph` severity badges |
| **Ignera Muse** | Locked versioned `ApprovalQueue` (`.aversum/approvals.json`), `ig-import`, `ig-manifest` (`aversum.results.v1`), `ig-reveal`, `Save as`, proposal/result exports, `Ctrl+O/S/E/W`, history restore | Dynamic target-app selector (defaults to `Cromel` for `Concept` proposals, never itself), `import_approved` handoff dispatch | Deterministic local procedural artifact generator for all 6 `ProposalKind`s + `AVERSUM_IGNERA_PROVIDER_CMD` external hook, `ig-kind`, `ig-generate`, rich inline review preview (PNG/SVG image, `Waveform`, JSON snippet) |

## Known limitations & external tool checks

- No encoded MP4/WebM/MKV video export in Kadrel (exports animated `.gif`, `.png` frame, SRT/WebVTT, and `.cutscene.json`).
- No PSD or Adobe Illustrator (`.ai`) codecs.
- Most non-Portuguese translations in `crates/lang/words/*.json` (outside PT-BR, PT-PT, ES, ES-MX, EN/EN-GB, and FR/DE/IT for Stage 1–2/selected Stage 3 keys) use English strings pending native review.
- `cargo +nightly xtask check`: `Cargo.lock`, `crates/apps/libraries.txt` (919 KB), and `reelioz/LIBRARIES.txt` (630 KB) all pass; `cargo-deny` and `cargo-vet` are not installed globally.
- MinGW linker emits a non-fatal `.rsrc merge failure: multiple non-default manifests` warning across GPUI binaries. Root cause verified in `crates/apps/build.rs`: it embeds only `ICON` and `VERSIONINFO` (no manifest); the duplicate manifest resource originates upstream in GPUI/MinGW linking.
- No global installation or Windows registry/theme modification was performed.
