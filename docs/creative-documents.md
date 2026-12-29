# Creative document lifecycle

Glifora, Cromel, Ondel, Tablen, Plandra, Kadrel, and Skendor share the GPUI document lifecycle implemented in `crates/apps/src/creative.rs`, `creative/metadata.rs`, `creative/file_menu.rs`, and `creative/recovery.rs`. `DocFiles` holds a `DocSession`, current path, last disk SHA-256 revision, optional `DocumentInfo`, pending dialog state, and per-app recent list. `DocSession` wraps typed `History` snapshots with an immutable stamp so asynchronous saves always mark the exact snapshot that was written.

## Persistent identity & metadata

Native `.json` documents embed an optional `_aversum` header (`DocumentInfo`):
- `id`: stable 128-bit hex identifier preserved across moves and renames
- `version`: schema version (`1`; future versions are refused)
- `editor`: owning `AppId` (cross-editor misuse is refused)
- `created_unix`, `updated_unix`: creation and last-modified timestamps (`#[serde(default)]` for backwards compatibility with legacy v1 headers)
- `project_id`: optional active `studio.json` project ID

`updated_unix` is updated only on real saves when the document is new or dirty (`save && format == 0 && (was_none || dirty)`); `Save As` and `Save a copy` of an already-clean document remain byte-identical (verified by SHA-256 equality across all 7 document editors in `scripts/test-creative-files.ps1`).

## File operations & shortcuts

The File menu (`Page::File`) exposes: New (`Ctrl+N`), Open (`Ctrl+O`), Recent, Save (`Ctrl+S`), Save All (`doc-save-all`), Save As (`Ctrl+Shift+S`), Save a Copy (`Ctrl+Alt+S`), Import (`Ctrl+I`), Export (`Ctrl+E`), Reload, History (`doc-history`), Recover Draft (`doc-recover`), Reveal in Folder, Transfers, Properties, Close Document (`Ctrl+W`), and Quit. `Ctrl+Shift+T` reopens the last closed document. `document_window()` uses `focus.contains_focused(window, cx)` so `Ctrl+Z`/`Ctrl+Y`/`Ctrl+Shift+Z` work even after clicking toolbar buttons, while `RfField` text inputs retain their own undo/redo bindings.

## Safety & validation

- `DocApp::validate()` runs before encoding/writing native format `0` and after decoding on open/handoff.
- `write_bytes()` validates filenames (rejecting Windows reserved names `CON`/`PRN`/`AUX`/`NUL`/`COM1-9`/`LPT1-9`, trailing spaces/dots, and control characters), acquires a per-target OS lock under user data, verifies the expected SHA-256 digest, preserves permissions, refuses read-only targets, writes a sibling `.aversum-tmp-*` temp file, fsyncs, and publishes atomically (no-clobber on create).
- `creative::draft::cleanup_stale_temps()` removes only regular `.aversum-tmp-*` files older than 1 hour, leaving unknown files and symlinks untouched.
- Ignera Muse keeps its separate locked, versioned `ApprovalQueue` (`approvals.json`) with `Ctrl+O/S/E/W`, proposal import (`ig-import`), approved results manifest export (`ig-manifest`, schema `aversum.results.v1`), and reveal (`ig-reveal`).

See [drafts](creative-drafts.md), [formats](creative-formats.md), and [testing](creative-testing.md).
