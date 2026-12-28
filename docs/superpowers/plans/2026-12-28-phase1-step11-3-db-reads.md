# Phase 1 Step 11, Pull Request 3: Database Reads Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to
> implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the screens of step 11 every read they lack in `koma-db`: the rest of `Card`, orders by rating and length, filters by genre and favourite, the list of other videos, the next episode, Continue watching with the next episode, the hero, and the genres. Measure all of it at 10,000 and 50,000 items.

**Architecture:** `titles()` stays one statement over one covering index per order and gives ids only. What a card shows is read by `cards()` for the few items near the visible part. The one value that an order needs and that lies in another table, the playing time, is stored in `items.length` and kept right by triggers, as the table `search` is. That column and the new indexes are the first numbered migration, version 2 of `library.db`. `user.db` does not change.

**Tech Stack:** Rust, edition 2024; `rusqlite` 0.44.0 with bundled SQLite. No new dependency.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.1, 5, 6, 7 and 9 (decisions 3, 4, 6 and 7), [queries design](../specs/2026-12-24-library-queries-design.md), [UI spec](../../design/ui-spec.md) sections 2.1 to 2.7 and 2.9, [ADR-0027](../../adr/0027-data-lifecycle.md), [ADR-0062](../../adr/0062-item-keys-and-file-identity.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [budgets](../../testing/performance.md#budgets)

**Branch:** `feat/db-reads-step11` from `main` (`ca1ad50`).

## Global Constraints
- Version 1 of both files is frozen: no character of `CURRENT.library[0]` or `CURRENT.user[0]` changes. `CURRENT.user` keeps one entry.
- `koma-db` and `koma-core` get no `unsafe`. No `unwrap`, `expect`, `panic!` or `println!` outside tests and the example.
- No title, path, key or genre in an error or a `Debug` output (ADR-0028).
- Every question goes through `with_hidden` or `read`, and leaves out what `temp.hidden` holds. Exceptions are named below.
- 100 % of lines and regions. A `?` or a closure that no test makes fail is a missed region: chain statements with `and_then` as the module does, or let a test deny that statement through the authorizer.
- The mutation gate does not change SQL. For every condition, order term and trigger in this plan, remove or flip it once by hand and see a test fail (README of `koma-db`). Say in the pull request that this was done.
- Budgets: list or row p95 at most 10 ms with 10,000 items and 30 ms with 50,000; search p95 at most 50 ms with 50,000.
- At most 250 mutants (`cargo mutants --list --in-diff`). Expected: 40 to 70. No split is planned; if it is needed, tasks 1 to 4 are one pull request and tasks 5 to 7 the next.
- Commits follow AGENTS.md section 6.

## Decisions
The specification leaves these open. All are **[Call]**; tasks refer to them by number.

| # | Decision | Reason |
|---|---|---|
| D1 | The playing time is a stored column, `items.length` in nanoseconds: the probed durations of all parts of the item's first version, else `runtime_secs` of the metadata, else NULL. NULL also when a part of that version has no duration and there is no `runtime_secs`. Always NULL for a show. A sum is cut off at 9 × 10^18 ns. | Reading it from `files` inside `titles()` took 69 ms at p95 with 50,000 items in a trial, against a budget of 30 ms. The file's own duration comes first because the position is a time in the file, and it exists offline. |
| D2 | The first version is the one with the lowest number, also when its files are gone or left out. | Triggers in `library.db` cannot see which folders `user.db` leaves out. Versions of one film differ little in length. |
| D3 | Triggers keep the column, not Rust code. | A dozen writes move files between items. The table `search` sets the precedent. |
| D4 | Order by length: longest first. Shows are ordered by seasons, then episodes, most first. Titles without a length come after those with one. | The list shows "2 seasons" where a film has its length (mock-up, `fmtLen`), no provider gives a show a running time (`ShowMetadata` has none), and a list has to look sorted by what it shows. |
| D5 | Order by rating: highest first, then by title; titles without a rating last. | The same rule as for a missing year. The row Top rated can stop at the first card without a rating. |
| D6 | Other videos are a call of their own, `other_videos()`, by title. `TitleKind` gets no third value. | Both users of `TitleKind`, the pages Films and Shows, would have to handle a value they never show. No screen filters or sorts other videos. |
| D7 | Continue watching has one card for each show. The episode that was played last decides: it is shown when it has a position; when it is watched, the next unwatched episode is shown; when it is neither, the show is not in the row. If it is a finished special without an unwatched special after it, the regular episode that was played last decides in the same way. | Decision 4 of the design. The mock-up has one card for each show. The third case makes "Remove from Continue watching" work with `set_position(key, MediaTime::ZERO, now)` on either kind of card, without a new column. A finished special must not take a half-watched show out of the row. |
| D8 | An episode that was watched and then deleted still decides what comes next. One with a position whose file is gone does not count. | People delete what they have seen. The state stays for 30 days (ADR-0027). |
| D9 | "Next" goes by season and number. A special never follows a regular episode, and only a special follows a special. A copy with the same number is not next, nor an episode whose first version has a file of the first version of this one. | A show would otherwise stay in the row for specials nobody asked for, and a double episode would be followed by itself. |
| D10 | The hero takes titles in progress from Continue watching, a show for its episode, then unwatched titles, added last first. Both need a backdrop. | Decision 3 of the design. It names the backdrop for the second group; its reason, "without a backdrop the hero is empty", holds for both. A title without one is still in Continue watching right below. |
| D11 | `Card` also gets the backdrop, which section 5 of the design does not list. An episode without a backdrop or wash colour of its own has that of its show. | Continue watching shows stills, and up to 60 calls of `item_details` for a row are the wrong way to get them. |
| D12 | `genres(kind)` gives the names in alphabetical order, each with the title added last that has a backdrop, and of several the one with the highest id. | One call serves the menu Genre and the row Genres. A scan gives all its titles the same time (`scan_source` takes one `now`), so after the first scan ties are the rule and the picture must not change by chance. The order of the signs is not specified. |
| D13 | `items_by_show` is replaced by the covering index `episodes_by_show (show, season, episode, key)`. | It holds all that the progress of a show needs. In the trial it took a third off the filtered show grids, until now the slowest lists. |

## What was tried
Candidate statements ran on 2026-12-28 on a synthetic library made like that of the example `measure`, with SQLite 3.46.1 from Python, 60 runs each, on the Linux development laptop. The numbers only choose between designs; Task 7 measures the real code with the bundled SQLite.

| Question, 50,000 items (p50 / p95, ms) | Version 1 | Version 2 |
|---|---|---|
| Films by rating, all | 24.3 / 25.7 | 8.7 / 9.0 |
| Row Top rated, ids | 12.2 / 13.1 | 0.04 / 0.04 |
| Films by length, all | 65.8 / 69.1 | 13.3 / 14.1 |
| Shows by title, in progress | 19.6 / 21.1 | 12.7 / 13.6 |
| Continue watching as it is today, with its cards ([measured 2026-12-25](../../testing/performance.md#library-queries-with-cached-hidden-sets-2026-12-25), real code) | 0.26 / 0.28 | – |
| Continue watching with the next episode, ids | 28.6 / 31.8 | 17.1 / 19.0 |
| Hero | not tried | 18.0 / 20.0 |
| Genres of films | 64.6 / 69.0 (one search per genre) | 25.6 / 27.4 (one pass, then a lookup) |
| Films and shows by length, all | not tried | 22.9 / 25.2 |
| Films and shows by length, unwatched | not tried | 31.4 / 34.1 |
| Films and shows by title, unwatched | not tried | 31.9 / 33.7 |
| Other videos | 6.9 / 7.7 | 0.05 / 0.06 |

The migration took 0.26 s for 50,000 items. With 10,000 items, Continue watching took 4.2 ms and the hero 4.4 ms at p95.

**Closest to the budget** are the genres of films and Continue watching. The row pays for the next episode: it has to look at the last played episode of every show, where today it reads one small index.

The last two rows of the table are over 30 ms. They ask for films and shows together, filtered by progress and without a limit. No screen does that: the pages hold one kind, and the mixed rows of Home have a limit. The order by title shows that this does not come from the length.

## Review Focus
1. **Frozen version 1:** the text of version 1 is unchanged, and a filled version 1 file comes through the migration with everything it held.
2. **The length stays right:** after a probe, a failed probe, a changed file, a moved file, a merged or split item, a deleted part and new metadata, `items.length` equals the view `item_lengths`.
3. **Rescans stay cheap:** `save_file` names `duration` in its `UPDATE` each time, so the trigger needs its `WHEN`, or each listing recomputes every item.
4. **Continue watching:** all cases of D7 to D9, above all removing a card, a finished special and a double episode.
5. **Plans:** every order of `titles()` reads a covering index and none reads `files`.
6. **Privacy:** the `Debug` of `TitleQuery`, `Genre`, `Card` and `ItemFile` shows no genre, title, hash or path.

---

### Task 1: Core Types (`koma-core`)
**Files:** `crates/koma-core/src/library.rs`, `crates/koma-core/src/lib.rs` (re-export `Genre`), `crates/koma-core/README.md`

- [ ] Add to `Card`, each documented:
  ```rust
  pub poster: Option<String>,
  pub backdrop: Option<String>,   // an episode without one has its show's (D11)
  pub blurhash: Option<String>,
  pub wash: Option<[u8; 3]>,      // sRGB; as for backdrop
  pub length: Option<MediaTime>,  // D1; None for a show
  pub rating_tenths: Option<u8>,
  pub genres: Vec<String>,        // by name; an episode has only its own
  ```
  The `Debug` of `Card` stays as it is and shows only the id.
- [ ] Add `pub id: FileId` as the first field of `ItemFile`, and to its `Debug`.
- [ ] `TitleOrder`: add `Rating` and `Length`; derive `Default` with `#[default] Added`.
- [ ] `TitleQuery`: add `pub genre: Option<String>` (the exact name, as `genres` gives it) and `pub favourite: bool` (only favourites when true). Derive `Clone, Default, PartialEq, Eq`; `Copy` goes, because of the genre. Write `Debug` by hand with `has_genre` in place of the genre.
- [ ] Add `pub struct Genre { pub name: String, pub title: Option<ItemId> }`, deriving `Clone, PartialEq, Eq`; its `Debug` shows only `title`.
- [ ] Do not touch `LibraryStore` or `LibraryWrite`: the scanner needs none of this.

**Tests** in the module `tests` of `library.rs`:
- extend `debug_output_of_a_file_holds_no_path`: `ItemFile { id: FileId(3), version: 2, part: 1, size: 5, .. }`;
- extend `debug_output_of_a_card_holds_no_title` with every new field filled; the text stays `Card { id: ItemId(4), .. }`;
- `debug_output_of_a_query_holds_no_genre`: contains `has_genre: true`, not the genre;
- `debug_output_of_a_genre_holds_no_name`;
- `a_query_asks_for_everything_by_default`: no kind, progress, genre or limit, `favourite` false, order `Added`.

**Verify:** `cargo test -p koma-core`

### Task 2: Version 2 of `library.db` (`koma-db`)
**Files:** `crates/koma-db/src/schema.rs`, `crates/koma-db/src/databases/tests.rs`, `crates/koma-db/src/library/tests.rs`, new `crates/koma-db/tests/fixtures/library-v1.sql`

- [ ] Write the fixture first: the text of version 1 of `library.db` copied from `schema.rs`, then `INSERT` statements, then `PRAGMA application_id = 1265593676; PRAGMA user_version = 1;` (`0x4B6F6D4C`, `sqlite::application_id`). Rows, all synthetic: a film with one probed file; a film in two probed parts; a film whose second part has no duration, with `runtime_secs`; a film with neither; an "other" video; a show with metadata, a regular episode and a special; genres; one file that is gone.
- [ ] Add the second entry of `CURRENT.library`:
  ```sql
  ALTER TABLE items ADD COLUMN length INTEGER CHECK (length IS NULL OR length > 0);
  CREATE VIEW item_lengths (item, length) AS SELECT i.id, ifnull(
      (SELECT CASE WHEN count(*) > 0 AND count(*) = count(duration)
              THEN CAST(min(total(duration), 9e18) AS INTEGER) END
          FROM item_files l JOIN files ON files.id = l.file
          WHERE l.item = i.id AND l.version = (SELECT min(version) FROM item_files o WHERE o.item = i.id)),
      i.runtime_secs * 1000000000) FROM items i;
  UPDATE items SET length = (SELECT length FROM item_lengths WHERE item = items.id) WHERE kind <> 'show';
  ```
  `sum()` would fail with an overflow, and with it the write that fired the trigger. `total()` gives 0 and not NULL without rows, hence the `count(*) > 0`; the `CHECK` would refuse the 0.

  Five triggers set `length` from the view in the same way:

  | Trigger | Fires | Items |
  |---|---|---|
  | `length_probed` | after `UPDATE OF duration ON files` when `old.duration IS NOT new.duration` | those of the file |
  | `length_runtime` | after `UPDATE OF runtime_secs ON items` when `old.runtime_secs IS NOT new.runtime_secs` | `new.id`, unless it is a show |
  | `length_part_added` | after `INSERT ON item_files` | `new.item` |
  | `length_part_changed` | after `UPDATE OF item, file, version ON item_files` | `old.item` and `new.item` |
  | `length_part_dropped` | after `DELETE ON item_files`, also by a cascade | `old.item` |

  and the indexes:
  ```sql
  CREATE INDEX titles_by_rating ON items (rating_tenths DESC, sort_title, id, kind, key) WHERE kind IN ('film', 'show');
  CREATE INDEX titles_by_length ON items (length DESC, sort_title, id, kind, key) WHERE kind IN ('film', 'show');
  CREATE INDEX others_by_title ON items (sort_title, id) WHERE kind = 'other';
  DROP INDEX items_by_show;
  CREATE INDEX episodes_by_show ON items (show, season, episode, key);
  ```
  `episodes_by_show` is not partial, so that the foreign key `items.show` can use it too. The comment of the entry says what `length` is and that a show has none.
- [ ] Adapt `databases/tests.rs`: `LATER.library` becomes `&[CURRENT.library[0], CURRENT.library[1], FILMS]`, and `a_newer_library_is_refused` expects `schema: 3`. `LATER.user` stays.

**Tests**
- `databases/tests.rs`, `version_1_of_the_library_is_what_was_released`: the fixture's rows of `sqlite_schema` equal those that `CURRENT.library[0]` makes, by name and `sql`. This guards the frozen text.
- `databases/tests.rs`, `a_library_of_version_1_is_brought_to_the_current_version`: open the folder once, close it, replace `library.db` by the fixture with the id of this `user.db` in `meta` (name `user`), open again. Assert `LibraryState::Kept`, `user_version` 2, the lengths of all rows (sum of two parts; runtime for the unknown part; NULL for neither and for the show), equal row counts of `items`, `files`, `item_files` and `item_genres`, a search that still finds a title, and no file in `backups`.
- `library/tests.rs`, `the_length_follows_the_files_and_the_metadata`: with a helper that compares `items.length` with `item_lengths` for all items that are no shows, after each of: `set_probe`, `set_probe_error`, `save_file` with another size, `save_metadata` with and without `runtime_secs`, a second part, a copy that joins as a second version, a move (`file_gone`, then `set_fingerprint` of the same content), a chosen file that gets other content (`leave_chosen`), and `clean_up` after 30 days. Assert the expected value too, not only that both agree.
- `library/tests.rs`, `two_huge_parts_do_not_overflow`: two parts, each probed with `MediaTime::from_nanos(i64::MAX)`, are stored without an error and give 9,000,000,000,000,000,000; an item that loses its last part falls back to `runtime_secs`, else NULL.
- `library/tests.rs`, `a_show_has_no_length`: `save_metadata` on a show with `runtime_secs` leaves NULL.
- `library/tests.rs`, `a_listing_without_changes_does_not_touch_the_length`: set `length` to another value through the connection, call `save_file` with the same `stat`, and see that value again (review focus 3).
- `whatever_statement_fails_nothing_is_half_done_and_it_can_be_done_again` passes unchanged: `dump()` reads `items` with its new column. If a change now passes the limit of 199 statements, raise the limit; do not shorten `CHANGES`.

**Verify:** `cargo test -p koma-db`

### Task 3: Cards and Files (`koma-db`)
**Files:** `crates/koma-db/src/queries.rs`, `crates/koma-db/src/queries/tests.rs`

- [ ] `cards(&self, items: &[ItemId])` keeps its signature. The present statement has 16 columns, the most that `rusqlite` converts into a tuple (`row.rs`, 0.44.0), so read the new fields with two more statements in the same `with_hidden`:
  1. the look: `poster_hash`, `ifnull(i.backdrop_hash, s.backdrop_hash)`, `blurhash`, `ifnull(i.wash_rgb, s.wash_rgb)`, `length`, `rating_tenths`, with the same `FROM`, join order and `ORDER BY wanted.key`, so that its rows pair with the cards one to one;
  2. the genres of all wanted items, by item and name, grouped in Rust. An item that is wanted twice gets them twice.
- [ ] The colour goes through `unpack_rgb`; the `CHECK` of the column allows no other value, so a colour that cannot be unpacked is `None` and no error.
- [ ] `item_files` also selects `files.id` and fills `ItemFile::id`.
- [ ] Update the documentation of both calls.

**Tests**
- extend `a_card_holds_what_is_stored`: a film with every field of `ItemMetadata` and a probe; one without any has `None` and no genres; genres come by name;
- `an_episode_borrows_the_backdrop_and_colour_of_its_show`: not the poster, `BlurHash`, rating or genres, and not when it has its own;
- `cards_that_are_asked_for_twice_are_whole`: `[film, show, film]` gives the same card twice, genres included;
- `a_card_needs_each_of_its_statements`: denying the columns `poster_hash` and then `genre` through the authorizer gives `DbError::Sqlite { file: DbFile::Library, code: 23 }`;
- extend `the_files_of_an_item_come_by_version_and_part` with the ids.

**Verify:** `cargo test -p koma-db queries`

### Task 4: Orders, Filters and Other Videos (`koma-db`)
**Files:** `crates/koma-db/src/queries.rs`, `crates/koma-db/src/queries/tests.rs`, and the callers `crates/koma-library/src/scan/tests.rs` (four), `crates/koma-ffmpeg/examples/scan.rs` (two), `crates/koma-db/examples/measure.rs`

- [ ] `pub fn titles(&self, query: &TitleQuery) -> Result<Vec<ItemId>, DbError>`. By reference, because `TitleQuery` is not `Copy` any more. Callers use `..TitleQuery::default()` where that is shorter.
- [ ] The macro `titles!` gets two conditions, before `seen!()`:
  ```sql
  AND (?4 IS NULL OR i.id IN (SELECT item FROM item_genres WHERE genre = ?4))
  AND (NOT ?5 OR EXISTS (SELECT 1 FROM user_state WHERE key = i.key AND favourite))
  ```
- [ ] Orders: `Rating` is `i.rating_tenths DESC, i.sort_title, i.id`. `Length` is `i.length DESC`, then for shows only (`CASE i.kind WHEN 'show' THEN … END DESC`) the number of seasons without specials and the number of episodes, both counted as in `cards`, then `i.sort_title, i.id` (D4).
- [ ] `pub fn other_videos(&self) -> Result<Vec<ItemId>, DbError>`: kind `other`, not hidden, by `sort_title, id`.

**Tests**
- extend `films_and_shows_come_in_every_order`: by rating with a tie and one without; by length with a film without one; shows by seasons, then episodes, with a special that does not count as a season; both kinds together put films with a length first;
- `a_genre_filters_films_and_shows`: exact name only; together with kind, progress and limit; an unknown genre gives nothing;
- `favourites_are_films_and_shows_with_the_mark`: a show by its own key; an episode's mark does not count for its show; a title without a key is none;
- `other_videos_come_by_title`: no film or episode, none that is gone or left out;
- extend `lists_come_from_indexes`: the two new orders start with `SCAN i USING COVERING INDEX titles_by_rating` and `titles_by_length`; `Rating` sorts nothing anew; `Length` may only sort the last terms (`USE TEMP B-TREE FOR LAST`); no plan contains `SCAN files`, `SEARCH files` or `SCAN item_genres`; other videos come from `others_by_title`; the progress of a show reads `episodes_by_show` as a covering index;
- `QUESTIONS` gets `other_videos`.

**Verify:** `cargo test -p koma-db -p koma-library`, `cargo build -p koma-db --examples`, and with `eval "$(cargo xtask ffmpeg env)"` also `cargo build -p koma-ffmpeg --example scan`

### Task 5: The Next Episode and Continue Watching (`koma-db`)
**Files:** `crates/koma-db/src/queries.rs`, `crates/koma-db/src/queries/tests.rs`

Three macros, used by all calls below so that they cannot differ:
- `last_played!($show, $only)`, where `$only` is empty or `AND e.season IS NOT 0` for regular episodes only: the episode `e` of a show with the latest `user_state.played`, without those that have a position and are hidden (D8); ties by season and number, specials last, then id. The order is written out, not left to the bare columns of `max()`, because the episodes of one file have the same time.
- `next_after!($condition)`: from episode `e`, the first `n` of the same show that is not hidden, with `(n.season IS 0) = (e.season IS 0)`, `(ifnull(n.season, -1), n.episode) > (ifnull(e.season, -1), e.episode)`, and without a shared file (D9): the files of the first version of `e` and of `n` are compared, the first being the lowest number as in D2. A shared file in a later version does not count; `ORDER BY n.season, n.episode, n.id LIMIT 1`. An episode without a season sorts before season 1, as in `episodes`.
- `goes_on!($show)`: for the last played `e` with the state `u`, `CASE WHEN u.position > 0 THEN e.id WHEN u.watched THEN` the next unwatched `END`. If `e` is a watched special and nothing is next, the same `CASE` for `last_played!` among the regular episodes, one level deep (D7). A special that was taken away has no position and is not watched, so it never gets there and the show leaves the row. `$show` is `i.id` or `?1`, never a column of `e`: the inner query has an `e` of its own.

- [ ] `continue_watching(&self, limit: u32) -> Result<Vec<ItemId>, DbError>` keeps its signature. Films and other videos with a position as now, but without episodes; and for each show `goes_on!("i.id")` with the time of its last played episode, also when that is a special and a regular episode is shown. Last played first, then by id. Write `i.kind IN ('film', 'show') AND i.kind = 'show'`, or SQLite cannot use a partial index and reads the whole table.
- [ ] `pub fn next_episode(&self, episode: ItemId) -> Result<Option<ItemId>, DbError>`: the next one in order, watched or not, for Up next in the player. `None` after the last, and for an item that is no episode.
- [ ] `pub fn episode_to_play(&self, show: ItemId) -> Result<Option<ItemId>, DbError>`: where Play goes on, for the hero and the page of a show. First `goes_on!("?1")`, then the first unwatched regular episode, then the first regular one, then the specials in the same way. `None` for a show without an episode to be seen.

**Tests.** A helper `finish(item, now)` does what the player will do: position zero at `now`, then `set_watched`.
- `after_an_episode_the_next_one_waits`: finished S1E1 gives S1E2; the end of a season gives the next season; after the last nothing;
- `a_watched_episode_is_passed_over`: S1E3 marked by hand, S1E2 finished, gives S2E1;
- `a_show_has_one_card`: two episodes with a position give the one played last;
- `taking_a_card_away_takes_the_show_away`: `set_position(ZERO)` on a begun episode, and on one that was only offered; playing another episode brings the show back;
- `an_offered_episode_can_be_brought_back`: S1E1 finished, the offered S1E2 taken away, then `set_position(key, MediaTime::ZERO, SystemTime::UNIX_EPOCH)` on S1E2: it is offered again;
- `specials_come_only_after_specials`;
- `a_finished_special_leaves_a_begun_show_in_the_row`: S1E2 has a position, then the last special is finished: S1E2 is shown, at the place of the special's time. With S1E2 finished instead, S1E3 is shown. With another unwatched special, that one is;
- `a_special_that_is_taken_away_takes_the_show_away`: the same show, but the special ends with position zero and not watched: no card;
- `both_episodes_of_one_file_are_over_together`: with a shared fingerprint key, and with two keys after a match. With two keys, mark both items of the file as watched and assert that the row and `episode_to_play` give S1E3, and that the card of the show counts 2 watched episodes and is `Progress::InProgress`; `two_episodes_of_one_file_are_watched_as_one` stays unchanged;
- `a_shared_file_in_a_later_version_does_not_hide_the_next_episode`: S1E1 and S1E2 each have a file of their own as version 1 and one double file as version 2; S1E1 finished gives S1E2, in the row and from `next_episode`;
- `a_copy_with_the_same_number_is_not_next`;
- `a_deleted_episode_still_tells_what_comes_next`: finished and gone gives the next one; begun and gone falls back to the one played before;
- `episodes_without_seasons_follow_their_numbers`;
- `marking_by_hand_brings_no_show_into_the_row`: `set_watched` alone stores no time, so the row stays empty while `episode_to_play` gives the next one;
- `what_was_played_last_comes_first` and `what_is_gone_or_left_out_is_not_seen` stay unchanged and pass;
- `the_next_episode_in_the_player_may_be_watched`;
- `a_show_is_played_from_where_the_user_is`: new, begun, half watched by hand, all watched, only specials, hidden;
- `QUESTIONS` gets both new calls.

**Verify:** `cargo test -p koma-db queries`

### Task 6: Hero and Genres (`koma-db`)
**Files:** `crates/koma-db/src/queries.rs`, `crates/koma-db/src/queries/tests.rs`

- [ ] `pub fn featured(&self, limit: u32) -> Result<Vec<ItemId>, DbError>`: ids of films and shows, no episodes and no other videos (D10). One statement: the rows of Continue watching with `ifnull(c.show, c.id)` as the title, then unwatched titles by `added DESC, id DESC`; both with `backdrop_hash IS NOT NULL`. A title comes once. That can happen when the only watched episode of a show is deleted: the show counts as unwatched and still goes on. The second part reads `?1` rows, which is enough.
- [ ] `pub fn genres(&self, kind: TitleKind) -> Result<Vec<Genre>, DbError>` (changed 2026-12-29): one pass over the visible titles of that kind joined with `item_genres`, with no lookup for each genre. It groups by genre and by the `added` time of the titles with a backdrop, each group with its highest id, then by genre with `max(added)`; the id is a bare column beside that `max()`, which is safe because each time comes once for a genre. `None` if no title has a backdrop (D12). The first form looked up the title of each genre by its latest time, which read nearly every title for a rare genre after a first scan.
- [ ] The other rows need no call of their own. Say so in the documentation of `titles`:

  | Row | Query |
  |---|---|
  | Recently added, Unwatched, Shows | as before |
  | Top rated | `order: Rating`, up to the first card without a rating |
  | Documentaries | `genre`, see the notes for later pull requests |
  | Try one of these (search) | `order: Rating` |

**Tests**
- `the_hero_shows_what_is_in_progress_first`: order, a show for its episode, no other video, none without a backdrop in either group, watched titles never, limit;
- `the_hero_shows_no_title_twice`: the case above, and the list is still full;
- `genres_come_by_name_with_a_picture`: only genres of that kind; the newest title with a backdrop, not a newer one without; of three titles added at the same time the one with the highest id, and the next one when that has no backdrop; `None` without any; no genre whose titles are all hidden or left out;
- `QUESTIONS` gets both calls.

**Verify:** `cargo test -p koma-db`

### Task 7: Measurement
**Files:** `crates/koma-db/examples/measure.rs`, `docs/testing/performance.md`

- [ ] Make the made-up library say something about the new questions: genres from a list of 19, two for each title; metadata for shows too; a probe for each file (`set_probe` with durations from 20 to 150 minutes); one film in ten without metadata, so without `runtime_secs` and backdrop.
- [ ] Add: all five orders in the loop of the grids; the order `Length` also with `kind: None`, for all three filters; films of one genre in each order; favourites; other videos; genres of films and of shows; `episode_to_play`; `next_episode`; the rows Top rated and Documentaries; the hero with 5. Rows include their cards. Print the time of the migration from version 1 if that needs no public API; otherwise time it in a test by hand and record it as such.
- [ ] Run `cargo run --release -p koma-db --example measure` three times on mains power with nothing else running. Report as the table of 2026-12-24 does: the median of the runs for p50 and p95, the longest of all, for 10,000 and 50,000 items, with half of the files hidden, and while a batch is written. Compare the time to write the library with that of `main`, because the triggers cost something.
- [ ] Add a section "Library queries of step 11" with its date to `performance.md`, and link it from the budget row.
- [ ] If a list that a screen asks for is over its budget in any run, the pull request does not go on without a fix. `kind: None` with a progress filter and no limit is recorded and said to be over, but does not stop it. `genres(TitleKind::Film)` and Continue watching are the closest. For the genres the first step is `backdrop_hash` as the last column of `titles_by_added`, recreated in version 2 (24.1 instead of 26.1 ms at p95 in an earlier trial). For Continue watching, and the hero with it, it is an index on `user_state.played`; that is the first migration of `user.db` and needs the open point about counting backups in `docs/progress.md` settled first, so ask before taking it.

### Task 8: Documents and Gate
- [ ] `crates/koma-db/README.md`: the public API; the invariants ("`items.length` is what the view `item_lengths` says; triggers keep it", "`user_state.played` decides where a show goes on"); how to test a migration with the fixture. `schema.rs` already says how versions work.
- [ ] `docs/superpowers/specs/2026-12-24-library-queries-design.md`: a dated note at the top that this plan replaces its rule for Continue watching and closes the rows "sort by rating", "length", "a list of all other videos" and "which titles the hero shows" of its table "Not here".
- [ ] `docs/superpowers/specs/2026-12-24-library-db-tables-design.md`: a dated note about version 2.
- [ ] `docs/architecture/overview.md` (`koma-db`), `docs/roadmap.md` (step 11 status).
- [ ] `docs/progress.md`: pull requests 2 (#159) and the local checks (#160) are merged and leave "In flight"; "Now" names the right pull request; this one enters; the notes below go into the deferred findings.
- [ ] By hand: break each SQL condition once (Global Constraints).
- [ ] `cargo mutants --list --in-diff` on the diff to `main`; then `cargo xtask windows --base origin/main`, `cargo xtask macos` and `cargo xtask ci --base origin/main`. No GPU window is opened.

## Notes for Later Pull Requests
| For | Note |
|---|---|
| 4 | Finishing a file stores the watched state for every item of that file, not only for the one that was opened: after a match, the episodes of a double file have keys of their own, and the second one would stay unwatched. |
| 4 | Finishing an item while playing has to store the time as well (`user_state.played`), or its show does not go on to the next episode. `set_watched` stores none today. Marking by hand stores none on purpose (Task 5). |
| 5 | The still of an episode belongs into `backdrop_hash`, because the cards read it from there. Genres are stored as the provider's words in the metadata language, so the row Documentaries finds nothing in another language; a stable id would need a migration. |
| 8 | The UI spec gets the rules of D4 and D5. The mock-up sorts shows by `mins`, the length of an episode; it follows D4 then. |
| 12 | The UI spec gets D7 to D10 and D12. Open there: what Home shows when no title has a backdrop; what the hero says about an unwatched title that was not added this week ("Added this week, not watched yet" is the only text, and `Card` has no date); that one title can stand for several genres. The row Unwatched holds films and shows, but its "See all" opens Films in the mock-up. |
| 12 | Undo of "Remove from Continue watching". For an episode that was only offered: `set_position(key, MediaTime::ZERO, SystemTime::UNIX_EPOCH)`. For a begun item: its old position, but with the present time, because no call gives the old one; so it comes back as the first card of the row and not at its old place. |
| 12, 13 | `Databases::file_probe` uses the connection for changes and waits for a batch. The picture badge needs a read through the reader. |
| 13 | "More like this" is not built. `titles` takes one genre. Search finds no genre, though the UI spec's text for no results suggests it. |
