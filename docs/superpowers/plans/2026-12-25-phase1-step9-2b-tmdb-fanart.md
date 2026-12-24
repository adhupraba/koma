# Phase 1 step 9-2b — TMDB and Fanart.tv providers

Date: 2026-12-25
Spec: [koma-metadata design](../specs/2026-12-25-koma-metadata-design.md)
Related: [ADR-0009](../../adr/0009-api-keys.md), [ADR-0026](../../adr/0026-security-model.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0029](../../adr/0029-network-tls-and-credentials.md)

## Goal

Add offline-testable TMDB v3 (`tmdb.rs`) and Fanart.tv v3.2 (`fanart.rs`) clients over `koma-net::HttpClient` and
`koma-net::DiskCache`, implement `koma_core::TitleSearch` on `TmdbClient`, and verify `TmdbClient` search results
score cleanly with `koma_library::score`.

## Changes

1. Add `koma-core`, `serde`, `serde_json`, `tracing`, and `url` to `crates/koma-metadata/Cargo.toml` (all already present in
   `Cargo.lock`); add `koma-library`, `koma-net` (`fakes` feature), and `tempfile` as dev-dependencies.
2. Add `crates/koma-metadata/src/tmdb.rs`: `TmdbClient`, `image_url`, `fetch_movie`, `fetch_show`, `fetch_season`,
   `TitleSearch` impl, and shared `pub(crate)` cached HTTP GET helper.
3. Add `crates/koma-metadata/src/fanart.rs`: `FanartClient`, `fetch_movie_artwork`, and `fetch_tv_artwork`.
4. Re-export new types and helpers from `crates/koma-metadata/src/lib.rs`.
5. Update `crates/koma-metadata/README.md`, `docs/superpowers/specs/2026-12-25-koma-metadata-design.md`,
   `docs/progress.md`, and `docs/roadmap.md`.

## Verification

- Offline tests with `koma_net::fake::FakeHttpClient` covering happy paths, 404, 429, 5xx, malformed JSON, missing
  key, offline mode, interrupt, disk-cache hit/miss, unsafe URL rejection, `Debug`/`Display` key redaction, and
  `TmdbClient` + `koma_library::score::decide` integration.
- `cargo xtask ci --base origin/main` passes with 100.00% coverage and zero missed mutants.
