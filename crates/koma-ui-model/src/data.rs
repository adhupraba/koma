//! What `koma-app` gives the pages of Files, Library, Films and Shows to show, with the picture requests of the title
//! cards. Nothing here is read from a database or a disk by the pages themselves. `Debug` leaves out every name,
//! title, genre, path and key (ADR-0028).
#![forbid(unsafe_code)]

use std::fmt;
use std::time::SystemTime;

use koma_core::{Card, ItemId, SourceFolder, SourceId, TitleKind, VPath};

/// What kind of place a source is, for its icon and label on the Files page (UI spec §2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SourceKind {
    /// A folder on this computer.
    Local,
}

/// A source on the Files or the Library page.
#[derive(Clone, PartialEq, Eq)]
pub struct SourceTile {
    /// The source.
    pub id: SourceId,
    /// What kind of place it is.
    pub kind: SourceKind,
    /// What it is called.
    pub name: String,
    /// How many videos it has.
    pub items: u32,
}

impl fmt::Debug for SourceTile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SourceTile")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("items", &self.items)
            .finish_non_exhaustive()
    }
}

/// What the Files page shows.
#[derive(Clone, PartialEq, Eq)]
pub struct FilesData {
    /// The visit of the page that asked.
    pub visit: u64,
    /// The sources.
    pub sources: Vec<SourceTile>,
    /// The favourite folders.
    pub favourites: Vec<VPath>,
}

impl fmt::Debug for FilesData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilesData")
            .field("visit", &self.visit)
            .field("sources", &self.sources)
            .field("favourites", &self.favourites.len())
            .finish_non_exhaustive()
    }
}

/// What the library knows of a folder. The folder on the disk comes on its own.
#[derive(Clone, PartialEq, Eq)]
pub struct FolderData {
    /// The visit of the page that asked.
    pub visit: u64,
    /// The folders directly in it that hold a file of the library somewhere below, by name.
    pub folders: Vec<VPath>,
    /// The films and shows in it.
    pub titles: Vec<TitleRow>,
    /// The videos in it.
    pub videos: Vec<VideoRow>,
}

impl fmt::Debug for FolderData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FolderData")
            .field("visit", &self.visit)
            .field("folders", &self.folders.len())
            .field("titles", &self.titles.len())
            .field("videos", &self.videos.len())
            .finish_non_exhaustive()
    }
}

/// A film or show of a folder.
#[derive(Clone, PartialEq, Eq)]
pub struct TitleRow {
    /// The film or show.
    pub item: ItemId,
    /// Its title.
    pub title: String,
    /// The year it came out.
    pub year: Option<u16>,
}

impl fmt::Debug for TitleRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitleRow")
            .field("item", &self.item)
            .finish_non_exhaustive()
    }
}

/// A video file of a folder.
#[derive(Clone, PartialEq, Eq)]
pub struct VideoRow {
    /// Where it is.
    pub path: VPath,
    /// What plays it.
    pub item: ItemId,
}

impl fmt::Debug for VideoRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoRow")
            .field("item", &self.item)
            .finish_non_exhaustive()
    }
}

/// The folders that are on the disk now.
#[derive(Clone, PartialEq, Eq)]
pub struct FolderListing {
    /// The visit of the page that asked. A later visit has a higher number.
    pub visit: u64,
    /// The folders directly in the folder of the page.
    pub folders: Vec<VPath>,
}

impl fmt::Debug for FolderListing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FolderListing")
            .field("visit", &self.visit)
            .field("folders", &self.folders.len())
            .finish_non_exhaustive()
    }
}

/// What the Library page shows.
#[derive(Clone, PartialEq, Eq)]
pub struct LibraryData {
    /// The visit of the page that asked.
    pub visit: u64,
    /// How many films the library has.
    pub films: u32,
    /// How many episodes.
    pub episodes: u32,
    /// How many other videos.
    pub others: u32,
    /// How many titles need review.
    pub review: u32,
    /// When the library last changed by a scan.
    pub updated: Option<SystemTime>,
    /// The sources.
    pub sources: Vec<SourceTile>,
    /// The folders directly below the root of each source.
    pub folders: Vec<SourceFolder>,
}

impl fmt::Debug for LibraryData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LibraryData")
            .field("visit", &self.visit)
            .field("films", &self.films)
            .field("episodes", &self.episodes)
            .field("others", &self.others)
            .field("review", &self.review)
            .field("updated", &self.updated)
            .field("sources", &self.sources)
            .field("folders", &self.folders.len())
            .finish_non_exhaustive()
    }
}

/// A film or show with the dark placeholder colour drawn behind its artwork.
#[derive(Clone, PartialEq, Eq)]
pub struct TitleData {
    /// The film or show.
    pub card: Card,
    /// The placeholder colour `room_from(wash)`; `None` for the velvet placeholder.
    pub placeholder: Option<[u8; 3]>,
}

impl fmt::Debug for TitleData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitleData")
            .field("card", &self.card.id)
            .field("has_placeholder", &self.placeholder.is_some())
            .finish_non_exhaustive()
    }
}

/// The ids of the films or shows a titles read found, in order. Its `Debug` leaves the ids out.
#[derive(Clone, PartialEq, Eq)]
pub struct TitlesListData {
    /// The visit of the page that asked.
    pub visit: u64,
    /// The serial of the request that asked.
    pub request: u64,
    /// Which kind of title the list holds.
    pub kind: TitleKind,
    /// The items, in the chosen order.
    pub ids: Vec<ItemId>,
}

impl fmt::Debug for TitlesListData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitlesListData")
            .field("visit", &self.visit)
            .field("request", &self.request)
            .field("kind", &self.kind)
            .field("ids", &self.ids.len())
            .finish_non_exhaustive()
    }
}

/// The genre names of a kind of title. Its `Debug` leaves the names out.
#[derive(Clone, PartialEq, Eq)]
pub struct TitlesGenresData {
    /// The visit of the page that asked.
    pub visit: u64,
    /// The serial of the request that asked.
    pub request: u64,
    /// Which kind of title the genres belong to.
    pub kind: TitleKind,
    /// The genre names, alphabetically.
    pub names: Vec<String>,
}

impl fmt::Debug for TitlesGenresData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitlesGenresData")
            .field("visit", &self.visit)
            .field("request", &self.request)
            .field("kind", &self.kind)
            .field("names", &self.names.len())
            .finish_non_exhaustive()
    }
}

/// The cards of a titles read. Its `Debug` shows only how many there are.
#[derive(Clone, PartialEq, Eq)]
pub struct TitlesCardsData {
    /// The serial of the request that asked.
    pub request: u64,
    /// Which kind of title the cards are.
    pub kind: TitleKind,
    /// The cards.
    pub cards: Vec<TitleData>,
}

impl fmt::Debug for TitlesCardsData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitlesCardsData")
            .field("request", &self.request)
            .field("kind", &self.kind)
            .field("cards", &self.cards.len())
            .finish_non_exhaustive()
    }
}

/// The size of a picture requested for a card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureSize {
    /// A poster in the grid.
    Grid,
    /// A small poster in a list row.
    Row,
}

/// A request for one picture of the artwork service. Its `Debug` leaves the picture key out.
#[derive(Clone, PartialEq, Eq)]
pub struct PictureRequest {
    /// The key of the picture in the artwork cache.
    pub key: String,
    /// The film or show the picture is for.
    pub item: ItemId,
    /// The size to decode it at.
    pub size: PictureSize,
}

impl fmt::Debug for PictureRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PictureRequest")
            .field("item", &self.item)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// What the Settings page and the first start notice show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsData {
    /// Whether Offline mode is on.
    pub offline: bool,
    /// Whether the first start notice was closed.
    pub notice_seen: bool,
}

/// How a scan ended that the user asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanSummary {
    /// The source.
    pub source: SourceId,
    /// Whether its folder could be reached.
    pub available: bool,
    /// New video files.
    pub added: usize,
    /// Previously missing video files that appeared again.
    pub returned: usize,
    /// Video files that are not there any more.
    pub missing: usize,
    /// Whether everything was looked at.
    pub complete: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::{Card, CardKind, ItemKey, ItemState, MediaTime, Progress};

    fn card(id: i64, title: &str) -> Card {
        Card {
            id: ItemId(id),
            kind: CardKind::Film,
            key: Some(ItemKey::stored("secret-key".to_owned())),
            title: title.to_owned(),
            show_title: Some("Secret show".to_owned()),
            year: Some(1994),
            state: ItemState::default(),
            progress: Progress::Unwatched,
            poster: Some("secret-key".to_owned()),
            backdrop: Some("secret-key".to_owned()),
            blurhash: Some("secret-key".to_owned()),
            wash: Some([12, 34, 56]),
            length: Some(MediaTime::from_nanos(1)),
            rating_tenths: Some(83),
            genres: vec!["Secret genre".to_owned()],
        }
    }

    fn title_data(id: i64, title: &str, placeholder: Option<[u8; 3]>) -> TitleData {
        TitleData {
            card: card(id, title),
            placeholder,
        }
    }

    #[test]
    fn debug_output_holds_no_titles_genres_or_keys() {
        let data = title_data(9, "Secret title", Some([1, 2, 3]));
        let second = title_data(3, "Another secret", None);
        let list = TitlesListData {
            visit: 11,
            request: 12,
            kind: TitleKind::Film,
            ids: vec![ItemId(9), ItemId(2)],
        };
        let genres = TitlesGenresData {
            visit: 13,
            request: 14,
            kind: TitleKind::Show,
            names: vec!["Secret genre".to_owned()],
        };
        let cards = TitlesCardsData {
            request: 15,
            kind: TitleKind::Film,
            cards: vec![data.clone(), second.clone()],
        };
        let picture = PictureRequest {
            key: "secret-key".to_owned(),
            item: ItemId(9),
            size: PictureSize::Grid,
        };
        let shown = format!("{data:?}|{second:?}|{list:?}|{genres:?}|{cards:?}|{picture:?}");
        assert!(!shown.to_lowercase().contains("secret"), "{shown}");
        assert!(!shown.contains("ItemId(2)"), "{shown}");
        assert_eq!(
            format!("{data:?}"),
            "TitleData { card: ItemId(9), has_placeholder: true, .. }"
        );
        assert_eq!(
            format!("{second:?}"),
            "TitleData { card: ItemId(3), has_placeholder: false, .. }"
        );
        assert_eq!(
            format!("{list:?}"),
            "TitlesListData { visit: 11, request: 12, kind: Film, ids: 2, .. }"
        );
        assert_eq!(
            format!("{genres:?}"),
            "TitlesGenresData { visit: 13, request: 14, kind: Show, names: 1, .. }"
        );
        assert_eq!(
            format!("{cards:?}"),
            "TitlesCardsData { request: 15, kind: Film, cards: 2, .. }"
        );
        assert_eq!(
            format!("{picture:?}"),
            "PictureRequest { item: ItemId(9), size: Grid, .. }"
        );
    }

    #[test]
    fn fields_are_kept_for_equality() {
        let first = title_data(9, "First title", Some([1, 2, 3]));
        let other_placeholder = title_data(9, "First title", None);
        let other_card = title_data(3, "First title", Some([1, 2, 3]));
        assert_eq!(first, first.clone());
        assert_ne!(first, other_placeholder);
        assert_ne!(first, other_card);
    }

    #[test]
    fn snapshot_fields_are_kept_for_equality() {
        let list = TitlesListData {
            visit: 1,
            request: 2,
            kind: TitleKind::Film,
            ids: vec![ItemId(9), ItemId(3)],
        };
        assert_eq!(list, list.clone());
        assert_ne!(
            list,
            TitlesListData {
                visit: 2,
                ..list.clone()
            }
        );
        assert_ne!(
            list,
            TitlesListData {
                request: 3,
                ..list.clone()
            }
        );
        assert_ne!(
            list,
            TitlesListData {
                kind: TitleKind::Show,
                ..list.clone()
            }
        );
        assert_ne!(
            list,
            TitlesListData {
                ids: vec![ItemId(9)],
                ..list.clone()
            }
        );

        let genres = TitlesGenresData {
            visit: 4,
            request: 5,
            kind: TitleKind::Show,
            names: vec!["Drama".to_owned(), "Western".to_owned()],
        };
        assert_eq!(genres, genres.clone());
        assert_ne!(
            genres,
            TitlesGenresData {
                visit: 5,
                ..genres.clone()
            }
        );
        assert_ne!(
            genres,
            TitlesGenresData {
                request: 6,
                ..genres.clone()
            }
        );
        assert_ne!(
            genres,
            TitlesGenresData {
                kind: TitleKind::Film,
                ..genres.clone()
            }
        );
        assert_ne!(
            genres,
            TitlesGenresData {
                names: vec!["Drama".to_owned()],
                ..genres.clone()
            }
        );
    }

    #[test]
    fn card_and_picture_fields_are_kept_for_equality() {
        let cards = TitlesCardsData {
            request: 7,
            kind: TitleKind::Film,
            cards: vec![title_data(9, "First title", Some([1, 2, 3]))],
        };
        assert_eq!(cards, cards.clone());
        assert_ne!(
            cards,
            TitlesCardsData {
                request: 8,
                ..cards.clone()
            }
        );
        assert_ne!(
            cards,
            TitlesCardsData {
                kind: TitleKind::Show,
                ..cards.clone()
            }
        );
        assert_ne!(
            cards,
            TitlesCardsData {
                cards: Vec::new(),
                ..cards.clone()
            }
        );

        let picture = PictureRequest {
            key: "secret-key".to_owned(),
            item: ItemId(9),
            size: PictureSize::Grid,
        };
        assert_eq!(picture, picture.clone());
        assert_ne!(
            picture,
            PictureRequest {
                key: "other-key".to_owned(),
                ..picture.clone()
            }
        );
        assert_ne!(
            picture,
            PictureRequest {
                item: ItemId(3),
                ..picture.clone()
            }
        );
        assert_ne!(
            picture,
            PictureRequest {
                size: PictureSize::Row,
                ..picture.clone()
            }
        );
    }

    #[test]
    fn picture_size_distinguishes_grid_and_row() {
        assert_ne!(PictureSize::Grid, PictureSize::Row);
        assert_eq!(format!("{:?}", PictureSize::Grid), "Grid");
        assert_eq!(format!("{:?}", PictureSize::Row), "Row");
    }

    #[test]
    fn title_data_empty_placeholder() {
        let data = title_data(9, "First title", None);
        assert_eq!(data.placeholder, None);
        assert_eq!(
            format!("{data:?}"),
            "TitleData { card: ItemId(9), has_placeholder: false, .. }"
        );
        let filled = title_data(9, "First title", Some([7, 8, 9]));
        assert_ne!(data, filled);
        assert!(format!("{filled:?}").contains("has_placeholder: true"));
    }

    #[test]
    fn debug_output_holds_no_names() {
        let source = SourceId(7);
        let path = |path: &str| VPath::new(source, path).unwrap();
        let drive = SourceTile {
            id: source,
            kind: SourceKind::Local,
            name: "Secret drive".to_owned(),
            items: 4,
        };
        let title = TitleRow {
            item: ItemId(9),
            title: "Secret film".to_owned(),
            year: Some(1999),
        };
        let video = VideoRow {
            path: path("Secret folder/secret.mkv"),
            item: ItemId(3),
        };
        let summary = ScanSummary {
            source,
            available: true,
            added: 2,
            returned: 3,
            missing: 1,
            complete: true,
        };
        let shown = format!(
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
            drive,
            FilesData {
                visit: 1,
                sources: vec![drive.clone()],
                favourites: vec![path("Secret favourite")],
            },
            FolderData {
                visit: 2,
                folders: vec![path("Secret subfolder"), path("Secret other")],
                titles: vec![title.clone()],
                videos: vec![video.clone()],
            },
            (&title, &video),
            FolderListing {
                visit: 3,
                folders: vec![path("Secret listing")],
            },
            LibraryData {
                visit: 4,
                films: 5,
                episodes: 6,
                others: 7,
                review: 8,
                updated: None,
                sources: vec![drive.clone()],
                folders: vec![SourceFolder {
                    path: path("Secret folder"),
                    included: true,
                    favourite: false,
                }],
            },
            summary,
        );
        assert!(!shown.to_lowercase().contains("secret"), "{shown}");
        // What tells one from another stays.
        for part in [
            "SourceId(7)",
            "kind: Local",
            "ItemId(9)",
            "ItemId(3)",
            "items: 4",
            "favourites: 1",
            "folders: 2",
            "titles: 1",
            "videos: 1",
            "folders: 1",
            "visit: 3",
            "visit: 4",
            "returned: 3",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
    }
}
