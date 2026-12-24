//! What the library stores about files and the items they belong to.

use std::fmt;
use std::time::SystemTime;

use crate::{ItemKey, ItemState, JobTarget, Progress, SourceFolder, SourceId, VPath};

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

/// What the screens show of a film, a show, an episode or another video. Its `Debug` shows only the id (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct Card {
    /// Its id.
    pub id: ItemId,
    /// What it is.
    pub kind: CardKind,
    /// The key of its state; `None` until its first file has a fingerprint, and nothing can be stored for it before.
    pub key: Option<ItemKey>,
    /// Its title.
    pub title: String,
    /// The title of the show, for an episode.
    pub show_title: Option<String>,
    /// Its year.
    pub year: Option<u16>,
    /// What is stored under its own key. Of a show only the favourite mark means something: the rest is that of its episodes.
    pub state: ItemState,
    /// How far the user is with it.
    pub progress: Progress,
}

impl fmt::Debug for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Card")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// What a [`Card`] is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// A film.
    Film,
    /// A show, with what the library has of it.
    Show {
        /// How many seasons, without the specials: 0 when there are only specials, or when the episodes are counted through
        /// all seasons.
        seasons: u32,
        /// How many episodes, with the specials.
        episodes: u32,
        /// How many of the episodes are watched.
        watched: u32,
    },
    /// An episode of a show, as [`ItemKind::Episode`].
    Episode {
        /// The show.
        show: ItemId,
        /// Its season, 0 for specials.
        season: Option<u16>,
        /// Its number.
        episode: u16,
    },
    /// A video whose name does not tell what it is.
    Other,
}

/// Which films and shows a grid or row holds, and in which order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TitleQuery {
    /// Only films or only shows; `None` for both.
    pub kind: Option<TitleKind>,
    /// Only those with which the user is this far; `None` for all.
    pub progress: Option<Progress>,
    /// The order.
    pub order: TitleOrder,
    /// At most so many; `None` for all.
    pub limit: Option<u32>,
}

/// A kind of title with a page of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleKind {
    /// Films.
    Film,
    /// Shows.
    Show,
}

/// An order of films and shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleOrder {
    /// Added last first.
    Added,
    /// By title, without the article in front.
    Title,
    /// Newest first, then by title; those without a year last.
    Year,
}

/// What a search found, in groups, each with the titles that begin with the search text first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchHits {
    /// Films, by title.
    pub films: Vec<ItemId>,
    /// Shows, by title.
    pub shows: Vec<ItemId>,
    /// Episodes, by show, season and number.
    pub episodes: Vec<ItemId>,
}

/// How much the library holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LibraryCounts {
    /// Films.
    pub films: u32,
    /// Episodes of shows.
    pub episodes: u32,
    /// Videos whose name does not tell what they are.
    pub other: u32,
    /// Titles of which Koma is not sure.
    pub review: u32,
    /// When the last complete listing of a source started.
    pub listed: Option<SystemTime>,
}

/// A file of an item. Its `Debug` leaves the path out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct ItemFile {
    /// Which version of the item it belongs to. The numbers can have gaps.
    pub version: u32,
    /// Which part of that version it is, from 1.
    pub part: u8,
    /// Where it is.
    pub path: VPath,
    /// Its size in bytes.
    pub size: u64,
}

impl fmt::Debug for ItemFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ItemFile")
            .field("version", &self.version)
            .field("part", &self.part)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// Why a [`LibraryStore`] read or write failed. Messages carry no paths or titles (ADR-0028).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StoreError {
    /// A database file is damaged and needs recovery (ADR-0027).
    #[error("the database is damaged")]
    Damaged,
    /// Another storage error, with a safe diagnostic message carrying no paths or titles.
    #[error("{0}")]
    Failed(String),
}

/// The library database operations needed by the scanner. Blocking by design; callers run it off the UI thread
/// (ADR-0031).
pub trait LibraryStore: Send + Sync {
    /// The folders of a source for which the user chose settings.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn source_folders(&self, source: SourceId) -> Result<Vec<SourceFolder>, StoreError>;

    /// The files that the library knows in a source, including gone ones.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn files(&self, source: SourceId) -> Result<Vec<LibraryFile>, StoreError>;

    /// Runs `change` inside one atomic transaction stamped with `now`.
    ///
    /// # Errors
    /// Returns the error from `change` or from committing the transaction.
    fn write(
        &self,
        now: SystemTime,
        change: &mut dyn FnMut(&dyn LibraryWrite) -> Result<(), StoreError>,
    ) -> Result<(), StoreError>;
}

/// Writes performed inside one [`LibraryStore::write`] transaction.
pub trait LibraryWrite {
    /// Stores a file found by a listing, returning its id.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn save_file(&self, path: &VPath, stat: FileStat) -> Result<FileId, StoreError>;

    /// Marks a file as gone without deleting it.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn file_gone(&self, file: FileId) -> Result<(), StoreError>;

    /// Records when a complete listing of `source` started.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn listed(&self, source: SourceId, started: SystemTime) -> Result<(), StoreError>;

    /// Adds a show by its name key, or returns the existing show under that key.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn add_show(&self, key: &ItemKey, title: &str, year: Option<u16>)
    -> Result<ItemId, StoreError>;

    /// Adds an unmatched film, episode or other video item.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn add_item(
        &self,
        kind: ItemKind,
        title: &str,
        year: Option<u16>,
    ) -> Result<ItemId, StoreError>;

    /// Attaches `file` as `part` of `item`.
    ///
    /// # Errors
    /// Fails when the store cannot be written or the part constraint is violated.
    fn add_part(&self, item: ItemId, file: FileId, part: u8) -> Result<(), StoreError>;

    /// Finds an existing film item that contains `file` and can accept `part` (either because that part number is
    /// gone, or because version 1 has no such part yet).
    ///
    /// # Errors
    /// Fails when the store cannot be read.
    fn film_for_part(&self, file: FileId, part: u8) -> Result<Option<ItemId>, StoreError>;

    /// Queues `target` with at least `priority` without resetting existing backoff state.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn enqueue_job(&self, target: JobTarget, priority: i32) -> Result<(), StoreError>;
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
        let file = ItemFile {
            version: 2,
            part: 1,
            path: file.path,
            size: 5,
        };
        let text = "ItemFile { version: 2, part: 1, size: 5, .. }";
        assert_eq!(format!("{file:?}"), text);
    }

    #[test]
    fn debug_output_of_a_card_holds_no_title() {
        let card = Card {
            id: ItemId(4),
            kind: CardKind::Film,
            key: None,
            title: "Glass Harbour".to_owned(),
            show_title: None,
            year: Some(1994),
            state: ItemState::default(),
            progress: Progress::Unwatched,
        };
        assert_eq!(format!("{card:?}"), "Card { id: ItemId(4), .. }");
    }

    #[test]
    fn store_errors_have_safe_display_messages() {
        assert!(!StoreError::Damaged.to_string().is_empty());
        assert_eq!(StoreError::Failed("busy".to_owned()).to_string(), "busy");
    }
}
