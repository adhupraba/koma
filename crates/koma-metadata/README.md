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
- `hint` reads the first document of the kind. A TMDB id gives the match once TMDB answers for it with 200, also when
  the answer cannot be read; else the IMDb id, or without one that of TheTVDB (shows only), is looked up and counts when
  exactly one title of the kind has it. The title and year come along.
- `details` asks TMDB only with a match and without `local_only`. An episode comes from the answer for its season, which
  the cache keeps for a day, so one request serves the season. An episode of that answer that cannot be read is left out;
  any other answer that cannot be read is an error.
- The NFO file wins field by field. Its people count role by role: where it names anyone in a role, its people are taken
  in their order, else those of TMDB. A person of the file takes the photo, and the character if the file has none, from
  the person of TMDB with the same role and name (letter case and spaces around the name do not count).
- A file that describes another film or show than the match is not used: its TMDB id differs and its IMDb id is not
  that of the match, or, without a TMDB id, its IMDb or else its TheTVDB id differs. When no id can be compared, it is
  used unless the user chose the match. For an episode the ids are ignored, the `<episodedetails>` with the numbers of
  the file name is taken (else the only one), and its actors are dropped. Reading several of them in one file assumes
  what Kodi writes for a double episode **[Verify]** (V-123).
- An answer that will stay the same (a 4xx other than 401, 403, 408 and 429) means that nothing is known. Every other
  failure of TMDB is an error. A failure of Fanart.tv, also a missing key, gives no pictures; only an interrupt is passed
  on. Fanart.tv is asked only when TMDB lacks a poster, a backdrop or a logo in the language of the texts.
- Kept are 15 of the cast, 2 directors, 3 writers, 2 composers and 2 editors, each person once in a role (letter case and spaces around the name do not count). The creators of a
  show come first among the writers. An episode keeps no cast and no photos.

## Invariants
- `#![forbid(unsafe_code)]`; blocking by design, no Tokio runtime (ADR-0031).
- `parse_nfo` enforces `MAX_NFO_BYTES` (1 MiB), `MAX_XML_DEPTH` (64), `MAX_XML_NODES` (50,000),
  `MAX_XML_ATTRIBUTES` (256), `allow_dtd: false`, and `entity_resolver: None` (ADR-0026). Reuses `roxmltree 0.21.3`
  from `koma-subs`. The limits count for the whole file, however many documents it holds.
- A file with the word `xmlns` more than 64 times is refused before parsing. `roxmltree` copies all inherited namespaces
  into every element that declares one: a file under 1 MiB took up to 592 MB, and 2 GiB was not enough for some (review of
  2026-12-29).
- A file counts as none when it is not UTF-8 (UTF-16, or Latin-1 with letters beyond ASCII), has a bare `&` or an entity
  such as `&nbsp;`, or has a second `<?xml ...?>` between its documents.
- An id of TMDB or TheTVDB of 0 and a rating of 0, of a file or of TMDB, are none. A number in `<id>` counts only when
  no `<uniqueid>` of the file can be used and none holds the same number.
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
