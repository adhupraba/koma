# Plan: library scanner (phase 1 step 8, pull request 8-6)

**Spec:** [library scanner](../specs/2026-12-24-library-scanner-design.md). One pull request, at most 400 mutants.

- [x] **Task 1: spec and plan.** Write design spec and this checklist.
- [x] **Task 2: `koma-core` traits and fake.** Move `Entry`/`EntryKind`, add `MediaSource`, `LibraryStore`, `LibraryWrite` and `fakes::MemorySource`.
- [x] **Task 3: `koma-sources`.** Re-export `Entry`/`EntryKind` and implement `MediaSource` for `LocalSource`.
- [x] **Task 4: `koma-db`.** Add `LibraryBatch::film_for_part`, implement `LibraryStore`/`LibraryWrite`, add authorizer and trait tests, and add a decomposed Korean show title test in `queries/tests.rs`.
- [x] **Task 5: `koma-library::scan`.** Implement `is_video_file`, `is_ignored_folder`, `ScanReport`, `scan_source`, `scan_folder` with unit and integration tests.
- [x] **Task 6: documents, review and gate.** Update crate READMEs, architecture overview, roadmap and progress; check mutant count, run `cargo xtask ci --base origin/main`, run independent review, fix findings and ship.
