# Phase 1 Step 11, Pull Requests 5a, 5b and 5c: Enrichment Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to
> implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every title of the library gets its details and pictures: from the NFO file and the picture files beside the video, from TMDB, and from Fanart.tv for what TMDB lacks. An NFO file also decides the match. The pictures stay in the cache folder, and details and pictures are fetched again before they are older than the provider allows.

**Architecture:** The job lives in `koma-library` and reaches everything else through two new traits of `koma-core`: `DetailsSource` (what an NFO file and the providers say, implemented by `koma-metadata`) and `PictureStore` (fetch, check and keep a picture, implemented by `koma-artwork`). The store is the existing `DiskCache` of `koma-net` with a longer lifetime. Version 4 of `library.db` adds the job kind and the time of the last details; triggers queue the job wherever an item gets a match or another one, so no caller can forget it. A title that waits for review keeps the name of its file and the placeholder poster, as the UI spec says.

**Tech Stack:** Rust, edition 2024; `rusqlite` 0.44.0 with bundled SQLite, `roxmltree`, `serde_json`, `image`, all present. No new dependency.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.1, 4.2, 4.4, 5 and 6, [metadata design](../specs/2026-12-25-koma-metadata-design.md), [artwork design](../specs/2026-12-25-koma-artwork-design.md), [design doc](../specs/2026-12-01-koma-design.md) sections 8.3 to 8.5, [UI spec](../../design/ui-spec.md) sections 2.4, 2.6 and 2.7, [third-party services](../../integrations/third-party-services.md), [ADR-0009](../../adr/0009-api-keys.md), [ADR-0019](../../adr/0019-workspace-and-crate-boundaries.md), [ADR-0026](../../adr/0026-security-model.md), [ADR-0027](../../adr/0027-data-lifecycle.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0029](../../adr/0029-network-tls-and-credentials.md), [ADR-0070](../../adr/0070-the-files-own-details-as-a-choice.md), [plan of pull request 4](2026-12-29-phase1-step11-4-db-writes.md)

**Branches:** `feat/enrich-pictures-step11` (5a, Tasks 1 to 4), `feat/enrich-metadata-step11` (5b, Tasks 5 to 8) and `feat/enrich-job-step11` (5c, Tasks 9 to 14). Each starts from `main` after the one before it is merged: 5b needs the contracts of Task 1, and 5c changes files that 5a changes (`koma-core/src/jobs.rs`, `koma-artwork/src/lib.rs`) and uses both. Within 5a, Tasks 2 and 3 come after Task 1 and in this order. The tasks of 5b and 5c are done in their order.

## Global Constraints
- Versions 1 to 3 of `library.db` and version 1 of `user.db` are frozen. Copy version 3 for the fixture from the merged `main`, not from the branch of pull request 4.
- `koma-library` depends on `koma-core` and not on `koma-metadata`, `koma-artwork`, `koma-net` or `koma-db` (ADR-0019). `koma-db` stays a dev-dependency.
- No `unsafe`. No `unwrap`, `expect`, `panic!` or `println!` outside tests.
- No title, name of a person, path, URL, key or catalogue id in an error, a log line or a `Debug` output (ADR-0028).
- What a file or a server says is untrusted (ADR-0026): NFO files at most 1 MiB, pictures at most 32 MiB and 8192 px, JSON at most 8 MiB. An NFO file never makes Koma open a path or contact an address that it names.
- Tests use synthetic titles, `FakeHttpClient` and recorded shapes of answers. No test contacts a provider, and no API key is read, printed or needed.
- 100 % of lines and regions. A `?` that no test makes fail is a missed region: every new change of `koma-db` gets a line in `CHANGES` (`library/tests.rs`) and every new question one in `QUESTIONS` (`queries/tests.rs`); the job tests fail each store call in turn through `InterceptStore::fail_on_call`.
- The mutation gate does not change SQL. Remove or flip every condition, order term and trigger of this plan once by hand and see a test fail. Say in the pull request that this was done.
- At most 250 mutants for each pull request (`cargo mutants --list --in-diff`). Expected, estimated from the density of the present code: 5a 90 to 130, 5b 110 to 160, 5c 150 to 210. Count after Task 3, after Task 6 and after Task 12. If a count together with the rest of its pull request would go above 230, the next task becomes a pull request of its own; the cuts are before Task 3, before Task 7 and before Task 13, and each leaves `main` working.
- Commits follow AGENTS.md section 6.

## Decisions
The specification leaves these open. All are **[Call]**; tasks refer to them by number.

| # | Decision | Reason |
|---|---|---|
| D1 | Three pull requests: 5a (contracts, store, pictures), 5b (NFO files and providers) and 5c (database, matching, job). The numbers of the others stay. | The table of the specification allows 300 mutants, the limit is now 250, and the work is 350 to 500. With two parts the first would have come close to the limit. |
| D2 | Details and pictures of a provider live for at most **180 days** and are fetched again after **150**; after **7** when the overview or the poster (of an episode the still) is missing, or when the release is less than 30 days ago or in the future. This replaces "without a time limit" of section 4.4 and is recorded in ADR-0071. Local pictures have no time limit. | TMDB's terms forbid to "Cache, for longer than 6 months, any information obtained through or from TMDB or the TMDB APIs" ([terms](https://www.themoviedb.org/api-terms-of-use), read 2026-12-29). The shortest six months have 181 days. The 30 days between give a computer that is rarely online time to refresh. A new episode often has no text and no still on its first day. The terms do not concern the user's own files. |
| D3 | The store is `DiskCache` in its own folder `artwork` of the cache folder, **2 GiB** instead of the 1 GiB **[Call]** of the specification. There is no second store type. | It already has names by SHA-256, writes that cannot leave half a file, a limit and eviction of what was read longest ago. Estimated: about 0.6 MB for a film with its photos and 80 KB for a still, so 1,000 films and 5,000 episodes already fill 1 GiB, and what does not fit would be loaded again and again (D5). |
| D4 | The key in the database is the file name in the store: the SHA-256 of the address for a picture from the network, and of the stored bytes for a local one, 64 hexadecimal digits. | The same picture of two titles is stored once, and one that was loaded less than a day ago is not loaded again. A provider gives a new picture a new address. A name of digits cannot leave the folder. |
| D5 | A picture that was evicted or cleared comes back through the enrichment job of its item with the priority `VISIBLE`. Pull request 6 queues it when a key has no file. | The database holds only the key, so the address must be asked for again. Storing addresses too would be a second source of truth, and this case is rare. |
| D6 | Two traits, `DetailsSource` and `PictureStore`. The job reads the files beside the video itself, through `MediaSource`. | One trait for each crate that implements it. Reading through `MediaSource` keeps network sources of later phases working and gives the parser only bytes. |
| D7 | `SearchError` is the error of `DetailsSource` too. An answer of a provider that will stay the same (a 4xx other than 401, 403, 408 and 429) means "nothing known" and is not an error. | The four cases are the same. A title that TMDB has deleted, or an id that it refuses, would otherwise be asked for every hour for ever. 401 and 403 are about the key and not about the title. |
| D8 | Triggers of `library.db` queue the job: for **every** new episode and "other" video; when their key changes; and for a film or show when it gets a match or is kept, and when its key changes after that. They reset the waiting time of a job that is there. The job has the priority -10 (`job_priority::DETAILS`), below matching. | `set_match`, `keep_name`, `split_off`, `unmatch` and the merges all change `key` or `state`, and a call in each could be forgotten. Episodes cannot depend on the state: one of a kept show, of a show in review, without a season, or split off stays `none` and would never get a job. With the lower priority the match comes first, and an episode is not looked at twice. |
| D9 | What is asked for follows from the key. `tmdb:` means NFO file and providers; any other key means NFO file and local pictures only. | This is exactly "for a kept title with the NFO file only", without a flag. |
| D10 | A film or show in the state `none` or `review` gets no job: no title, text or poster from an NFO file or from a picture beside it. The episodes of such a show, and "other" videos, do use their own files. | UI spec 2.3 and 2.4: a title that was not found or needs review "keeps the name from its file and a placeholder poster". "None" keeps the title, and then its files are used ("Kept the file's details"). An episode is not on the review list. |
| D11 | When a provider cannot be reached, the local part is saved once, if nothing was saved before or the old details have reached 180 days, and the job stays with its backoff. Otherwise nothing is saved and the old details stay. The request still names the match, with `local_only`. | A matched title is not empty while the network is away, good details are not replaced by poorer ones, and D2 also holds for a computer that stays offline. With the match in the request, D15 also works offline. |
| D12 | The job pauses while a video plays, like fingerprints and probes. | It decodes pictures and loads the network, and playback comes first. |
| D13 | The job saves only if the item still has the key that it read. If not, the job stays in the queue. | Fix match (pull request 14) runs on another thread, and an answer about the old match must not land on the new one. |
| D14 | An NFO file decides the match before any search: its TMDB id, after TMDB has answered for it with 200, also when the answer cannot be read; else its IMDb or TheTVDB id through `/find`, if that gives exactly one title of the kind; else its title and year are searched, and if that finds nothing certain, those of the file name. What the user chose stays above it. | [Third-party services](../../integrations/third-party-services.md) gives NFO files the "highest match priority". Many have only an IMDb id. An id that TMDB no longer has would give a match without details that nobody is told about. The answer stays in the JSON cache, so the job after it sends no second request. |
| D15 | An NFO file that describes another title than the match is not used for a film or show: its TMDB id differs and its IMDb id is not that of the match, or, without a TMDB id, its IMDb or else its TheTVDB id differs from the one that TMDB gives for the match. When no id can be compared, it is used unless the user chose the match. For an episode the ids are ignored. | After Fix match an NFO file with only an IMDb id, or with none, would otherwise put its title and text over what the user chose, also offline. A match that Koma found itself mostly comes from that file. The id in the NFO file of an episode is that of the episode, while the key of Koma has the id of the show. |
| D16 | Names of NFO files: for a film `<video>.nfo`, then `movie.nfo`; for a show `tvshow.nfo`; for an episode or other video `<video>.nfo`. Case does not matter. The folder of a film is above `CD1`, that of a show above its season folders. | Kodi's source reads the same names (`VideoTagLoaderNFO.cpp`, read 2026-12-29). Kodi prefers `movie.nfo`; Koma prefers the more exact name. |
| D17 | `movie.nfo`, `tvshow.nfo`, `poster.*`, `folder.*`, `fanart.*` and other names without a video in them count only when no file of another item lies in the folder or below it. For a film, another film with the same title and year in the names of its files is not another one. The database answers this, not the listing. | In a flat folder with many films one `poster.jpg` would otherwise become the poster of all, and a library folder that holds only folders would give its poster to the show or film below it. Two versions of a film can be two items before they are matched. |
| D18 | Order of pictures: a local file, then TMDB's own first choice, then the others of TMDB, then Fanart.tv; within one language first the language of the metadata, then no language. At most 3 addresses are tried for one picture. | Today a Fanart.tv picture with one like beats TMDB's main poster, because TMDB pictures count as 0 likes, and the main poster loses to any poster with a language because it has none. |
| D19 | Fanart.tv is asked only when TMDB lacks a poster, a backdrop or a logo in the wanted language. If it fails, the title is saved without it. | Fewer requests, and fewer titles that a second service learns about. TMDB has all three for most titles. |
| D20 | Stored credits, in this order: 15 cast, 2 directors, 3 writers, 2 music, 2 editors; the same person once in each role. Films and shows get photos (`w185`). An episode keeps only crew, without photos. | The one-sheet shows a row of cast and crew and a billing block (UI spec 2.6); nothing shows the guests of an episode. A circle of 72 px needs 144 px at scale 2. |
| D21 | Jobs of TMDB: "Director"; "Writer", "Screenplay", "Teleplay" and "Story"; "Original Music Composer" and "Music"; "Editor". The creators of a show (`created_by`) come first among the writers. | These are the names in TMDB's own [list](https://developer.themoviedb.org/reference/configuration-jobs) (read 2026-12-29). `CreditRole` has no creator, and only the mock-up shows "Created by"; a new role would rebuild the table `credits`. |
| D22 | `PersonRole` goes; `koma-metadata` uses `CreditRole`. | Two enums for one thing are how music and editor were lost. |
| D23 | `blurhash` is that of the poster, else of the backdrop; `wash_rgb` is the colour of the backdrop, else of the poster. The still of an episode, or its `<video>-thumb`, goes into `backdrop_hash`. | `Card::blurhash` stands for the poster and the wash colours the room behind the backdrop. The cards read the still from `backdrop`. |
| D24 | Genres stay words in the language of the metadata. | The language is fixed to English until the settings page (pull request 20), so the row Documentaries works until then. A column added now would have no user. |
| D25 | A date is kept only as `YYYY-MM-DD` with a month of 1 to 12 and a day of 1 to 31. | `koma-db` stores the text as it is. |
| D26 | Changed or new NFO and picture files are not noticed by this step. "Refresh metadata", the refresh after 150 days and a new match read them. | The scanner sees only videos. Pull request 7 owns scans and watchers; the note below says what it needs. |
| D27 | `DiskCache` remembers its size and lists its folder only at the first write and when the limit is passed; it then evicts down to 90 %. | Listing 30,000 files takes about 70 ms, and today every write does it. With 24 photos that is 1.7 s for each title. |
| D28 | Only a source that is away, a timeout and an interrupt make a job wait. Away means: no source, `Unavailable`, `TimedOut`, a folder that is `NotFound`, or a listing without the way to the item's own file. Every other error of a folder, an NFO file or a picture (no permission, an invalid path, a disk error, a broken file) means that there is none. | A file that can never be read would block the match and the details for ever. A drive that is not there often leaves an empty folder behind, or none; that must not look like "no NFO file". A file that was really deleted is marked by the next scan, and then the item no longer expects it. |
| D29 | While the source is away: without a `tmdb:` key the job always waits. With one it waits too, until the details are 180 days old; then it saves what the provider says and stays in the queue. | A kept title has nothing but its files, and nothing of it may expire. For a matched one D2 counts, and the local text and pictures come back with the drive. |
| D30 | After a picture host could not be reached, `Pictures` sends it nothing for 5 minutes and answers "unavailable" at once. A job that lacks a picture for this reason comes back at most 8 times (about 20 minutes) and is then completed without it. | One blocked host costs up to four attempts of 10 seconds for each address, and a title has up to 33 addresses. A rule inside one job would still let every title wait. D2 asks again after 7 days. |
| D31 | Stills are loaded as `w780`, and as `original` when that is missing. A picture that is larger than 1920 px on a side or than 2 MiB is stored smaller. | Today a still is the original: four samples have 359 KB on average, and 79 KB as `w780`. The largest still on a card is 480 px wide. `w300`, the largest documented size, is too small. A local poster can have many megabytes. |
| D32 | A time that lies more than one day in the future counts as expired, for details and for cache entries. | A clock that was once wrong would otherwise keep them for years, against D2. One day covers small corrections and time zones. |

> **Changed 2026-12-29 (review of pull request 5b):** the people of an NFO file count role by role, not all or nothing
> (Task 7). Where the file names anyone in a role, its people are taken in their order, else those of TMDB; TMDB's people
> are never added to a role that the file names. A person of the file takes the photo, and the character if the file has
> none, from the person of TMDB with the same role and name, letter case and spaces around the name aside. Films, shows
> and episodes share this rule; episodes keep no cast and no photos. D15 takes the IMDb id into account beside another
> TMDB id, because a file can name an id that TMDB has dropped. Also: `parse_nfo` refuses a file with the word `xmlns`
> more than 64 times; a rating or an id of 0 is none; a number in `<id>` counts only without a usable `<uniqueid>` and when none holds the same number; a person is shown once
> in a role whatever the letter case of the name.

## Changes after the Review of 5c (2026-12-29)

The independent review of 5c found faults in D11, D13, D29 and D30. What is built now differs from the decisions above and from Tasks 9 to 13 as follows.

- **What was saved (instead of "fresh").** `items.enriched`, read as `koma_core::Saved`: NULL nothing (`Never`), 0 saved with nothing in it (`Empty`), 1 the files alone (`Files`), else the time of the oldest thing of a provider in the details (`Provider`). Only `Provider` gets old (ADR-0071). The trigger `enrich_stale` clears the column with every new key.
- **The job writes only for what it read (D13).** In one transaction it asks `item_is(item, key, state)` and then saves and completes, or defers. An item that changed meanwhile keeps the job as the triggers set it. `queue_old_details` also queues matched and kept titles without saved details, whose job was lost that way.
- **Pictures (D30).** A picture that cannot be had no longer holds up the texts. The item keeps the picture that it has for that role, and its placeholder and colour, while the details are under 180 days old, and their time stays the older one. The tries are counted in the new column `jobs.misses`, only in runs in which the provider answered; after 8 the job is completed.
- **A source that is away (D11, D29).** A matched title with nothing that must stay (never saved, empty, or over 180 days) asks the provider also while its drive is away. Saved files and fresh details wait for the drive, so that nothing of the files is lost. A provider that cannot be asked gives the part of the files to a title with its drive there that was never saved or is empty, and to one whose details are over 180 days old.
- **Never-saved and empty matched titles no longer wait for their drive** (against D29). ADR-0071 stays as it is.
- **A run that comes back writes nothing twice:** when what would be saved is what is there and comes from the same kind of source, nothing is written.
- **Season folders (D16).** A season folder is looked above only when no title stands before the season, or the title of the folder above (`Bloom/Bloom.S01/`).
- **`tvshow.nfo` (D17).** Only an episode of another show makes it unclear: `folder_is_shared(item, source, folder, by_shows)`.
- **NFO title without a year (D14).** The year of the item is used for the search and for judging the answers.

What a run of the job does with a matched title. "Provider" means that it answers, is away, or says that it has no such title. "New" is what the provider and the files say now; "old" is what was there.

| Drive | Provider | Saved before | New picture | Saved by the run | Job |
|---|---|---|---|---|---|
| there | answers | any | loads | new texts and picture, this time | done |
| there | answers | any | refused | new texts, no picture, this time | done |
| there | answers | never, empty, over 180 days | unavailable | new texts, no picture, this time | stays |
| there | answers | files | unavailable | new texts, old picture, this time | stays |
| there | answers | under 180 days | unavailable | new texts, old picture, the old time | stays |
| there | says no | any | any | what the files say, this time | done |
| there | away | never, empty, over 180 days | any | what the files say, as `Files` (or `Empty`) | stays |
| there | away | files, under 180 days | any | nothing: as before | stays |
| away | answers | never, empty, over 180 days | loads | texts and picture of the provider, this time | stays |
| away | answers | never, empty, over 180 days | unavailable, refused | texts of the provider, no picture, this time | stays |
| away | says no | never, empty, over 180 days | any | nothing in it, this time | stays |
| away | away | never, empty | any | nothing: as before | stays |
| away | away | over 180 days | any | nothing in it, as `Empty` | stays |
| away | any | files, under 180 days | any | nothing: as before | stays |

The test `what_a_run_keeps_and_gets` runs every combination and then a second run an hour later, which writes nothing.

## What Was Checked
Outside facts, all read on 2026-12-29:

| Fact | Source |
|---|---|
| The six months of D2; the notice and logo that Koma must show; a licence that ends requires deleting all content | [TMDB terms](https://www.themoviedb.org/api-terms-of-use), last changed 2023-10-20 |
| About 40 requests a second, "could change at any time", respect a 429. Koma's pause of 25 ms is exactly 40 a second and leaves nothing spare; what protects Koma is that it waits after a 429 as `Retry-After` says | [rate limits](https://developer.themoviedb.org/docs/rate-limiting) |
| Sizes: poster to `w780`, backdrop to `w1280`, still `w92 w185 w300`, profile `w45 w185 h632`, logo to `w500`, and `original` for all | [configuration](https://developer.themoviedb.org/reference/configuration-details), example answer |
| `w780` exists for stills although the list ends at `w300`: four of four stills from the example of the season page answered 200, with 54 to 120 KB (`original`: 246 to 563 KB). Not documented, hence the fallback of D31 | requests to `image.tmdb.org` |
| SVG files are not resized and come only as `original` | [image basics](https://developer.themoviedb.org/docs/image-basics) |
| `cast` and `crew` have `name` and `profile_path` (can be null), `crew` has `job`; a show has `created_by` with `name` and `profile_path` | [movie credits](https://developer.themoviedb.org/reference/movie-credits), [series details](https://developer.themoviedb.org/reference/tv-series-details) |
| The answer for a season has `crew`, `guest_stars`, `still_path`, `air_date` and `runtime` for every episode, so one request serves a whole season | [season details](https://developer.themoviedb.org/reference/tv-season-details) |
| `/find/{id}` takes `imdb_id` and `tvdb_id` and answers `movie_results` and `tv_results`; TheTVDB ids work for shows, not films | [find by id](https://developer.themoviedb.org/reference/find-by-id) |
| Not found is HTTP 404, a wrong key 401, too many requests 429 | [errors](https://developer.themoviedb.org/docs/errors) |
| Fanart.tv v3.2: films by TMDB or IMDb id, shows by TheTVDB id; pictures at `https://assets.fanart.tv/`; a 429 with `Retry-After` is possible | [official client](https://github.com/fanart-tv/fanart.tv-api) |
| NFO: `uniqueid` with `type` and `default`, `credits` for writers, `premiered` and `aired` as dates, no tag for a composer; one file can hold several `<movie>`, also inside `<movies>` | Kodi's source, `VideoInfoTag.cpp` and `NfoFile.cpp` (read for facts only, it is GPL: copy nothing) |

Not confirmed, **[Verify]**, each with a row in the [register](../../verify-register.md): the terms of Fanart.tv about keeping pictures (its site refuses automated reading; D2 is used for it too), and that NFO files of double episodes hold several `<episodedetails>` (the wiki of Kodi refuses as well; reading them does no harm).

Tried with SQLite 3.46.1 against the three migrations of pull request 4 (a throwaway script):
- The rebuild of `jobs` in Task 9 keeps ids, priorities, attempts and times. `ALTER TABLE … RENAME` fails with "error in trigger jobs_file_dropped: no such table" unless the three old triggers are dropped **first**.
- Each case of D8 queues exactly one job, among them a new episode without a season and one that is split off with the state `none`. A film that is scanned, sent to review or taken back queues none, nor does an update that changes nothing, or `found` to `chosen` with the same key.
- The refresh of Task 10 takes 8 days without an overview or poster, 8 days after a recent release, 151 days, and 2 days in the future; not 8 days when complete, 6 days, an item that was never saved, or a kept title.
- The question of D17 answers "shared" for a show folder that holds a second show and for the root of the source, and "not shared" for two unmatched versions of one film. It uses the index on `files (source, path)`.
- The query of Task 10 for the files of a show uses `episodes_by_show` and scans no table.
- Listing a folder of 30,000 files with their sizes took 71 ms, three times, with a warm cache.

## Review Focus
1. An answer never lands on an item whose match has changed meanwhile, and no job is lost then (D13).
2. While Koma runs, nothing that a provider said stays longer than 180 days, on disk or in the database, also offline, without a key, with a source that is away and after a wrong clock (D2, D11, D29, D32). The one exception, the ids in keys, stands in ADR-0071.
3. What comes only from the user's files is never lost because a drive or a network is away (D28, D29).
4. A network failure never makes details poorer (D11), and an answer that stays the same is not asked for ever (D7, D28).
5. A generic file name in a shared folder is never used (D17), and an NFO file never overrides what the user chose (D15).
6. A film or show that needs review shows nothing but the name of its file (D10), and every episode gets its job (D8).
7. An NFO file cannot make Koma contact an address or open a path; pictures come from two hosts only.
8. The rebuild of `jobs` loses no job and no trigger.

---

# Pull Request 5a: Contracts, Store and Pictures

### Task 1: The Contracts (`koma-core`)
**Files:** `crates/koma-core/src/item.rs`, new `crates/koma-core/src/details.rs`, `lib.rs`, `jobs.rs` (text of `SearchError`), `fakes.rs`

- [x] `item.rs`: parse a TMDB key in one place. `tmdb_show_id` becomes a call of it and keeps its tests.

```rust
/// What a key of TMDB stands for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TmdbId {
    /// A film.
    Movie(u64),
    /// A show.
    Show(u64),
    /// An episode, by its show and its numbers.
    Episode { show: u64, season: u16, episode: u16 },
}

impl ItemKey {
    /// The match that this key stands for; `None` for a key without a match or one that Koma would not have written.
    #[must_use]
    pub fn tmdb(&self) -> Option<TmdbId>;
}
```

  Split at `:`, parse the numbers, build the key again with `ItemKey::movie`, `show` or `episode` and compare it with `self`. That refuses leading zeros, signs and extra parts without a rule for each. `Debug` of `TmdbId` names only the variant.
- [x] `details.rs`:

```rust
/// Details of a provider are fetched again after this time (ADR-0071).
pub const REFRESH_DETAILS_AFTER: Duration = Duration::from_hours(150 * 24);
/// Nothing that a provider said is kept longer (ADR-0071).
pub const KEEP_DETAILS_FOR: Duration = Duration::from_hours(180 * 24);
/// Details without a text or picture, or of a new release, are fetched again after this time.
pub const REFRESH_INCOMPLETE_AFTER: Duration = Duration::from_hours(7 * 24);
/// A time that lies further in the future than this comes from a wrong clock and counts as expired.
pub const CLOCK_TOLERANCE: Duration = Duration::from_hours(24);

/// Whose details are wanted.
pub struct DetailsRequest<'a> {
    /// What the item is; an episode with the numbers in the name of its file.
    pub kind: MatchItemKind,
    /// Its match. Without one no provider is asked.
    pub id: Option<TmdbId>,
    /// Whether the user chose the match.
    pub chosen: bool,
    /// Asks no provider. The id still tells whether the NFO file describes this title.
    pub local_only: bool,
    /// The content of the NFO file beside it.
    pub nfo: Option<&'a [u8]>,
}

/// What is known about an item. The keys of pictures in `metadata` are empty; the addresses stand beside it, best first.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Details {
    pub metadata: ItemMetadata,
    pub posters: Vec<String>,
    /// Of an episode its stills.
    pub backdrops: Vec<String>,
    pub logos: Vec<String>,
    /// One for each of `metadata.credits`.
    pub photos: Vec<Option<String>>,
}

/// What an NFO file says about the match.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct NfoHint {
    pub key: Option<ItemKey>,
    pub title: Option<String>,
    pub year: Option<u16>,
}

pub trait DetailsSource: Send + Sync {
    /// What an NFO file says about the match of a film or show. A key in it is one that the provider knows. A file that
    /// cannot be read says nothing, and neither does an id that the provider refuses.
    fn hint(&self, nfo: &[u8], kind: SearchKind, interrupt: &Interrupt) -> Result<NfoHint, SearchError>;
    /// Joins the NFO file and the providers. Without an id, or with `local_only`, it needs no network and fails only when interrupted.
    fn details(&self, request: &DetailsRequest<'_>, interrupt: &Interrupt) -> Result<Details, SearchError>;
}

/// A picture that is in the store.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its name in the store, 64 hexadecimal digits.
    pub key: String,
    pub blurhash: String,
    pub wash_rgb: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PictureError {
    /// It is not there, not a picture, too large or at an address that is not allowed. Trying again does not help.
    #[error("the picture cannot be used")]
    Unusable,
    /// It cannot be loaded or stored now.
    #[error("the picture is unavailable")]
    Unavailable,
    #[error("interrupted")]
    Interrupted,
}

pub trait PictureStore: Send + Sync {
    fn keep_url(&self, url: &str, interrupt: &Interrupt) -> Result<Picture, PictureError>;
    fn keep_file(&self, bytes: &[u8]) -> Result<Picture, PictureError>;
}
```

  Every item gets a doc comment, and the traits their "# Errors". `Debug` of `DetailsRequest`, `Details`, `NfoHint` and `Picture` is written by hand and shows only kinds, counts and whether something is there.
- [x] `fakes.rs`: `FakeDetails` (answers by item kind and id, a hint by the bytes of the NFO file, an error to give, and a list of the requests it saw, with all their fields) and `FakePictures` (every address and file succeeds with a key made from it, except those set to an error; it lists what it was asked for).

**Tests:** `tmdb_keys_are_read_back`, `keys_koma_would_not_write_are_no_match` (`tmdb:movie:01`, `tmdb:movie:`, `tmdb:movie:1:2`, `tmdb:person:1`, a season above 65535, `file:` and `name:` keys), `debug_shows_no_id_address_or_title`, one test for each fake.

**Verify:** `cargo test -p koma-core --all-features`

### Task 2: A Cache That Can Be the Store (`koma-net`)
**Files:** `crates/koma-net/src/cache.rs`

- [x] `CachedEntry` gets `stored: SystemTime`, when it was written (from the header, not from the file's time, which every read changes).
- [x] Names. `get` and `put` go through them, so the present files stay valid:

```rust
/// The name under which `key` is stored: 64 hexadecimal digits.
#[must_use]
pub fn name_of(key: &str) -> String;
/// Reads an entry by its name. Anything but 64 lower-case hexadecimal digits is not a name.
#[must_use]
pub fn get_named(&self, name: &str, now: SystemTime) -> Option<CachedEntry>;
/// Stores bytes under the SHA-256 of themselves and returns that name.
pub fn put_content(&self, body: &[u8], ttl: Duration, now: SystemTime) -> Result<String, CacheError>;
```

- [x] D27: a field `size: Arc<Mutex<Option<u64>>>`, shared by clones. `None` means unknown. A write adds its length; when the size is unknown or above `max_bytes`, the folder is listed, the oldest entries go until 90 % of `max_bytes` is left, and the size is set from the listing. An entry that is replaced counts twice until then, which only lists earlier. `clear` and an entry that `get` removes set it to `None`.
- [x] `pub fn sweep(&self, now: SystemTime) -> Result<(), CacheError>` removes every expired entry. It reads only the header of each file. Nothing else deletes an expired entry that nobody asks for, and D2 needs that.
- [x] D32: `get`, `get_named` and `sweep` share one function `is_expired(created, ttl, now)`, which is also true when `created` is more than `CLOCK_TOLERANCE` after `now`. Today such an entry never expires. A lifetime of `Duration::MAX` has no end, and only the size limit removes such an entry.

**Tests:** `a_name_finds_what_its_key_stored`, `other_names_are_refused` (`../x`, 63 and 65 digits, upper case, an empty one), `content_is_stored_under_its_own_hash`, `an_entry_tells_when_it_was_stored_after_a_read`, `eviction_leaves_nine_tenths`, `the_folder_is_listed_only_when_the_limit_is_passed` (a file put into the folder by hand is not evicted before that), `clones_share_the_size`, `sweep_removes_expired_entries_only`, `sweep_ignores_other_files`, `an_entry_from_the_future_is_expired` (one day ahead stays, one second more goes, in all three functions), `an_entry_without_an_end_stays`. Adapt `disk_cache_evicts_least_recently_used_and_clears` to 90 %.

**Verify:** `cargo test -p koma-net --all-features`

### Task 3: Keeping Pictures (`koma-artwork`)
**Files:** `crates/koma-artwork/src/fetch.rs` becomes `store.rs`, `decode.rs`, `lib.rs`

- [x] `ArtworkPipeline::process_bytes` becomes the free function `process_bytes`. `ArtworkPipeline`, `fetch_remote` and `ARTWORK_CACHE_TTL` go: nothing calls them, and the store takes their place.

```rust
/// How much the store holds (ADR-0071).
pub const STORE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// Fetches, checks and keeps pictures (ADR-0026, ADR-0029, ADR-0071).
pub struct Pictures<'a> {
    http: &'a dyn HttpClient,
    store: &'a DiskCache,
    /// How long a host that could not be reached is left alone (D30).
    pause: Duration,
    silent_since: Mutex<HashMap<ProviderId, Instant>>,
}

impl<'a> Pictures<'a> {
    #[must_use]
    pub fn new(http: &'a dyn HttpClient, store: &'a DiskCache) -> Self;
}
impl PictureStore for Pictures<'_> { /* below */ }
```

- [x] `keep_url`: the address must be `https`, without a user name, password or port, at `image.tmdb.org` (`ProviderId::Tmdb`) or `assets.fanart.tv` (`ProviderId::Fanart`); anything else is `Unusable`. An entry that was stored less than one day ago **[Call]** is used as it is, so an entry never ends long before the details that name it; an age that cannot be computed counts as old. Otherwise load it; when loading fails with `Unavailable` and an entry is there, use that. Decode before storing, so nothing that is not a picture is stored. `key` is `DiskCache::name_of(url)`.
- [x] D30: when the network answers with an error that is `Unavailable` (below), note the time for its `ProviderId`. While `elapsed() < pause`, `keep_url` sends that host nothing; a stored entry is still used, else the answer is `Unavailable`. A success removes the note. `new` sets 5 minutes; the tests set the pause through a private function. A store that cannot be written silences no host.
- [x] `keep_file`: decode, then `put_content` with `Duration::MAX`: the user's own pictures do not expire (D29).
- [x] D31: `decode.rs` gets `pub(crate) fn shrink(bytes: &[u8]) -> Result<Option<Vec<u8>>, ArtworkError>`. `None` means that the picture fits into 1920 x 1920 px and has at most 2 MiB. Otherwise it is scaled to fit and written as JPEG with quality 90, or as PNG when a pixel is transparent; if that is not shorter than what came in, `None`. `decode_and_resize` and `shrink` share the part that checks and decodes, so the limits of ADR-0026 stay in one place. Both ways of keeping a picture store what `shrink` gives, else the bytes as they came. The encoders come with the features `jpeg` and `png` that are already on.
- [x] Decode what is stored into `SizeBucket::Shelf` at scale 1, which is enough for `BlurHash` and colour. A picture from the network is kept for `KEEP_DETAILS_FOR`.
- [x] Errors: `NetError::Interrupted` is `Interrupted`. `InvalidUrl`, `SchemeRejected`, `RedirectDowngrade`, `TooManyRedirects`, `BodyTooLarge`, a status other than 200, 429 or 5xx, and a picture that cannot be decoded are `Unusable`. Everything else, also a store that cannot be written, is `Unavailable`.

**Tests:** `a_picture_is_kept_under_its_key` (read back with `get_named`, byte for byte), `a_picture_of_today_is_not_loaded_again`, `a_picture_of_yesterday_is_loaded_again`, `an_old_picture_stays_when_loading_fails`, `only_the_two_picture_hosts_are_asked` (also `image.tmdb.org.example.test`, `http`, a user name, a port), `what_is_no_picture_is_not_stored`, `each_failure_has_its_kind` (a table), `a_local_picture_is_kept_by_its_content`, `a_local_picture_does_not_expire` (after 200 days and a `sweep`), `a_host_that_timed_out_is_left_alone` (the second address sends no request, the other host is still asked), `after_the_pause_it_is_asked_again`, `a_missing_picture_silences_no_host`, `a_full_disk_is_unavailable` (a file takes the place of the folder of the store first; the host is asked again), `a_large_picture_is_stored_smaller` (1920 and 1921 px on each side; 2 MiB and one byte more), `a_transparent_picture_stays_transparent`, `a_smaller_copy_that_is_longer_is_not_used`.

**Verify:** `cargo test -p koma-artwork --all-features`

- [x] Count the mutants (Global Constraints).

  Counted on 2026-12-29: 250 (`koma-core` 54, `koma-net` 73, `koma-artwork` 123), far above the estimate and above 230.
  5a stayed one pull request, because 250 is within the limit; a cut before this task would give 127 and 123.

### Task 4: Documents and Gate of 5a
- [x] **ADR-0071 "Details and pictures of other services are kept for at most 180 days"**: context (the sentence of TMDB's terms, with its date), decision (D2, D3, D4, D5, D11, D29, D32), consequences, alternatives (keep for ever: against the terms; delete without refreshing first: pages would lose their pictures). Header lines as in ADR-0070. A row in `docs/adr/README.md`. The consequences say:
  - A computer that is offline for more than 180 days shows only local details. "Permanent" in the specification means "longer than the network cache".
  - The user's own pictures and NFO texts have no time limit.
  - TMDB ids stay as parts of keys in `library.db` and `user.db`. In `user.db` they stay without an end, because watched marks, favourites and collections belong to them: after 180 days offline, or when a film leaves the library and comes back, the user's own history would otherwise be gone. A key holds a kind and numbers, and no text, picture or rating of TMDB. The terms speak of "any information" and make no exception for ids, so this is our reading **[Call]**, and the ADR says so.
- [x] Dated notes at the top of the [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) (section 4.4: "without a time limit" and 1 GiB are replaced by ADR-0071; section 6: 5 is 5a, 5b and 5c) and the [artwork design](../specs/2026-12-25-koma-artwork-design.md).
- [x] [Privacy](../../privacy.md): how long details and pictures stay and where. [Third-party services](../../integrations/third-party-services.md): the six months, and the rate limit with what is said about 25 ms above, both with their date.
- [x] READMEs of `koma-core`, `koma-net` and `koma-artwork`; `docs/architecture/overview.md`; a row in the verify register for the terms of Fanart.tv; `docs/progress.md` and `docs/roadmap.md`.
- [x] `cargo mutants --list --in-diff` on the diff to `main`; then `cargo xtask windows --base origin/main`, `cargo xtask macos` and `cargo xtask ci --base origin/main`.

---

# Pull Request 5b: NFO Files and Providers

### Task 5: Dates, People and NFO Files (`koma-metadata`)
**Files:** `crates/koma-metadata/src/types.rs`, `nfo.rs`, `lib.rs`, `fuzz/fuzz_targets/nfo.rs` (compiles unchanged)

- [x] `types.rs`: `PersonRole` goes (D22). `PersonCredit { name, role: CreditRole, character, photo: Option<String> }`, the photo as an address. `released: Option<String>` in `FilmMetadata`, `ShowMetadata` and `EpisodeMetadata`. `pub(crate) fn full_date(text: &str) -> Option<String>` (D25). `ArtworkSource` derives `PartialOrd` and `Ord` in the order Nfo, Tmdb, Fanart.
- [x] `nfo.rs`: `released` from `premiered` for films and shows, from `aired`, else `premiered`, for episodes.
- [x] `pub fn parse_nfo(bytes: &[u8]) -> Result<Vec<NfoDocument>, MetadataError>`. All limits stay, and they count for the whole file:
  1. Cut the text after its last `>`. Some programs write the address of a web page there, and an `&` in it breaks the XML.
  2. Parse as today. One root gives one document; a root `<movies>` gives one for each `<movie>` in it, and none is `InvalidNfo`.
  3. If that fails for another reason than a limit, take a leading `<?xml … ?>` off, put `<nfo>` and `</nfo>` around the rest and parse again; the children are the documents. Children with other names are left out, and none at all is `InvalidNfo`.
- [x] Limits for what is kept, beside the 1 MiB for the file **[Call]**: a title, tagline, name or character 500 characters, an overview 10,000, a certificate or genre 100; 32 genres, 200 credits. Longer texts are cut at a character, further entries are left out. The text goes into the database and onto pages, and a file of 1 MiB can hold a title of 1 MiB.
- [x] A file with only the address of a web page stays `InvalidNfo` and counts as no NFO file.

**Tests:** `dates_are_kept_only_when_complete` (`2020-02-03`; not `2020`, `2020-13-01`, `2020-00-10`, `2020-01-32`, `2020-01-00`, `2020/01/01`, `+020-01-01`, text with other letters), `nfo_files_give_the_date`, `a_file_with_two_episodes_gives_both`, `films_inside_movies_are_read` (one, two, none), `long_texts_are_cut` (at the limit and one more, with letters of several bytes), `long_lists_are_cut`, `a_web_address_after_the_document_is_ignored`, `a_dtd_is_refused_in_both_forms`, `limits_count_for_all_documents`, `a_file_without_a_known_document_is_invalid`.

**Verify:** `cargo test -p koma-metadata`

### Task 6: What the TMDB Client Leaves Out (`koma-metadata`)
**Files:** `crates/koma-metadata/src/tmdb.rs`

- [x] `TmdbCast` and `TmdbCrew` read `profile_path`; the photo is `image_url("w185", …)`. `map_credits` uses the jobs of D21. `TmdbShow` reads `created_by`, whose names become writers before the others.
- [x] `TmdbEpisode` reads `crew` and maps it the same way, without photos. `guest_stars` is not read (D20).
- [x] `released` of films, shows and episodes through `full_date`.
- [x] Pictures: `poster_path` and `backdrop_path` get the language of the request, because TMDB chose them for it (D18). A path that ends in `.svg`, in any case, is left out: the decoder cannot read it. A still gives two candidates, `w780` and then `original` (D31).
- [x] Look up an id of another catalogue:

```rust
/// The film or show that has this id at `IMDb` or `TheTVDB`, if there is exactly one. An answer that will stay the
/// same (D7), or that is not JSON of the expected form, finds nothing.
///
/// # Errors
/// Returns [`MetadataError`] as [`TmdbClient::fetch_movie`] does.
pub fn find(&self, ids: &ExternalIds, kind: SearchKind, interrupt: &Interrupt) -> Result<Option<ItemKey>, MetadataError>;
```

  `/find/{id}` with `external_source=imdb_id`, else `tvdb_id` for a show; without a usable id `Ok(None)` and no request. An IMDb id must have the form that `nfo.rs` checks before it goes into a path. The answer goes through `cached_get`.
- [x] `impl MetadataError { pub(crate) fn is_final(&self) -> bool }` for D7: `HttpStatus` from 400 to 499 without 401, 403, 408 and 429.
- [x] `pub fn language(&self) -> &str` for Task 7.

**Tests:** `credits_have_their_roles_and_photos`, `creators_come_first_among_the_writers`, `an_episode_has_its_crew`, `released_is_the_full_date`, `the_first_choice_has_the_language_of_the_request`, `svg_logos_are_left_out`, `an_id_of_another_catalogue_finds_the_title`, `two_or_no_titles_find_nothing`, `an_id_that_is_none_is_not_sent`, `a_refused_id_finds_nothing` (400, 404 and 422; but 401, 429, 500 and a timeout are errors), `a_still_has_a_second_address`.

**Verify:** `cargo test -p koma-metadata`

- [x] Count the mutants (Global Constraints).

### Task 7: Joining NFO and Providers (`koma-metadata`)
**Files:** `crates/koma-metadata/src/merge.rs`, new `crates/koma-metadata/src/catalogue.rs`, `lib.rs`

- [x] `merge.rs`: carry `released`. `rank_artwork` sorts stably by the language rank, the source, then likes, most first; area and address go out of the order, so the order of the provider stays (D18).
- [x] `catalogue.rs`:

```rust
/// Everything that is known about a title, from its NFO file, TMDB and Fanart.tv.
pub struct Catalogue<'a> { tmdb: &'a TmdbClient<'a>, fanart: &'a FanartClient<'a> }
impl DetailsSource for Catalogue<'_> { … }
```

- [x] `hint`: take the first document of the kind (`<movie>` for a film, `<tvshow>` for a show). With a TMDB id call `fetch_movie` or `fetch_show`: when it answers, the id gives the key; when the error `is_final`, go on (D14). Then `find` with the other ids. The title and year always come along. Any other error goes through `map_search_error`, so the match waits. A file that cannot be read gives `NfoHint::default()` and a `debug` line without its name.
- [x] `details`, by `request.kind`:
  - Film and Other: the first `<movie>`; `fetch_movie` for `TmdbId::Movie`.
  - Show: the first `<tvshow>`; `fetch_show` for `TmdbId::Show`.
  - Episode: the `<episodedetails>` with the season and number of the file name, else the only one there is; `fetch_season` for `TmdbId::Episode`, and in it the episode with the number of the **key**. The JSON cache of 24 hours makes this one request for each season.
  - An id of another kind than the item, and `local_only`, ask nobody.
- [x] D15 for films and shows, before merging: `fn describes(nfo: &ExternalIds, id: TmdbId, provider: Option<&ExternalIds>, chosen: bool) -> bool`. Compare the TMDB ids when the NFO file has one; else the IMDb ids, else those of TheTVDB, when both sides have one; else the answer is `!chosen`. Without a match (a kept title) the NFO file is always used. With `local_only` there is no `provider`, so only the TMDB ids can be compared.
- [x] D7: an error that `is_final` is `None`. Everything else goes through `map_search_error`, now `pub(crate)`.
- [x] D19: `fanart` is asked with the TMDB id of the film or the TheTVDB id of the show, if `[Poster, Backdrop, ClearLogo]` has one without a candidate in the wanted language. `Interrupted` is passed on; any other failure, also a missing key, gives no pictures and a `debug` line.
- [x] D20: one function `shown(Vec<PersonCredit>) -> Vec<PersonCredit>` over the list `[(Cast, 15), (Director, 2), (Writer, 3), (Music, 2), (Editor, 2)]`.
- [x] Then the three metadata types become `Details`: addresses by `ArtworkKind` (`Still` goes to `backdrops`), photos beside the credits.

**Tests:** `an_nfo_id_is_asked_for_once` (hint and details send one request), `an_nfo_id_that_answers_404_goes_on_to_the_other_ids`, `a_dead_id_alone_leaves_the_title`, `an_nfo_id_waits_when_tmdb_is_away`, `an_nfo_with_an_imdb_id_is_looked_up`, `a_broken_nfo_says_nothing`, `an_nfo_of_another_kind_is_not_used`, `the_nfo_wins_field_by_field`, `an_nfo_of_another_title_is_not_used`, `an_nfo_with_only_an_imdb_id_does_not_override_a_choice` (online: another IMDb id, the same one; the same for TheTVDB), `offline_it_does_not_either` (`local_only` and `chosen`; not chosen it is used), `an_nfo_without_ids_does_not_override_a_choice`, `a_kept_title_uses_its_nfo`, `local_only_asks_nobody`, `without_an_id_nobody_is_asked` (the fake client has no request), `an_episode_comes_from_its_season` (two episodes, one request), `a_double_episode_takes_its_own_document`, `a_deleted_title_has_no_details` (404; its NFO file is still used), `fanart_is_asked_only_for_what_is_missing`, `a_failure_of_fanart_does_not_matter`, `tmdb_first_then_fanart`, `credits_are_limited_and_ordered`, `each_failure_has_its_kind`, `an_interrupt_stops_every_request`.

**Verify:** `cargo test -p koma-metadata`

### Task 8: Documents and Gate of 5b
- [x] [Privacy](../../privacy.md): TMDB also gets IMDb and TheTVDB ids from NFO files, and TMDB ids from them; Fanart.tv is asked only for what TMDB lacks. [Third-party services](../../integrations/third-party-services.md): the order of D14. A dated note at the top of the [metadata design](../specs/2026-12-25-koma-metadata-design.md).
- [x] README of `koma-metadata`; `fuzz/README.md` if it describes the result of `parse_nfo`; `docs/architecture/overview.md`; the row about double episodes in the verify register; `docs/progress.md` and `docs/roadmap.md`.
- [x] `cargo mutants --list --in-diff` on the diff to `main`; then `cargo xtask windows --base origin/main`, `cargo xtask macos` and `cargo xtask ci --base origin/main`.

---

# Pull Request 5c: The Enrichment Job

### Task 9: Version 4 of `library.db` (`koma-db`)
**Files:** `crates/koma-db/src/schema.rs`, new `crates/koma-db/tests/fixtures/library-v3.sql`, `crates/koma-db/src/databases/tests.rs`

- [x] First the fixture of version 3, from the merged `main`, with a matched film, a film in review and one in the state `none`, an "other" video, a show in review with an episode without a season, and jobs of all three kinds, one with attempts and a time.
- [x] The fourth entry. The order matters (What Was Checked):

```sql
-- enriched is when the details of an item were last saved, in milliseconds since 1970; NULL when they never were.
ALTER TABLE items ADD COLUMN enriched INTEGER;
-- A CHECK cannot be changed, so the table is made anew. Its triggers go first, or the renaming fails.
DROP TRIGGER jobs_file_dropped;
DROP TRIGGER jobs_item_dropped;
DROP TRIGGER jobs_file_changed;
CREATE TABLE new_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL CHECK (kind IN ('fingerprint', 'probe', 'match', 'enrich')),
    target INTEGER NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    not_before INTEGER NOT NULL DEFAULT 0,
    UNIQUE (kind, target)
) STRICT;
INSERT INTO new_jobs SELECT id, kind, target, priority, attempts, not_before FROM jobs;
DROP TABLE jobs;
ALTER TABLE new_jobs RENAME TO jobs;
CREATE INDEX jobs_order ON jobs (priority DESC, id);
-- jobs_file_dropped and jobs_file_changed as in version 1, word for word.
CREATE TRIGGER jobs_item_dropped AFTER DELETE ON items BEGIN
    DELETE FROM jobs WHERE kind IN ('match', 'enrich') AND target = old.id;
END;
-- An episode or other video always gets its details, a film or show only with a match or when it is kept. A job that waits after
-- a failure starts anew, because it is about something else. Below matching, so that the match comes first.
CREATE TRIGGER enrich_added AFTER INSERT ON items
WHEN new.kind IN ('episode', 'other') OR new.state IN ('found', 'chosen') BEGIN
    INSERT INTO jobs (kind, target, priority) VALUES ('enrich', new.id, -10)
    ON CONFLICT (kind, target) DO UPDATE SET attempts = 0, not_before = 0;
END;
CREATE TRIGGER enrich_changed AFTER UPDATE OF key, state ON items
WHEN (new.kind IN ('episode', 'other') OR new.state IN ('found', 'chosen'))
    AND (old.key IS NOT new.key OR (old.state IN ('none', 'review') AND new.state IN ('found', 'chosen'))) BEGIN
    INSERT INTO jobs (kind, target, priority) VALUES ('enrich', new.id, -10)
    ON CONFLICT (kind, target) DO UPDATE SET attempts = 0, not_before = 0;
END;
INSERT INTO jobs (kind, target, priority) SELECT 'enrich', id, -10 FROM items
WHERE kind IN ('episode', 'other') OR state IN ('found', 'chosen');
```

- [x] `databases/tests.rs`: `LATER`, the number of the refused newer version, and the test that opens the new fixture.

**Tests:** `version_3_keeps_its_jobs` (every column, and the next id goes on), `version_4_queues_what_has_no_details_yet` (the matched film, the "other" video and the episode; not the show and the films in `review` and `none`), `old_jobs_still_go_with_their_file_and_item`, `a_changed_file_still_starts_its_jobs_anew`, and one for each case of D8 through the public calls: `a_match_queues_the_details`, `another_match_queues_them_again`, `keeping_the_name_queues_them`, `a_film_without_a_match_queues_nothing` (scanned, sent to review, taken back), `every_new_episode_queues_its_details` (its show in each of the four states, and without a season), `an_episode_that_is_split_off_queues_its_details` (by `unmatch`, state `none`, and by a choice), `episodes_of_a_show_that_is_taken_back_queue_theirs`, `details_wait_behind_matches`, `choosing_what_was_found_queues_nothing`, `a_waiting_job_starts_anew_with_another_match`.

**Verify:** `cargo test -p koma-db`

### Task 10: Reading and Saving (`koma-core`, `koma-db`)
**Files:** `crates/koma-core/src/jobs.rs`, `crates/koma-db/src/jobs.rs`, `library.rs`, the test files

- [x] `JobKind::Enrich` and `JobTarget::Enrich(ItemId)` ("Fetch the details and pictures of an item"). `job_priority::DETAILS` is -10; a test compares it with what the triggers write. `next_job` takes a fifth flag for the kind; `target_parts` and `read_job` get their arms, `match` stays the last one in `read_job`.
- [x] In `JobStore` and `Databases`:

```rust
/// What the enrichment needs to know about an item. Its `Debug` shows no key and no path.
#[derive(Clone, PartialEq, Eq)]
pub struct DetailsItem {
    pub id: ItemId,
    pub kind: MatchItemKind,
    pub key: Option<ItemKey>,
    pub state: MatchState,
    /// Its files that are there, the first version first; of a show those of its episodes.
    pub files: Vec<VPath>,
    /// When details were last saved.
    pub saved: Option<SystemTime>,
}
fn details_item(&self, item: ItemId) -> Result<Option<DetailsItem>, StoreError>;
/// Whether `folder` or a folder below it holds a file of another item (D17).
fn folder_is_shared(&self, item: ItemId, folder: &VPath) -> Result<bool, StoreError>;
```

```sql
SELECT f.source, f.path FROM items i JOIN item_files l ON l.item = i.id JOIN files f ON f.id = l.file
WHERE (i.id = ?1 OR i.show = ?1) AND f.gone IS NULL
GROUP BY f.id ORDER BY min(l.version), min(l.part), f.path
```

  Both reads happen under one lock. The kind is read as in `match_item`; share that code.
- [x] `folder_is_shared`. `?3` is the path of the folder with a `/` behind it and `?4` the same with a `0`, the next character after `/`; for the root of a source they are empty and `U+10FFFF`. The range uses the index on `files`, which `LIKE` would not.

```sql
SELECT EXISTS (
    SELECT 1 FROM files f JOIN item_files l ON l.file = f.id JOIN items i ON i.id = l.item
    WHERE f.source = ?2 AND f.path >= ?3 AND f.path < ?4 AND f.gone IS NULL AND ifnull(i.show, i.id) <> ?1
    AND NOT (i.kind = 'film' AND EXISTS (
        SELECT 1 FROM item_files m JOIN files n ON n.id = m.file
        WHERE m.item = ?1 AND n.name_title = f.name_title AND n.name_year IS f.name_year)))
```
- [x] In `JobWrite` and `LibraryBatch` (D13):

```rust
/// Saves the details of `item` if its key is still `key`, and notes the time. Tells whether it was.
fn save_details(&self, item: ItemId, key: Option<&ItemKey>, metadata: &ItemMetadata) -> Result<bool, StoreError>;
```

  `UPDATE items SET enriched = ?3 WHERE id = ?1 AND key IS ?2`, then `save_metadata`. `forget_details` also sets `enriched` to `NULL`.
- [x] `pub fn queue_old_details(&self, now: SystemTime) -> Result<(), DbError>` of `Databases` queues what D2 and D32 name. A job that is there keeps its backoff. It is not a part of `clean_up`, which runs only after a complete listing: with a source that stays away, old details would never be asked for again. A title without a match is not queued, because only its files know something about it (D26).

```sql
-- ?1 is now, ?2 is 150 days before it, ?3 is 7 days before it and ?4 one day after it, in milliseconds.
INSERT INTO jobs (kind, target, priority)
SELECT 'enrich', id, -10 FROM items
WHERE key GLOB 'tmdb:*' AND (
    enriched < ?2 OR enriched > ?4
    OR (enriched < ?3 AND (
        overview IS NULL
        OR iif(kind = 'episode', backdrop_hash, poster_hash) IS NULL
        OR released > date(?1 / 1000, 'unixepoch', '-30 days'))))
ON CONFLICT (kind, target) DO NOTHING
```

  The times come from the constants of Task 1.

**Tests:** `enrich_jobs_are_read_only_when_wanted`, `an_item_gives_its_files_in_order`, `a_show_gives_the_files_of_its_episodes`, `missing_files_are_left_out`, `a_double_episode_gives_its_file_once`, `details_are_saved_with_their_time`, `details_of_another_match_are_not_saved` (also a key that is `NULL` on one side), `forgotten_details_have_no_time`, `old_details_are_queued_and_new_ones_are_not`, `incomplete_details_are_queued_after_a_week` (no overview; a film without a poster; an episode without a still; one second before and at the limit), `a_recent_or_coming_release_is_queued_after_a_week`, `details_from_the_future_are_queued` (one day ahead is not), `a_kept_title_is_never_queued_by_its_age`, `a_waiting_refresh_keeps_its_backoff`, `two_versions_of_one_film_do_not_share_a_folder` (they are two items; another year does), `a_folder_with_another_title_below_it_is_shared`, `the_root_of_a_source_is_shared_by_two_titles`, `a_folder_with_a_similar_name_does_not_count` (`Glass` and `Glasses`), `files_that_are_gone_do_not_share`. Lines in `CHANGES` and `QUESTIONS`.

**Verify:** `cargo test -p koma-db -p koma-core --all-features`

### Task 11: The Files Beside a Video (`koma-library`)
**Files:** `crates/koma-artwork/src/local.rs` moves to `crates/koma-library/src/local.rs` (`git mv`, so that an unchanged line is no new mutant), new `crates/koma-library/src/beside.rs`, `name.rs`, both `lib.rs`

- [x] The recognised names move because they are names, like those in `name.rs`, and `koma-library` may not depend on `koma-artwork`. `find_local_artwork` goes; `beside.rs` takes its place.
- [x] `name.rs`: `pub(crate) fn is_season_folder(name: &str) -> bool` beside `is_part_folder`.
- [x] `beside.rs`:

```rust
/// What lies beside the video of an item.
#[derive(Default)]
pub(crate) struct Beside {
    pub(crate) nfo: Option<VPath>,
    pub(crate) poster: Option<VPath>,
    pub(crate) backdrop: Option<VPath>,
    pub(crate) logo: Option<VPath>,
}
/// Why nothing can be said about the files now.
pub(crate) enum LookError {
    /// The source is not there (D28).
    Away,
    Interrupted,
    Store(StoreError),
}
pub(crate) fn look(store: &dyn JobStore, source: SourceLookup<'_>, item: &DetailsItem) -> Result<Beside, LookError>;
/// The content of a small file; `None` when it is larger than `limit` or cannot be read.
pub(crate) fn read_small(source: SourceLookup<'_>, path: &VPath, limit: usize, interrupt: &Interrupt) -> Result<Option<Vec<u8>>, LookError>;
```

- [x] `SourceLookup` is the type of `JobServices::source`. The folders are those of the files, in their order, each once: for a film go up while the name is that of a part, for a show while it is that of a season or part. An item without files has nothing beside it and needs no source.
- [x] D28 for each folder: no source, `Unavailable`, `TimedOut` and `NotFound` mean away. So does a listing that lacks the next part of the path to the item's own file, which is what an empty mount point gives. Any other error is a folder with nothing in it. The files are away when every folder is; otherwise the folders that are there count, and for each role the first folder that has it wins. A show on two drives then lacks what lies on the drive that is away until its next refresh **[Call]**; waiting for both could leave it without details for ever.
- [x] Names without the video in them count only for a film or show and only when `folder_is_shared` says no (D17); ask only when the listing has such a name. Episodes and other videos never use a name without their video in it.
- [x] Only entries of the kind `File` count. For one role a name with the video in it comes before one without, then the alphabet decides. `Thumb` is the backdrop when there is no other.
- [x] `read_small` refuses by `size()` first and again while reading, because a stream need not know its size. `Unavailable` and `TimedOut` are `Away`, `Interrupted` stays; every other error is `None` (D28).

**Tests:** `a_film_takes_the_nfo_with_its_name_first`, `names_match_in_any_case`, `a_shared_folder_gives_only_files_with_the_name`, `an_extra_does_not_make_a_folder_shared`, `movie_nfo_serves_two_versions_of_a_film` (before and after they are one item), `a_library_folder_without_videos_gives_no_poster`, `a_film_on_two_discs_looks_above_them`, `a_show_looks_above_its_seasons`, `a_show_without_season_folders_looks_in_its_own`, `a_show_at_the_root_of_a_source`, `a_show_in_two_folders_uses_both`, `one_of_two_folders_is_away`, `an_episode_takes_its_thumb`, `an_episode_never_takes_the_poster_of_the_folder`, `a_folder_named_like_a_picture_is_none`, `a_large_file_is_refused` (with and without a known size), `short_reads_are_joined`, `an_unreadable_folder_has_nothing_beside`, `an_unreadable_file_is_none`, `a_missing_folder_is_away`, `an_empty_mount_point_is_away` (the root is listed, the file is not in it), `each_error_has_its_meaning` (a table of every `SourceError` for folder and file).

**Verify:** `cargo test -p koma-library`

### Task 12: The NFO File Decides the Match (`koma-library`)
**Files:** `crates/koma-library/src/jobs.rs`, `jobs/tests.rs`

- [x] `JobServices` gets one field; without it everything stays as it is today:

```rust
/// What the enrichment needs. Without it, enrichment jobs stay queued and matching ignores NFO files.
pub enrich: Option<EnrichServices<'a>>,

#[derive(Clone, Copy)]
pub struct EnrichServices<'a> {
    pub details: &'a dyn DetailsSource,
    pub pictures: &'a dyn PictureStore,
}
```

- [x] `run_match` for films and shows, before the search: `details_item`, `look`, `read_small` (1 MiB), `hint` (D14). `Away` defers the job: a search without the NFO file could find another title, and nothing would ask again. An NFO file or folder that cannot be read counts as none (D28), and the search goes on. An error of `hint` is treated as one of `search`.
- [x] A key in the hint is accepted at once. Otherwise search with the title and year of the hint and give the same to `score::decide`. When that is not accepted, or there is no title in the hint, do it with those of the item; skip this when both are the same. Only the last answer can send the title to review. What follows `Decision::Accepted` becomes a function `accept` for both.
- [x] Nothing is queued here for the details: the triggers do it (D8), and a title in review has none (D10).

**Tests:** `an_nfo_id_matches_without_a_search`, `an_nfo_id_of_a_show_matches_its_episodes`, `a_title_in_an_nfo_is_searched_first`, `the_file_name_is_tried_when_the_nfo_title_finds_nothing`, `equal_titles_are_searched_once`, `an_unreadable_nfo_does_not_stop_the_match` (file, folder and broken XML), `a_choice_of_the_user_stays_above_the_nfo`, `a_source_that_is_away_defers_the_match` (also an empty mount point), `a_failed_lookup_defers_the_match`, `an_interrupt_leaves_the_match_ready` (in each step), `a_title_in_review_keeps_the_name_of_its_file` (its NFO file has another title and a poster lies beside it), `without_enrichment_matching_reads_no_file`. Every store call fails once.

**Verify:** `cargo test -p koma-library`

- [x] Count the mutants (Global Constraints).

### Task 13: The Job (`koma-library`)
**Files:** new `crates/koma-library/src/enrich.rs`, `jobs.rs`, `lib.rs`

- [x] `run_next_job` asks for `JobKind::Enrich` only when `enrich` is there and nothing plays (D12), and checks both again for the job it gets, as for probes.
- [x] `fresh` below means: details were saved, less than `KEEP_DETAILS_FOR` ago and not more than `CLOCK_TOLERANCE` in the future (D32).
- [x] `run_enrich`:
  1. `details_item`; an item that is gone completes the job, and so does a film or show in the state `none` or `review` (D10).
  2. `look` and read the NFO file. An unreadable file is none (D28). `Away` (D29): without a `tmdb:` key defer. With one defer too, unless details were saved and are no longer `fresh`; then go on without the files and note that the job has to come back.
  3. Ask `details` with `key.tmdb()` and `chosen` from the state. On `Interrupted` stop and leave the job ready. On another error defer when the details are `fresh`; otherwise ask again with `local_only`, go on, and note that the job has to come back (D11).
  4. Pictures in the order poster, backdrop, logo, photos. A local file first (at most 32 MiB); one that cannot be read is none, and `Away` here is treated as in step 2. Then up to 3 addresses. `Unusable` tries the next one. `Unavailable` goes to the next address too, because it may be at the other host, and when none works, notes that the job has to come back, but only while `job.attempts` is below 8 (D30). A photo has one address.
  5. Fill the keys, `blurhash` and `wash_rgb` (D23).
  6. When the job has to come back only because of a picture and the details are `fresh`, defer without saving. Otherwise, in one transaction, `save_details` with the key of step 1, then `complete_job`, or `fail_job` with the backoff when the job has to come back. When the key was another one, do neither and return `StepOutcome::Deferred`: the job is still in the queue and looks at the new match (D13).
- [x] The first save of a title without some of its pictures makes its details `fresh`, so the tries after it write nothing until all pictures are there or the eighth has failed.

**Tests:** `a_matched_film_gets_details_and_pictures`, `a_kept_title_uses_only_its_files`, `a_film_in_review_gets_nothing` (nor one in the state `none`), `an_episode_of_a_show_in_review_uses_its_files`, `an_episode_without_a_season_uses_its_files`, `an_other_video_uses_its_nfo`, `a_still_becomes_the_backdrop`, `local_pictures_come_first`, `a_broken_local_picture_falls_back` (also one that cannot be read), `an_unreadable_nfo_or_folder_does_not_stop_the_job`, `the_fourth_address_is_not_tried`, `offline_saves_the_local_part_once`, `offline_keeps_good_details`, `details_of_180_days_do_not_survive_offline` (one second before and at the limit), `a_missing_picture_is_saved_without_and_tried_again`, `after_eight_tries_a_title_stays_without_the_picture` (the seventh and the eighth), `a_refresh_keeps_the_old_picture_until_then`, `the_other_host_is_asked_when_one_is_silent`, `a_match_that_changed_meanwhile_is_not_overwritten` (the fake changes the key while it is asked; the job is still queued and runs again), `an_item_that_went_away_meanwhile`, `a_source_that_is_away_defers` (also an empty mount point), `after_180_days_a_matched_title_goes_on_without_its_source` (saved, and the job is still queued), `when_the_drive_is_back_its_details_return` (the NFO text and the local poster), `a_kept_title_waits_for_its_source_for_ever` (200 days; its text and its poster in the store are still there), `details_from_the_future_are_old`, `an_nfo_with_only_an_imdb_id_does_not_undo_fix_match` (online and offline), `nothing_is_fetched_while_a_video_plays`, `an_interrupt_in_each_step_leaves_the_job_ready`, `placeholder_and_colour_fall_back`. Every store call fails once.

**Verify:** `cargo test -p koma-library`

### Task 14: The Whole Way, Documents and Gate of 5c
**Files:** new `crates/koma-metadata/tests/enrichment.rs`, `crates/koma-metadata/Cargo.toml` (dev-dependencies), documents

- [x] One test with the real `Databases`, `scan_source`, `run_ready_jobs`, `TmdbClient`, `FanartClient`, `Catalogue`, `Pictures` and `DiskCache`, a `MemorySource` and a `FakeHttpClient`: a film with an NFO file, a film without one, a film that nothing finds, and a show with two episodes are scanned and run until idle. Check the cards, the details, the credits with photos, that every key has a file in the store, that the season was asked for once, and that the film that nothing finds has the name of its file and no poster. A second run sends no request. A second test uses real folders in a temporary directory through `koma-sources`, if that crate can be a dev-dependency there without FFmpeg: the folder of a film is emptied and then removed, and its job waits both times. The test lives in `koma-metadata`, which already uses `koma-library` in its tests and needs no FFmpeg; `koma-db`, `koma-artwork` and `tempfile` are dev-dependencies there. `koma-app` starts no job yet (pull request 7).
- [x] Measure and write into [performance](../../testing/performance.md): listing a folder with 1,000 videos through `koma-sources`, which a film in a flat folder costs twice (match and details), and one write into a store of 30,000 files. Above 100 ms for the listing on a local disk, a finding for pull request 7 goes into the progress file.
- [x] READMEs of `koma-db` (version 4, the triggers, "the details of an item belong to its key"), `koma-library`, `koma-core` and `koma-artwork`. A dated note at the top of the [tables of library.db](../specs/2026-12-24-library-db-tables-design.md). The [step 11 design](../specs/2026-12-28-step11-app-integration-design.md): in section 5 the gaps of `koma-library` and the store of `koma-artwork` are closed.
- [x] `docs/architecture/overview.md`, `docs/roadmap.md`, `docs/progress.md`: remove the two findings for pull request 5, add the limits of D10, D17, D21, D24 and D26, the one of ADR-0026 (a local poster of more than 32 MiB when decoded, about 8 million pixels, is not used) and the notes below.
- [x] By hand: break each SQL condition and trigger once (Global Constraints).
- [ ] `cargo mutants --list --in-diff` on the diff to `main`; then `cargo xtask windows --base origin/main`, `cargo xtask macos` and `cargo xtask ci --base origin/main`. No GPU window is opened.

## Notes for Later Pull Requests
| For | Note |
|---|---|
| 6 | `DiskCache::get_named` gives the original bytes for a key. When there is none, queue `JobTarget::Enrich(item)` with `VISIBLE` (D5), and only once for each item and start, or an address that is gone for good would be asked for again and again. All users of the store share clones of one `DiskCache` (D27). |
| 7 | Start the job thread with `search` and `enrich` always set, also without a key or offline: the clients answer "unavailable", and the NFO files are still used. One `DiskCache` for JSON, another in the folder `artwork` with `STORE_BYTES`. Five minutes after the start and then once a day call `queue_old_details` and then `sweep` on both, not earlier because of a clock that is set late (ADR-0071). Without these calls D2 does not hold: the job thread does not start without them (merge condition). |
| 7 | A provider whose API cannot be reached costs each match and each enrichment up to four attempts of 10 seconds; D30 covers only the picture hosts. The job thread should leave both kinds alone for a few minutes after such an answer. |
| 7 | New and changed NFO and picture files (D26): the scanner already lists every folder with times. Queue `Enrich` for the items with a file in a folder whose NFO or picture file is newer than `items.enriched`; an item in the state `none` or `review` needs its match again too. |
| 7, 12, 13 | "Refresh metadata" queues `Enrich` again. The JSON cache answers for 24 hours, so it has to be cleared first if the user wants what is new at the provider. |
| 7 | A source that comes back should reset the waiting time of the jobs of its files and items, or they wait for up to an hour. |
| 12, 13 | The billing block starts with a company ("A … picture", UI spec 2.6). No table stores one, and no plan so far fetches it: leave the line out, or add a column and `production_companies` of TMDB. |
| 12, 13 | Creators of a show are stored as writers (D21). For "Created by" as in the mock-up, the UI spec needs the text first, and `credits` a role. |
| 14 | An NFO file that names another title is ignored after Fix match (D15), so its own title and text are gone from the page as well; that is intended. |
| 14 | `set_match` and `keep_name` queue the details by themselves; raise the priority to `VISIBLE` afterwards. A running job cannot write to the new match (D13). |
| 15 | Offline mode needs nothing here: the clients refuse, and the jobs wait. After 180 days offline only local details are left (ADR-0071); the page about offline mode should say so. |
| 20 | Another metadata language has to queue every item again. The genres change with it: store TMDB's genre ids then, in a new version of `library.db` (D24). "Clear cache" calls `DiskCache::clear` on both folders; the pictures come back as in D5. |
| 20 | The page About has to show TMDB's logo and notice before a release (terms, section 3). The notice in the terms is now "This [website, program, service, application, product] uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB." (read 2026-12-29). `TMDB_ATTRIBUTION` in `koma-metadata` still has the older words "This product uses the TMDB API but is not endorsed or certified by TMDB."; change it with its test. |
