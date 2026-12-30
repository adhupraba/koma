//! The note that the databases have to be checked, and what a start makes of it.
//!
//! A damaged file has to be closed everywhere before it is replaced, so damage that shows while Koma runs is only noted
//! in the data folder. The next start reads both files completely before it opens them; [`crate::startup`] decides what
//! to do with what that finds.
#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::path::Path;

use koma_db::{DbError, DbFile};

/// There when the files have to be checked.
const CHECK: &str = "check-databases";
/// There when a library was rebuilt although both files were sound.
const REBUILT: &str = "library-rebuilt";

/// What the last sessions left in the data folder.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// Check the files before they are opened.
    pub check: bool,
    /// A sound library was already rebuilt once.
    pub rebuilt: bool,
}

/// What a good start does with the note that a sound library was rebuilt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Note {
    /// Leaves it as it is.
    #[default]
    Keep,
    /// A sound library was rebuilt now, which is not done a second time.
    Write,
    /// Real damage was found, so an earlier rebuild counts no more.
    Remove,
}

/// Notes in the data folder that the databases have to be checked before they are opened again.
///
/// # Errors
/// When the mark cannot be written.
pub(crate) fn mark_damaged(folder: &Path) -> io::Result<()> {
    fs::write(folder.join(CHECK), "")
}

/// The marks in `folder`.
///
/// No check is asked for while `user.db` is missing or empty, also when a restored copy waits to take its place:
/// `SQLite` deletes the log beside an empty database that it opens, and that log may hold the last changes.
/// [`koma_db::Databases::open`] moves it away first. Nothing is missed, because it starts a new library then.
pub(crate) fn marks(folder: &Path) -> Marks {
    let data = fs::metadata(folder.join(DbFile::User.name())).is_ok_and(|file| file.len() > 0);
    Marks {
        check: data && folder.join(CHECK).exists(),
        rebuilt: folder.join(REBUILT).exists(),
    }
}

/// Called once the databases are open. What fails here costs one more check or one more rebuild, so it is only logged.
pub(crate) fn opened(folder: &Path, note: Note) {
    // The note first: after a crash between the two, the next start sets nothing aside again.
    let noted = match note {
        Note::Keep => Ok(()),
        Note::Write => fs::write(folder.join(REBUILT), ""),
        Note::Remove => remove(&folder.join(REBUILT)),
    };
    if let Err(error) = noted {
        let kind = error.kind();
        tracing::warn!(?kind, "cannot note whether the library was rebuilt");
    }
    if let Err(error) = remove(&folder.join(CHECK)) {
        let kind = error.kind();
        tracing::warn!(?kind, "cannot remove the mark of damage");
    }
}

/// Removes a file that may not be there.
fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Logs what [`koma_db::check_files`] found wrong. `false` when a file is damaged; a file that could not be read is not
/// known to be.
#[must_use]
pub fn is_sound(checked: &[(DbFile, Result<(), DbError>)]) -> bool {
    let mut sound = true;
    for (file, result) in checked {
        if let Err(error) = result {
            tracing::warn!(?file, %error, "database integrity check failed");
            sound &= !matches!(error, DbError::Damaged(_));
        }
    }
    sound
}

#[cfg(test)]
mod tests;
