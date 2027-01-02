# koma-db

Koma's two SQLite files ([ADR-0027](../../docs/adr/0027-data-lifecycle.md)): `library.db`, which a scan can rebuild, and
`user.db`, which nothing can. So far it opens, migrates, backs up, checks and replaces them
([design](../../docs/superpowers/specs/2026-12-24-koma-db-foundation-design.md)), and `user.db` holds sources, their folders, the state of
items and settings ([design](../../docs/superpowers/specs/2026-12-24-user-db-tables-design.md)). `library.db` holds files (with probe results), items (with versions and parts) and the persistent priority job queue
([design](../../docs/superpowers/specs/2026-12-24-library-db-tables-design.md),
[jobs](../../docs/superpowers/specs/2026-12-24-library-jobs-design.md)). It answers what the screens ask and searches
([design](../../docs/superpowers/specs/2026-12-24-library-queries-design.md)).

## Public API
- `Databases::open(folder)`: opens both files, creates what is missing, migrates, and replaces a `library.db` that is damaged or belongs
  to another `user.db`; `library_state()` tells which. `user_state()` tells when `user.db` was missing or empty, and how many backups
  there are. `close()` empties the write-ahead logs and reports errors.
- `Databases::user() -> &UserDb`, with the types of `koma-core`:
  - `add_source(name, root)`, `sources()`, `remove_source(id)`;
  - `source_folders(id)`, `set_folder_included(path, bool)`, `set_folder_favourite(path, bool)`;
  - `item_state(key)`, `set_position(key, position, now)`, `set_favourite(key, bool)`;
  - `offline_mode()`, `first_start_notice_seen()`, `subtitle_style()` and their `set_` calls.
- `Databases::set_watched(item, watched)` marks a film, an episode, another video or every episode of a show that can be seen, and returns what
  it changed as `Marked`; `undo(&marked)` puts it back. `finish(file, now)` marks what a file holds as watched at the end of
  a video.
- `Databases::files(source)`: the files that the library knows, also those that are gone, for comparing with a listing.
- `Databases::file_at(path)`: the file at a path that is not gone, also one in a folder that is left out;
  `items_of_file(file)`: the items that hold it, by id.
- `Databases::beside_files(source)`: the NFO and recognised local artwork files remembered beside videos in a source,
  ordered by path (version 5 of `library.db`).
- `Databases::file(file)`, `file_probe(file)`, `match_item(item)`, `show_episodes_to_match(show)`,
  `next_job(now, kinds, skip_item)` (also picking jobs whose `not_before` is more than `LONGEST_WAIT` ahead),
  `retry_source(source)` (resets `attempts` and `not_before` for all jobs of a source, leaving `misses`), and
  `set_playing(item)` (records the playing item under the library lock and returns its key): reads and controls for
  probing, matching and the persistent priority job queue. `Databases::library` uses `parking_lot::FairMutex`
  ([ADR-0076](../../docs/adr/0076-fair-mutex-for-library-db-writer.md)) so back-to-back writers cannot starve
  `set_playing`.
- For the enrichment job: `details_item(item)`, `folder_is_shared(item, source, folder, by_shows)` (whether the
  folder, or one below it, holds a file of another item; with `by_shows` only an episode of another show counts) and
  `queue_old_details(now)`, which queues the matched titles whose details are due
  ([ADR-0071](../../docs/adr/0071-details-and-pictures-kept-for-180-days.md)) and the matched and kept titles without
  saved details that lost their job. Nothing calls it yet.
- For a refresh: `queue_all_details()` queues the details of every matched and kept title, ready at once with
  `attempts` and `misses` at 0, leaves the saved details as they are and returns how many titles there are. A job
  keeps its priority. Titles whose files are missing or left out count too, so the number can be larger than what the
  library shows. Nothing calls it yet.
- For what is on screen: `raise_enrich(items)` raises the waiting `enrich` jobs of these items to
  `job_priority::VISIBLE`. It raises existing jobs only and never queues one.
- `Databases::write(now, |batch| ...)`: changes `library.db` in one transaction. `LibraryBatch` has
  - `save_file(path, stat)`, `file_gone(id)`, `listed(source, started)`, `save_beside(file)`, `forget_beside(path)`,
    `beside_changed(files)` (deletes and inserts new job rows so a running job cannot clear the wish, keeping the higher
    priority; `match` only for `none`/`review` films and shows with no live non-empty un-fingerprinted file);
  - `add_show(key, title, year)`, `add_item(kind, title, year)`, `add_part(item, file, part)`, `film_for_part(file, part)`;
  - `set_fingerprint(file, stat, hash)`, `set_match(item, key, by_user)`, `needs_review(item)`, which also move the state in `user.db`.
    What the user chose is stored there too and applied again when the content or the show is new, but not to other
    content under the same name ([ADR-0063](../../docs/adr/0063-watch-history-follows-the-content.md)). Both can make items one: use the returned id, and no
    id of an item that was read before `set_fingerprint`;
  - `keep_name(item)`: the user wants what the name of the file says, and no match ([ADR-0070](../../docs/adr/0070-the-files-own-details-as-a-choice.md)).
    It takes a match back, gives each version its own item again and returns the items that have the files now;
  - `set_probe(file, stat, info)`, `set_probe_error(file, stat, error)`, `save_metadata(item, metadata)`,
    `save_details(item, metadata, saved)`, `item_is(item, key, state)`, `count_miss(job)`, `item_key(item)`, `enqueue_matches_for_file(path)`, `enqueue_job(target, priority)`, `complete_job(job)` and
    `fail_job(job, expected_attempts, not_before)` (updates only while `attempts` matches `expected_attempts`).
- `Databases` implements `koma_core::LibraryStore` and `koma_core::JobStore`; `LibraryBatch` implements
  `koma_core::LibraryWrite` and `koma_core::JobWrite` (converting `DbError` into `koma_core::StoreError`, also with `From`).
- What the screens show, as ids:
  - `titles(&TitleQuery)`: films and shows by kind, progress, genre and favourite, ordered by added, title, year, rating
    or length; `other_videos()`;
  - `continue_watching(limit)`, `featured(limit)` for the hero, `episodes(show)`;
  - `next_episode(episode)` for Up next, `episode_to_play(show)` for Play on a show;
  - `search(text)`, `folder_items(source, folder)`, `to_review()`;
  - `subfolders(source, folder)` for the folders of a folder page that hold a file further down. It seeks from
    folder to folder in the index of the paths and does not read their files one by one.
- And what to show of them: `cards(ids)`, `genres(kind)` with a title for each, `item_details(item)`,
  `item_files(item)` with the id of each file, `source_files()`, `has_files(source)`, `library_folders()`, `library_counts()`. Of all these questions only
  `cards` and `item_details` answer for an item that is gone, left out or of a removed source, because they answer for
  any id they are given.
- `Databases::clean_up(now) -> bool`: forgets up to 200 files and removed-source `beside_files` rows per transaction
  (removed sources' files first, then removed sources' `beside_files`, then files missing for 30 days once every source
  was listed since) and items without files, returning whether more work remains. User history in `user.db` and
  `old_keys` stay ([ADR-0073](../../docs/adr/0073-keep-user-history-until-removed.md)).
- `look_at_user(folder)`: tells before `open` whether `user.db` is missing and how many backups there are, as `UserFile`.
  It reads names and sizes only, so a program can ask the user first and a kill while it asks loses nothing.
- `check_files(folder)`: reads both files completely (`PRAGMA quick_check`) and gives a result for each. A file of a
  newer Koma gives `Newer` and one of something else `Foreign`, without being read further, so that neither passes for
  damaged. The databases may be open.
- `restore_backup(folder)`: puts the newest usable backup in the place of `user.db` and returns its number and time.
- `set_aside(folder, file)`: renames a file to `*.corrupt`, so that the next `open` creates a new one.
- `DbFile`, `DbError`, `LibraryState`, `UserState`, `UserFile`, `Backup`, `Marked`; metadata is the `ItemMetadata` and `ItemDetails` of
  `koma-core`.

## Invariants
- `next_job` reads along the index `jobs_order`, so that its cost is the jobs it steps over and not all that are ready
  ([measured](../../docs/testing/performance.md#the-next-job-of-step-11-pull-request-7e-1-2026-12-30)).
- Every call blocks; never call it on the UI thread or directly in async code (ADR-0031). No `unsafe`, no Tokio.
- `user.db` is never replaced or deleted without a call that says so, and never migrated without a backup. No backup is
  deleted after a migration that failed.
- Close all connections before `set_aside` and `restore_backup`: Windows refuses to move an open file, and elsewhere the open
  connection would go on writing to the file that was moved.
- `files.name_title` and `show_names` keep what a name says about a title, so that a provider's title can be taken
  away. An item with a match can show an older title until metadata is saved: a moved or renamed file changes
  `name_title`, not `items.title`.
- The time a show was added is that of its latest episode; triggers keep it.
- The details of an item belong to its key. A new key clears `items.enriched` (trigger `enrich_stale`), and a job asks
  `item_is` before it saves or ends. `items.enriched` notes what the saved details came from (`koma_core::Saved`): NULL
  nothing was saved, 0 nothing in it, 1 the files alone, else when a provider answered, in milliseconds since 1970.
- Version 4 of `library.db` queues the enrichment itself: the triggers `enrich_added` and `enrich_changed` do it for
  every new episode and other video, for a film or show that gets a match or is kept, and when a key changes. A job
  that waits after a failure starts anew, with `attempts` and `misses` at 0. Its priority is below that of matching, so the match comes first.
- An item has a match when its key starts with `tmdb:`. One that is `chosen` with a `file:` or `name:` key is one that the
  user wants without a match.
- Errors hold no path and no message of SQLite, which can contain one; use `DbFile::sqlite` for every result of `rusqlite`.
  `Databases` has no `Debug`, because a `rusqlite::Connection` prints its path (rusqlite 0.44.0, 2026-12-24).
- Whoever creates, migrates, moves or deletes a database holds `files::lock`. `open`, `set_aside` and `restore_backup` take it, so they
  must not call each other. The lock ends with the call: `koma-app` must have its single-instance guard before it opens the databases.
- Nothing is replaced or deleted because a folder could not be read: `Numbered::list` and `next` return the error, and
  `files::rename` refuses a name that is taken.
- The version is read before any table (`version`): a schema that a newer SQLite wrote looks damaged to this one.
- A database moves together with its `-wal`, `-shm` and `-journal` files (`files::rename`).
- `SQLite` deletes the log beside a database that is missing or empty when it opens it, so `open` first sets the files
  beside such a `user.db` aside to the next damaged name, where they stay.
- What the screens read has a third connection, which only reads both files and waits for no batch; it sees what was committed. It must close first (`Databases::reader`).
- `items.sort_title` is written wherever a title is (`title::sort_title`). Triggers keep the table `search` as `items` is.
- `items.length` is what the view `item_lengths` says; triggers keep it. A show has none.
- `user_state.played` decides where a show goes on: the episode played last says which one Continue watching and
  `episode_to_play` offer. A change that stores no time does not move a show.
- Hidden files and items are cached per reader in memory-backed `TEMP` tables (`temp.hidden_files`, `temp.hidden` indexed by rowid) and refreshed inside the query's `Deferred` transaction only when `library.db` `data_version` changes or `user.sources` / excluded `user.source_folders` change (never on playback-state writes). Every visibility-aware query reads through `with_hidden` and `temp.hidden*`, or it shows files that are gone or left out.
- Any thread can use `Databases`. Each file has one connection behind its own lock for changes. A batch holds the lock of `library.db` and takes that of
  `user.db` for one change at a time, never the other way round; so saving a position never waits for a scan, and the two cannot block each other.
  Inside `write` neither `write`, `files` nor `clean_up` may be used, because the lock is not reentrant.
- When a key changes, `user.db` is committed before `library.db` (ADR-0062). What fails in between is done again.
- User history (`user_state`, `choices`) and `old_keys` are never deleted automatically ([ADR-0073](../../docs/adr/0073-keep-user-history-until-removed.md)); `files.gone` counts 30 days in `library.db` only for rebuildable rows.
- The scanner puts a file and its items into one batch, marks missing files before it stores fingerprints, neither lists nor marks files
  in folders that are left out, treats a source whose root is missing, or empty although files are known in it, as unavailable, and calls `listed` only for a listing without errors, with the time it started.
- No key of an item changes while it plays, or the player asks for the key again: it saves the position under the key it has.
- A change of `user.db` is one statement or one transaction, so none is ever half done. A setting gets a typed call and no caller sees its name or text.
- A statement that writes and returns a row runs through `query_one`, never `query_row`. `query_row` stops at the row, and rusqlite drops
  the error of the commit that follows, so it would report a change that was not saved (rusqlite 0.44.0, 2026-12-24). `execute` is fine.
- The id of a removed source is never given to another one: `library.db` may still hold files of the old one.
- A released migration is never edited. The table `meta` stays in every version, because an older Koma reads from it who wrote the file.

## Facts
- On Windows SQLite reports a folder in the place of a file as `SQLITE_CANTOPEN_ISDIR` (526), on Linux as `SQLITE_CANTOPEN` (14)
  (source of SQLite 3.55.0, 2026-12-24). Compare the low byte.
- `VACUUM INTO` keeps `user_version` and `application_id`, works on a read-only connection, and syncs the copy unless `synchronous` is `OFF`.

## How to test
`cargo test -p koma-db`. The tests write real files to temporary folders. The first build compiles SQLite and needs a C
compiler. A test lets every statement of every change fail once, through the authorizer of SQLite (feature `hooks` of `rusqlite`, in tests only). A new
change gets a line there, and a new question one in `QUESTIONS`. The mutation gate does not change SQL text, so check by hand that a test fails for each condition in a statement. From the first release that opens these files, a new migration needs a test with a file of every released version.

A migration is tested with the schema of an earlier version, kept as SQL in `tests/fixtures` (`library-v1.sql` to
`library-v4.sql` are versions 1 to 4 of `library.db`, with a few made-up rows and the header values). The test builds the
file from that text, opens it with `Databases::open` and compares what was made. A second test holds each text against the
entries of `schema.rs` up to its version, so that a released migration cannot change unseen. For a new version, add its
fixture and leave the old ones.

`cargo run --release -p koma-db --example measure` measures the questions on made-up libraries of 10,000 and 50,000 items
([queries](../../docs/testing/performance.md#library-queries-of-step-11-2026-12-29),
[writes](../../docs/testing/performance.md#library-writes-of-step-11-2026-12-29)), and times what the user and the player
change.
