# Phase 1 Step 11, Pull Request 4: Database Writes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to
> implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the screens and jobs of step 11 every change they lack in `koma-db`: the title, year, catalogue ids and credits of a provider; watched marks that also clear the position, cover a show and can be undone; what the player stores at the end of a video; a new episode that brings its show to the front of Recently added; and taking a match back, which is also the answer "None" to a title that needs review.

**Architecture:** What the name of a file says about its title is stored with the file, so a provider's title can replace the item's and still be taken back. Version 3 of `library.db` adds that, the ids and a table `credits`, and keeps the time of a show by triggers, as version 2 keeps `items.length`. "None" is stored in the table `choices` of `user.db` as a choice of the item's own key, so `user.db` gets no migration. Marks read the keys through the reader and write `user.db` in one transaction, so they never wait for a scan.

**Tech Stack:** Rust, edition 2024; `rusqlite` 0.44.0 with bundled SQLite. No new dependency.

**Spec:** [step 11 design](../specs/2026-12-28-step11-app-integration-design.md) sections 4.1, 5, 6 and 9 (decisions 4, 5 and 7), [tables of library.db](../specs/2026-12-24-library-db-tables-design.md), [UI spec](../../design/ui-spec.md) sections 2.1, 2.4, 2.6, 3 and 4, [ADR-0027](../../adr/0027-data-lifecycle.md), [ADR-0062](../../adr/0062-item-keys-and-file-identity.md), [ADR-0063](../../adr/0063-watch-history-follows-the-content.md), [ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [plan of pull request 3](2026-12-28-phase1-step11-3-db-reads.md)

**Branch:** `feat/db-writes-step11` from `main`, after pull request 3 is merged.

## Global Constraints
- Versions 1 and 2 of `library.db` and version 1 of `user.db` are frozen: no character of them changes. Copy version 2 for the fixture from the merged `main`, not from the branch of pull request 3.
- `koma-db` gets no `unsafe`. No `unwrap`, `expect`, `panic!` or `println!` outside tests and the example.
- No title, name of a person, path, key or id of a catalogue in an error or a `Debug` output (ADR-0028).
- Where a key changes, `user.db` is written before `library.db` commits, and doing it again has the same result (ADR-0062). The locks are taken in the order that the README of `koma-db` gives.
- 100 % of lines and regions. A `?` that no test makes fail is a missed region: every new change gets a line in `CHANGES` (`library/tests.rs`) and every new question one in `QUESTIONS` (`queries/tests.rs`).
- The mutation gate does not change SQL. For every condition, order term and trigger in this plan, remove or flip it once by hand and see a test fail. Say in the pull request that this was done.
- At most 250 mutants (`cargo mutants --list --in-diff`). Expected: 60 to 110, an estimate from the number of new functions. **No split is planned.** If one is needed, Task 5 (marks) is a pull request of its own: it needs nothing from the other tasks.
- Commits follow AGENTS.md section 6.

## Decisions
The specification leaves these open. All are **[Call]**; tasks refer to them by number.

| # | Decision | Reason |
|---|---|---|
| D1 | The provider's title and year go into `items.title`, `sort_title` and `year`. What the name of the file says is kept in `files.name_title` and `files.name_year`, and for a show in `show_names`. | Orders, search and cards read `items.title` through indexes; a second title there would touch all of them. The versions of one item have names of their own, so the name belongs to the file. Reading the name again would need the parser of `koma-library`, on which `koma-db` cannot depend. |
| D2 | A title or year that the metadata does not have is that of the name. | A title never becomes empty, and saving metadata again has the same result. |
| D3 | Of the catalogue ids, those of IMDb and TheTVDB are stored. The TMDB id is not: it is in the key. | The IMDb score and Fanart.tv need the two ids. Two places for one id can differ. |
| D4 | Credits are a table with place, role, name, character and the photo (D19). The roles are director, writer, music, editor and cast. `credits_json` is dropped. | The design asks for a table, and the billing block shows all of these but the writer, which the provider already gives. Nothing has written the JSON column yet except tests and the measurement. There is no index by name yet: the search for people (pull request 13) decides what it needs. |
| D5 | `ItemMetadata` and `ItemDetails` move to `koma-core`. | Their fields change here anyway. The enrichment job in `koma-library` and the detail pages in `koma-ui` see only `koma-core`. |
| D6 | The time of a show, `items.added`, is the latest time of its episodes, kept by triggers. | A scan gives all it writes one time, so a show moves once per scan, however many batches the scan has. Because the time is worked out again, a renamed file, which becomes a new item until its fingerprint is known, or a better copy that joins an episode does not keep the show in front: neither is news. Only raising the time in `add_item` would get both wrong. |
| D7 | Marking by hand goes by item: `Databases::set_watched(item, watched)`. For a show it covers the episodes that are to be seen, with the specials. It sets the position to zero in both directions and stores no time. | Decision 7 of the design. The progress of a show counts just these episodes. An item with a position counts as in progress, so "Mark as unwatched" would otherwise show no effect. The missing time is what keeps a mark from moving a show in Continue watching (pull request 3, D7). |
| D8 | `set_watched` gives back what was there, and `Databases::undo` puts it back, under the key that was marked and under the key that the item has by then. `Marked` also tells how many items were marked and how many have no key yet. `UserDb::set_watched` by key goes. | The UI spec has **Undo** on the toast "Marked as watched". Since the mark clears the position, taking the mark away would lose it. A match that is found while the toast is up copies the mark to a new key, and an undo of the old key alone would show nothing. Without the numbers the toast would say "Marked as watched" when nothing was stored. A call that keeps the position has no user left. |
| D9 | The end of a video is `Databases::finish(file, now)`: every item of that file is watched, at position zero, played now. | After a match the episodes of a double file have keys of their own (finding of pull request 3). The file and not the item, because another version of the item can hold one episode only. |
| D10 | Marking an episode by hand does not mark the other episode of its file. Before a match both share one key, and then it does. | The user marked one card. Nothing was played. |
| D11 | One call takes a match back, splits versions and dismisses a title from the review list: `LibraryBatch::keep_name(item)`. | The UI spec has one gesture for all of it: "None — use the details embedded in the file". A user who wants to split versions picks "None" and then matches each. |
| D12 | "None" is stored as the choice of the item's own key: `choices` holds a `file:` key for each of its files, and for the names of a show a `name:` key. A choice of a `file:` key always means "no match". The item is then `chosen` with that key; one whose content was never read is `chosen` without a key until it is. So `chosen` no longer says that there is a match: the test for that is `key GLOB 'tmdb:*'`. | It needs no new state (the `CHECK` of `items.state` could only change by building the table again) and no migration of `user.db`. Every place that leaves a chosen item alone already does the right thing: no search, not on the review list, and found again in a new `library.db`. |
| D13 | Each version becomes an item of its own, except copies of the same content, which join the kept one again as `join_copy` does today. Each takes the state of the match along, under the key in `files.content`, also while the file waits for a new fingerprint. The first version with a file that is not gone keeps the id. The state under the key of the match stays for at least 30 days, and longer while a film, show or episode waits for a match (ADR-0063), which the episodes of a kept show do for good. | Files with different content have no common key without a match. Which version was watched is not known, and ADR-0062 lets marks win over none. `files.hash` is empty after every change of size or time, and with fingerprinting paused or a drive offline that lasts; an item without a key would lose its history. The open page shows the item by its id, so the id must not go to a deleted file. **Limit:** if no file of the item ever had a fingerprint, there is no key to copy to; the history stays under the match. |
| D14 | A kept title whose file gets other content stays kept, and its history goes along. | It has no match, so ADR-0062 applies as to any file without one. The rule of ADR-0063 for chosen matches guards against showing another film's details, and there are none here. The UI spec says that the title stays off the list. A renamed file brings its new name, as without a match, and stays kept by its content. **Limits:** "None" for an episode is stored with its number, so a new name with another number loses it, and so does a file that is renamed before its first fingerprint. |
| D15 | Taking back a show takes back the episodes that have a key of its match (`tmdb:episode:<id of the show>:…`), and these wait without a match. What the user chose for them is deleted. Every other episode stays as it is, and so do all of them when the show has no match. All names of the show stay together, under the first by name. | Their keys come from the show. An episode that the user matched to another show by hand has nothing to do with the wrong match. If the others counted as chosen, the next match of the show would pass them over. Copies of an episode are items of their own until then, as before any match. An old choice would bring the wrong match back. Which name an episode came from is not stored; two folders that found the same show are most likely one. |
| D16 | When an item gets another match, its details go at once: title and year of the name, no metadata, until new metadata is saved. | Otherwise the title and picture of the wrong film would stay under the new key for as long as Koma is offline. |
| D17 | Of two positions saved at the same time `copy_state` takes the smaller one. | Only a mark by hand clears a position without a new time. Without this rule, taking a match back would bring the cleared position back from the old key. |
| D18 | ADR-0070 records D11 to D15. It supersedes ADR-0063 in part and refines ADR-0062. | ADR-0063 says that choices are not deleted, that each is a match, and that a chosen item whose file gets other content needs review. Of an accepted ADR only the status line changes, as in ADR-0027. |
| D19 | Version 3 also has `credits.photo_hash` and `items.released`, a date as `YYYY-MM-DD`. Pull request 5 fills them. | The UI spec shows photos of people (section 2.6), the release of a film (2.6) and the air date of an episode (2.7). Without the columns the next pull request would need version 4. Both are read only by the detail page, so they need no index. |
| D20 | A mark that is made while a batch changes the key of the same item can stay under the old key. This is a recorded limit. | The batch copies the state and commits a moment later, and the reader sees the old key until then. To copy the state again after the commit was tried: it carries a mark but not "unwatched", because marks win over none, and an error in it would report a saved batch as failed. For one match the gap is a few statements, and marking once more is enough. `keep_name` writes `user.db` near its end and so has the same small gap. |

## What was tried
The migration of Task 2, the statement of `name_of` (Task 3) and those of Task 5 ran on 2026-12-29 with SQLite 3.46.1 from Python over the text of versions 1 and 2, with made-up rows. The numbers only choose between designs; Task 7 measures the real code with the bundled SQLite.

- `DROP COLUMN credits_json` works in a `STRICT` table with the table-level `CHECK`, the triggers and the view of version 2 present. `quick_check` and `foreign_key_check` are clean afterwards.
- **A trap:** in `UPDATE show_names SET … = (SELECT … FROM items WHERE id = show)` the name `show` means `items.show`, and every title becomes NULL. Write `show_names.show`.
- The column is `name_title` and not `title`, because statements that join `items` and `files` name `title` and `year` without a table, and SQLite would refuse them as ambiguous.
- The time of a show follows a new episode, one that turns out to be a moved file, a merge of two shows and a deleted episode.
- The migration took 0.2 s with 1,000 shows of 30 episodes and 20,000 films. Moving all 3,000 episodes of one show to another took 0.7 s and deleting them 0.4 s, because each one looks at the others. No real show is near that size.
- The independent review of this plan and the author ran Task 6 as a Python port of `LibraryBatch` on 2026-12-29. That led to the rules on a file that waits for its fingerprint, on parts, renamed files, deleted versions and episodes chosen by hand. With the statements below every one of these cases gave the expected items, keys, states and choices. The port shows that the rules fit together; it does not replace the tests.
- In the reviewer's run `keep_name` on a show of 300 episodes took about 0.27 s with one synced write of `user.db` per episode. Task 6 therefore writes them in one transaction.

## Review Focus
1. **Frozen versions:** the text of versions 1 and 2 is unchanged, and a filled file of each comes through the migration with everything it held.
2. **Taking a match back:** several versions, copies, parts, a double episode, a show with two names, an empty file without a fingerprint, a file that waits for a new one, a version whose file is gone, an episode chosen by hand. No item without files stays behind, and no key is shared by mistake.
3. **"None" lasts:** after a rescan, a changed file, a match job, a new `library.db` and a removed and added source.
4. **No lost history:** what was watched before, during and after a wrong match is there when the match is taken back; undo gives back position, time and mark, also when the item got its match meanwhile.
5. **Recently added:** a scan with several batches moves a show once; a rename and a better copy do not move it.
6. **Never wait for a scan:** `set_watched`, `finish` and `undo` return while a batch is open.
7. **Privacy:** the `Debug` of `ItemMetadata`, `ItemDetails`, `Credit` and `Marked` shows no title, name, id or key.

---

### Task 1: Core Types (`koma-core`)
**Files:** `crates/koma-core/src/library.rs`, `crates/koma-core/src/lib.rs`, `crates/koma-core/README.md`, `crates/koma-db/src/{lib.rs,library.rs,queries.rs}` and its tests and example (imports)

- [x] Move `ItemMetadata` and `ItemDetails` from `koma-db` with their documentation and hand-written `Debug` (D5). `koma-db` does not re-export them.
- [x] Change `ItemMetadata`: `credits_json` goes, and these come, each documented:
  ```rust
  pub title: Option<String>,    // None: that of the file's name (D2)
  pub year: Option<u16>,        // as title
  pub imdb: Option<String>,
  pub tvdb: Option<u64>,
  pub released: Option<String>, // YYYY-MM-DD: release of a film, first air date of a show or episode (D19)
  pub credits: Vec<Credit>,     // in the order in which they are shown
  ```
  Its `Debug` adds `has_title`, `has_imdb`, `has_tvdb`, `has_released` and `credits_len`, and nothing of their content.
- [x] Add `pub struct Credit { pub name: String, pub role: CreditRole, pub character: Option<String>, pub photo_hash: Option<String> }`, deriving `Clone, PartialEq, Eq`, with a `Debug` that shows only `role`; and `pub enum CreditRole { Director, Writer, Music, Editor, Cast }`, deriving `Clone, Copy, Debug, PartialEq, Eq`.
- [x] Do not touch `LibraryWrite` or `JobWrite`. Pull request 5 adds what its job needs.

**Tests** in the module `tests` of `library.rs`:
- `debug_output_of_metadata_holds_no_text`: every field filled; none of the texts, ids and hashes appears, and the `has_` and `_len` fields do. `ItemDetails` too;
- `debug_output_of_a_credit_holds_no_name`.

**Verify:** `cargo test -p koma-core`

### Task 2: Version 3 of `library.db` (`koma-db`)
**Files:** `crates/koma-db/src/schema.rs`, `crates/koma-db/src/databases/tests.rs`, new `crates/koma-db/tests/fixtures/library-v2.sql`

- [x] Write the fixture first: the texts of versions 1 and 2 copied from `schema.rs`, one after the other, then `INSERT` statements, then `PRAGMA application_id = 1265593676; PRAGMA user_version = 2;`. `library-v1.sql` stays. Rows, all synthetic: a film with `credits_json` and metadata; a matched film with two versions; a show under two names whose latest episode is newer than the show; one whose episodes are all older than it; a double episode; an "other" video; a file without an item.
- [x] Add the third entry of `CURRENT.library`:
  ```sql
  ALTER TABLE files ADD COLUMN name_title TEXT;
  ALTER TABLE files ADD COLUMN name_year INTEGER;
  UPDATE files SET (name_title, name_year) = (SELECT i.title, i.year FROM item_files l JOIN items i ON i.id = l.item
      WHERE l.file = files.id ORDER BY i.id LIMIT 1);
  ALTER TABLE show_names ADD COLUMN title TEXT NOT NULL DEFAULT '';
  ALTER TABLE show_names ADD COLUMN year INTEGER;
  UPDATE show_names SET (title, year) = (SELECT i.title, i.year FROM items i WHERE i.id = show_names.show);
  ALTER TABLE items ADD COLUMN imdb TEXT;
  ALTER TABLE items ADD COLUMN tvdb INTEGER;
  ALTER TABLE items ADD COLUMN released TEXT;
  ALTER TABLE items DROP COLUMN credits_json;
  CREATE TABLE credits (
      item INTEGER NOT NULL REFERENCES items ON DELETE CASCADE,
      place INTEGER NOT NULL,
      role TEXT NOT NULL CHECK (role IN ('director', 'writer', 'music', 'editor', 'cast')),
      name TEXT NOT NULL CHECK (name <> ''),
      character TEXT,
      photo_hash TEXT,
      PRIMARY KEY (item, place)
  ) STRICT, WITHOUT ROWID;
  UPDATE items SET added = ifnull((SELECT max(e.added) FROM items e WHERE e.show = items.id), added) WHERE kind = 'show';
  ```
  Until this version every title came from a name, so the first statements copy the right thing. For a matched film with several versions it is the name of the first one; the others get that name too.
- [x] Three triggers keep the time of a show (D6):

  | Trigger | Fires | Does |
  |---|---|---|
  | `show_grew` | after `INSERT ON items` when `new.show IS NOT NULL` | sets `added = new.added` of that show if it was smaller, so an equal time writes nothing |
  | `show_changed` | after `UPDATE OF added, show ON items` when `old.show IS NOT new.show OR (new.show IS NOT NULL AND old.added <> new.added)` | works out `old.show` and `new.show` again |
  | `show_shrank` | after `DELETE ON items` when `old.show IS NOT NULL` | works out `old.show` again |

  "Works out again" is `ifnull((SELECT max(e.added) FROM items e WHERE e.show = items.id), added)`: a show whose last episode goes keeps its time until `drop_empty` deletes it. The comment of the entry says what each new column and the time of a show are.
- [x] Adapt `databases/tests.rs`: `LATER.library` gets `CURRENT.library[2]` before `FILMS`, `a_newer_library_is_refused` expects `schema: 4`, and the test of version 1 expects `user_version` 3.

**Tests** in `databases/tests.rs`:
- `version_2_of_the_library_is_what_was_released`, as the one for version 1;
- `a_library_of_version_2_is_brought_to_the_current_version`, with the code that opens a fixture shared with the test of version 1. Assert `LibraryState::Kept`, version 3, the names of all files and shows (NULL for the file without an item), the time of both shows, equal row counts, the length of every item, a search that still finds a title, and no file in `backups`.

**Verify:** `cargo test -p koma-db databases`

### Task 3: Titles, Ids and Credits of a Provider (`koma-db`)
**Files:** `crates/koma-db/src/library.rs`, `crates/koma-db/src/queries.rs`, both `tests.rs`

- [x] `fn name_of(&self, item: i64) -> Result<Option<(String, Option<u16>)>, DbError>`: what the name says, or `None` for an item that does not exist. One statement, so that there is one place that knows the order:
  ```sql
  SELECT title, year FROM (
      SELECT 0 AS a, 0 AS b, name AS c, title, year FROM show_names WHERE show = ?1
      UNION ALL SELECT version, part, '', name_title, name_year FROM item_files JOIN files ON files.id = file
          WHERE item = ?1 AND name_title IS NOT NULL
      UNION ALL SELECT 9223372036854775807, 0, '', title, year FROM items WHERE id = ?1)
  ORDER BY a, b, c LIMIT 1
  ```
- [x] `add_show` writes `title` and `year` into `show_names`; name the columns in that `INSERT`.
- [x] `add_part` reads `name_of(item)` **before** it deletes a part that is gone, and stores it in the row of the new file. A new item has the name as its title. A part that joins a film with a match gets the name of the first part, not the provider's title.
- [x] `move_file` takes `name_title` and `name_year` from the row of the new file along, always: the new name is the better one, also when the match stays. That makes 12 columns and 13 parameters; `rusqlite` converts up to 16.
- [x] `save_metadata` starts with `name_of` and returns `Ok(false)` on `None`. Title and year are those of the metadata, else those of the name, each on its own (D2). A title goes through `clean`, one with nothing but spaces counts as none, and `sort_title` is written with it. It also writes `imdb`, `tvdb` (with the bits kept, as for the size of a file), `released` and the credits: delete, then insert with places from 1 by `(1_i64..).zip(…)`. Names are trimmed, and those without text are left out. The `UPDATE` has 17 parameters and a tuple holds at most 16: use `rusqlite::params!`.
- [x] `item_details` gives the title and year that are shown, the ids and the credits by place. The row has 15 columns, one below the limit of a tuple; the credits are a third statement in the same transaction. The role is read with a `match` whose last arm is `_ => CreditRole::Cast`, as `hdr_from_str` does, because the `CHECK` allows no other value.

**Tests**
- `a_provider_names_an_item`: title, year and sort title change; the orders Title and Year and the search follow, and the old title is not found any more;
- `without_a_title_the_name_stands`: for a film, an episode and a show; after a provider's title, metadata with `None` or `"  "` brings the name back; the year on its own;
- extend `item_details_round_trips_metadata_genres_constraints_and_redaction` with ids (`u64::MAX` too), the date and one credit of every role, with and without a photo; the order stays, a blank name is left out, and saving again replaces them; extend the cascade test with `credits`, and deny the statement for the credits through the authorizer;
- `a_later_part_of_a_matched_film_has_the_name_of_the_first`: also when the part that it replaces was the only one;
- `a_moved_file_brings_its_new_name`: with a match the title stays and `name_title` is new;
- `dump()` gets `credits`, and the change in `CHANGES` that saves metadata has all new fields.

**Verify:** `cargo test -p koma-db`

### Task 4: Recently Added (`koma-db`, `koma-library`)
**Files:** `crates/koma-db/src/library/tests.rs`, `crates/koma-db/src/queries.rs` (documentation of `titles`), `crates/koma-core/src/library.rs` (`TitleOrder::Added`), `crates/koma-library/src/scan/tests.rs`

No code beyond the triggers of Task 2. The scanner needs no change: `scan_source` and `scan_folder` give every batch the `now` of the scan.

**Tests**
- `library/tests.rs`, `the_time_of_a_show_is_that_of_its_latest_episode`: a helper compares both for all shows after each of: a new episode, one with the same time, one with an earlier time, a rename (new item, then `set_fingerprint`), a better copy that joins by `set_match`, two shows that become one, and `clean_up` after 30 days. Assert the expected time too, not only that both agree;
- `library/tests.rs`, `an_episode_of_the_same_scan_writes_no_show`: the show is left alone when the time is equal; count changes as `a_change_recomputes_only_the_lengths_that_it_touches` does;
- `scan/tests.rs`, `a_scan_brings_a_show_to_the_front_once`: 70 new episodes of two old shows, more than one batch of 64; both have the time of the scan, and a film that was added before comes after them. A second scan without changes moves nothing;
- `scan/tests.rs`, `renamed_episodes_are_not_news`: rename the files of an old show, scan, run the fingerprint jobs: the order of `titles` is as before.

**Verify:** `cargo test -p koma-db -p koma-library`

### Task 5: Marks (`koma-db`)
**Files:** `crates/koma-db/src/user.rs`, `crates/koma-db/src/queries.rs`, `crates/koma-db/src/lib.rs` (export `Marked`), their tests, `crates/koma-library/src/jobs/tests.rs` (one call)

- [x] `pub struct Marked`, opaque: for each item its id, the key that was marked, and the position, time and mark that were there, the default if nothing was stored. `marked(&self) -> usize` tells how many items were marked and `without_key(&self) -> usize` how many have no key yet. Its `Debug` shows only these two numbers.
- [x] `pub(crate) fn mark(&self, keys: &[String], watched: bool, played: Option<SystemTime>) -> Result<Vec<Before>, DbError>` on `UserDb`, one `Immediate` transaction as in `forget`. `Before` is `pub(crate)` and holds position, time and mark. Read all of them first, because the two episodes of one file can share a key, then for each key
  ```sql
  INSERT INTO user_state (key, watched, played) VALUES (?1, ?2, ?3)
  ON CONFLICT DO UPDATE SET position = 0, watched = excluded.watched, played = ifnull(excluded.played, played)
  ```
- [x] `pub fn undo(&self, marked: &Marked) -> Result<(), DbError>` on `Databases`: reads through `read` the key that each item has now, then `UserDb::restore(&[(&str, &Before)])`, `pub(crate)`, writes position, time and mark back in one transaction, for the old key and for the present one if it differs. The favourite mark stays as it is now. An item that went into another one meanwhile has no key to find; the documentation says that its mark then stays with the other item.
- [x] `pub fn set_watched(&self, item: ItemId, watched: bool) -> Result<Marked, DbError>` on `Databases`, in `queries.rs`, because it reads through the reader (D7). The keys, through `read`:
  ```sql
  SELECT id, key FROM items i
      WHERE (i.id = ?1 AND i.kind <> 'show') OR (i.show = ?1 AND i.id NOT IN temp.hidden)
  ```
  An item without a key, whose file has no fingerprint yet, cannot be marked: it only counts in `without_key`. The documentation says so, and that the caller has to tell the user. It also has the limit of D20.
- [x] `pub fn finish(&self, file: FileId, now: SystemTime) -> Result<bool, DbError>` on `Databases` (D9): the keys of all items of the file, then `mark(keys, true, Some(now))`, whose result it drops; tells whether there was a key. The documentation says: call it with the last file of what was played, and save no position for this playback afterwards.
- [x] Remove `UserDb::set_watched`. The tests of `koma-db` that need a mark by key use `mark`; the one in `koma-library` marks by item.
- [x] `copy_state`: the position is `CASE WHEN excluded.played > ifnull(played, -1) THEN excluded.position WHEN excluded.played = played THEN min(position, excluded.position) ELSE position END` (D17).

**Tests**
- `user/tests.rs`: `a_mark_clears_the_position_and_keeps_the_time`, in both directions, and the favourite mark stays; `restore_brings_everything_back`: position, time and mark, for a key without a row too, and a favourite mark that was set meanwhile stays; `two_items_of_one_key_restore_what_was_there`; `a_mark_is_made_for_all_keys_or_none`: deny the second `INSERT`; `of_two_positions_of_one_time_the_smaller_counts`, copied in both directions; `debug_output_of_a_mark_holds_no_key`; extend `only_a_position_sets_when_an_item_was_played`;
- `queries/tests.rs`: `a_show_is_watched_when_it_is_marked`: progress `Watched` with a special, one episode in progress and one that is left out, whose state stays; then unwatched; undo restores each episode; the show leaves and enters Continue watching as D7 of pull request 3 says;
- `marking_a_begun_film_takes_it_out_of_the_row`, and undo brings it back to its old place;
- `an_item_without_a_key_cannot_be_marked`: `marked` 0 and `without_key` 1, and no row is stored; a show with two episodes that have a key and one that has none gives 2 and 1; an id that does not exist gives 0 and 0;
- `undo_follows_the_item_to_its_match`: mark, `set_match`, undo: nothing is left of the mark under either key and the position is back; the same with a new fingerprint in place of the match; an item that went into another one is no error;
- `the_end_of_a_file_is_the_end_of_all_its_episodes`: a double file with a match: both are watched, and the third is offered. With a version of its own for one episode only that one is watched. `false` for a file without a key;
- the test helper `finish` calls `Databases::finish`, and the tests of pull request 3 stay as they are;
- `marks_do_not_wait_for_a_batch`, as `a_position_is_saved_while_a_batch_is_open`;
- `QUESTIONS` gets all three calls, and `every_call_reports_a_table_that_is_missing` gets `mark` and `restore`.

**Verify:** `cargo test -p koma-db -p koma-library`

### Task 6: Taking a Match Back (`koma-db`)
**Files:** `crates/koma-db/src/library.rs`, `crates/koma-db/src/user.rs`, `crates/koma-db/src/library/tests.rs`, `crates/koma-library/src/jobs/tests.rs`, new `docs/adr/0070-the-files-own-details-as-a-choice.md`

- [x] Write the ADR first (D18): "Supersedes in part" ADR-0063 (its calls that a choice is always a match and is never deleted, and that a chosen item with other content needs review), "Refines" ADR-0062, status as for the other decisions of step 11 (Claude, under the owner's delegation). If the number is taken by then, use the next one. In the same commit the status line of ADR-0063 becomes "Accepted; superseded in part by ADR-0070" with a link and the date, in the form of ADR-0027; nothing else in it changes.
- [x] `fn split_off(&self, item: i64, version: i64, state: &str) -> Result<i64, DbError>`: a new item of the same kind, show, season, number and time, with `name_title` and `name_year` of the first file of that version as its title, sort title and year; the version becomes its version 1, not chosen. `leave_chosen` uses it with `'review'`. Today it copies title and year of the item, which would now be those of the wrong film.
- [x] `fn forget_details(&self, item: i64)`: title, sort title and year of `name_of`; every other column that `save_metadata` writes is NULL; no genres and no credits.
- [x] `fn unmatch(&self, item: i64, back: &mut TakenBack) -> Result<Vec<i64>, DbError>`: for an item whose key is not `tmdb:*` only `[item]`. Otherwise:
  - The versions, those with a file that is not gone first: `SELECT version FROM item_files JOIN files ON files.id = file WHERE item = ?1 GROUP BY version ORDER BY min(gone IS NOT NULL), version`. The first keeps the id, `split_off` the others with `'none'`; the result has the same order.
  - For the item and each new one: state `none`, not chosen, and as its key the `content` of its first file that has one, by version and part, or NULL. Do not use `set_content_key` here: it needs `hash`, which is empty while a file waits for its fingerprint (D13). If the content turns out to have changed, `set_content_key` takes the history on to the new key.
  - Note in `back` the content and episode of each file with a `content`, whose choice goes, and the pair of old and new key.
  - Then `forget_details(item)` and `retire` the old key with `missing_since`.
- [x] `struct TakenBack { choices: Vec<(String, String)>, states: Vec<(String, String)> }`, private to the crate, and `UserDb::take_back(&self, back: &TakenBack)`, `pub(crate)`: deletes the choices and copies the states in one `Immediate` transaction. The statement of `copy_state` becomes a constant that both use. Nothing in `keep_name` reads `user.db` between the two, so the order is safe, and `user.db` is still written before `library.db` commits.
- [x] `fn keep(&self, item: i64)`: `item_files.chosen = 1`, state `chosen`; if the item has a key, `choose` it for the `content` of each of its files that has one; then `join_copies(item)`. Not `remember_choice`: it leaves out files that wait for a fingerprint, which is right for a match and wrong here. Do not go through `match_item`: it joins items with the same key, and the two episodes of one file share theirs.
- [x] `pub fn keep_name(&self, item: ItemId) -> Result<Vec<ItemId>, DbError>`: "The user wants what the name of the file says, and no match." Gives the items that have its files now, `item` first; empty when it does not exist.
  - A film, an episode or another video: `unmatch`, `take_back`, then `keep` each. A copy may have joined an earlier one meanwhile, so give back only those that still exist. Those with a file that is there come first.
  - A show whose key is `tmdb:show:<id>`: `unmatch` each of its episodes with `key GLOB 'tmdb:episode:<id>:*'`, without `keep` (D15). Its key becomes the first of its names, the pair of keys goes into the same `TakenBack`, the old key is retired, the details are forgotten; then one `take_back` for all.
  - Every show, also one without a match, whose episodes stay as they are: the state `chosen`, and for each of its names the choice of that key.
  - The documentation says that the item must not be playing, as for `set_match`.
- [x] `use_choice`: when the choice is a `file:` key, `keep` instead of `match_item`. It need not be the item's own: in a film in several parts the choice of each part holds the key of the first. A show goes through `match_item` as today, also with its own name: that joins the other names of the show in a new library.
- [x] `set_content_key`: the condition is `(key IS NULL OR key GLOB 'file:*')` in place of the state. It is the same for items without a match, and a kept one now gets the key of its new content with its history (D14), and its first key when it was kept before its fingerprint was known. `hash IS NOT NULL` stays.
- [x] `set_fingerprint`: after the loop with `use_choice`, `keep` each item of the file that is `chosen` with a `file:` key. That stores the choice for every part as soon as the key is known, and for new content. The last statement gets `AND key IS NOT NULL`: a kept film whose first part cannot be read has no key, and reading NULL as a `String` fails. `run_fingerprint` hands that error on without deferring the job, so it would stop every library job.
- [x] `leave_chosen`: both statements get `key GLOB 'tmdb:*'` (D14). Not "no `file:` key", because a kept item can have none.
- [x] `move_file`: "has a match" is `key GLOB 'tmdb:*'` in place of the state. A kept file that was renamed then gets the item of its new name, like one without a match, and `use_choice` keeps that one. `join_copy` still goes by the state: copies of a kept file do join it.
- [x] `match_item`: when the old key is `tmdb:*` and differs, and the item does not go into another one, `forget_details` (D16).

**Tests** in `library/tests.rs` unless another file is named:
- `a_match_that_is_taken_back_leaves_what_the_name_says`: found and chosen, film and "other"; title, year, key, no details, genres or credits; the search finds the name;
- `what_was_watched_under_a_wrong_match_stays`: a mark and a position from before, during and after; a position that a mark by hand cleared does not come back; in a library in which nothing else waits for a match the state of the match goes after 30 days;
- `none_while_a_file_waits_for_its_fingerprint`: a match chosen by hand, a mark, then `save_file` with a new time and `keep_name` before `set_fingerprint`; with the same content and with new content: the item keeps its id, the mark and "None", and the old choice does not bring the match back;
- `each_version_is_an_item_again`: three versions, two of them copies, and one in two parts: two items, each with the title and year of its own name after `save_metadata` had set another year; all have the state of the match;
- `the_version_that_is_there_keeps_the_item`: the file of version 1 is gone, version 2 is there: version 2 keeps the id and comes first in the result; also with one part of version 1 still there, which counts as there;
- `none_takes_a_title_off_the_list`: review becomes chosen; still so after a rescan, `needs_review`, a match that was only found, and a new library (`without_library`);
- `a_kept_title_can_be_matched`: the state goes along, and the choice is replaced;
- `a_kept_file_that_changes_stays_kept`: with its history; with a content that the library knows from another file, without; also when only the time changes;
- `an_empty_file_can_be_kept`: no key; with content it gets its key and its choice;
- `a_renamed_kept_file_has_its_new_name`: title and year are the new ones, it is still chosen, and its history is there; an episode that gets another number is not kept any more;
- `a_copy_of_a_kept_file_joins_it`, whether the copy or the choice came first;
- `a_film_in_parts_can_be_kept`: kept before any fingerprint, then the second part gets its own first and the call succeeds; once the first part has one, both parts have the choice. Also in a new library, whichever part gets its fingerprint first, and when a new library has only the second part. A film with a match whose first part never had a fingerprint takes its history along under the content of the second;
- `one_episode_of_a_file_can_be_kept`: the other keeps its state and stays an item of its own, also in a new library;
- `a_show_that_is_taken_back_takes_its_episodes_along`: two versions of one episode become two; a choice for an episode of this show is gone, and that episode is not chosen; an episode that was matched to another show by hand keeps its match and its choice; the favourite mark of the show stays; a new match of the show finds the episodes that were taken back through `show_episodes_to_match`;
- `none_on_a_show_without_a_match_leaves_its_episodes`: matches found and chosen stay;
- `a_show_with_two_names_stays_one`: also in a new library, whichever name comes first;
- `another_match_brings_no_details_of_the_first`: and the same key again keeps them;
- extend `another_film_under_the_name_of_a_chosen_one_is_not_that_film` with a provider's title: the item to review has the title and year of the file's name;
- `jobs/tests.rs` of `koma-library`, `a_kept_title_is_not_searched_again`: with `FakeSearch` and a changed file, for a film and a show with a new episode; no match job is left in the queue;
- `user/tests.rs`, `a_match_is_taken_back_as_a_whole_or_not_at_all`: deny the second statement of `take_back`, and nothing has changed;
- `jobs/tests.rs` of `koma-library`, `a_kept_film_with_an_unreadable_part_does_not_stop_the_jobs`: the job after it runs;
- `CHANGES` gets a film with two versions, a show and a kept file that changes. If one passes the limit of 199 statements, raise the limit; do not shorten the changes. `states` gets the new keys.

**Verify:** `cargo test -p koma-db -p koma-library`

### Task 7: Measurement
**Files:** `crates/koma-db/examples/measure.rs`, `docs/testing/performance.md`

- [x] Give the made-up titles a provider's title and 20 credits, and every show episodes with different times.
- [x] Add: `set_watched` on a show with its undo, `finish`, `save_metadata`, and `keep_name` on a film with two versions and on a show with 300 matched episodes. There is no budget for them; record them.
- [x] Run `cargo run --release -p koma-db --example measure` three times on mains power with nothing else running, and report as the section "Library queries of step 11" does. Measure the time to write the library against `main`, taken in turn, and the migration of a version 2 library of 50,000 items as that section did for version 1.
- [x] If a list that a screen asks for is over its budget in any run, the pull request does not go on without a fix. The hero and the genres of films are the closest; nothing here should change them, because neither reads a new column.
- [x] If writing the library takes more than 1.5 times as long as on `main`, find out whether the credits or the triggers cost it, and prepare the statement for the credits once for each item before anything else is tried.

### Task 8: Documents and Gate
- [x] `crates/koma-db/README.md`: the public API; the invariants ("the title of an item is the provider's or that of its name, `files.name_title` and `show_names` keep the name", "the time of a show is that of its latest episode; triggers keep it", "an item that is chosen with a `file:` or `name:` key is one that the user wants without a match"); the fixture of version 2. `crates/koma-core/README.md`.
- [x] Dated notes at the top of [tables of library.db](../specs/2026-12-24-library-db-tables-design.md) (version 3; its row "Taking a match back, splitting versions" is closed, "making an 'other' video a film" is not) and of [tables of user.db](../specs/2026-12-24-user-db-tables-design.md) (`set_watched` went, `choices` can hold an item's own key and rows of it can be deleted).
- [x] `docs/privacy.md`: `user.db` also holds for which files you chose to keep the details of the name. `docs/adr/README.md`: a row for ADR-0070 ("supersedes 0063 in part; refines 0062"), and in the row of ADR-0063 "superseded in part by 0070" with the date.
- [x] `docs/architecture/overview.md` (`koma-db`, `koma-core`), `docs/roadmap.md` (step 11 status).
- [x] `docs/progress.md`: pull request 3 is merged and leaves "In flight"; this one enters. Remove the findings that it closes: pull request 4 of the database reads; the front of Recently added and "Mark as watched" of the queries; taking a match back and splitting versions of the tables. The notes below and the limits of D13, D14 and D20 go into the deferred findings.
- [x] By hand: break each SQL condition and trigger once (Global Constraints).
- [ ] `cargo mutants --list --in-diff` on the diff to `main`; then `cargo xtask windows --base origin/main`, `cargo xtask macos` and `cargo xtask ci --base origin/main`. No GPU window is opened.

## Notes for Later Pull Requests
| For | Note |
|---|---|
| 5 | `save_metadata` replaces everything, so the job merges NFO and provider first. After `keep_name` and after another match the details are gone: queue the enrichment again, for a kept title with the NFO file only. |
| 5 | `PersonRole` of `koma-metadata` has only director, writer and cast, and the TMDB client drops every other job. The billing block of the UI spec also shows music and editor; `CreditRole` has both. |
| 5 | Limit the credits of an item before they are stored. |
| 5 | Fill `photo_hash` and `released` (D19). `PersonCredit` has no photo, and the client does not read `profile_path`; the metadata types keep only the year of `release_date`, `first_air_date` and `air_date`. Take only a date of the form `YYYY-MM-DD`, else none: `koma-db` stores the text as it is. |
| 7 | The watchers have to collect changes before they scan. Each scan has its own time, so two shows that are being copied at once would otherwise change places in Recently added with every file. |
| 10 | At the end of a video: `finish` with the id of the last file, then no more positions for this playback, or the credits bring the film back into Continue watching. `finish` reads the keys at that moment; the rule that no key changes while an item plays stays. |
| 12 | "Remove from Continue watching" can use `Marked` for its undo, which also keeps the time. That closes the finding that the card comes back at the wrong place. It needs a call that clears the position and leaves the mark. |
| 12, 13 | The toast "Marked as watched" goes by `Marked`: with `marked` 0 it must not appear, and with `without_key` above 0 it has to say that so many titles cannot be marked until their files have been read. The UI spec has no text for that yet. |
| 12, 13 | The UI spec gets D7 and D10: what "Mark as watched" does to a show, to a position and to a double episode. |
| 13 | The search for people needs a read, and an index or a full-text table for `credits.name`. That is a new version of `library.db`. |
| 14 | An "other" video that gets the match of a film stays an "other" video, so Films does not show it. Fix match has to change the kind, and taking the match back has to change it back; where the old kind is kept is open. |
| 14 | After another match for a show, its episodes keep the keys of the first one: `show_episodes_to_match` gives only those without a match. Call `keep_name` on the show before the new match, because it finds the episodes by the match that the show has then, or match every episode again. |
| 14 | After "None" on a show, an episode that was matched by hand to another show keeps that match (D15). "None" on the episode takes it back. |
| 14 | `keep_name` and `set_match` change keys, so Fix match must not run for an item that plays, nor for its show. |
| 14 | Two different shows that found the same match cannot be taken apart (D15): which name an episode came from is not stored. |
