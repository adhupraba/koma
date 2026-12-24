//! What the library stores about files and the items they belong to.

use std::fmt;
use std::time::SystemTime;

use crate::VPath;

/// What tells that a file has changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStat {
    /// The size in bytes.
    pub size: u64,
    /// When the content was last changed, as precise as the file system stores it.
    pub modified: SystemTime,
}

/// The id of a file in `library.db`. No later file gets it, but a rebuilt library starts anew.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileId(pub i64);

/// The id of an item in `library.db`, as [`FileId`]. What the user did is stored under an [`ItemKey`](crate::ItemKey).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ItemId(pub i64);

/// A file as the library knows it. Its `Debug` leaves the path out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct LibraryFile {
    /// Its id.
    pub id: FileId,
    /// Where it is, or was.
    pub path: VPath,
    /// Its size and time when it was last listed.
    pub stat: FileStat,
    /// Whether a listing has shown that it is not there any more.
    pub gone: bool,
    /// Whether its fingerprint is known.
    pub fingerprinted: bool,
}

impl fmt::Debug for LibraryFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryFile")
            .field("id", &self.id)
            .field("stat", &self.stat)
            .field("gone", &self.gone)
            .field("fingerprinted", &self.fingerprinted)
            .finish_non_exhaustive()
    }
}

/// What an item with files is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// A film.
    Film,
    /// An episode of a show.
    Episode {
        /// The show.
        show: ItemId,
        /// Its season, 0 for specials; `None` when the episodes are counted through all seasons.
        season: Option<u16>,
        /// Its number.
        episode: u16,
    },
    /// A video whose name does not tell what it is.
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceId;

    #[test]
    fn debug_output_of_a_file_holds_no_path() {
        let file = LibraryFile {
            id: FileId(3),
            path: VPath::new(SourceId(1), "Glass Harbour.mkv").unwrap(),
            stat: FileStat {
                size: 5,
                modified: SystemTime::UNIX_EPOCH,
            },
            gone: false,
            fingerprinted: true,
        };
        let text = format!("{file:?}");
        assert!(!text.contains("Glass"), "{text}");
        assert!(text.starts_with("LibraryFile { id: FileId(3), stat: FileStat { size: 5,"));
        assert!(text.ends_with("gone: false, fingerprinted: true, .. }"));
    }
}
