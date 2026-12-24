# Database foundation: design

Status: built on `feat/db-foundation` under the owner's delegation, 2026-12-24. Part 8-1 of phase 1 step 8. **[Call]** marks a
judgement call. Basis: [ADR-0006](../../adr/0006-sqlite-library-database.md), [ADR-0027](../../adr/0027-data-lifecycle.md),
[ADR-0028](../../adr/0028-diagnostics-without-telemetry.md), [ADR-0031](../../adr/0031-concurrency-and-lifecycle.md) and
[ADR-0062](../../adr/0062-item-keys-and-file-identity.md).

## 1. Scope
The new crate `koma-db` opens `library.db` and `user.db`, migrates them, backs `user.db` up, and finds and replaces damaged files. It is
synchronous and knows nothing of Tokio; `koma-app` will call it on the blocking pool. Each file has one table, `meta`, with names
and values. Sources, titles, user state, settings, queries joined with `ATTACH` and search follow in later pull requests.

## 2. Interface
```rust
Databases::open(folder: &Path) -> Result<Databases, DbError>
Databases::library_state(&self) -> LibraryState   // Kept, Created, WasDamaged, OtherUser
Databases::user_state(&self) -> UserState         // Kept, Created { backups }
Databases::close(self) -> Result<(), DbError>
check_files(folder: &Path) -> [(DbFile, Result<(), DbError>); 2]
restore_backup(folder: &Path) -> Result<Backup, DbError>   // number and time of the one used
set_aside(folder: &Path, file: DbFile) -> Result<(), DbError>
```
| When | Call |
|---|---|
| Start | `open`; unless the library is `Kept`, everything is scanned |
| `user.db` was `Created` although there are backups | tell the user, who may want `restore_backup`; the next `open` no longer says it |
| After the first frame | `check_files`, on connections of its own, so nothing waits for it. An error with one file does not hide the other |
| `library.db` is damaged | close everything, `set_aside`, `open`. `open` does this itself when it cannot read the file |
| `user.db` is damaged | close everything, ask the user, then `restore_backup` or `set_aside`, then `open`. `open` never decides this |
| Shutdown | `close` |

## 3. Rules
**Recognising a file.** `application_id` is `0x4B6F6D4C` (`KomL`) for `library.db` and `0x4B6F6D55` (`KomU`) for `user.db` **[Call]**, so
the two cannot be confused. A file without id, version and tables is new. Any other id is refused as foreign; a
foreign `library.db` is replaced like a damaged one **[Call]**. Nothing is written to a file before these checks. The
id and version come from the header, before any table is looked at, because this SQLite may take a table that a newer one wrote for damage.

**Settings.** Both files use the write-ahead log. `user.db` has `synchronous = FULL`, so a saved position survives a power
loss; `library.db` has `NORMAL`, which may lose the last changes but keeps the file consistent **[Call]**. `user.db` also has
`fullfsync = ON`, which only macOS uses. (SQLite's "PRAGMA" documentation, checked 2026-12-24.)

**Migrations.** An entry per version, each in one transaction with `user_version`, `application_id` and the version of Koma
that applied it. That last one lets an older Koma say which version wrote a file that is too new; the table `meta` therefore stays in every version **[Call]**.
No released Koma opens these files yet, so version 1 may change until one does.

**One at a time.** `open`, `set_aside` and `restore_backup` hold a lock on the file `koma-db.lock` in the folder from start to
end (`std::fs::File::lock`), so two of these calls, in one process or two, never overlap **[Call]**. A crash releases it. The lock does not
cover the time after `open`: while one Koma uses the databases, another could still set them aside or restore a backup under it. `koma-app` therefore needs
its single-instance guard before it opens the databases (step 11).

**Backups.** `backups/user-<n>.db`. Numbers and not dates, because a clock can be set back **[Call]**. A migration does not start
without its backup, which is written as `user-<n>.tmp` and gets its name when it is complete. The older ones are deleted, down to
three, only after the migration has worked. After a failure nothing is deleted: the migration may have failed because the file is
damaged, and then the new backup can be the only good copy. When the folder cannot be listed, nothing is written.

**Damaged files** become `library-<n>.corrupt` and `user-<n>.corrupt` in the same folder, with their logs. The last one of
`library.db` and the last three of `user.db` are kept **[Call]**: a second damaged file must not replace the first, which may still hold the older history.

**Restoring** takes the newest backup that passes `quick_check` and is not too new. Only a damaged, newer or foreign backup is
passed over; with any other error the search stops, because the newest one may be readable at the next try. The backup gets a new id (ADR-0062) and is written to
`user.db.restored`. Only then is the damaged file moved away and the new one put in its place; if a crash comes between the two, the next `open` finishes it,
after setting aside a log that still lies in the place of `user.db` (`user-<n>.corrupt-wal`). If the damaged file cannot be moved, the copy is
deleted, and so is one that is left over when `user.db` opens.

**Moving files.** A log beside the wrong database damages it, so `-wal`, `-shm` and `-journal` move with their database and before
it. If one of them cannot be moved, the others go back. A move never replaces a file, and a new number is higher than that of
any other file, also of a log alone. Windows does not move open files: the caller closes them first, and otherwise gets an error.

**Errors** name the file, SQLite's result code or the kind of IO error, never SQLite's message, which can hold the path. The
crate logs nothing.

## 4. Dependencies
Checked on crates.io on 2026-12-24: `rusqlite` 0.44.0 (MIT, newest) with the feature `bundled` only, which brings `libsqlite3-sys`
0.41.0 (MIT) with SQLite 3.55.0 (public domain), `fallible-iterator` 0.3.0 and `fallible-streaming-iterator` 0.1.9 (both MIT or Apache-2.0).
`cargo deny` passes without a new exception. The build script of `libsqlite3-sys` 0.41.0 passes `-DSQLITE_ENABLE_FTS5`, and a test
searches with FTS5, so an upgrade that drops it fails.

## 5. Known limits
- An empty (0 bytes) `user.db` is taken for a new one, although it may be what a failing disk left. `user_state` tells how many backups there are.
- `quick_check` finds a broken structure, not changed values in an intact one.
- A folder on a file system without file locks cannot be used: `open` fails.
- Waiting for the lock has no time limit: if another Koma hangs while it holds the lock, `open`, `set_aside` and `restore_backup` wait until it ends.
- A migration that fails at every start adds a backup each time. The first one that works leaves the newest three, which are then copies of the same version.
- A log that was set aside without its database is never deleted.
- A migration that has to rebuild a table which others refer to needs foreign keys switched off outside its transaction. The first such migration adds that.

## 6. Tests
Real files in temporary folders: new, migrated, newer, foreign, damaged at the start and inside, locked; failing migration and backup; both halves of a restore
that a crash cut in two; two opens at once; folders that cannot be listed (Unix only); files that cannot be moved. No coverage exclusion.
