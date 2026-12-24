# Plan: tables of user.db (phase 1 step 8, pull request 8-3)

**Spec:** [tables of user.db](../specs/2026-12-24-user-db-tables-design.md). One pull request, at most 400 mutants. Tests first, on real files.

- [x] **Task 1: core types.** `ItemKey`, `ItemState`, `Source`, `SourceFolder` in `koma-core`.
- [x] **Task 2: tables.** In version 1 of `user.db`, which no released Koma has opened.
- [x] **Task 3: calls.** `UserDb` in `koma-db`: sources, folders, item state, settings.
- [x] **Task 4: documents and gate.** READMEs, architecture overview, roadmap, progress; `cargo mutants --list`, then
  `cargo xtask ci --base origin/main`.
