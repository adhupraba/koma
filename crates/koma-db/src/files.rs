//! Moving, deleting and numbering database files. The files must be closed: Windows refuses to move an open one.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

/// A database and the files that `SQLite` puts next to it. A write-ahead log that ends up beside another database is
/// applied to it and damages it, so they always go where the database goes, and go first.
const PARTS: [&str; 4] = ["-wal", "-shm", "-journal", ""];

/// The parts without the database itself.
const SIBLINGS: [&str; 3] = ["-wal", "-shm", "-journal"];

fn part(path: &Path, suffix: &str) -> PathBuf {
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

/// Whether something has this name. A link counts, wherever it leads.
pub(crate) fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Waits until no other thread or process holds the lock of `folder`. It is free again when the file is dropped, also by
/// a crash. Whoever creates, migrates, moves or deletes a database holds it.
pub(crate) fn lock(folder: &Path) -> io::Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("koma-db.lock"))
        .and_then(|file| file.lock().map(|()| file))
}

/// Moves a database with its siblings, and leaves out what does not exist. It never replaces anything: the caller holds
/// the lock, so nothing appears at `to` after the check. When one part cannot be moved, the others go back.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    rename_parts(&PARTS, from, to)
}

/// Moves what lies beside a database that is gone, as `rename` does. A database at `from` stays.
pub(crate) fn rename_siblings(from: &Path, to: &Path) -> io::Result<()> {
    rename_parts(&SIBLINGS, from, to)
}

fn rename_parts(parts: &[&str], from: &Path, to: &Path) -> io::Result<()> {
    let free = PARTS.iter().try_for_each(|suffix| {
        exists(&part(to, suffix)).and_then(|taken| {
            if taken {
                Err(io::ErrorKind::AlreadyExists.into())
            } else {
                Ok(())
            }
        })
    });
    free.and_then(|()| {
        (0..).zip(parts).try_for_each(|(moved, suffix)| {
            missing_is_fine(fs::rename(part(from, suffix), part(to, suffix))).inspect_err(|_| {
                for suffix in parts.iter().take(moved) {
                    fs::rename(part(to, suffix), part(from, suffix)).ok();
                }
            })
        })
    })
}

/// Deletes a database with its siblings. What does not exist is left out.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    PARTS
        .iter()
        .try_for_each(|suffix| missing_is_fine(fs::remove_file(part(path, suffix))))
}

/// Copies of one database, `<prefix><number><suffix>` in one folder. Numbers and not times, because a clock can be set
/// back; the highest number is the newest.
pub(crate) struct Numbered {
    pub(crate) folder: PathBuf,
    pub(crate) prefix: &'static str,
    pub(crate) suffix: &'static str,
}

impl Numbered {
    /// Every name that begins with the prefix and a number, with the rest of the name. A missing folder has none.
    fn names(&self) -> io::Result<Vec<(u32, String, PathBuf)>> {
        let entries = exists(&self.folder).and_then(|there| {
            if there {
                fs::read_dir(&self.folder).and_then(Iterator::collect)
            } else {
                Ok(Vec::new())
            }
        });
        entries.map(|entries: Vec<fs::DirEntry>| {
            let mut names: Vec<_> = entries
                .iter()
                .filter_map(|entry| {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    name.strip_prefix(self.prefix).and_then(|name| {
                        let rest = name.trim_start_matches(|c: char| c.is_ascii_digit());
                        name[..name.len() - rest.len()]
                            .parse()
                            .ok()
                            .map(|number| (number, rest.to_owned(), entry.path()))
                    })
                })
                .collect();
            names.sort_unstable();
            names
        })
    }

    /// The copies, oldest first.
    pub(crate) fn list(&self) -> io::Result<Vec<(u32, PathBuf)>> {
        self.names().map(|names| {
            names
                .into_iter()
                .filter(|(_, rest, _)| rest == self.suffix)
                .map(|(number, _, path)| (number, path))
                .collect()
        })
    }

    /// Where the next copy goes: after every number that any file has, such as a log that was moved alone.
    pub(crate) fn next(&self) -> io::Result<PathBuf> {
        self.names().map(|names| {
            let number = names
                .last()
                .map_or(1, |(number, _, _)| number.saturating_add(1));
            self.folder
                .join(format!("{}{number}{}", self.prefix, self.suffix))
        })
    }

    /// Deletes all but the newest `keep` copies. What cannot be deleted now is tried again next time.
    pub(crate) fn prune(&self, keep: usize) {
        for (_, path) in self.list().unwrap_or_default().iter().rev().skip(keep) {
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
        let error = rename(&path("a.db"), &path("b")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(names(folder.path()), ["a.db", "a.db-wal", "b-wal"]);
        remove(&path("b")).unwrap_err();
    }

    #[test]
    fn when_the_database_cannot_move_its_log_comes_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        // A folder cannot move into itself, but the log beside it can.
        fs::create_dir(path("a")).unwrap();
        fs::write(path("a-wal"), "log").unwrap();
        rename(&path("a"), &path("a").join("b")).unwrap_err();
        assert_eq!(names(folder.path()), ["a", "a-wal"]);
        assert_eq!(names(&path("a")), [""; 0]);
    }

    #[test]
    fn a_log_can_move_without_its_database() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        for name in ["a", "a-wal", "a-shm", "a-journal"] {
            fs::write(path(name), "").unwrap();
        }
        rename_siblings(&path("a"), &path("b")).unwrap();
        assert_eq!(names(folder.path()), ["a", "b-journal", "b-shm", "b-wal"]);
    }

    #[test]
    fn only_a_missing_file_does_not_exist() {
        let folder = tempfile::tempdir().unwrap();
        assert!(exists(folder.path()).unwrap());
        assert!(!exists(&folder.path().join("missing")).unwrap());
        let error = exists(Path::new("a\0b")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn the_lock_is_held_until_it_is_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let held = lock(folder.path()).unwrap();
        let other = File::open(folder.path().join("koma-db.lock")).unwrap();
        assert!(other.try_lock().is_err());
        drop(held);
        other.try_lock().unwrap();
    }

    #[test]
    fn copies_in_a_folder_that_cannot_be_listed_are_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let copies = Numbered {
            folder: folder.path().join("file"),
            prefix: "user-",
            suffix: ".db",
        };
        fs::write(&copies.folder, "").unwrap();
        copies.list().unwrap_err();
        copies.next().unwrap_err();
        copies.prune(0);
        assert!(copies.folder.exists());
    }

    #[test]
    fn copies_are_numbered_and_the_newest_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let copies = Numbered {
            folder: folder.path().join("copies"),
            prefix: "user-",
            suffix: ".db",
        };
        assert_eq!(copies.list().unwrap(), []);
        assert_eq!(copies.next().unwrap(), copies.folder.join("user-1.db"));
        fs::create_dir(&copies.folder).unwrap();
        let others = ["library-20.db", "user-20", "user-19.db-wal", "user-x.db"];
        for name in others
            .iter()
            .chain(&["user-2.db", "user-9.db", "user-10.db"])
        {
            fs::write(copies.folder.join(name), "").unwrap();
        }
        let numbers = || {
            copies
                .list()
                .unwrap()
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
        };
        assert_eq!(numbers(), [2, 9, 10]);
        assert_eq!(copies.next().unwrap(), copies.folder.join("user-21.db"));
        copies.prune(3);
        assert_eq!(numbers(), [2, 9, 10]);
        copies.prune(1);
        assert_eq!(numbers(), [10]);
        assert_eq!(names(&copies.folder).len(), others.len() + 1);
    }
}
