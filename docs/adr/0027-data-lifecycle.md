# ADR-0027: Data lifecycle

- **Status:** Accepted; superseded in part by [ADR-0066](0066-named-threads-instead-of-tokio.md) (2026-12-28) and
  [ADR-0073](0073-keep-user-history-until-removed.md) (2026-12-29)
- **Date:** 2026-12-01
- **Proposed by:** Claude · **Approval:** project owner, 2026-12-03 (design approval)
- **Related:** [ADR-0006](0006-sqlite-library-database.md), [ADR-0021](0021-media-server-libraries.md)

## Context
[ADR-0006](0006-sqlite-library-database.md) chose SQLite with "versioned migrations" and nothing more. Watch
history, ratings, playlists and settings are the one thing users cannot recreate, and under trunk-based
development every schema change ships to real users. An unreachable share must not look like a deleted one.

## Decision
- **Two database files** **[Call]**: `library.db` holds what a rescan can rebuild (files, probe results,
  items, metadata, artwork index, ratings cache, FTS5 index, jobs); `user.db` holds what users cannot
  recreate (source definitions, `user_state`, the user's own ratings, playlists, collections, Home rows,
  settings). Queries join them with `ATTACH`. In WAL mode a transaction is atomic per file, not across attached
  files (SQLite "WAL" documentation, checked 2026-12-01), so no operation may need a cross-file transaction.
- **Stable identity for user state.** `user_state` is keyed by a stable item key, not a row id: `tmdb:movie:<id>`,
  `tmdb:episode:<show id>:<season>:<episode>`, `server:<server id>:<item id>`, and for unmatched files a content
  fingerprint (size plus a hash of the first and last 64 KiB) **[Call]**. Rescans, renamed or moved files and a
  rebuilt `library.db` keep the history; Fix match moves the user state to the new key.
- **Migrations.** Forward-only, numbered, embedded in the binary, each in one transaction; `PRAGMA user_version`
  stores the schema version and `PRAGMA application_id` marks the file as Koma's. A small runner in `koma-db`
  applies them (no extra dependency) **[Call]**. Tests migrate a fixture database of every released schema to the
  current one.
- **Newer schema than the app.** Koma refuses to open the file and says which version created it; it never
  migrates downwards. The pre-migration backup (below) is the way back after a downgrade.
- **Backup before migrating.** Before any migration of `user.db`, Koma copies it with `VACUUM INTO` into a
  `backups/` folder next to it and keeps the last three copies **[Call]**. `library.db` is not backed up; it can
  be rebuilt.
- **Integrity check and recovery.** `PRAGMA quick_check` runs on both files at start-up, after the first frame,
  on the blocking pool. A damaged `library.db` is renamed to `*.corrupt` and rebuilt by a rescan. A damaged
  `user.db` is kept for diagnostics and Koma offers to restore the newest backup.
- **Unavailable is not deleted.** Each source has an availability state (online, offline, error). Items of an
  unavailable source stay in the library, marked unavailable ([UI spec §2.3](../design/ui-spec.md#23-files)).
  An item is removed only after a successful listing of its folder shows the file is gone; its user state stays
  under its stable key for 30 days **[Call]**, so a file that comes back keeps its history.
- **Offline work.** Metadata, artwork and ratings jobs that fail because the network or a source is unavailable
  stay queued and retry with exponential backoff (capped at one hour **[Call]**); nothing is dropped.
- **Export and import** (phase 2 **[Call]**): user data (watch state, ratings, favourites, playlists,
  collections, Home rows, settings without secrets) as versioned JSON; import merges by stable key. This is a
  portability and recovery tool, not sync.
- **Uninstall** leaves user data in place, following each OS's convention; the
  [privacy statement](../privacy.md) says where it is and how to delete it.

## Consequences
- Corruption or a broken migration of the rebuildable file loses nothing irreplaceable.
- Every schema change needs a migration, a fixture-based upgrade test and, for `user.db`, a backup.
- Downgrades after a schema change need a manual restore; release notes say when a release migrates.

## Alternatives considered
- **One database file:** simpler queries, but recovery from corruption would risk user data. Rejected.
- **A migration crate:** possible; a few dozen lines over `user_version` meet the need without a dependency.
- **Treat an unreachable source as empty:** silent loss of items and history. Rejected.
