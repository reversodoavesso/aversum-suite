# Creative format registry

| Editor | Native editable format | Exchange formats & codecs | Limits / notes |
|---|---|---|---|
| **Skendor Studio** | `.scene.json` (`studio.json` project) | `.prefab.json` (read/write), `.json` (read/write), `.gltf`/`.glb` (metadata import via `model_metadata`), `compiled.json` (`auriga-scene` v1 export) | Emits `config.camera` and `arquetipos` (`ASSETLESS`); passes `auriga_scene::validate::validate` with `ok=true erros=0` |
| **Cromel Surface** | `.surface.json` | PNG, JPEG, WebP, BMP (import & graded export), `.cube` (3D LUT export), `.material.json` (`gravora.material.v1` read/write round-trip) | JPEG drops alpha; empty raster documents refuse media exports; no PSD import |
| **Glifora Vector** | `.vector.json` | SVG (import & export subset), PNG (raster export via `resvg`) | External SVG `url(...)` paint references stripped; no AI/EPS import |
| **Ondel Audio** | `.audio.json` | WAV, FLAC (import & stereo PCM16 export), MP3, Ogg (import via `rf-convert`), `.bank.json` (export) | Shared DSP chain (solo, trim, shelf EQ, gain, pan) matches playback 1:1; 64M stereo sample session cap; muted/empty sessions refuse audio export |
| **Kadrel Motion** | `.motion.json` | SRT, WebVTT (import & export), animated `.gif` (`GifEncoder`, verified with `GifDecoder`), `.png` frame export, `.cutscene.json` (export) | Decodes real input video frames via `rf_player`; no MP4/WebM/MKV video encoding |
| **Plandra CAD** | `.plan.json` | DXF (import & export), SVG (export), `.blockout.json` (export), interactive 3D blockout preview (`compile_floorplan`) | Validates finite coordinates and positive room sizes; door/window cutouts rendered in 3D |
| **Tablen Codex** | `.codex.json` | CSV, TSV (first table import/export), XLSX (multi-sheet import/export via `calamine`/`rust_xlsxwriter`), `.dialogue.txt`, `.dialogue.json`, `.localisation.csv`, `.data.json` | Formulas stored as data, never executed by Excel |
| **Ignera Muse** | `.aversum/approvals.json` | Queue export (`approvals.json`), proposal import/export (`proposal.json`), approved results manifest (`results-manifest.json`, `aversum.results.v1`), approved artifact copy export | Local deterministic procedural generator + `AVERSUM_IGNERA_PROVIDER_CMD` hook; only exports approved artifacts that exist inside the project |

All codecs refuse malformed input without modifying the original file or silently replacing it with an empty document.
