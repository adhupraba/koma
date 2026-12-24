# Phase 1 step 8-7a: library probe columns, job queue and core traits

Spec: [2026-12-24-library-jobs-design.md](../specs/2026-12-24-library-jobs-design.md).
Branch: `feat/library-jobs-db` from `main`.

## Tasks

1. **`koma-core` domain types, object-safe traits and fakes**
   - Add `ItemKey::tmdb_show_id` and tests in `crates/koma-core/src/item.rs`.
   - Add `crates/koma-core/src/jobs.rs` with `HdrKind`, `ProbeInfo`, `FileProbe`, `ProbeError`, `MediaProbe`,
     `SearchKind`, `SearchCandidate`, `SearchError`, `TitleSearch`, `JobId`, `JobKind`, `JobTarget`,
     `job_priority`, `Job`, `MatchState`, `MatchItemKind`, `MatchItem`, `JobStore` and `JobWrite`, plus unit tests
     covering redaction, `Display`, conversions and defaults.
   - Add `FakeProbe` and `FakeSearch` (with unit tests) to `crates/koma-core/src/fakes.rs`.
   - Re-export new public items from `crates/koma-core/src/lib.rs` and update `crates/koma-core/README.md`.

2. **`koma-db` schema v1 extensions, probe storage and job queue**
   - Add probe columns (`duration`, `width`, `height`, `codec`, `hdr`, `probe_json`, `probe_error`) and the `jobs`
     table, index and maintenance triggers to `crates/koma-db/src/schema.rs`.
   - Clear probe columns in `LibraryBatch::save_file` when size or modification time changes; preserve or transfer
     probe columns and pending `probe` jobs in `LibraryBatch::move_file`.
   - Add `crates/koma-db/src/jobs.rs` with `Databases::{file, file_probe, match_item, show_episodes_to_match,
     next_job}`, `LibraryBatch::{set_probe, set_probe_error, enqueue_job, complete_job, fail_job}`, and
     `JobStore`/`JobWrite` trait implementations.
   - Add `crates/koma-db/src/jobs/tests.rs` testing every SQL condition, boundary, trigger, `move_file`
     interaction and trait roundtrip.
   - Include `"jobs"` in `dump()` and add the new write operations to the authorizer failure test in
     `crates/koma-db/src/library/tests.rs`.
   - Update `crates/koma-db/README.md`, `docs/architecture/overview.md` and `docs/progress.md`.

3. **Verification and review**
   - Stage new `.rs` files, check mutant count (must stay well under 400).
   - Run `cargo xtask ci --base origin/main` under the build lock and memory scope.
   - Run independent whole-branch review (ADR-0036) with adversarial probes, fix findings, re-verify, open PR and
     squash-merge once CI is green.
