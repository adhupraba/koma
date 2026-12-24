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
Databases::close(self) -> Result<(), DbError>
damaged_files(folder: &Path) -> Result<Vec<DbFile>, DbError>
restore_backup(folder: &Path) -> Result<(), DbError>
set_aside(folder: &Path, file: DbFile) -> Result<(), DbError>
```
| When | Call |
|---|---|
| Start | `open`; unless the library is `Kept`, everything is scanned |
| After the first frame | `damaged_files`, on connections of its own, so nothing waits for it |
| `library.db` is damaged | close everything, `set_aside`, `open`. `open` does this itself when it cannot read the file |
| `user.db` is damaged | close everything, ask the user, then `restore_backup` or `set_aside`, then `open`. `open` never decides this |
| Shutdown | `close` |

## 3. Rules
**Recognising a file.** `application_id` is `0x4B6F6D4C` (`KomL`) for `library.db` and `0x4B6F6D55` (`KomU`) for `user.db` **[Call]**, so
the two cannot be confused. A file without id, version and tables is new. Any other id is refused as foreign; a
foreign `library.db` is replaced like a damaged one **[Call]**. Nothing is written to a file before these checks.

**Settings.** Both files use the write-ahead log. `user.db` has `synchronous = FULL`, so a saved position survives a power
loss; `library.db` has `NORMAL`, which may lose the last changes but keeps the file consistent **[Call]**. `user.db` also has
`fullfsync = ON`, which only macOS uses. (SQLite's "PRAGMA" documentation, checked 2026-12-24.)

**Migrations.** An entry per version, each in one transaction with `user_version`, `application_id` and the version of Koma
that applied it. That last one lets an older Koma say which version wrote a file that is too new; the table `meta` therefore stays in every version **[Call]**.
No released Koma opens these files yet, so version 1 may change until one does.

**Backups.** `backups/user-<n>.db`, the three highest numbers are kept. Numbers and not dates, because a clock can be set
back **[Call]**. A migration does not start without its backup. One that fails is deleted. One that a crash cuts short stays; restoring skips it.

**Damaged files** become `library-<n>.corrupt` and `user-<n>.corrupt` in the same folder, with their logs. The last one of
`library.db` and the last three of `user.db` are kept **[Call]**: a second damaged file must not replace the first, which may still hold the older history.

**Restoring** takes the newest backup that passes `quick_check` and is not too new, gives it a new id (ADR-0062) and writes it to
`user.db.restored`. Only then is the damaged file moved away and the new one put in its place; if a crash comes between the two, the next `open` finishes it.

**Moving files.** A log beside the wrong database damages it, so `-wal`, `-shm` and `-journal` move with their database and before
it. Windows does not move open files: the caller closes them first, and otherwise gets an error with the file still in place.

**Errors** name the file, SQLite's result code or the kind of IO error, never SQLite's message, which can hold the path. The
crate logs nothing.

## 4. Dependencies
Checked on crates.io on 2026-12-24: `rusqlite` 0.44.0 (MIT, newest) with the feature `bundled` only, which brings `libsqlite3-sys`
0.41.0 (MIT) with SQLite 3.55.0 (public domain), `fallible-iterator` 0.3.0 and `fallible-streaming-iterator` 0.1.9 (both MIT or Apache-2.0).
`cargo deny` passes without a new exception. The build script of `libsqlite3-sys` 0.41.0 passes `-DSQLITE_ENABLE_FTS5`, and a test
searches with FTS5, so an upgrade that drops it fails.

## 5. Known limits
- An empty (0 bytes) `user.db` is taken for a new one, although it may be what a failing disk left. Its backups stay.
- `quick_check` finds a broken structure, not changed values in an intact one.
- A migration that fails at every start makes a backup each time, so after three starts only copies of the current version are left.
- A migration that has to rebuild a table which others refer to needs foreign keys switched off outside its transaction. The first such migration adds that.

## 6. Tests
Real files in temporary folders: new, migrated, newer, foreign, damaged at the start and inside, locked; failing migration and backup; both halves of a restore
that a crash cut in two; files that cannot be moved. No coverage exclusion.
