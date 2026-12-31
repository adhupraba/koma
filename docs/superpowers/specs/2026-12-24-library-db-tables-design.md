# Tables of library.db: design

Status: built on `feat/db-library-tables` under the owner's delegation, 2026-12-24. Part 8-4 of phase 1 step 8. **[Call]** marks a
judgement call. Basis: [ADR-0012](../../adr/0012-segment-based-playable-model.md), [ADR-0027](../../adr/0027-data-lifecycle.md),
[ADR-0062](../../adr/0062-item-keys-and-file-identity.md), [ADR-0063](../../adr/0063-watch-history-follows-the-content.md) and the [tables of user.db](2026-12-24-user-db-tables-design.md).

**Note, 2026-12-31:** step 11, pull request 7i ([plan](../plans/2026-12-29-phase1-step11-7-sources-and-scans.md)) adds
version 5 of `library.db`: `beside_files (source, path, size, modified)` (`PRIMARY KEY (source, path)`,
`STRICT, WITHOUT ROWID`) to remember NFO and recognised local artwork files beside videos (D29–D31). `beside_changed`
re-queues `enrich` (and `match` for `none`/`review` films and shows without un-fingerprinted files) with a fresh job
row keeping the higher priority. `clean_up` removes `beside_files` rows of removed sources in its 200-row steps.
Versions 1 to 4 do not change any more.

**Note, 2026-12-29:** step 11, pull request 7a ([ADR-0073](../../adr/0073-keep-user-history-until-removed.md)) stops
`clean_up` from deleting `user_state` or pruning `old_keys`, and runs it in steps of at most 200 files.

**Note, 2026-12-29:** step 11, pull request 5c ([plan](../plans/2026-12-29-phase1-step11-5-enrichment.md)) adds version 4
of `library.db`: `items.enriched`, the job kind `enrich` and `jobs.misses` (the table `jobs` is made anew) and the
triggers `enrich_added`, `enrich_changed` and `enrich_stale`. Versions 1 to 3 do not change any more.

**Note, 2026-12-29:** step 11, pull request 3 ([plan](../plans/2026-12-28-phase1-step11-3-db-reads.md)) adds version 2 of
`library.db`: `items.length`, the view `item_lengths` with triggers that keep the column, and indexes for the orders by
rating and length, for the other videos and for the episodes of a show. Version 1 does not change any more.

**Note, 2026-12-29:** step 11, pull request 4 ([plan](../plans/2026-12-29-phase1-step11-4-db-writes.md)) adds version 3 of `library.db`: what a file name says
(`files.name_title` and `name_year`, `show_names.title` and `year`), the ids and release date of a provider, the table
`credits` in place of `items.credits_json`, and triggers that keep the time of a show at that of its latest episode. It
also takes a match back and splits versions ([ADR-0070](../../adr/0070-the-files-own-details-as-a-choice.md)), which
closes that half of its row below; making an "other" video a film is still open. Version 2 does not change any more.

## 1. Scope
`library.db` gets its tables for files, items, versions and parts, and `koma-db` the calls that change them, move the state of an item to a new
key and forget what has been missing for 30 days. Both files can be used from any thread. Nothing calls it yet.

| Not here | Where |
|---|---|
| Listing folders, finding out what changed, which files are parts of one film | the scanner (8-6) |
| Reading files for the fingerprint, probe results and their columns, the job queue | jobs (8-7) |
| Lists for the screens, search, sort titles, connections of their own for reading | queries (8-5) |
| Taking a match back, splitting versions, making an "other" video a film | Fix match (steps 9 and 11) |

## 2. Tables
They are part of version 1, which may change until a released Koma opens the file. `user.db` gets one more table in its version 1, `choices`.

| Table | Columns |
|---|---|
| `files` | id, source, path, size, modified (ns since 1970), hash (of the fingerprint; empty until it is known), content (the key of the last fingerprint), gone (when a listing first missed the file) |
| `items` | id, kind (film, show, episode, other), key, title, year, show, season, episode, added, match state (none, review, found, chosen) |
| `item_files` | item, file, version, part, chosen (whether the user chose the match for this file) |
| `show_names` | the key that a name of a show gives, show; also after the show has a match |
| `listings` | source, when its last complete listing started |
| `old_keys` | a key that an item of this library had, and since when it does not |
| `choices` (`user.db`) | fingerprint key of a file or name key of a show, episode number as in the name, the key of the match that the user chose |

A season is a number of its episodes and no item, because nothing is stored for it **[Call]**. Ids are never used again, so that one that a job or a
screen still holds never means something else.

## 3. Interface
```rust
Databases::files(source) -> Vec<LibraryFile>
Databases::write(now, |batch| ...) -> T      // one transaction of library.db
Databases::clean_up(now)

save_file(&VPath, FileStat) -> FileId    file_gone(FileId)    listed(SourceId, started)
add_show(&ItemKey, title, year) -> ItemId    add_item(ItemKind, title, year) -> ItemId    add_part(ItemId, FileId, part)
set_fingerprint(FileId, FileStat, &hash) -> bool    set_match(ItemId, &ItemKey, by_user) -> Option<ItemId>    needs_review(ItemId)
```

## 4. Rules
**Threads.** Each file has one connection behind a lock of its own. A batch holds that of `library.db` and takes that of `user.db` only for the moment of
one change, never the other way round, so saving a position never waits for a scan and nothing can block itself.

**Batches.** Everything in one `write` happens or nothing does, also when the commit fails. The caller puts a file and its items into one batch.

**Two steps.** When a key changes, the state is committed in `user.db` before the batch commits in `library.db` (ADR-0062). A crash or an error in between
leaves the old key in `library.db`, and doing it again has the same result.

**Files.**
- A file that a listing misses is marked as gone and hidden, not deleted: its row, match and history stay 30 days. If it comes back, nothing is lost.
- A changed size or time clears the hash. The item keeps its old key until the new fingerprint is known, and then its state is copied.
- A fingerprint counts only if the file still has the size and time it was read with.
- **Moved:** a new file with the fingerprint of a gone one takes the place of its row. A match stays. Without a match the name is all Koma knows, so
  the title comes from the new name, and the state follows through the fingerprint **[Call]**.
- **Copies:** a file with the content of a file whose item has a match joins that item as another version, whether the copy or the match came first. So a film
  that is copied to another drive and then deleted keeps its match and its progress, and what was watched as a copy counts for the film. Copies of the parts of a film make one version again.
- **Names that were exchanged:** if a changed file has a fingerprint that the library knows from another file, it is that file under this name. The state is then
  not copied, or renumbering the episodes of a show would mix up what was watched (ADR-0063). A match
  that Koma found stays with the name instead, with its state.

**Items.**
- The key of a film without a match in several parts is the fingerprint of its first part **[Call]** (left open by ADR-0062).
- A new file can take the place of a part that is gone. The row of the old file goes, so the new one is probed again even with the same content.
- Items without a match can share a key: copies of one file, or the two episodes of one file. Shows without a match share the item too.
- `set_match` makes files of one title versions of one item: if another item has the key already, the files go there as the next version and the other item goes.
- **What the user chose** cannot be found again by a scan, so `user.db` keeps it (ADR-0027): under the fingerprint of every file of the item, or
  the names of a show. A file or show without a match that has a choice gets it at once, also in a new `library.db`. The number of the episode in
  the name tells the episodes of one file apart. When the content of such a file changes, it can be another film under
  the same name: it leaves the chosen item and needs review, and the choice stays with the old content (ADR-0063). In a film in several parts the first
  part decides. A guess that joins a chosen item is not stored as a choice. A match that was only
  found never replaces a chosen one. Choices are not deleted; one takes about 200 bytes **[Call]**. A choice is used at the end of a batch that adds files, so no item goes while the caller still adds parts to it.
- A show is found by its names also after it has a match, so new episodes join it.
- An item without files and a show without episodes go at once.

**Thirty days.** `clean_up` deletes what has been missing for more than 30 days, first the state in `user.db`, then the rows in `library.db`.
- Every source must have been listed completely, starting after the item went missing. A source that is offline stops the clock.
- Nothing is deleted while a file waits for its fingerprint, because it may be the missing one. Files in folders that are left out do not count, since
  nothing reads them.
- The state of a TMDB key also stays while a film, show or episode has no match, because it may be a new copy of that title,
  and while any item needs review **[Call]**.
- A state whose position was saved in the last 30 days stays; a file that is left out can be played too **[Call]**.
- If the computer's clock is behind, the start of the last listing counts as the time when something went missing.
- The clocks are in `library.db`, so a rebuilt one starts without any and deletes nothing.
- Files of a source that the user removed leave the library, but their state stays without a limit: taking a folder out of Koma does not delete
  videos (ADR-0063).

**Left-out folders** keep the rows of their files, so their history stays. The scanner neither lists them nor marks their files as gone, and queries hide
them. A folder is compared by its whole names: leaving out `Noir` leaves `Noir 2` in.

## 5. Known limits
- The scanner should mark what is gone before it stores fingerprints. Otherwise a moved file counts as a copy: nothing is lost, but the film shows the old
  file as a second version until that is marked.
- If only one part of a film in several parts is a copy, that part joins the film with the match and the other parts stay behind as an item of their own.
- A better copy in the place of a file with a chosen match has to be matched again. A change before the first fingerprint is not noticed.
- A file that moves into a folder that is left out counts as missing, and its history goes after 30 days unless it was played there.
- The folder of a drive that is not mounted can look empty. The scanner has to treat a source whose root is missing, or empty although files are
  known in it, as unavailable, and must not call `listed`.
- A choice for an episode in a file with several is not found again if `library.db` is lost and the file got another episode number in its name.
- A player that holds the old key of an item while a match changes it saves the position where nobody looks. The caller has to change no key of an item
  that is playing, or ask for its key again.
- When a film without a match gets its first part after its second, the position of the second part counts for the whole.
- A file that can never be read for its fingerprint keeps everything that is missing. That costs a few rows, not history.
- If the computer's clock jumps ahead by 30 days and every source is listed then, what is missing is forgotten too early.

## 6. Tests
Real files in temporary folders. One test makes every statement of every call fail once, on both files, and checks that `library.db` did not change and that
doing it again gives the same result as without a failure. No coverage exclusion.
