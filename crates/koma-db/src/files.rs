//! Moving, deleting and numbering database files. The files must be closed: Windows refuses to move an open one.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The files that `SQLite` puts next to a database. A write-ahead log that ends up beside another database is applied
/// to it and damages it, so they always go where the database goes, and go first.
const SIBLINGS: [&str; 3] = ["-wal", "-shm", "-journal"];

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

fn missing_is_fine(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Moves a database with its siblings. What does not exist is left out.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    SIBLINGS.iter().chain([&""]).try_for_each(|suffix| {
        missing_is_fine(fs::rename(sibling(from, suffix), sibling(to, suffix)))
    })
}

/// Deletes a database with its siblings. What does not exist is left out.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    SIBLINGS
        .iter()
        .chain([&""])
        .try_for_each(|suffix| missing_is_fine(fs::remove_file(sibling(path, suffix))))
}

/// Copies of one database, `<prefix><number><suffix>` in one folder. Numbers and not times, because a clock can be set
/// back; the highest number is the newest.
pub(crate) struct Numbered {
    pub(crate) folder: PathBuf,
    pub(crate) prefix: &'static str,
    pub(crate) suffix: &'static str,
}

impl Numbered {
    /// The copies, oldest first. A folder that cannot be read has none.
    pub(crate) fn list(&self) -> Vec<(u32, PathBuf)> {
        let mut found: Vec<_> = fs::read_dir(&self.folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .strip_prefix(self.prefix)
                    .and_then(|name| name.strip_suffix(self.suffix))
                    .and_then(|number| number.parse().ok())
                    .map(|number| (number, entry.path()))
            })
            .collect();
        found.sort_unstable();
        found
    }

    /// Where the next copy goes.
    pub(crate) fn next(&self) -> PathBuf {
        let number = self
            .list()
            .last()
            .map_or(1, |(number, _)| number.saturating_add(1));
        self.folder
            .join(format!("{}{number}{}", self.prefix, self.suffix))
    }

    /// Deletes all but the newest `keep` copies. One that cannot be deleted now is tried again next time.
    pub(crate) fn prune(&self, keep: usize) {
        for (_, path) in self.list().iter().rev().skip(keep) {
            remove(path).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn a_database_moves_and_goes_with_its_siblings() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        for name in ["a.db", "a.db-wal", "a.db-shm", "a.db-journal", "a.db-other"] {
            fs::write(path(name), name).unwrap();
        }
        rename(&path("a.db"), &path("b")).unwrap();
        assert_eq!(
            names(folder.path()),
            ["a.db-other", "b", "b-journal", "b-shm", "b-wal"]
        );
        assert_eq!(fs::read_to_string(path("b-wal")).unwrap(), "a.db-wal");
        remove(&path("b")).unwrap();
        assert_eq!(names(folder.path()), ["a.db-other"]);
        rename(&path("a.db"), &path("b")).unwrap();
        remove(&path("a.db")).unwrap();
        assert_eq!(names(folder.path()), ["a.db-other"]);
    }

    #[test]
    fn a_log_that_cannot_move_keeps_the_database_where_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        fs::write(path("a.db"), "").unwrap();
        fs::write(path("a.db-wal"), "").unwrap();
        fs::create_dir_all(path("b-wal").join("full")).unwrap();
        rename(&path("a.db"), &path("b")).unwrap_err();
        assert!(path("a.db").exists());
        remove(&path("b")).unwrap_err();
    }

    #[test]
    fn copies_are_numbered_and_the_newest_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let copies = Numbered {
            folder: folder.path().join("copies"),
            prefix: "user-",
            suffix: ".db",
        };
        assert_eq!(copies.list(), []);
        assert_eq!(copies.next(), copies.folder.join("user-1.db"));
        fs::create_dir(&copies.folder).unwrap();
        let others = ["library-20.db", "user-20", "user-20.db-wal", "user-x.db"];
        for name in others
            .iter()
            .chain(&["user-2.db", "user-9.db", "user-10.db"])
        {
            fs::write(copies.folder.join(name), "").unwrap();
        }
        let numbers = || copies.list().iter().map(|(n, _)| *n).collect::<Vec<_>>();
        assert_eq!(numbers(), [2, 9, 10]);
        assert_eq!(copies.next(), copies.folder.join("user-11.db"));
        copies.prune(3);
        assert_eq!(numbers(), [2, 9, 10]);
        copies.prune(1);
        assert_eq!(numbers(), [10]);
        assert_eq!(names(&copies.folder).len(), others.len() + 1);
    }
}
