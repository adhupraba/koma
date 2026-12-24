//! The migrations of both files. The n-th entry brings a file from version n - 1 to version n.
//!
//! No released Koma opens the files yet, so version 1 may still change. From the first release that does, an entry is
//! never edited again, and a test migrates a file of every released version (ADR-0027).

/// The migrations of both files.
#[derive(Clone, Copy)]
pub(crate) struct Schemas {
    pub(crate) library: &'static [&'static str],
    pub(crate) user: &'static [&'static str],
}

/// What this Koma works with. Every version of either file keeps the table `meta`: Koma reads its own version from it
/// even in a file that is too new.
pub(crate) const CURRENT: Schemas = Schemas {
    library: &[
        "CREATE TABLE meta (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;",
    ],
    user: &[
        "CREATE TABLE meta (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;
        INSERT INTO meta VALUES ('id', lower(hex(randomblob(16))));",
    ],
};
