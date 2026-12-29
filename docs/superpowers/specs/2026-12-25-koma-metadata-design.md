# `koma-metadata` design

> **Changed 2026-12-29 (step 11, pull request 5b,
> [plan](../plans/2026-12-29-phase1-step11-5-enrichment.md)):** `parse_nfo` gives every document of a file (several films
> in `<movies>`, or documents one after another), ignores what follows the last `>` and cuts long texts and lists.
> `PersonRole` is gone: credits use `CreditRole` of `koma-core` and carry the address of a photo. The metadata records keep
> the full release date. The people of an NFO file replace those of TMDB role by role and take their photos, and a rating
> of 0 is none. `TmdbClient` also finds a title by its IMDb or TheTVDB id. Artwork is ranked by language, source
> and likes, no longer by size. The new module `catalogue` joins the three sources as the `DetailsSource` of `koma-core`.
> Where the text below says otherwise, this note counts.

Date: 2026-12-25
Status: Accepted (implemented in phase 1 steps 9-2a and 9-2b)
Related: [ADR-0009](../../adr/0009-api-keys.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0026](../../adr/0026-security-model.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [third-party services](../../integrations/third-party-services.md)

## 1. Purpose

`koma-metadata` supplies local Kodi-style NFO parsing, API-key resolution, metadata merge rules, and TMDB v3 and
Fanart.tv v3.2 providers over `koma-net::HttpClient`.

## 2. Crate boundaries

`koma-metadata` uses `#![forbid(unsafe_code)]` and `#![deny(missing_docs)]`. It depends on `koma-core`, `koma-net`,
`roxmltree` (reused from `koma-subs` to avoid a second XML dependency), `serde`, `serde_json`, `tracing`, `url`,
and `thiserror`. No Tokio runtime is used: calls are blocking and run off the UI thread (ADR-0031).

## 3. Modules

- `types`: `ExternalIds`, `ArtworkKind`, `ArtworkSource`, `ArtworkCandidate`, `PersonRole`, `PersonCredit`,
  `FilmMetadata`, `ShowMetadata`, `EpisodeMetadata`, and `MetadataError`. Every `Debug` implementation omits titles,
  plots, taglines, person names, external identifiers, and URLs (ADR-0028).
- `keys`: `KeySource` (`BuiltIn`, `User`, `Missing`), `ResolvedKey` (redacted `Debug`), `ApiKeys`,
  `BUILT_IN_TMDB_KEY`, `BUILT_IN_FANART_PROJECT_KEY` (build-time `option_env!("KOMA_TMDB_API_KEY")` and
  `option_env!("KOMA_FANART_PROJECT_KEY")` per ADR-0009, runtime overrides for TMDB, Fanart.tv project, and
  Fanart.tv personal keys), and `TMDB_ATTRIBUTION`.
- `nfo`: Kodi-style XML parser (`<movie>`, `<tvshow>`, `<episodedetails>`) using `roxmltree` with `allow_dtd: false`,
  `entity_resolver: None`, `nodes_limit: 50_000`, `MAX_NFO_BYTES = 1 MiB`, `MAX_XML_DEPTH = 64`, and
  `MAX_XML_ATTRIBUTES = 256` (ADR-0026).
  A `cargo-fuzz` target (`fuzz/fuzz_targets/nfo.rs`) exercises arbitrary byte inputs.
- `merge`: `merge_film`, `merge_show`, `merge_episode`, and `rank_artwork`. NFO fields override TMDB where present;
  Fanart.tv contributes clear logos, clearart, extra backdrops, and posters. Artwork candidates are deduplicated by
  URL and ranked by preferred language match, likes descending, and pixel area descending.
- `tmdb` (step 9-2b): `TmdbClient` implementing `koma_core::TitleSearch` plus `fetch_movie`, `fetch_show`,
  `fetch_season`, and validated `image_url`. Shares a non-generic `cached_get` helper with `fanart`.
- `fanart` (step 9-2b): `FanartClient` with `fetch_movie_artwork` (TMDB or IMDb ID) and `fetch_tv_artwork` (TVDB
  ID) over Fanart.tv v3.2, sending `api_key` and optional `client_key` and filtering to HTTPS artwork URLs.

## 4. Security and redaction

- XML input larger than 1 MiB, containing a DTD, exceeding 64 levels of nesting, exceeding 50,000 nodes, or
  containing more than 256 attributes on one element returns `MetadataError::NfoLimit`.
- Invalid UTF-8, malformed XML, or unsupported root elements return `MetadataError::InvalidNfo`.
- `ResolvedKey` and `ApiKeys` never expose key values in `Debug` or `Display`.
- `TMDB_ATTRIBUTION` stores the required notice text ("This product uses the TMDB API but is not endorsed or
  certified by TMDB.").
