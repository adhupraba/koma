//! What the library stores about files and the items they belong to.

use std::fmt;
use std::time::SystemTime;

use crate::{ItemKey, ItemState, Progress, VPath};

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
}
