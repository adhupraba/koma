# Phase 1 Step 9-2a Plan: `koma-metadata` core, NFO parser, API keys, merge rules

Date: 2026-12-25
Spec: [koma-metadata design](../specs/2026-12-25-koma-metadata-design.md)
Branch: `feat/metadata-core-and-nfo`

## Tasks

1. **Crate skeleton and fuzz target wiring:** Add `crates/koma-metadata` to the root workspace `Cargo.toml` and wire `fuzz/Cargo.toml` + `fuzz/fuzz_targets/nfo.rs` (ADR-0026).
2. **Types and API keys (`types.rs`, `keys.rs`):** Define metadata structs and errors with ADR-0028 redacted `Debug`, `ApiKeys` (`option_env!` + runtime overrides per ADR-0009), and `TMDB_ATTRIBUTION`.
3. **NFO parser (`nfo.rs`):** Reuse `roxmltree 0.21.3` (already in `Cargo.lock` for `koma-subs::ttml`) with `allow_dtd: false`, `entity_resolver: None`, `MAX_NFO_BYTES = 1 MiB`, `MAX_XML_DEPTH = 64`, and `MAX_XML_NODES = 50_000`. Parse `<movie>`, `<tvshow>`, and `<episodedetails>` including `<uniqueid>`, legacy `<id>`, credits, genres, ratings, and dates.
4. **Merge rules (`merge.rs`):** Implement `merge_film`, `merge_show`, `merge_episode`, and `rank_artwork` (NFO > TMDB; Fanart.tv supplements artwork; deduplicate and rank).
5. **Docs and verification:** Add `crates/koma-metadata/README.md`, update `docs/architecture/overview.md`, `docs/progress.md`, and `docs/roadmap.md`. Run `cargo xtask ci --base origin/main` (100.00% coverage, 0 missed mutants, `cargo deny` green).
6. **Review and merge:** Independent `pro` review to `APPROVE`, push, open PR, post ADR-0036 comment, wait for active CI checks, squash-merge, fast-forward `main`, and append to ledger.
