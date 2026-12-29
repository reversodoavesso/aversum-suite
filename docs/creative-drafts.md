# Creative draft recovery & versioning

Skendor, Glifora, Plandra, Tablen, Cromel, Ondel, and Kadrel persist committed working edits to `.aversum/drafts/<editor>.json` (or `drafts/<editor>.json` under `SUITE_DATA_DIR` without an active project). `SUITE_DATA_DIR` isolates test runs.

## History & retention

- Each distinct write archives the prior snapshot under `drafts/<editor>.history/` with a sidecar `.event` file (`aversum.history.v1`) recording origin attribution (`<app> · <action label>` or `<app> · <action label> (<agent>)`).
- Default retention is 10 snapshots. Users can switch between `10`, `25`, `50`, and `100` directly in the History bar (persisted via `suite::keep("creative-history-retention")`). `AVERSUM_HISTORY_LIMIT` (`1..=1000`) overrides the preference.
- Restoring a snapshot is itself a reversible edit that keeps the previous version in history and survives restarts.

## Coalescing, safety & cleanup

- Edits are coalesced with a 120ms debounce in `DraftApp::checkpoint()` and flushed immediately on window close (`leave_draft()`) and `Save All` (`doc_flush_draft()`).
- Writers serialize through a per-editor OS lock, verify the expected SHA-256 revision, refuse read-only targets, write `.aversum-tmp-*` temp files, fsync, and replace atomically.
- `creative::draft::cleanup_stale_temps()` removes only regular `.aversum-tmp-*` files older than 1 hour, preserving unknown files and symlinks.
- Malformed drafts remain untouched on disk and surface a retry state (`retry-draft`).

## Verification

- `./scripts/test-creative-drafts.ps1 -Build target/fast`: **passed** (all 6 document satellites + malformed JSON preservation).
- `./scripts/test-creative-crash.ps1 -Build target/fast`: **passed** (hard `Stop-Process -Force` recovery + stale `.aversum-tmp-*` cleanup verified on `glifora`, `plandra`, `ondel`, and `kadrel`).
- `cargo +nightly test --profile fast -p creative --lib draft::tests`: **passed**.
