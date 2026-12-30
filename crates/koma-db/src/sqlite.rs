//! One database file: its version, migrations, backup and check.

use std::fs::{self, File};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};

use crate::error::{DbError, DbFile};
use crate::files::{self, Numbered};

/// How many backups of `user.db` stay (ADR-0027).
const BACKUPS: usize = 3;

/// Puts every change on the disk before it returns. macOS needs `fullfsync` for that; elsewhere it does nothing.
macro_rules! durable {
    () => {
        "PRAGMA synchronous = FULL; PRAGMA fullfsync = ON;"
    };
}

/// Gives a copy of `user.db` an identity of its own.
const NEW_ID: &str = concat!(
    durable!(),
    "UPDATE meta SET value = lower(hex(randomblob(16))) WHERE name = 'id';"
);

/// Waits until no other thread uses the connection. A thread that panicked has left nothing half done, because its
/// transaction was rolled back.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Marks the file as Koma's and as this one of the two: `KomL` and `KomU` in ASCII.
fn application_id(file: DbFile) -> i32 {
    match file {
        DbFile::Library => 0x4B6F_6D4C,
        DbFile::User => 0x4B6F_6D55,
    }
}

/// The backups of the `user.db` in `folder`.
pub(crate) fn backups(folder: &Path) -> Numbered {
    Numbered {
        folder: folder.join("backups"),
        prefix: "user-",
        suffix: ".db",
    }
}

/// Backups that a crash cut short.
fn unfinished_backups(folder: &Path) -> Numbered {
    Numbered {
        suffix: ".tmp",
        ..backups(folder)
    }
}

/// Opens or creates `file` in `folder` and brings it to the newest version, `user.db` after a backup. Also returns the
/// version it had, 0 for a new one. The caller holds the folder's lock.
pub(crate) fn open(
    folder: &Path,
    file: DbFile,
    migrations: &[&str],
) -> Result<(Connection, u32), DbError> {
    let (mut connection, version) = connect(folder, file, migrations)?;
    let due = file == DbFile::User && version > 0 && (version as usize) < migrations.len();
    if due {
        back_up(&connection, folder)?;
    }
    file.sqlite(migrate(&mut connection, file, migrations))
        .map(|()| {
            // Only after a migration that worked. One that fails may have found damage, and then the new backup can be
            // the only good copy, so nothing is deleted.
            if due {
                backups(folder).prune(BACKUPS);
                unfinished_backups(folder).prune(0);
            }
            (connection, version)
        })
}

/// Opens or creates a file that this Koma may use, with its settings, and tells its version.
fn connect(folder: &Path, file: DbFile, migrations: &[&str]) -> Result<(Connection, u32), DbError> {
    let connection = file.sqlite(Connection::open(folder.join(file.name())))?;
    // Nothing is written before the version is known to be one that this Koma may touch.
    let version = version(&connection, file, migrations)?;
    let settings = match file {
        // May lose the last changes at a power loss, never its consistency; a scan finds them again.
        DbFile::Library => {
            "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;"
        }
        // Every change is on the disk when it returns, and so is a backup made with this connection.
        DbFile::User => {
            concat!(
                "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;",
                durable!()
            )
        }
    };
    file.sqlite(connection.execute_batch(settings))
        .map(|()| (connection, version))
}

fn user_version(connection: &Connection) -> rusqlite::Result<u32> {
    connection.pragma_query_value(None, "user_version", |row| row.get(0))
}

/// The version of a file that this Koma may use; 0 for a new, empty one.
pub(crate) fn version(
    connection: &Connection,
    file: DbFile,
    migrations: &[&str],
) -> Result<u32, DbError> {
    // These two are in the file's header. The tables are not looked at before the version is known, because a newer
    // SQLite may have written them in a way that this one takes for damage.
    let id = connection.pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0));
    let (id, version) =
        file.sqlite(id.and_then(|id| user_version(connection).map(|version| (id, version))))?;
    if id == application_id(file) {
        if version as usize > migrations.len() {
            return Err(DbError::Newer {
                file,
                schema: version,
                koma: meta(connection, file, "koma")
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "unknown".to_owned()),
            });
        }
        return Ok(version);
    }
    let tables = connection.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0));
    match (id, version, file.sqlite::<u32>(tables)?) {
        (0, 0, 0) => Ok(0),
        _ => Err(DbError::Foreign(file)),
    }
}

/// Applies the missing migrations, each in a transaction of its own that also stores the new version.
fn migrate(connection: &mut Connection, file: DbFile, migrations: &[&str]) -> rusqlite::Result<()> {
    let id = application_id(file);
    (1_u32..).zip(migrations).try_for_each(|(version, sql)| {
        // The version is read again inside the transaction, in case a program without the lock was faster.
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let applied = user_version(&transaction).and_then(|current| {
            if current >= version {
                return Ok(());
            }
            transaction.execute_batch(&format!(
                "{sql}
                PRAGMA application_id = {id};
                PRAGMA user_version = {version};
                INSERT OR REPLACE INTO meta VALUES ('koma', '{}');",
                env!("CARGO_PKG_VERSION")
            ))
        });
        applied.and_then(|()| transaction.commit())
    })
}

/// A value of the table `meta`.
pub(crate) fn meta(
    connection: &Connection,
    file: DbFile,
    name: &str,
) -> Result<Option<String>, DbError> {
    let sql = "SELECT value FROM meta WHERE name = ?1";
    file.sqlite(
        connection
            .query_row(sql, [name], |row| row.get(0))
            .optional(),
    )
}

/// Writes a value of the table `meta`.
pub(crate) fn set_meta(
    connection: &Connection,
    file: DbFile,
    name: &str,
    value: &str,
) -> Result<(), DbError> {
    let sql = "INSERT OR REPLACE INTO meta VALUES (?1, ?2)";
    file.sqlite(connection.execute(sql, [name, value]).map(drop))
}

/// Moves what the write-ahead log holds into the database, as far as other connections allow.
pub(crate) fn checkpoint(connection: &Connection, file: DbFile) -> Result<(), DbError> {
    file.sqlite(connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);"))
}

/// Copies `user.db` into the folder of backups. The copy gets its name when it is complete, and never
/// that of another file.
fn back_up(connection: &Connection, folder: &Path) -> Result<(), DbError> {
    let backups = unfinished_backups(folder);
    let unfinished = fs::create_dir_all(&backups.folder)
        .and_then(|()| backups.next())
        .and_then(|path| File::create_new(&path).map(|_| path))?;
    let target = unfinished.with_extension("db");
    let written = vacuum_into(connection, &unfinished)
        .and_then(|()| files::rename(&unfinished, &target).map_err(DbError::from));
    if written.is_err() {
        files::remove(&unfinished).ok();
    }
    written
}

/// Writes a compact copy of `user.db`, on the disk when this returns: `SQLite` syncs it unless the connection has
/// `synchronous = OFF`.
fn vacuum_into(connection: &Connection, target: &Path) -> Result<(), DbError> {
    // As text whatever the bytes are, because a Unix path need not be UTF-8.
    let target = ValueRef::Text(target.as_os_str().as_encoded_bytes());
    DbFile::User.sqlite(connection.execute("VACUUM INTO ?1", [target]).map(drop))
}

/// Writes a sound backup of `user.db` to `target`, with a new identity, so that a `library.db` made with the damaged
/// file is not taken for its own.
pub(crate) fn copy_backup(
    backup: &Path,
    target: &Path,
    migrations: &[&str],
) -> Result<(), DbError> {
    let file = DbFile::User;
    files::remove(target)?;
    let connection = open_read_only(backup, file)?;
    version(&connection, file, migrations)
        .and_then(|version| match version {
            // An empty file is no backup.
            0 => Err(DbError::Damaged(file)),
            _ => check(&connection, file),
        })
        .and_then(|()| file.sqlite(connection.execute_batch(durable!())))
        .and_then(|()| vacuum_into(&connection, target))?;
    file.sqlite(Connection::open(target).and_then(|copy| copy.execute_batch(NEW_ID)))
}

/// Opens a file for reading only. It is not created.
pub(crate) fn open_read_only(path: &Path, file: DbFile) -> Result<Connection, DbError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY.union(OpenFlags::SQLITE_OPEN_NO_MUTEX);
    file.sqlite(Connection::open_with_flags(path, flags))
}

/// Reads the whole file and fails with `Damaged` when its structure is broken.
pub(crate) fn check(connection: &Connection, file: DbFile) -> Result<(), DbError> {
    let result: String =
        file.sqlite(connection.query_row("PRAGMA quick_check(1)", [], |row| row.get(0)))?;
    if result == "ok" {
        Ok(())
    } else {
        Err(DbError::Damaged(file))
    }
}

#[cfg(test)]
mod tests;
