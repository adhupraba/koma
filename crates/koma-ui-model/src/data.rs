//! What `koma-app` gives the pages of Files and Library to show. Nothing here is read from a database or a disk by the
//! pages themselves. `Debug` leaves out every name, title and path (ADR-0028).
#![forbid(unsafe_code)]

use std::fmt;
use std::time::SystemTime;

use koma_core::{ItemId, SourceFolder, SourceId, VPath};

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
