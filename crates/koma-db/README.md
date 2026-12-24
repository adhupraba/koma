# koma-db

Koma's two SQLite files ([ADR-0027](../../docs/adr/0027-data-lifecycle.md)): `library.db`, which a scan can rebuild, and
`user.db`, which nothing can. So far it opens, migrates, backs up, checks and replaces them
([design](../../docs/superpowers/specs/2026-12-24-koma-db-foundation-design.md)). The tables for sources, titles, user state and settings follow;
today each file only has `meta` (names and values).

## Public API
- `Databases::open(folder)`: opens both files, creates what is missing, migrates, and replaces a `library.db` that is damaged or belongs
  to another `user.db`; `library_state()` tells which. `user_state()` tells when `user.db` was missing or empty, and how many backups
  there are. `close()` empties the write-ahead logs and reports errors.
- `check_files(folder)`: reads both files completely (`PRAGMA quick_check`) and gives a result for each. The databases may be open.
- `restore_backup(folder)`: puts the newest usable backup in the place of `user.db` and returns its number and time.
- `set_aside(folder, file)`: renames a file to `*.corrupt`, so that the next `open` creates a new one.
- `DbFile`, `DbError`, `LibraryState`, `UserState`, `Backup`.

## Invariants
- Every call blocks; never call it on the UI thread or directly in async code (ADR-0031). No `unsafe`, no Tokio.
- `user.db` is never replaced or deleted without a call that says so, and never migrated without a backup. No backup is
  deleted after a migration that failed.
- Close all connections before `set_aside` and `restore_backup`: Windows refuses to move an open file, and elsewhere the open
  connection would go on writing to the file that was moved.
- Errors hold no path and no message of SQLite, which can contain one; use `DbFile::sqlite` for every result of `rusqlite`.
  `Databases` has no `Debug`, because a `rusqlite::Connection` prints its path (rusqlite 0.44.0, 2026-12-24).
- Whoever creates, migrates, moves or deletes a database holds `files::lock`. `open`, `set_aside` and `restore_backup` take it, so they
  must not call each other. The lock ends with the call: `koma-app` must have its single-instance guard before it opens the databases.
- Nothing is replaced or deleted because a folder could not be read: `Numbered::list` and `next` return the error, and
  `files::rename` refuses a name that is taken.
- The version is read before any table (`version`): a schema that a newer SQLite wrote looks damaged to this one.
- A database moves together with its `-wal`, `-shm` and `-journal` files (`files::rename`).
- A released migration is never edited. The table `meta` stays in every version, because an older Koma reads from it who wrote the file.

## Facts
- On Windows SQLite reports a folder in the place of a file as `SQLITE_CANTOPEN_ISDIR` (526), on Linux as `SQLITE_CANTOPEN` (14)
  (source of SQLite 3.55.0, 2026-12-24). Compare the low byte.
- `VACUUM INTO` keeps `user_version` and `application_id`, works on a read-only connection, and syncs the copy unless `synchronous` is `OFF`.

## How to test
`cargo test -p koma-db`. The tests write real files to temporary folders. The first build compiles SQLite and needs a C
compiler. From the first release that opens these files, a new migration needs a test with a file of every released version.
