# Phase 1 step 8-7b: library workers, fingerprinting and scanner job enqueueing

Spec: [2026-12-24-library-jobs-design.md](../specs/2026-12-24-library-jobs-design.md).
Branch: `feat/library-workers` from `main`.

## Tasks

1. **Wire `enqueue_job` into `LibraryWrite`, `koma-db` and `koma-library::scan`**
   - Add `enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), StoreError>` to
     `koma_core::LibraryWrite` and implement it on `koma_db::LibraryBatch`.
   - Enqueue `Fingerprint`, `Probe` and `Match` jobs from `scan::apply_diff` and `scan::write_new_item`:
     skip `Fingerprint` for 0-byte files, skip `Match` for `Other` items and season-less episodes, enqueue
     `Probe` for new and changed files, and enqueue `Fingerprint` for un-fingerprinted returned files.
   - Update `crates/koma-db/src/library/tests.rs` and `crates/koma-library/src/scan/tests.rs`.

2. **Add `koma-library::fingerprint`**
   - Add `sha2 = "0.11.3"` (already in `Cargo.lock`) to `crates/koma-library/Cargo.toml`.
   - Implement `compute(&mut dyn RandomAccess, expected_size)` hashing the first and last 64 KiB (whole file up
     to 128 KiB, `Ok(None)` for 0-byte files or size mismatches, stack buffer, zero per-chunk allocation).
   - Add unit tests covering empty, small, exact boundary (64/128 KiB, 128 KiB + 1), short reads, truncation,
     size growth on unknown-size streams, interruption and IO errors.

3. **Add `koma-library::jobs` workers and runner**
   - Exponential backoff from 5 s capped at 1 hour (`backoff_delay`, ADR-0027).
   - `JobServices`, `RunPolicy`, `StepOutcome`, `RunReport`, `run_next_job` and `run_ready_jobs`.
   - Fingerprint worker, probe worker and matcher worker (deduplicating candidates by `ItemKey`, delegating to
     `score::decide`, propagating TMDB show ids to episodes, marking ambiguous/empty results `needs_review`).
   - Pause fingerprinting and probing while `playing_item` is set; never rekey the playing item (re-enqueue its
     `Match` job instead when its parent show matches).
   - Write unit and end-to-end tests against real `koma_db::Databases` plus `MemorySource`, `FakeProbe` and
     `FakeSearch`, and update docs (`README.md` files, `docs/architecture/overview.md`, `docs/progress.md`,
     `docs/roadmap.md`).

4. **Verification and review**
   - Stage new `.rs` files, format, check mutant count stays well under 350.
   - Run `cargo xtask ci --base origin/main` under the build lock and memory scope.
   - Run independent whole-branch review (ADR-0036) with adversarial probes, fix findings, re-verify gate, open
     PR and squash-merge once all 10 required CI checks pass (`gate`, `mutants`, `package` on Linux, Windows and
     macOS, plus `flatpak`; macOS CI is currently paused by owner request per `docs/progress.md`).
