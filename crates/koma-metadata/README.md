# koma-metadata

Koma's metadata crate ([design](../../docs/superpowers/specs/2026-12-25-koma-metadata-design.md),
[ADR-0009](../../docs/adr/0009-api-keys.md)). Provides domain types, API-key resolution, the Kodi-style NFO XML
parser, merge/artwork-ranking rules, TMDB v3 and Fanart.tv v3.2 providers over `koma-net::HttpClient`, and the
`Catalogue` that joins them as the `DetailsSource` of `koma-core`
([step 11, pull request 5b](../../docs/superpowers/plans/2026-12-29-phase1-step11-5-enrichment.md)). Nothing in the app
calls the catalogue yet.

## Public API
- `ExternalIds`, `ArtworkKind`, `ArtworkSource`, `ArtworkCandidate`, `PersonCredit`, `FilmMetadata`,
  `ShowMetadata`, `EpisodeMetadata`, `MetadataError` (`types`).
- `KeySource`, `ResolvedKey`, `ApiKeys`, `BUILT_IN_TMDB_KEY`, `BUILT_IN_FANART_PROJECT_KEY`, `TMDB_ATTRIBUTION`
  (`keys`).
- `NfoDocument`, `MAX_NFO_BYTES`, `MAX_XML_ATTRIBUTES`, `MAX_XML_DEPTH`, `MAX_XML_NODES`, `parse_nfo` (`nfo`).
- `merge_film`, `merge_show`, `merge_episode`, `rank_artwork` (`merge`).
- `Catalogue` (`catalogue`, implements `koma_core::DetailsSource`).
- `TmdbClient`, `TMDB_API_BASE`, `TMDB_IMAGE_BASE`, `TMDB_CACHE_TTL`, `image_url` (`tmdb`, implements
  `koma_core::TitleSearch`).
- `FanartClient`, `FANART_API_BASE`, `FANART_CACHE_TTL` (`fanart`).

## What the catalogue does
- `hint` reads the first document of the kind. A TMDB id gives the match once TMDB answers for it; else the IMDb or
  TheTVDB id is looked up and counts when exactly one title of the kind has it. The title and year come along.
- `details` asks TMDB only with a match and without `local_only`. An episode comes from the answer for its season, which
  the cache keeps for a day, so one request serves the season.
- The NFO file wins field by field; its credits, when it has any, replace all of TMDB's, with their photos. A file that
  describes another film or show than the match is not used: the TMDB ids differ, or else the IMDb or TheTVDB ids. When
  no id can be compared, it is used unless the user chose the match. For an episode the ids are ignored, the
  `<episodedetails>` with the numbers of the file name is taken (else the only one), and its actors are dropped.
  Reading several of them in one file assumes what Kodi writes for a double episode **[Verify]** (V-123).
- An answer that will stay the same (a 4xx other than 401, 403, 408 and 429) means that nothing is known. Every other
  failure of TMDB is an error. A failure of Fanart.tv, also a missing key, gives no pictures; only an interrupt is passed
  on. Fanart.tv is asked only when TMDB lacks a poster, a backdrop or a logo in the language of the texts.
- Kept are 15 of the cast, 2 directors, 3 writers, 2 composers and 2 editors, each person once in a role. The creators of a
  show come first among the writers. An episode keeps no cast and no photos.

## Invariants
- `#![forbid(unsafe_code)]`; blocking by design, no Tokio runtime (ADR-0031).
- `parse_nfo` enforces `MAX_NFO_BYTES` (1 MiB), `MAX_XML_DEPTH` (64), `MAX_XML_NODES` (50,000),
  `MAX_XML_ATTRIBUTES` (256), `allow_dtd: false`, and `entity_resolver: None` (ADR-0026). Reuses `roxmltree 0.21.3`
  from `koma-subs`. The limits count for the whole file, however many documents it holds.
- Of an NFO file at most 500 letters of a title, tagline, name or character are kept, 10,000 of an overview, 100 of a
  certificate or genre, 32 genres and 200 credits. An IMDb id of more than 20 letters is none. An address in an NFO file is
  never contacted and a path in it never opened.
- `Debug` implementations on metadata records, clients, and API keys omit titles, plots, taglines, names, external
  IDs, URLs, and secret key values (ADR-0028).
- Auth parameters (`api_key`, `client_key`) are appended only to the outgoing request URL and never stored in disk
  cache keys. Fanart.tv caches use a non-secret tier suffix (`:public` vs `:personal`) so adding a personal key
  bypasses older public-tier entries. Only HTTP 200 responses are cached (24 h TTL).
- `image_url` validates alphanumeric sizes and allowlists safe TMDB path bytes (blocking traversal, `%`, schemes,
  queries, fragments, backslashes, whitespace, and controls). SVG pictures are left out, which the decoder cannot
  read. An episode still has two addresses: `w780`, which TMDB answers although its list of still sizes ends at `w300`
  (four of four stills, checked 2026-12-29), and then `original`. Fanart.tv image URLs must parse as `https://` with a host and no userinfo (ADR-0029).
- No API keys are committed to the repository; build-time keys come solely from `option_env!` (ADR-0009).

## How to test
`cargo test -p koma-metadata`. Fuzz target: `fuzz/fuzz_targets/nfo.rs` (built in `fuzz/` on nightly).
