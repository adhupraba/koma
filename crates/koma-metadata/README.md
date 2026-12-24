# koma-metadata

Koma's metadata crate ([design](../../docs/superpowers/specs/2026-12-25-koma-metadata-design.md),
[ADR-0009](../../docs/adr/0009-api-keys.md)). Step 9-2a provides domain types, API-key resolution, the Kodi-style
NFO XML parser, and merge/artwork-ranking rules. Step 9-2b adds the TMDB v3 and Fanart.tv v3.2 providers over
`koma-net::HttpClient`.

## Public API
- `ExternalIds`, `ArtworkKind`, `ArtworkSource`, `ArtworkCandidate`, `PersonRole`, `PersonCredit`, `FilmMetadata`,
  `ShowMetadata`, `EpisodeMetadata`, `MetadataError` (`types`).
- `KeySource`, `ResolvedKey`, `ApiKeys`, `BUILT_IN_TMDB_KEY`, `BUILT_IN_FANART_PROJECT_KEY`, `TMDB_ATTRIBUTION`
  (`keys`).
- `NfoDocument`, `MAX_NFO_BYTES`, `MAX_XML_ATTRIBUTES`, `MAX_XML_DEPTH`, `MAX_XML_NODES`, `parse_nfo` (`nfo`).
- `merge_film`, `merge_show`, `merge_episode`, `rank_artwork` (`merge`).

## Invariants
- `#![forbid(unsafe_code)]`; blocking by design, no Tokio runtime (ADR-0031).
- `parse_nfo` enforces `MAX_NFO_BYTES` (1 MiB), `MAX_XML_DEPTH` (64), `MAX_XML_NODES` (50,000),
  `MAX_XML_ATTRIBUTES` (256), `allow_dtd: false`, and `entity_resolver: None` (ADR-0026). Reuses `roxmltree 0.21.3`
  from `koma-subs`.
- `Debug` implementations on metadata records and API keys omit titles, plots, taglines, names, external IDs, URLs,
  and secret key values (ADR-0028).
- No API keys are committed to the repository; build-time keys come solely from `option_env!` (ADR-0009).

## How to test
`cargo test -p koma-metadata`. Fuzz target: `fuzz/fuzz_targets/nfo.rs` (built in `fuzz/` on nightly).
