# Plan: match scoring (phase 1 step 8)

**Spec:** [match scoring design](../specs/2026-12-24-match-scoring-design.md). One small pull request; all titles are made up.

- [x] **Task 1: plain title.** `title.rs` in `koma-library`, private until the keys of ADR-0062 are built, with its table of
  spellings; the two ICU crates, and their features in `koma-features`.
- [x] **Task 2: score.** `score.rs`: constants, `Candidate`, title comparison, year and kind.
- [x] **Task 3: decision.** Threshold and lead; property tests.
- [x] **Task 4: documents and gate.** README, architecture overview, roadmap, progress, glossary;
  `cargo xtask ci --base origin/main`.
