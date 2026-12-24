# Plan: queries for the screens and search (phase 1 step 8, pull request 8-5)

**Spec:** [queries and search](../specs/2026-12-24-library-queries-design.md). One pull request, at most 400 mutants. Tests on real files.

- [x] **Task 1: core types.** `Card`, `CardKind`, `Progress`, `TitleQuery`, `SearchHits`, `LibraryCounts`, `ItemFile`.
- [x] **Task 2: tables.** Sort titles, search table and indexes, in version 1 of both files.
- [x] **Task 3: reading.** A connection that only reads, with both files.
- [x] **Task 4: queries and search.**
- [x] **Task 5: measurement.** The example `measure` with 10,000 and 50,000 made-up items, against the budgets.
- [x] **Task 6: documents and gate.** READMEs, performance, architecture overview, roadmap, progress; `cargo mutants --list`, then
  `cargo xtask ci --base origin/main`.
