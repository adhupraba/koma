# Phase 1 step 9-4 — `koma-db` metadata, artwork, and first-start notice

Date: 2026-12-25
Related: [library tables design](../specs/2026-12-24-library-db-tables-design.md),
[user tables design](../specs/2026-12-24-user-db-tables-design.md),
[library queries design](../specs/2026-12-24-library-queries-design.md),
[UI spec §3.7](../../design/ui-spec.md#3-sheets), [ADR-0027](../../adr/0027-data-lifecycle.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md)

## Goal

Finish Phase 1 Step 9 by persisting the first-start online-lookup notice flag in `user.db`, adding nullable
metadata/artwork columns and `item_genres` to the unreleased `library.db` schema v1, exposing redacted
`ItemMetadata`/`ItemDetails` read and write APIs, and re-measuring 10k/50k query latency budgets.

## Changes

1. `user.rs`: add `first_start_notice_seen` (default `false`; unknown stored value counts as `false`) and
   `set_first_start_notice_seen`.
2. `schema.rs`: extend unreleased `library.db` v1 `items` with `overview`, `tagline`, `rating_tenths`,
   `certification`, `runtime_secs`, `poster_hash`, `backdrop_hash`, `logo_hash`, `blurhash`, `wash_rgb`, and
   `credits_json`, plus `item_genres` and `item_genres_by_genre`.
3. `library.rs` / `queries.rs` / `lib.rs`: add redacted `ItemMetadata` and `ItemDetails`,
   `LibraryBatch::save_metadata`, and `Databases::item_details`.
4. Update `library/tests.rs` (`CHANGES`), `queries/tests.rs` (`QUESTIONS`), `user/tests.rs`, and
   `examples/measure.rs`.
5. Record updated 10k/50k measurements in `docs/testing/performance.md`, update `crates/koma-db/README.md`,
   `docs/progress.md`, and mark Step 9 complete in `docs/roadmap.md`.

## Verification

- `cargo run --release -p koma-db --example measure` meets all budgets (`<= 10 ms` p95 at 10k, `<= 30 ms` p95 at
  50k, `<= 50 ms` search p95 at 50k).
- `cargo xtask ci --base origin/main` passes with 100.00% coverage and zero missed mutants.
