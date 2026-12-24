# Plan: database foundation (phase 1 step 8, pull request 8-1)

**Spec:** [database foundation design](../specs/2026-12-24-koma-db-foundation-design.md). One pull request, at most 400 mutants, because the
first build of SQLite counts against the budget too. Tests use real files in temporary folders.

- [x] **Task 1: decisions.** [ADR-0062](../../adr/0062-item-keys-and-file-identity.md) (accepted by the owner on 2026-12-24) and the spec.
- [x] **Task 2: crate.** `crates/koma-db` with `rusqlite`, `forbid(unsafe_code)`, README, `koma-features` as dev-dependency; `cargo deny`;
  a test for FTS5.
- [x] **Task 3: one file.** `error.rs`, `files.rs`, `sqlite.rs`: recognise, migrate, back up, check.
- [x] **Task 4: both files.** `databases.rs`: pairing, a damaged `library.db`, setting aside, restoring.
- [x] **Task 5: findings of the review.** A lock around every change, backups that never replace or delete another file, moves that can be
  undone, the version before the tables, a result for each file; every finding has a test.
- [x] **Task 6: documents and gate.** Architecture overview, roadmap, progress, verify register, glossary, privacy;
  `cargo mutants --list`, then `cargo xtask ci --base origin/main`.
