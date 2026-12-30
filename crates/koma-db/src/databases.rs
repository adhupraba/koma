//! Both files together, and what happens to a damaged one.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

use koma_core::{ItemId, ItemKey};
use parking_lot::FairMutex;
use rusqlite::{Connection, OptionalExtension};

use crate::error::{DbError, DbFile};
use crate::files::{self, Numbered};
use crate::queries;
use crate::schema::{CURRENT, Schemas};
use crate::sqlite;
use crate::user::UserDb;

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

/// What [`Databases::open`] found in the place of `user.db`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserState {
    /// The user's data.
    Kept,
    /// Nothing or an empty file; a new one was created.
    Created {
        /// How many backups there are. With any, there was a `user.db` before, and [`restore_backup`] can bring one back.
        /// Only this one call tells it.
        backups: usize,
    },
}

/// A backup of `user.db`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backup {
    /// Its number; a newer one has a higher number.
    pub number: u32,
    /// When it was made.
    pub made: SystemTime,
}

/// What lies in the place of `user.db` before [`Databases::open`] touches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserFile {
    /// There is no file, or an empty one, and no restored one that waits to take its place.
    pub missing: bool,
    /// How many backups there are.
    pub backups: usize,
}

/// Looks at `user.db` in `folder` before it is opened. It reads names and sizes only, and changes and creates nothing.
///
/// [`Databases::open`] creates a missing `user.db` and tells only that one time that backups exist, so whether to ask
/// the user has to be settled before it.
///
/// # Errors
/// [`DbError::Io`] when the folder of the backups or the file cannot be read.
pub fn look_at_user(folder: &Path) -> Result<UserFile, DbError> {
    let missing = fs::metadata(folder.join(DbFile::User.name()))
        .map(|file| file.len() == 0)
        .or_else(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                // `open` puts a restored copy in place only when there is no `user.db`; beside an empty one it
                // deletes it.
                files::exists(&folder.join(RESTORED)).map(|pending| !pending)
            } else {
                Err(error)
            }
        });
    missing
        .and_then(|missing| {
            sqlite::backups(folder).list().map(|backups| UserFile {
                missing,
                backups: backups.len(),
            })
        })
        .map_err(DbError::from)
}

/// The library connection paired with the currently playing item, so both share one lock.
pub(crate) struct LibraryConn {
    pub(crate) connection: Connection,
    pub(crate) playing: Option<ItemId>,
}

#[cfg(test)]
impl std::ops::Deref for LibraryConn {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.connection
    }
}

#[cfg(test)]
impl std::ops::DerefMut for LibraryConn {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }
}

/// The two open databases. No `Debug`, because a `Connection` prints its path.
///
/// Any thread can use them. Each file has a lock of its own, so what is saved in `user.db` never waits for a scan that writes
/// `library.db`. What the screens read has a connection of its own and waits for neither.
pub struct Databases {
    /// Reads both files for the screens. The first to close, because the last connection to a file removes its log, and
    /// one that only reads cannot.
    pub(crate) reader: Mutex<queries::Reader>,
    pub(crate) library: FairMutex<LibraryConn>,
    pub(crate) user: UserDb,
    library_state: LibraryState,
    user_state: UserState,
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
        let _lock = fs::create_dir_all(folder)
            .and_then(|()| files::lock(folder))
            .and_then(|lock| {
                finish_restore(folder)
                    .and_then(|()| keep_stray_log(folder))
                    .map(|()| lock)
            })?;
        let (user, version) = sqlite::open(folder, DbFile::User, schemas.user)?;
        // A restored copy that is still there was made for a `user.db` that is in use after all.
        files::remove(&folder.join(RESTORED)).ok();
        let user_state = match version {
            0 => UserState::Created {
                backups: sqlite::backups(folder).list()?.len(),
            },
            _ => UserState::Kept,
        };
        let id = sqlite::meta(&user, DbFile::User, "id")?.unwrap_or_default();
        let (library, library_state) = match open_library(folder, &id, schemas.library) {
            Err(DbError::Damaged(_) | DbError::Foreign(_)) => {
                move_aside(folder, DbFile::Library)?;
                open_library(folder, &id, schemas.library)
                    .map(|(library, _)| (library, LibraryState::WasDamaged))
            }
            other => other,
        }?;
        queries::open(folder).map(|reader| Databases {
            reader: Mutex::new(reader),
            library: FairMutex::new(LibraryConn {
                connection: library,
                playing: None,
            }),
            user: UserDb(Mutex::new(user)),
            library_state,
            user_state,
        })
    }

    /// What `user.db` holds.
    #[must_use]
    pub fn user(&self) -> &UserDb {
        &self.user
    }

    /// What was found in the place of `library.db`.
    #[must_use]
    pub fn library_state(&self) -> LibraryState {
        self.library_state
    }

    /// What was found in the place of `user.db`.
    #[must_use]
    pub fn user_state(&self) -> UserState {
        self.user_state
    }

    /// Notes what plays and gives its key, which stays until this is called again. Waits for a batch that is being
    /// written. If `item` is gone, gives `Ok(None)` and notes it all the same.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`] when the file cannot be read.
    pub fn set_playing(&self, item: Option<ItemId>) -> Result<Option<ItemKey>, DbError> {
        let mut library = self.library.lock();
        let key = match item {
            Some(id) => DbFile::Library
                .sqlite(
                    library
                        .connection
                        .query_one("SELECT key FROM items WHERE id = ?1", [id.0], |row| {
                            row.get::<_, Option<String>>(0)
                        })
                        .optional(),
                )
                .map(|found| found.flatten().map(ItemKey::stored)),
            None => Ok(None),
        };
        key.inspect(|_| {
            library.playing = item;
        })
    }

    /// Moves everything from the write-ahead logs into the files and closes them (ADR-0031). Dropping closes them too,
    /// but tells no error; nothing is lost either way, because the logs are read at the next start.
    ///
    /// # Errors
    /// [`DbError::Sqlite`] or [`DbError::Damaged`], after both files were tried.
    pub fn close(self) -> Result<(), DbError> {
        let user = sqlite::checkpoint(&self.user.connection(), DbFile::User);
        user.and(sqlite::checkpoint(
            &self.library.lock().connection,
            DbFile::Library,
        ))
    }
}

/// Opens `library.db` and makes sure that it belongs to the `user.db` with this id.
fn open_library(
    folder: &Path,
    user: &str,
    migrations: &[&str],
) -> Result<(Connection, LibraryState), DbError> {
    let file = DbFile::Library;
    let (library, _) = sqlite::open(folder, file, migrations)?;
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
                .map(|(library, _)| (library, LibraryState::OtherUser))
        }
    };
    opened.and_then(|(library, state)| {
        sqlite::set_meta(&library, file, "user", user).map(|()| (library, state))
    })
}

/// Reads both files in `folder` completely and tells for each whether it is sound: [`DbError::Damaged`] when it is not, and
/// another error when it could not be read. It uses connections of its own, so the databases can be in use meanwhile.
///
/// A file of a newer Koma gives [`DbError::Newer`] and is not read further, and one of something else
/// [`DbError::Foreign`], as from [`Databases::open`].
///
/// A damaged file must be closed everywhere before it is replaced: `library.db` with [`set_aside`], `user.db` with
/// [`restore_backup`] or [`set_aside`], as the user decides. Then open the databases again.
pub fn check_files(folder: &Path) -> [(DbFile, Result<(), DbError>); 2] {
    [
        (DbFile::Library, CURRENT.library),
        (DbFile::User, CURRENT.user),
    ]
    .map(|(file, migrations)| {
        let checked =
            sqlite::open_read_only(&folder.join(file.name()), file).and_then(|connection| {
                // The version first: a schema that a newer SQLite wrote looks damaged to this one.
                sqlite::version(&connection, file, migrations)
                    .and_then(|_| sqlite::check(&connection, file))
            });
        (file, checked)
    })
}

/// Renames a file to `library-<n>.corrupt` or `user-<n>.corrupt`, so that the next [`Databases::open`] creates a new one.
/// The last one of `library.db` and the last three of `user.db` are kept. The file must be closed.
///
/// # Errors
/// [`DbError::Io`] when the file cannot be moved, on Windows also while it is open. What was already moved then goes
/// back, unless that fails too; the next call or [`Databases::open`] never replaces what lies aside.
pub fn set_aside(folder: &Path, file: DbFile) -> Result<(), DbError> {
    let _lock = files::lock(folder)?;
    let forgotten = match file {
        DbFile::Library => Ok(()),
        // Otherwise the next start would put it in the place of the file that goes now.
        DbFile::User => files::remove(&folder.join(RESTORED)),
    };
    Ok(forgotten.and_then(|()| move_aside(folder, file))?)
}

/// The files of this kind that were set aside.
fn damaged(folder: &Path, file: DbFile) -> Numbered {
    Numbered {
        folder: folder.to_path_buf(),
        prefix: match file {
            DbFile::Library => "library-",
            DbFile::User => "user-",
        },
        suffix: ".corrupt",
    }
}

fn move_aside(folder: &Path, file: DbFile) -> io::Result<()> {
    let keep = match file {
        DbFile::Library => 1,
        DbFile::User => 3,
    };
    let aside = damaged(folder, file);
    aside
        .next()
        .and_then(|target| files::rename(&folder.join(file.name()), &target))
        .map(|()| aside.prune(keep))
}

/// Puts the newest usable backup in the place of `user.db`, which is set aside as by [`set_aside`], and tells which one it
/// was. The file must be closed. The next [`Databases::open`] starts a new library.
///
/// A backup that is damaged or was written by a newer Koma is passed over. Any other error stops the search, because the
/// newest backup may be readable at the next try.
///
/// # Errors
/// `user.db` is unchanged after each of these, except that an [`DbError::Io`] can also come after it was set aside; the
/// next [`Databases::open`] then puts the backup in its place.
/// - [`DbError::NoBackup`] when there is none, or why the newest one is not usable when none is.
/// - [`DbError::Sqlite`] and [`DbError::Io`] when a backup cannot be read or copied now, or a file cannot be moved.
pub fn restore_backup(folder: &Path) -> Result<Backup, DbError> {
    restore_with(folder, CURRENT.user)
}

fn restore_with(folder: &Path, migrations: &[&str]) -> Result<Backup, DbError> {
    let _lock = files::lock(folder)?;
    let restored = folder.join(RESTORED);
    let ready = copy_newest_backup(folder, &restored, migrations).and_then(|backup| {
        move_aside(folder, DbFile::User)?;
        Ok(backup)
    });
    if ready.is_err() {
        files::remove(&restored).ok();
    }
    // After a crash before this, `Databases::open` does it.
    ready.and_then(|backup| {
        finish_restore(folder)
            .map(|()| backup)
            .map_err(DbError::from)
    })
}

/// Writes the newest usable backup to `target`.
fn copy_newest_backup(
    folder: &Path,
    target: &Path,
    migrations: &[&str],
) -> Result<Backup, DbError> {
    let mut unusable = None;
    for (number, path) in sqlite::backups(folder).list()?.into_iter().rev() {
        let made = fs::metadata(&path).and_then(|metadata| metadata.modified());
        match sqlite::copy_backup(&path, target, migrations) {
            Err(error @ (DbError::Damaged(_) | DbError::Newer { .. } | DbError::Foreign(_))) => {
                unusable.get_or_insert(error);
            }
            copied => {
                return copied.and_then(|()| {
                    made.map(|made| Backup { number, made })
                        .map_err(DbError::from)
                });
            }
        }
    }
    Err(unusable.unwrap_or(DbError::NoBackup))
}

/// Puts a restored `user.db` in its place when that is empty. A log that lies there belongs to a file that is gone, and
/// would be applied to the restored one. It is set aside, because it may hold the last changes.
fn finish_restore(folder: &Path) -> io::Result<()> {
    let user = folder.join(DbFile::User.name());
    let restored = folder.join(RESTORED);
    let due = files::exists(&user)
        .and_then(|there| files::exists(&restored).map(|pending| pending && !there));
    due.and_then(|due| {
        if due {
            damaged(folder, DbFile::User)
                .next()
                .and_then(|aside| files::rename_siblings(&user, &aside))
                .and_then(|()| files::rename(&restored, &user))
        } else {
            Ok(())
        }
    })
}

/// Whether there is nothing in the file of this name: it is missing, or holds no byte.
fn is_blank(path: &Path) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(data) => Ok(data.len() == 0),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}

/// `SQLite` deletes the log beside a database that is missing or empty when it opens it, and with the log the changes
/// that are only there. So the files beside such a `user.db` go to the next damaged name first, and stay.
fn keep_stray_log(folder: &Path) -> io::Result<()> {
    let user = folder.join(DbFile::User.name());
    let due = is_blank(&user).and_then(|user_blank| {
        is_blank(&folder.join("user.db-wal")).map(|log_blank| user_blank && !log_blank)
    });
    due.and_then(|due| {
        if due {
            damaged(folder, DbFile::User)
                .next()
                .and_then(|aside| files::rename_siblings(&user, &aside))
        } else {
            Ok(())
        }
    })
}

#[cfg(test)]
mod tests;
