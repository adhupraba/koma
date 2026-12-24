//! Which file, and what can go wrong with it. Nothing here holds a path, a title or a message of `SQLite`, which can
//! contain both (ADR-0028).

use std::fmt;
use std::io;

/// One of Koma's two database files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbFile {
    /// `library.db`: what a scan can find again.
    Library,
    /// `user.db`: what the user cannot get back, such as the watch history.
    User,
}

impl DbFile {
    /// The file's name in the data folder.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            DbFile::Library => "library.db",
            DbFile::User => "user.db",
        }
    }

    /// Turns an error of `SQLite` about this file into Koma's, without its message.
    pub(crate) fn sqlite<T>(self, result: rusqlite::Result<T>) -> Result<T, DbError> {
        result.map_err(|error| self.failed(&error))
    }

    fn failed(self, error: &rusqlite::Error) -> DbError {
        use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
        match error.sqlite_error_code() {
            Some(DatabaseCorrupt | NotADatabase) => DbError::Damaged(self),
            _ => DbError::Sqlite {
                file: self,
                code: error.sqlite_extended_error_code().unwrap_or_default(),
            },
        }
    }
}

impl fmt::Display for DbFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Why a database file could not be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DbError {
    /// A newer Koma has changed the file. It was left as it is.
    #[error("{file} was written by a newer Koma (version {koma}, schema {schema})")]
    Newer {
        /// The file.
        file: DbFile,
        /// The schema version of the file.
        schema: u32,
        /// The version of the Koma that wrote it.
        koma: String,
    },
    /// The file is damaged, or no database at all.
    #[error("{0} is damaged")]
    Damaged(DbFile),
    /// The file is a database, but not this one of Koma's.
    #[error("{0} is a database of something else")]
    Foreign(DbFile),
    /// The file is sound, but a row holds a value that Koma does not write.
    #[error("{0} holds a value that Koma does not know")]
    UnknownValue(DbFile),
    /// Another error of `SQLite`.
    #[error("SQLite error {code} in {file}")]
    Sqlite {
        /// The file.
        file: DbFile,
        /// The [extended result code](https://www.sqlite.org/rescode.html), or 0 for an error outside of `SQLite`.
        code: i32,
    },
    /// The system could not create, rename or delete a file.
    #[error("a database file could not be created or moved: {0}")]
    Io(io::ErrorKind),
    /// `user.db` has no backup.
    #[error("there is no backup of user.db")]
    NoBackup,
}

impl From<io::Error> for DbError {
    fn from(error: io::Error) -> DbError {
        DbError::Io(error.kind())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_name_the_file_and_never_a_path() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("Glass Harbour").join("user.db");
        let error = rusqlite::Connection::open(&missing).unwrap_err();
        assert!(error.to_string().contains("Glass Harbour"), "{error}");
        let error = DbFile::User.failed(&error);
        assert_eq!(
            error,
            DbError::Sqlite {
                file: DbFile::User,
                code: 14
            }
        );
        assert_eq!(error.to_string(), "SQLite error 14 in user.db");
        assert_eq!(
            DbFile::Library
                .failed(&rusqlite::Error::QueryReturnedNoRows)
                .to_string(),
            "SQLite error 0 in library.db"
        );
    }

    #[test]
    fn an_io_error_keeps_only_its_kind() {
        let error = DbError::from(io::Error::new(io::ErrorKind::NotFound, "Glass Harbour"));
        assert_eq!(error, DbError::Io(io::ErrorKind::NotFound));
        assert!(!error.to_string().contains("Glass"));
    }
}
