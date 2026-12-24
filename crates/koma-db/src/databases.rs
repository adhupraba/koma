//! Both files together, and what happens to a damaged one.

use std::fs;
use std::io;
use std::path::Path;

use rusqlite::Connection;

use crate::error::{DbError, DbFile};
use crate::files::{self, Numbered};
use crate::schema::{CURRENT, Schemas};
use crate::sqlite;

/// A restored `user.db` that is complete but not yet in its place.
const RESTORED: &str = "user.db.restored";

/// What [`Databases::open`] found in the place of `library.db`. Unless it was kept, everything has to be scanned again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryState {
    /// The library of this `user.db`.
    Kept,
    /// Nothing; it was created.
    Created,
    /// A damaged or foreign file; it was set aside and a new one created.
    WasDamaged,
    /// The library of another `user.db`, for example of the one before a backup was restored; it was deleted and a new
    /// one created, because the numbers of its sources mean something else here.
    OtherUser,
}

/// The two open databases. No `Debug`, because a `Connection` prints its path.
pub struct Databases {
    library: Connection,
    user: Connection,
    library_state: LibraryState,
}

impl Databases {
    /// Opens both files in `folder`, creates what is missing and brings them to the current version. `user.db` is backed
    /// up before it changes; a damaged `library.db` is replaced.
    ///
    /// # Errors
    /// - [`DbError::Newer`] when a newer Koma has written one of the files. Neither is migrated down.
    /// - [`DbError::Damaged`] or [`DbError::Foreign`] for `user.db`, which stays as it is: ask the user, then call
    ///   [`restore_backup`] or [`set_aside`] and open again.
    /// - [`DbError::Sqlite`] and [`DbError::Io`] for everything else, such as a full disk.
    pub fn open(folder: &Path) -> Result<Databases, DbError> {
        Databases::open_with(folder, CURRENT)
    }

    fn open_with(folder: &Path, schemas: Schemas) -> Result<Databases, DbError> {
        fs::create_dir_all(folder).and_then(|()| finish_restore(folder))?;
        let user = sqlite::open(folder, DbFile::User, schemas.user)?;
        let id = sqlite::meta(&user, DbFile::User, "id")?.unwrap_or_default();
        let (library, library_state) = match open_library(folder, &id, schemas.library) {
            Err(DbError::Damaged(_) | DbError::Foreign(_)) => {
                set_aside(folder, DbFile::Library)?;
                open_library(folder, &id, schemas.library)
                    .map(|(library, _)| (library, LibraryState::WasDamaged))
            }
            other => other,
        }?;
        Ok(Databases {
            library,
            user,
            library_state,
        })
    }

    /// What was found in the place of `library.db`.
    #[must_use]
    pub fn library_state(&self) -> LibraryState {
        self.library_state
    }

    /// Moves everything from the write-ahead logs into the files and closes them (ADR-0031). Dropping closes them too,
    /// but tells no error; nothing is lost either way, because the logs are read at the next start.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`], after both files were tried.
    pub fn close(self) -> Result<(), DbError> {
        let user = sqlite::checkpoint(&self.user, DbFile::User);
        user.and(sqlite::checkpoint(&self.library, DbFile::Library))
    }
}

/// Opens `library.db` and makes sure that it belongs to the `user.db` with this id.
fn open_library(
    folder: &Path,
    user: &str,
    migrations: &[&str],
) -> Result<(Connection, LibraryState), DbError> {
    let file = DbFile::Library;
    let library = sqlite::open(folder, file, migrations)?;
    let opened = match sqlite::meta(&library, file, "user")? {
        Some(id) if id == user => return Ok((library, LibraryState::Kept)),
        // Written before anything else is, so a library without it is empty.
        None => Ok((library, LibraryState::Created)),
        Some(_) => {
            // Windows deletes no open file.
            drop(library);
            files::remove(&folder.join(file.name()))
                .map_err(DbError::from)
                .and_then(|()| sqlite::open(folder, file, migrations))
                .map(|library| (library, LibraryState::OtherUser))
        }
    };
    opened.and_then(|(library, state)| {
        sqlite::set_meta(&library, file, "user", user).map(|()| (library, state))
    })
}

/// Reads both files in `folder` completely and names the damaged ones. It uses connections of its own, so the databases
/// can be in use meanwhile.
///
/// A damaged file must be closed everywhere before it is replaced: `library.db` with [`set_aside`], `user.db` with
/// [`restore_backup`] or [`set_aside`], as the user decides. Then open the databases again.
///
/// # Errors
/// [`DbError::Sqlite`] when a file could not be read, for example because it does not exist.
pub fn damaged_files(folder: &Path) -> Result<Vec<DbFile>, DbError> {
    let mut damaged = Vec::new();
    for file in [DbFile::Library, DbFile::User] {
        let checked = sqlite::open_read_only(&folder.join(file.name()), file)
            .and_then(|connection| sqlite::check(&connection, file));
        match checked {
            Err(DbError::Damaged(file)) => damaged.push(file),
            other => other?,
        }
    }
    Ok(damaged)
}

/// Renames a file to `library-<n>.corrupt` or `user-<n>.corrupt`, so that the next [`Databases::open`] creates a new one.
/// The last one of `library.db` and the last three of `user.db` are kept. The file must be closed.
///
/// # Errors
/// [`DbError::Io`] when the file cannot be moved, on Windows also while it is open. It is then still in its place.
pub fn set_aside(folder: &Path, file: DbFile) -> Result<(), DbError> {
    files::remove(&folder.join(RESTORED)).and_then(|()| move_aside(folder, file))?;
    Ok(())
}

fn move_aside(folder: &Path, file: DbFile) -> io::Result<()> {
    let (prefix, keep) = match file {
        DbFile::Library => ("library-", 1),
        DbFile::User => ("user-", 3),
    };
    let aside = Numbered {
        folder: folder.to_path_buf(),
        prefix,
        suffix: ".corrupt",
    };
    files::rename(&folder.join(file.name()), &aside.next())?;
    aside.prune(keep);
    Ok(())
}

/// Puts the newest usable backup in the place of `user.db`, which is set aside as by [`set_aside`]. The file must be
/// closed. The next [`Databases::open`] starts a new library.
///
/// # Errors
/// [`DbError::NoBackup`], or why the oldest backup could not be used when none could; `user.db` is then unchanged.
/// [`DbError::Io`] when a file cannot be moved.
pub fn restore_backup(folder: &Path) -> Result<(), DbError> {
    restore_with(folder, CURRENT.user)
}

fn restore_with(folder: &Path, migrations: &[&str]) -> Result<(), DbError> {
    let restored = folder.join(RESTORED);
    let mut copied = Err(DbError::NoBackup);
    for (_, backup) in sqlite::backups(folder).list().iter().rev() {
        copied = sqlite::copy_backup(backup, &restored, migrations);
        if copied.is_ok() {
            break;
        }
    }
    copied?;
    // After a crash between these two, `Databases::open` finishes the job.
    move_aside(folder, DbFile::User).and_then(|()| finish_restore(folder))?;
    Ok(())
}

/// Puts a restored `user.db` in its place when that is empty.
fn finish_restore(folder: &Path) -> io::Result<()> {
    let user = folder.join(DbFile::User.name());
    if user.exists() {
        return Ok(());
    }
    files::rename(&folder.join(RESTORED), &user)
}

#[cfg(test)]
mod tests;
