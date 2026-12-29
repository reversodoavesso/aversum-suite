# Project assets & central library

The schema-1 `studio.json` manifest is the single source of truth for asset IDs, relative paths, SHA-256 hashes, tags, collections, favorites, dependencies, provenance, license, and build lineage. `StudioProject::init()` creates standard `raw/` (`scenes`, `meshes`, `surfaces`, `textures`, `vectors`, `audio`, `motion`, `plans`, `codex`, `fonts`, `scripts`, `references`), `build/` (`scenes`, `meshes`, `materials`, `textures`, `audio`, `motion`, `data`), and `.aversum/` (`drafts`, `history`, `thumbnails`, `cache`, `handoff`, `staging`, `index`, `logs`) directories without altering `ProjectPaths` schema compatibility for existing projects.

## Classification & indexing

`creative::persistence::classify_asset()` and `classify_subtype()` categorize all 28 asset types: scenes, prefabs, 3D models (`.gltf`/`.glb`/`.obj`/`.fbx`), meshes (`.lmesh`/`.stl`), animations, materials, surfaces, LUTs (`.cube`), PBR maps, images, textures, vectors, icons, audio/music/SFX, videos, sequences, subtitles, floorplans, CAD, spreadsheets, dialogues, scripts, fonts, structured data, concepts, and generic unknown files.

The in-memory `Index` is rebuilt deterministically from `studio.json` and supports `search_filtered()` by query terms, `AssetKind`, owning `AppId`, `AssetStatus`, tag, and collection, plus reverse-dependent lookup and iterative postorder `closure()` with cycle detection.

## Asset Browser & Asset Picker

`crates/apps/src/creative/browser.rs` provides the shared `BrowserHost` panel in every editor's left rail and a reusable `AssetPicker` modal (`picker_dialog`) wired into Cromel (PBR channel selection) and Skendor (node `asset_id` binding):

- **Navigation & filtering:** folder tree with drag-and-drop moves, grid/list toggle, instant search, scope modes (`All`, `Favorites`, `Missing`, `Duplicates`, `Unused`, `Recent`), kind/app/status filters, clickable tag/collection chips, sort field (`Name`, `Modified`, `Size`, `Kind`) and direction, keyboard navigation (`Up`/`Down`/`Enter`/`Escape`).
- **Operations:** import (dialog or drag-drop), export selection, reindex (cancellable), reimport single asset (`reimport_asset`), create folder, rename/move, duplicate, remove from catalog, trash with reverse-dependent warning, restore, replace origin, reconnect (strict hash by default, explicit `allow_modified` via picker), license, notes, manual dependency add (`set_dependency` with cycle guard), reveal, open in owning editor, and cross-app reference dispatch.
- **Previews:** worker-only content-addressed PNG thumbnails cached at `.aversum/thumbnails/v3-{hash}.png` with a bounded 64-entry LRU in-memory cache keyed by `(asset_id, content_key)`. Supports rasters (with transparency checkerboard), SVG, `.plan.json`, `.vec.json`/`.vector.json`, `.surface.json`/`.mat.json`, `.audio.json`/`.snd.json`, audio waveforms, video frames, and `.cube` LUT swatch strips, plus Lucide `AssetKind` placeholder icons and rich snippets (image dimensions, audio rate/channels, `.codex.json` counts, `.xlsx` sheet names).
- **Monitoring:** event-driven `notify::RecommendedWatcher` watching `raw/` recursively and project root non-recursively with 300ms debounce, noise filtering, self-write suppression (`last_stamp`), and polling fallback if OS watcher init fails.
- **Dependencies:** extracts native JSON `asset_id` links, PBR channel paths, glTF/GLB buffer/image URIs, and normalized SVG `<image href>` references (`normalize_joined`).

## Gravora Engine build bridge

`creative::build_project()` emits `.aversum/index/build.json` (`aversum.build.v1`) with `project_id`, `built_unix`, incremental `outputs` (including `dependencies`), structured `asset_errors`, and `report`. `AssetKind::Scene` compilation targets `.scene.json` and `.prefab.json` only so binary/glTF models are not parsed as native scenes. `compile_scene()` emits `config.camera` and `arquetipos` (`ASSETLESS`) so exported scenes pass `auriga_scene::validate::validate` directly with **0 errors, 0 warnings, and 0 diagnostics**.
