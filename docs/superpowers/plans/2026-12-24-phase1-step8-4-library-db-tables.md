# Plan: tables of library.db (phase 1 step 8, pull request 8-4)

**Spec:** [tables of library.db](../specs/2026-12-24-library-db-tables-design.md). One pull request, at most 400 mutants. Tests first, on real files.

- [x] **Task 1: core types.** `FileStat` (moved from `koma-sources`), `FileId`, `LibraryFile`, `ItemId`, `ItemKind`, and the comparison of left-out folders.
- [x] **Task 2: threads.** Each connection behind a lock of its own.
- [x] **Task 3: tables and batches.** In version 1 of `library.db`, which no released Koma has opened.
- [x] **Task 4: key moves.** Fingerprints, moved files, matches, versions.
- [x] **Task 5: thirty days.** `clean_up`.
- [x] **Task 6: documents and gate.** READMEs, architecture overview, roadmap, progress; `cargo mutants --list`, then
  `cargo xtask ci --base origin/main`.
