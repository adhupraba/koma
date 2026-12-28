# Queries for the screens and search: design

Status: built on `feat/db-queries` under the owner's delegation, 2026-12-24. Part 8-5 of phase 1 step 8. **[Call]** marks a
judgement call. Basis: [UI spec §2](../../design/ui-spec.md#2-screens), [budgets](../../testing/performance.md#budgets),
the [tables of library.db](2026-12-24-library-db-tables-design.md) and [of user.db](2026-12-24-user-db-tables-design.md).

**Note, 2026-12-29:** step 11, pull request 3 ([plan](../plans/2026-12-28-phase1-step11-3-db-reads.md)) replaces the rule
for Continue watching below: a watched episode now brings the next unwatched episode of its show into the row. It also
closes four rows of the table "Not here": sort by rating, length, a list of all other videos, and which titles the hero
shows. Which episode a show goes on with is decided there too.

## 1. Scope
`koma-db` answers what the screens ask, from the data that exists by now. Nothing calls it yet.

| Screen (UI spec) | Call of `Databases` |
|---|---|
| Home: Recently added, Unwatched, Shows (§2.1) | `titles(TitleQuery { kind, progress, order, limit })` |
| Home: Continue watching | `continue_watching(limit)` |
| Films and Shows: grid, count, sort by added, title or year, Show filter (§2.2) | `titles`, without a limit |
| Files: count on a source, a folder's films, shows and other videos (§2.3) | `source_files()`, `folder_items(source, folder)` |
| Library: numbers, last update, titles that need review (§2.4) | `library_counts()`, `to_review()` |
| Search (§2.5) | `search(text)` |
| Detail: files, episodes (§2.6, §2.7) | `item_files(item)`, `episodes(show)` |
| Everything that shows an item | `cards(items)` |

| Not here | Why |
|---|---|
| Genres, people, ratings, sort by rating, artwork, "More like this", "Try one of these" | their data comes in step 9 |
| Length, "47 min left", sort by length | the probe's results come with the jobs (8-7) |
| Favourite folders | `UserDb::source_folders` has them |
| A list of all other videos | the UI spec shows none: only a tile "Other" on Home, which opens the Files page in the mock-up, the rows in a folder, and the count |
| Recent searches | nothing stores them yet; a setting for step 11 |
| Which titles the hero shows, which episode a show goes on with | the UI spec does not say how they are chosen; step 11 can decide from the cards |

## 2. Lists and cards
A list gives only ids, all of them, so its length is the count; the screen reads the cards near the visible part with `cards` **[Call]**.
An item that went away in between has no card.

- **Progress.** Of an item with files: in progress when it has a position, else watched or unwatched. Of a show, from its episodes only: in progress
  when one has a position or only some are watched, watched when all are. So "Mark as watched" on a show has to mark its episodes; its own
  key only holds the favourite mark **[Call]**. A position counts more than the mark, so marking as watched also has to set the position to zero.
- **What is hidden:** files that are gone, in a folder that is left out, or of a source that was removed (until `clean_up` deletes them); items without another file; shows without another
  episode. No list, count or search has them. `cards` still gives a card for one, because its page can be open
  while the files go; a show then has no episodes and is unwatched **[Call]**. The files of a source that is not connected stay.
- **Continue watching** has the last played first. Files with the same content share a state, as do the episodes of one file, so the first item stands for all of them.
- **Seasons** are counted without the specials, so there are 0 when a show has only specials or counts its episodes through all seasons. The specials come last among the episodes. A show to review comes with the file of its first real episode.
- **A folder** gives the items of the files directly in it, an episode as its show. An item comes once for each of its files there. `koma-app` lists the folder itself and shows files that are not among them by name.
- **Recently added** goes by when the title was added. A new episode does not bring its show to the front **[Call]**.

## 3. Sort titles
`items.sort_title` is written with the title: lower case, compatibility decomposition (NFKD) without the accents of Latin, Greek and Cyrillic letters, without
signs in front and without a leading "the", "a" or "an", unless nothing would be left. Only English articles are dropped **[Call]**. Numbers sort as text, so "10" comes before "2".

Titles are stored in composed form (NFC), with a space for each control character, and a search text is read the same way: macOS can give decomposed names, and FTS5 takes decomposed Korean for other words.

## 4. Search
An FTS5 table holds the words of titles and years, without a copy of the text (`content=''`, `contentless_delete=1`). Triggers on `items` keep it right, so no
later change of a title can forget it. The build script of `libsqlite3-sys` 0.41.0 (SQLite 3.55.0) enables FTS5 (checked 2026-12-24), and the tests search.

- Every word of the text must begin a word of the title or be the beginning of the year, whatever case and accents. The text is quoted, so it holds no operators.
- With a Chinese or Japanese letter in the text, each word can be anywhere in the title, because FTS5 takes a run of these letters for one word. The text then loses signs and an article in front as the sort title does. This reads all titles.
- Groups: films, shows, episodes. In each, titles that begin with the text come first, then by title, episodes by show and number **[Call]**. Other videos are
  not found, as the UI spec has no group for them. All hits are returned, for the count.
- Only the first 16 words count **[Call]**: SQLite refuses expressions that are too deep.

## 5. Connection and speed
The answers need a connection of their own: a batch of a scan holds the one of `library.db` for as long as it takes. `Databases` opens one that only reads, with both files (`ATTACH`); in
WAL mode it sees the last committed state and waits for no writer. One is enough: the slowest answer takes about 25 ms at 50,000 items **[Call]**. Each answer is one statement.

- What is hidden is cached per reader in memory-backed `TEMP` tables (`temp.hidden_files`, `temp.hidden` indexed by rowid), refreshed only when `library.db` `data_version` changes or `user.sources` / excluded `user.source_folders` change (never on playback-state writes).
- Three partial indexes hold films and shows in the three orders, with all that a list needs. One index each finds missing files, titles to review and what is in progress.
- A test checks the plans of the lists and `REFRESH_HIDDEN_FILES`, so that a change does not lose an index unnoticed. The counts, and a search in Chinese or Japanese, read all items.
- [Measured](../../testing/performance.md#library-queries-2026-12-24) and [re-measured with cached hidden sets](../../testing/performance.md#library-queries-with-cached-hidden-sets-2026-12-25): all within the budgets, also while a batch is written and when half of 50,000 files are hidden.

**Changes in version 1 of both files**, which no released Koma has opened: `library.db` gets `items.sort_title`, the table `search` with its triggers and five indexes, `user.db` one index.

## 6. Known limits
- An error names `library.db` although the cause can be in `user.db`. `check_files` tells which file is damaged.
- "oceans" does not find "Ocean's", because the sign ends a word. "ocean" does.
- Thai, Lao, Khmer and Burmese have no spaces between words either; there only the beginning of a run is found.
- A filter on shows looks at every episode; it is the slowest list.
- The speed previously dropped to 60–110 ms p50 when half of 50,000 files were hidden. **Resolved (2026-12-25):** per-reader memory `TEMP` tables (`temp.hidden_files`, `temp.hidden`) keep rows and filtered show grids at 0.25–8.34 ms p50 ([results](../../testing/performance.md#library-queries-with-cached-hidden-sets-2026-12-25)).
- The titles of episodes are searched, not the titles of their shows; those are in the group of shows.

## 7. Tests
Real files in temporary folders, for every rule above; each question also with a file that cannot be read, and while a batch is open. Each
condition in the SQL was changed or removed by hand once to see a test fail, because the mutation gate does not change SQL.
