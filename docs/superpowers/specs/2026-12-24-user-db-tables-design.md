# Tables of user.db: design

Status: built on `feat/db-user-tables` under the owner's delegation, 2026-12-24. Part 8-3 of phase 1 step 8. **[Call]** marks a
judgement call. Basis: [ADR-0027](../../adr/0027-data-lifecycle.md), [ADR-0062](../../adr/0062-item-keys-and-file-identity.md) and the
[database foundation](2026-12-24-koma-db-foundation-design.md).

## 1. Scope
`user.db` gets its tables for sources, folders, the state of items and settings, and `koma-db` the calls that read and write them.
`koma-core` gets the types they share. Nothing calls them yet.

| Not here | Where |
|---|---|
| Computing the fingerprint of a file | with the scanner's jobs |
| Copying the state to a new key, the 30 days for missing items and the column they need, lists of items in progress | with the tables of `library.db` and the queries |
| When a film counts as watched or in progress | with the queries and the player (step 11) |
| Traits such as a library store | with the scanner, their first user; one without two implementations is not allowed (AGENTS.md §1) |
| Address and user name of a share, and the kind of a source | step 10. Every source is a local folder until then, so a kind would say nothing **[Call]** |
| Playlists, ratings, Home rows | their features |

## 2. Tables
They are part of version 1, which may change until a released Koma opens the file.

| Table | Columns |
|---|---|
| `sources` | id (never used again), name, root (unique) |
| `source_folders` | source, path, included, favourite; removed with the source |
| `user_state` | key, position (ns), played (when the position was saved, ms since 1970), watched, favourite |
| `settings` | name, value |

## 3. Interface
```rust
Databases::user(&self) -> &UserDb

add_source(name, root) -> SourceId        sources() -> Vec<Source>        remove_source(id)
source_folders(id) -> Vec<SourceFolder>   set_folder_included(&VPath, bool)   set_folder_favourite(&VPath, bool)
item_state(&ItemKey) -> ItemState         set_position(&ItemKey, MediaTime, SystemTime)
set_watched(&ItemKey, bool)               set_favourite(&ItemKey, bool)
offline_mode() / set_offline_mode(bool)   subtitle_style() / set_subtitle_style(TextStyle)
```
All return a `Result` with `DbError`.

## 4. Rules
- **One statement per change**, so a crash never leaves half of one, and saving a position cannot undo a mark that was set meanwhile.
- **Keys** are built only by `ItemKey`, in the forms of ADR-0062. Its `Debug` leaves the key out, because it can hold a title (ADR-0028).
- **A source** is found by its root. Adding the same root again keeps the id and the folders and takes the new name **[Call]**. Roots are
  compared as text, so the caller gives them in one form. A root is text: a folder whose path is not valid Unicode cannot be a source **[Call]**.
- **Removing a source** keeps the state of its items (ADR-0027).
- **Folders** have a row only once something was chosen. A folder without one is included and no favourite. What lies inside
  a folder that is left out is left out too, whatever its own row says **[Call]**, because making a folder a favourite also creates a row.
- **The time of the last playing** changes only with the position; ADR-0062 needs it to decide which of two positions wins.
  The caller gives the time, so tests do not depend on the clock.
- **Watched and position** are independent: a film that is watched again has both. "Remove from Continue watching" saves the zero position.
- **Settings** are text under a name, behind typed calls. Only two exist, whose types and use are known: the offline mode and the look of
  subtitles. Each other one comes with the feature that reads it **[Call]**. An unknown value never stops Koma: it gives the default, except
  for the offline mode, where it counts as on, so that nothing is sent against the user's wish **[Call]**.

## 5. Known limits
- `UserDb` is reached through `Databases`, which one thread uses at a time. Saving a position must not wait for a scan, so the two files
  have to be usable from two threads before the scanner writes. That comes with the tables of `library.db`.
- On Windows two spellings of one folder that differ in case are two roots.

## 6. Tests
Real files in temporary folders, opened again between writing and reading: every call, a source that does not exist, values Koma does not
know, and every call with its table missing. No coverage exclusion.
