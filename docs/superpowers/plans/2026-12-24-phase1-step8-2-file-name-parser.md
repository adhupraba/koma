# Plan: file name parser (phase 1 step 8, pull request 8-2)

**Spec:** [file name parser design](../specs/2026-12-24-file-name-parser-design.md). One pull request, at most 400 mutants. Tests come first in
each task; all names are made up.

- [x] **Task 1: crate and types.** `crates/koma-library` (`forbid(unsafe_code)`, README, workspace member,
  `koma-features` as dev-dependency), the public types and the tables of expected results, failing.
- [x] **Task 2: words and tags.** `name/token.rs` splits a name into words with their brackets; `name/tags.rs` holds
  the table of tags and finds the longest entry at a word.
- [x] **Task 3: one name.** `name/read.rs`: year, episode, part, extra, title, release group and checksum.
- [x] **Task 4: folders.** `name.rs`: `parse` joins the file's name with its folders.
- [x] **Task 5: properties and fuzzing.** `tests/properties.rs`, `fuzz/fuzz_targets/file_name.rs`, its corpus and step in
  `scheduled.yml`, a short local run.
- [x] **Task 6: documents and gate.** Architecture overview, roadmap, progress, strategy, fuzz README;
  `cargo mutants --list`, then `cargo xtask ci --base origin/main`.
