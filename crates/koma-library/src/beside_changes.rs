//! Computes which remembered NFO and local artwork files changed during a scan and which video files are concerned
//! (step 11 PR 7i, decisions D29 and D30).

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use koma_core::{BesideFile, FileId, FileStat, ItemKey, LibraryFile, VPath};

use crate::beside::{self, ClimbKind};
use crate::local::{self, classify_local_artwork};
use crate::scan::{self, Absence, DirListing, NewItem};

/// Change to persist for one beside file.
pub(crate) enum BesideOp {
    Save(BesideFile),
    Forget(VPath),
}

impl BesideOp {
    fn path(&self) -> &VPath {
        match self {
            BesideOp::Save(file) => &file.path,
            BesideOp::Forget(path) => path,
        }
    }
}

/// One beside-file change paired with the live video files whose items it concerns.
pub(crate) struct BesideChange {
    pub(crate) op: BesideOp,
    pub(crate) videos: Vec<FileId>,
}

/// Identity of an item owning a video file for folder-sharedness checks (matching `beside.rs` and `folder_is_shared`).
#[derive(Clone, PartialEq, Eq)]
enum Owner {
    Film(String, Option<u16>),
    Show(ItemKey),
    Other(FileId),
}

#[derive(Clone)]
enum FolderOwners {
    One(Owner),
    Many,
}

impl FolderOwners {
    fn record(
        map: &mut HashMap<Option<String>, FolderOwners>,
        folder: Option<&str>,
        owner: &Owner,
    ) {
        let key = folder.map(str::to_owned);
        match map.get_mut(&key) {
            Some(FolderOwners::Many) => {}
            Some(FolderOwners::One(existing)) if existing == owner => {}
            Some(slot) => *slot = FolderOwners::Many,
            None => {
                map.insert(key, FolderOwners::One(owner.clone()));
            }
        }
    }
}

struct VideoIndex<'a> {
    video_by_stem: HashMap<(Option<&'a str>, String), Vec<FileId>>,
    films_in_folder: HashMap<Option<&'a str>, Vec<FileId>>,
    shows_in_folder: HashMap<Option<&'a str>, Vec<FileId>>,
    all_owners_under: HashMap<Option<String>, FolderOwners>,
    show_owners_under: HashMap<Option<String>, FolderOwners>,
}

impl<'a> VideoIndex<'a> {
    fn build(videos: &'a [LibraryFile]) -> Self {
        let mut index = VideoIndex {
            video_by_stem: HashMap::new(),
            films_in_folder: HashMap::new(),
            shows_in_folder: HashMap::new(),
            all_owners_under: HashMap::new(),
            show_owners_under: HashMap::new(),
        };
        for video in videos.iter().filter(|video| !video.gone) {
            let Some(kind) = scan::classify(&video.path) else {
                continue;
            };
            let (direct_folder, file_name) = beside::split(video.path.path());
            let stem = file_name
                .rsplit_once('.')
                .map_or(file_name, |(stem, _)| stem)
                .trim()
                .to_ascii_lowercase();
            let owner = match kind {
                NewItem::Film { title, year, .. } => {
                    let (film_folder, _) =
                        beside::climb_folder(direct_folder, file_name, ClimbKind::Film);
                    index
                        .video_by_stem
                        .entry((film_folder, stem))
                        .or_default()
                        .push(video.id);
                    index
                        .films_in_folder
                        .entry(film_folder)
                        .or_default()
                        .push(video.id);
                    Owner::Film(title, year)
                }
                NewItem::Episode { show_key, .. } => {
                    let (show_folder, _) =
                        beside::climb_folder(direct_folder, file_name, ClimbKind::Show);
                    index
                        .video_by_stem
                        .entry((direct_folder, stem))
                        .or_default()
                        .push(video.id);
                    index
                        .shows_in_folder
                        .entry(show_folder)
                        .or_default()
                        .push(video.id);
                    Owner::Show(show_key)
                }
                NewItem::Other { .. } => {
                    index
                        .video_by_stem
                        .entry((direct_folder, stem))
                        .or_default()
                        .push(video.id);
                    Owner::Other(video.id)
                }
            };
            let is_show = matches!(owner, Owner::Show(_));
            let mut ancestor = direct_folder;
            loop {
                FolderOwners::record(&mut index.all_owners_under, ancestor, &owner);
                if is_show {
                    FolderOwners::record(&mut index.show_owners_under, ancestor, &owner);
                }
                match ancestor {
                    Some(path) => ancestor = beside::split(path).0,
                    None => break,
                }
            }
        }
        index
    }

    fn is_shared(&self, folder: Option<&str>, by_shows: bool) -> bool {
        let map = if by_shows {
            &self.show_owners_under
        } else {
            &self.all_owners_under
        };
        let key = folder.map(str::to_owned);
        matches!(map.get(&key), Some(FolderOwners::Many))
    }

    fn concerned(&self, path: &VPath) -> Vec<FileId> {
        let (dir, name) = beside::split(path.path());
        let mut ids = BTreeSet::new();
        let mut extend = |found: Option<&Vec<FileId>>| {
            if let Some(found) = found {
                for &id in found {
                    ids.insert(id.0);
                }
            }
        };
        if let Some((stem, ext)) = name.rsplit_once('.')
            && ext.eq_ignore_ascii_case("nfo")
        {
            extend(self.video_by_stem.get(&(dir, stem.to_ascii_lowercase())));
            if stem.eq_ignore_ascii_case("movie") && !self.is_shared(dir, false) {
                extend(self.films_in_folder.get(&dir));
            } else if stem.eq_ignore_ascii_case("tvshow") && !self.is_shared(dir, true) {
                extend(self.shows_in_folder.get(&dir));
            }
        } else if classify_local_artwork(name, None).is_some() {
            if !self.is_shared(dir, false) {
                extend(self.films_in_folder.get(&dir));
                extend(self.shows_in_folder.get(&dir));
            }
        } else if let Some(video_stem) = local::video_artwork_stem(name) {
            extend(
                self.video_by_stem
                    .get(&(dir, video_stem.to_ascii_lowercase())),
            );
        }
        ids.into_iter().map(FileId).collect()
    }
}

/// Computes the beside-file saves, forgets and concerned video files from the current walk.
///
/// A remembered beside file is forgotten only when `!too_many` and its folder was listed without it (or replaced by a
/// regular file). Unreadable folders, links and `Other` entries leave remembered files untouched.
pub(crate) fn plan(
    start: Option<&VPath>,
    known: &[&BesideFile],
    found: &BTreeMap<String, (VPath, FileStat)>,
    listed_dirs: &BTreeMap<Option<String>, DirListing>,
    too_many: bool,
    videos: &[LibraryFile],
) -> Vec<BesideChange> {
    let mut ops = Vec::new();
    let mut seen_known = BTreeSet::new();
    for file in known {
        if let Some((path, stat)) = found.get(file.path.path()) {
            seen_known.insert(file.path.path());
            if *stat != file.stat {
                ops.push(BesideOp::Save(BesideFile {
                    path: path.clone(),
                    stat: *stat,
                }));
            }
        } else if !too_many
            && scan::check_absence(start, &file.path, listed_dirs) == Absence::Missing
        {
            ops.push(BesideOp::Forget(file.path.clone()));
        }
    }
    for (key, (path, stat)) in found {
        if !seen_known.contains(key.as_str()) {
            ops.push(BesideOp::Save(BesideFile {
                path: path.clone(),
                stat: *stat,
            }));
        }
    }
    if ops.is_empty() {
        return Vec::new();
    }
    let index = VideoIndex::build(videos);
    ops.into_iter()
        .map(|op| {
            let videos = index.concerned(op.path());
            BesideChange { op, videos }
        })
        .collect()
}
