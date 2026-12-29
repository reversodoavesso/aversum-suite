# Creative cross-app handoffs

Handoff tickets live under `<project>/.aversum/handoff/<id>.json`. Publishers write complete `.aversum-tmp-*` files and publish with `persist_noclobber` so competing senders never overwrite each other.

## Claim, retry & recovery

Receivers take a per-ticket OS lock (`<id>.lock`), verify `ticket.to == P::APP`, transition `Pending`/`Failed` -> `Claimed`, resolve sources by stable `asset_id` (surviving moves and renames), validate approved proposals against `approvals.json`, and finish as `Completed`, `Cancelled`, or `Failed`. Dropping a crashed claim releases the OS lock so another process can reclaim it.

## Verified live flows

- **Skendor -> Glifora** (`edit`): opens `raw/vectors/mark.svg` as editable geometry, marks ticket `completed`.
- **Plandra -> Skendor** (`reference`): appends `hall.plan.json` as `instance-<asset_id>` (`asset_id` bound), persists in `.aversum/drafts/skendor.json`, marks ticket `completed`.
- **Tablen -> Kadrel** (`reference`): imports `intro.codex.json` dialogue lines (`Captain · Land ahead.`) separate from timed subtitles, persists in `.aversum/drafts/kadrel.json`, marks ticket `completed`.
- **Ignera Muse** (`import_approved`): target selector defaults to `Cromel` for `Concept` proposals (never `Ignera` itself) and cycles across all 7 target creative apps. Supports deterministic local procedural generation for all 6 `ProposalKind`s plus optional external execution via `AVERSUM_IGNERA_PROVIDER_CMD`.

## Reference consumers

- **Skendor**: floorplans (`.plan.json`, rendered as 3D blockout walls in the viewport), materials (`.material.json`), 3D models (`.gltf`/`.glb`)
- **Cromel**: textures (auto-binds PBR channel suffix or `albedo` + raster preview)
- **Glifora**: SVG editable vector shapes and linked image references
- **Ondel**: `.wav`/`.flac`/`.mp3`/`.ogg` decoded into linked tracks
- **Kadrel**: `.audio.json`/`.snd.json`/`.wav`/`.flac`/`.mp3`/`.ogg`, `.mp4`/`.mkv`/`.webm`/`.mov` (real duration & frame decoding), `.srt`/`.vtt`, `.codex.json`
