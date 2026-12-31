//! What the library stores about files and the items they belong to.

use std::fmt;
use std::time::SystemTime;

use crate::{ItemKey, ItemState, JobTarget, MediaTime, Progress, SourceFolder, SourceId, VPath};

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

/// A file beside videos (an NFO file or recognised local artwork) remembered by the library.
/// Its `Debug` leaves the path out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct BesideFile {
    /// Where it is.
    pub path: VPath,
    /// Its size and modification time when last scanned.
    pub stat: FileStat,
}

impl fmt::Debug for BesideFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BesideFile")
            .field("stat", &self.stat)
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
    /// The key of its poster in the artwork cache; `None` without one.
    pub poster: Option<String>,
    /// The key of its backdrop, or of the still of an episode. An episode without one has its show's.
    pub backdrop: Option<String>,
    /// The `BlurHash` that stands for the poster while it loads.
    pub blurhash: Option<String>,
    /// The colour of its artwork as sRGB; an episode without one has its show's.
    pub wash: Option<[u8; 3]>,
    /// How long it plays: that of all parts of its first version, else the running time of its metadata. `None` when
    /// neither is known, and for a show.
    pub length: Option<MediaTime>,
    /// Its rating in tenths, 0 to 100.
    pub rating_tenths: Option<u8>,
    /// Its genres, by name. An episode has only its own.
    pub genres: Vec<String>,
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

/// Which films and shows a grid or row holds, and in which order. Its `Debug` leaves the genre out (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TitleQuery {
    /// Only films or only shows; `None` for both.
    pub kind: Option<TitleKind>,
    /// Only those with which the user is this far; `None` for all.
    pub progress: Option<Progress>,
    /// Only those of this genre, by its exact name as `Genre` gives it; `None` for all.
    pub genre: Option<String>,
    /// Only favourites.
    pub favourite: bool,
    /// The order.
    pub order: TitleOrder,
    /// At most so many; `None` for all.
    pub limit: Option<u32>,
}

impl fmt::Debug for TitleQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitleQuery")
            .field("kind", &self.kind)
            .field("progress", &self.progress)
            .field("has_genre", &self.genre.is_some())
            .field("favourite", &self.favourite)
            .field("order", &self.order)
            .field("limit", &self.limit)
            .finish()
    }
}

/// A genre of the films or of the shows, with a title to show for it. Its `Debug` leaves the name out (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct Genre {
    /// Its name, as the metadata gives it.
    pub name: String,
    /// The title of this genre that was added last and has a backdrop; `None` when none has one.
    pub title: Option<ItemId>,
}

impl fmt::Debug for Genre {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Genre")
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TitleOrder {
    /// Added last first. A show counts from the time of its latest episode, so a new one brings it to the front.
    #[default]
    Added,
    /// By title, without the article in front.
    Title,
    /// Newest first, then by title; those without a year last.
    Year,
    /// Highest rating first, then by title; those without a rating last.
    Rating,
    /// Longest first; shows by their seasons and then their episodes, most first. Those without a length come after
    /// those with one, then by title.
    Length,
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
    /// The id of the file.
    pub id: FileId,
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
            .field("id", &self.id)
            .field("version", &self.version)
            .field("part", &self.part)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// What a provider or an NFO file tells about a film, a show, an episode or another video. Saving it replaces everything
/// that was saved before. Its `Debug` shows no title, id, date, text, hash, name or genre (ADR-0028).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ItemMetadata {
    /// The title; `None` keeps the one that the name of the file gives.
    pub title: Option<String>,
    /// The year; `None` keeps the one that the name of the file gives.
    pub year: Option<u16>,
    /// The id at `IMDb`, such as `tt0000001`, for its score and Fanart.tv.
    pub imdb: Option<String>,
    /// The id at `TheTVDB`, for Fanart.tv.
    pub tvdb: Option<u64>,
    /// The release of a film, or the first air date of a show or an episode, as `YYYY-MM-DD`.
    pub released: Option<String>,
    /// Synopsis / plot summary.
    pub overview: Option<String>,
    /// Short marketing tagline.
    pub tagline: Option<String>,
    /// Rating scaled to tenths (`0..=100`).
    pub rating_tenths: Option<u8>,
    /// Content certification (for example `PG-13`).
    pub certification: Option<String>,
    /// Runtime in seconds (`> 0`).
    pub runtime_secs: Option<u32>,
    /// Cached poster artwork key (opaque string stored without format validation).
    pub poster_hash: Option<String>,
    /// Cached backdrop artwork key (opaque string stored without format validation).
    pub backdrop_hash: Option<String>,
    /// Cached logo artwork key (opaque string stored without format validation).
    pub logo_hash: Option<String>,
    /// Compact `BlurHash` placeholder string.
    pub blurhash: Option<String>,
    /// Clamped artwork colour used to mix `room` (V-28).
    pub wash_rgb: Option<[u8; 3]>,
    /// The people who made it, in the order in which they are shown.
    pub credits: Vec<Credit>,
    /// Genre labels associated with the item.
    pub genres: Vec<String>,
}

impl fmt::Debug for ItemMetadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ItemMetadata")
            .field("rating_tenths", &self.rating_tenths)
            .field("runtime_secs", &self.runtime_secs)
            .field("has_title", &self.title.is_some())
            .field("has_imdb", &self.imdb.is_some())
            .field("has_tvdb", &self.tvdb.is_some())
            .field("has_released", &self.released.is_some())
            .field("has_overview", &self.overview.is_some())
            .field("has_poster", &self.poster_hash.is_some())
            .field("has_backdrop", &self.backdrop_hash.is_some())
            .field("has_logo", &self.logo_hash.is_some())
            .field("has_blurhash", &self.blurhash.is_some())
            .field("has_wash_rgb", &self.wash_rgb.is_some())
            .field("credits_len", &self.credits.len())
            .field("genres_len", &self.genres.len())
            .finish_non_exhaustive()
    }
}

/// The metadata and artwork of an item, as the detail pages read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemDetails {
    /// Library item identifier.
    pub id: ItemId,
    /// Stored metadata and artwork fields. The title and year are those that are shown.
    pub metadata: ItemMetadata,
}

/// A person who took part in a title. Its `Debug` shows only the role (ADR-0028).
#[derive(Clone, PartialEq, Eq)]
pub struct Credit {
    /// The name.
    pub name: String,
    /// What the person did.
    pub role: CreditRole,
    /// Whom the person plays, for the cast.
    pub character: Option<String>,
    /// The key of the person's photo in the artwork cache; `None` without one.
    pub photo_hash: Option<String>,
}

impl fmt::Debug for Credit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credit")
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

/// What a person did in a title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditRole {
    /// Directed it.
    Director,
    /// Wrote it.
    Writer,
    /// Composed its music.
    Music,
    /// Edited it.
    Editor,
    /// Played in it.
    Cast,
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

    /// The NFO and local artwork files that the library remembers beside videos in a source.
    ///
    /// # Errors
    /// Fails when the store cannot be read or holds an invalid value.
    fn beside_files(&self, source: SourceId) -> Result<Vec<BesideFile>, StoreError>;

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

    /// Remembers a file beside videos with its size and modification time.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn save_beside(&self, file: &BesideFile) -> Result<(), StoreError>;

    /// Forgets a file beside videos.
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn forget_beside(&self, path: &VPath) -> Result<(), StoreError>;

    /// Queues the details of the items of these files anew, and the match of a film or show that has none (D31).
    ///
    /// # Errors
    /// Fails when the store cannot be written.
    fn beside_changed(&self, files: &[FileId]) -> Result<(), StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MediaTime, SourceId};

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
            id: FileId(3),
            version: 2,
            part: 1,
            path: file.path,
            size: 5,
        };
        let text = "ItemFile { id: FileId(3), version: 2, part: 1, size: 5, .. }";
        assert_eq!(format!("{file:?}"), text);
    }

    #[test]
    fn debug_output_of_a_beside_file_holds_no_path() {
        let beside = BesideFile {
            path: VPath::new(SourceId(7), "Glass Harbour/poster.jpg").unwrap(),
            stat: FileStat {
                size: 42,
                modified: SystemTime::UNIX_EPOCH,
            },
        };
        let text = format!("{beside:?}");
        assert!(!text.contains("Glass"), "{text}");
        assert!(!text.contains("poster"), "{text}");
        assert!(text.starts_with("BesideFile { stat: FileStat { size: 42,"));
        assert!(text.ends_with(".. }"));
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
            poster: Some("poster".to_owned()),
            backdrop: Some("backdrop".to_owned()),
            blurhash: Some("L00000".to_owned()),
            wash: Some([1, 2, 3]),
            length: Some(MediaTime::from_nanos(7)),
            rating_tenths: Some(83),
            genres: vec!["Mystery".to_owned()],
        };
        assert_eq!(format!("{card:?}"), "Card { id: ItemId(4), .. }");
    }

    #[test]
    fn debug_output_of_a_query_holds_no_genre() {
        let query = TitleQuery {
            genre: Some("Mystery".to_owned()),
            ..TitleQuery::default()
        };
        let text = format!("{query:?}");
        assert!(text.contains("has_genre: true"), "{text}");
        assert!(!text.contains("Mystery"), "{text}");
    }

    #[test]
    fn debug_output_of_a_genre_holds_no_name() {
        let genre = Genre {
            name: "Mystery".to_owned(),
            title: Some(ItemId(4)),
        };
        assert_eq!(format!("{genre:?}"), "Genre { title: Some(ItemId(4)), .. }");
    }

    #[test]
    fn a_query_asks_for_everything_by_default() {
        let everything = TitleQuery {
            kind: None,
            progress: None,
            genre: None,
            favourite: false,
            order: TitleOrder::Added,
            limit: None,
        };
        assert_eq!(TitleQuery::default(), everything);
    }

    #[test]
    fn debug_output_of_metadata_holds_no_text() {
        let metadata = ItemMetadata {
            title: Some("Glass Harbour".to_owned()),
            year: Some(1994),
            imdb: Some("tt0000042".to_owned()),
            tvdb: Some(7777),
            released: Some("1994-03-02".to_owned()),
            overview: Some("A quiet lighthouse".to_owned()),
            tagline: Some("Light in the fog".to_owned()),
            rating_tenths: Some(83),
            certification: Some("PG-13".to_owned()),
            runtime_secs: Some(6120),
            poster_hash: Some("poster-sha".to_owned()),
            backdrop_hash: Some("backdrop-sha".to_owned()),
            logo_hash: Some("logo-sha".to_owned()),
            blurhash: Some("L00000".to_owned()),
            wash_rgb: Some([1, 2, 3]),
            credits: vec![Credit {
                name: "Mara Quill".to_owned(),
                role: CreditRole::Cast,
                character: Some("Keeper".to_owned()),
                photo_hash: Some("photo-sha".to_owned()),
            }],
            genres: vec!["Mystery".to_owned()],
        };
        let details = ItemDetails {
            id: ItemId(4),
            metadata: metadata.clone(),
        };
        for text in [format!("{metadata:?}"), format!("{details:?}")] {
            let hidden = [
                "Glass",
                "1994",
                "tt0000042",
                "7777",
                "lighthouse",
                "fog",
                "PG-13",
                "-sha",
                "L00000",
                "Mara",
                "Keeper",
                "Mystery",
            ];
            for hidden in hidden {
                assert!(!text.contains(hidden), "{hidden} in {text}");
            }
            for shown in [
                "has_title: true",
                "has_imdb: true",
                "has_tvdb: true",
                "has_released: true",
                "has_overview: true",
                "credits_len: 1",
                "genres_len: 1",
                "rating_tenths: Some(83)",
                "runtime_secs: Some(6120)",
            ] {
                assert!(text.contains(shown), "{shown} not in {text}");
            }
        }
        let empty = format!("{:?}", ItemMetadata::default());
        for shown in [
            "has_title: false",
            "has_imdb: false",
            "has_tvdb: false",
            "has_released: false",
            "credits_len: 0",
        ] {
            assert!(empty.contains(shown), "{shown} not in {empty}");
        }
    }

    #[test]
    fn debug_output_of_a_credit_holds_no_name() {
        let credit = Credit {
            name: "Mara Quill".to_owned(),
            role: CreditRole::Director,
            character: Some("Keeper".to_owned()),
            photo_hash: Some("photo-sha".to_owned()),
        };
        assert_eq!(format!("{credit:?}"), "Credit { role: Director, .. }");
    }

    #[test]
    fn store_errors_have_safe_display_messages() {
        assert!(!StoreError::Damaged.to_string().is_empty());
        assert_eq!(StoreError::Failed("busy".to_owned()).to_string(), "busy");
    }
}
