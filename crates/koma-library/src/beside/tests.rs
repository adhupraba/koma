use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use koma_core::fakes::MemorySource;
use koma_core::{
    DetailsItem, Entry, EntryKind, FileStat, ItemId, ItemKey, ItemKind, MediaSource, RandomAccess,
    SourceError, SourceId,
};
use koma_db::Databases;
use tempfile::TempDir;

use super::*;
use crate::jobs::tests::InterceptStore;

struct Library {
    // Dropped before `_dir` so Windows can remove the temporary directory.
    databases: Databases,
    _dir: TempDir,
    source: SourceId,
}

impl Library {
    fn new() -> Library {
        let dir = tempfile::tempdir().unwrap();
        let databases = Databases::open(dir.path()).ok().unwrap();
        let source = databases.user().add_source("Local", "/local").unwrap();
        Library {
            databases,
            _dir: dir,
            source,
        }
    }

    fn path(&self, path: &str) -> VPath {
        VPath::new(self.source, path).unwrap()
    }

    /// An item of the given kind with these files, one version each. Its names say `title`.
    fn add(&self, kind: ItemKind, title: &str, paths: &[&str]) -> ItemId {
        self.databases
            .write(UNIX_EPOCH, |batch| {
                let item = batch.add_item(kind, title, None)?;
                for (part, path) in (1..).zip(paths) {
                    let stat = FileStat {
                        size: 1,
                        modified: UNIX_EPOCH + Duration::from_secs(1),
                    };
                    let file = batch.save_file(&self.path(path), stat)?;
                    batch.add_part(item, file, part)?;
                }
                Ok(item)
            })
            .unwrap()
    }

    fn film(&self, title: &str, paths: &[&str]) -> ItemId {
        self.add(ItemKind::Film, title, paths)
    }

    fn show(&self, title: &str) -> ItemId {
        let key = ItemKey::unmatched_show(title, None).unwrap();
        self.databases
            .write(UNIX_EPOCH, |batch| batch.add_show(&key, title, None))
            .unwrap()
    }

    fn episode(&self, show: ItemId, number: u16, path: &str) -> ItemId {
        let kind = ItemKind::Episode {
            show,
            season: Some(1),
            episode: number,
        };
        self.add(kind, "Pilot", &[path])
    }

    fn item(&self, item: ItemId) -> DetailsItem {
        self.databases.details_item(item).unwrap().unwrap()
    }

    /// The paths of the NFO, poster, backdrop and logo found beside `item`.
    fn beside(&self, item: ItemId, media: &dyn MediaSource) -> [Option<String>; 4] {
        paths(&self.look(item, media).ok().unwrap())
    }

    fn look(&self, item: ItemId, media: &dyn MediaSource) -> Result<Beside, LookError> {
        let lookup = |_: SourceId| Some(media);
        look(&self.databases, &lookup, &self.item(item))
    }
}

fn paths(found: &Beside) -> [Option<String>; 4] {
    [&found.nfo, &found.poster, &found.backdrop, &found.logo]
        .map(|path| path.as_ref().map(|path| path.path().to_owned()))
}

fn expected(paths: [Option<&str>; 4]) -> [Option<String>; 4] {
    paths.map(|path| path.map(str::to_owned))
}

const NOTHING: [Option<&str>; 4] = [None; 4];

/// A source with these files and the folders that lead to them, listed against the order of their names.
pub(crate) fn source(files: &[&str]) -> MemorySource {
    let mut folders: BTreeMap<Option<String>, BTreeMap<String, EntryKind>> = BTreeMap::new();
    folders.entry(None).or_default();
    for file in files {
        let mut parent: Option<String> = None;
        let mut names = file.split('/').peekable();
        while let Some(name) = names.next() {
            let kind = if names.peek().is_some() {
                EntryKind::Folder
            } else {
                EntryKind::File
            };
            folders
                .entry(parent.clone())
                .or_default()
                .insert(name.to_owned(), kind);
            parent = Some(parent.map_or_else(|| name.to_owned(), |up| format!("{up}/{name}")));
        }
    }
    folders
        .into_iter()
        .fold(MemorySource::new(), |media, (folder, entries)| {
            let listing = entries
                .into_iter()
                .rev()
                .map(|(name, kind)| (Entry { name, kind }, None))
                .collect();
            media.with_dir(folder.as_deref(), listing)
        })
}

#[test]
fn a_film_takes_the_nfo_with_its_name_first() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/Glass.mkv"]);
    let media = source(&["Glass/Glass.mkv", "Glass/movie.nfo", "Glass/Glass.nfo"]);
    assert_eq!(
        library.beside(film, &media),
        expected([Some("Glass/Glass.nfo"), None, None, None])
    );
    let media = source(&["Glass/Glass.mkv", "Glass/movie.nfo", "Glass/Tide.nfo"]);
    assert_eq!(
        library.beside(film, &media),
        expected([Some("Glass/movie.nfo"), None, None, None])
    );
    // Also when its name comes later in the alphabet.
    let late = library.film("Zeta", &["Zeta/zeta.mkv"]);
    let media = source(&[
        "Zeta/zeta.mkv",
        "Zeta/movie.nfo",
        "Zeta/zeta.nfo",
        "Zeta/folder.jpg",
        "Zeta/zeta-poster.jpg",
    ]);
    assert_eq!(
        library.beside(late, &media),
        expected([
            Some("Zeta/zeta.nfo"),
            Some("Zeta/zeta-poster.jpg"),
            None,
            None
        ])
    );
    // Every role: the name with the video before the one without, then the alphabet.
    let media = source(&[
        "Glass/Glass.mkv",
        "Glass/poster.jpg",
        "Glass/folder.jpg",
        "Glass/Glass-fanart.png",
        "Glass/backdrop.jpg",
        "Glass/logo.png",
        "Glass/clearlogo.png",
        "Glass/clearart.png",
        "Glass/season01-poster.jpg",
    ]);
    assert_eq!(
        library.beside(film, &media),
        expected([
            None,
            Some("Glass/folder.jpg"),
            Some("Glass/Glass-fanart.png"),
            Some("Glass/clearlogo.png"),
        ])
    );
    let media = source(&[
        "Glass/Glass.mkv",
        "Glass/folder.jpg",
        "Glass/Glass-poster.jpg",
    ]);
    assert_eq!(
        library.beside(film, &media),
        expected([None, Some("Glass/Glass-poster.jpg"), None, None])
    );
}

#[test]
fn names_match_in_any_case() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/Glass.mkv"]);
    let media = source(&[
        "Glass/Glass.mkv",
        "Glass/GLASS.NFO",
        "Glass/Poster.JPG",
        "Glass/glass-FANART.Png",
    ]);
    assert_eq!(
        library.beside(film, &media),
        expected([
            Some("Glass/GLASS.NFO"),
            Some("Glass/Poster.JPG"),
            Some("Glass/glass-FANART.Png"),
            None,
        ])
    );
    let media = source(&["Glass/Glass.mkv", "Glass/Movie.Nfo"]);
    assert_eq!(
        library.beside(film, &media),
        expected([Some("Glass/Movie.Nfo"), None, None, None])
    );
    // A name without an ending is no NFO file.
    let media = source(&[
        "Glass/Glass.mkv",
        "Glass/nfo",
        "Glass/movie",
        "Glass/Glass.txt",
    ]);
    assert_eq!(library.beside(film, &media), expected(NOTHING));
}

#[test]
fn a_shared_folder_gives_only_files_with_the_name() {
    let library = Library::new();
    let film = library.film("Glass", &["Films/Glass.mkv"]);
    library.film("Tide", &["Films/Tide.mkv"]);
    let media = source(&[
        "Films/Glass.mkv",
        "Films/Tide.mkv",
        "Films/movie.nfo",
        "Films/poster.jpg",
        "Films/fanart.jpg",
        "Films/logo.png",
        "Films/Tide-poster.jpg",
        "Films/Tide.nfo",
        "Films/Glass-fanart.jpg",
    ]);
    assert_eq!(
        library.beside(film, &media),
        expected([None, None, Some("Films/Glass-fanart.jpg"), None])
    );
}

#[test]
fn an_extra_does_not_make_a_folder_shared() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/Glass.mkv"]);
    // A bonus file is no item, so nothing in the library says it is there.
    let media = source(&[
        "Glass/Glass.mkv",
        "Glass/Extras/making.mkv",
        "Glass/poster.jpg",
    ]);
    assert_eq!(
        library.beside(film, &media),
        expected([None, Some("Glass/poster.jpg"), None, None])
    );
}

#[test]
fn movie_nfo_serves_two_versions_of_a_film() {
    let files = [
        "Glass/a.mkv",
        "Glass/b.mkv",
        "Glass/movie.nfo",
        "Glass/poster.jpg",
    ];
    let wanted = expected([
        Some("Glass/movie.nfo"),
        Some("Glass/poster.jpg"),
        None,
        None,
    ]);
    // Two items before matching.
    let library = Library::new();
    let first = library.film("Glass", &["Glass/a.mkv"]);
    let second = library.film("Glass", &["Glass/b.mkv"]);
    assert_eq!(library.beside(first, &source(&files)), wanted);
    assert_eq!(library.beside(second, &source(&files)), wanted);
    // One item with two versions after it.
    let library = Library::new();
    let film = library.film("Glass", &["Glass/a.mkv", "Glass/b.mkv"]);
    assert_eq!(library.beside(film, &source(&files)), wanted);
}

#[test]
fn a_library_folder_without_videos_gives_no_poster() {
    let library = Library::new();
    let film = library.film("Glass", &["Films/Glass/Glass.mkv"]);
    let media = source(&[
        "Films/Glass/Glass.mkv",
        "Films/poster.jpg",
        "Films/movie.nfo",
    ]);
    assert_eq!(library.beside(film, &media), expected(NOTHING));
    // Also when a disc folder lies directly in it.
    let library = Library::new();
    let film = library.film("Glass", &["Films/CD1/Glass.mkv"]);
    library.film("Tide", &["Films/Tide/Tide.mkv"]);
    let media = source(&["Films/CD1/Glass.mkv", "Films/poster.jpg", "Films/movie.nfo"]);
    assert_eq!(library.beside(film, &media), expected(NOTHING));
}

#[test]
fn a_film_on_two_discs_looks_above_them() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/CD1/a.mkv", "Glass/CD2/b.mkv"]);
    let media = source(&[
        "Glass/CD1/a.mkv",
        "Glass/CD2/b.mkv",
        "Glass/CD1/poster.jpg",
        "Glass/movie.nfo",
        "Glass/b-poster.jpg",
    ]);
    assert_eq!(
        library.beside(film, &media),
        expected([
            Some("Glass/movie.nfo"),
            Some("Glass/b-poster.jpg"),
            None,
            None
        ])
    );
}

#[test]
fn a_show_looks_above_its_seasons() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "Bloom/Season 1/Disc 2/1.mkv");
    library.episode(show, 2, "Bloom/Season 2/2.mkv");
    let media = source(&[
        "Bloom/Season 1/Disc 2/1.mkv",
        "Bloom/Season 2/2.mkv",
        "Bloom/tvshow.nfo",
        "Bloom/poster.jpg",
        "Bloom/fanart.jpg",
        "Bloom/logo.png",
        // Names of an episode or of a film are not the show's.
        "Bloom/movie.nfo",
        "Bloom/1.nfo",
        "Bloom/1-poster.jpg",
        "Bloom/2-fanart.jpg",
    ]);
    assert_eq!(
        library.beside(show, &media),
        expected([
            Some("Bloom/tvshow.nfo"),
            Some("Bloom/poster.jpg"),
            Some("Bloom/fanart.jpg"),
            Some("Bloom/logo.png"),
        ])
    );
}

#[test]
fn a_show_looks_above_a_disc_of_a_season() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "Bloom/Season 1/Disc 2/1.mkv");
    let media = source(&["Bloom/Season 1/Disc 2/1.mkv", "Bloom/poster.jpg"]);
    assert_eq!(
        library.beside(show, &media),
        expected([None, Some("Bloom/poster.jpg"), None, None])
    );
}

#[test]
fn a_season_folder_with_the_title_of_its_show_is_looked_above() {
    for path in [
        "Bloom/Bloom S01/1.mkv",
        "Bloom (2019)/Bloom.S01.1080p/Disc 2/1.mkv",
    ] {
        let library = Library::new();
        let show = library.show("Bloom");
        library.episode(show, 1, path);
        let folder = path.split_once('/').unwrap().0;
        let poster = format!("{folder}/poster.jpg");
        let media = source(&[path, &poster]);
        assert_eq!(
            library.beside(show, &media),
            expected([None, Some(&poster), None, None]),
            "{path}"
        );
    }
}

#[test]
fn a_folder_that_names_a_title_and_a_season_is_the_folder_of_the_show() {
    // With nothing above it, a library folder, or the folder of something else.
    for (folder, above) in [("Bloom S01", ""), ("Shows/Bloom S01", "Shows/")] {
        let library = Library::new();
        let show = library.show("Bloom");
        let episode = format!("{folder}/Bloom S01E01.mkv");
        library.episode(show, 1, &episode);
        let [nfo, poster] = ["tvshow.nfo", "poster.jpg"].map(|name| format!("{folder}/{name}"));
        let media = source(&[&episode, &nfo, &poster, &format!("{above}fanart.jpg")]);
        assert_eq!(
            library.beside(show, &media),
            expected([Some(&nfo), Some(&poster), None, None]),
            "{folder}"
        );
    }
}

#[test]
fn one_of_two_files_in_a_folder_is_gone() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/a.mkv", "Glass/b.mkv"]);
    let media = source(&["Glass/b.mkv", "Glass/poster.jpg"]);
    assert_eq!(
        library.beside(film, &media),
        expected([None, Some("Glass/poster.jpg"), None, None])
    );
}

#[test]
fn a_show_without_season_folders_looks_in_its_own() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "Shows/Bloom/1.mkv");
    let media = source(&[
        "Shows/Bloom/1.mkv",
        "Shows/Bloom/tvshow.nfo",
        "Shows/poster.jpg",
    ]);
    assert_eq!(
        library.beside(show, &media),
        expected([Some("Shows/Bloom/tvshow.nfo"), None, None, None])
    );
}

#[test]
fn a_show_at_the_root_of_a_source() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "Season 1/1.mkv");
    let media = source(&["Season 1/1.mkv", "tvshow.nfo", "poster.jpg"]);
    assert_eq!(
        library.beside(show, &media),
        expected([Some("tvshow.nfo"), Some("poster.jpg"), None, None])
    );
    // A film elsewhere in the source: the poster at its root is not clearly the show's any more.
    library.film("Tide", &["Tide/Tide.mkv"]);
    assert_eq!(
        library.beside(show, &media),
        expected([Some("tvshow.nfo"), None, None, None])
    );
}

#[test]
fn only_another_show_makes_the_nfo_of_a_show_folder_unclear() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "Bloom/1.mkv");
    library.film("Tide", &["Bloom/Extras/Tide.mkv"]);
    let media = source(&["Bloom/1.mkv", "Bloom/tvshow.nfo", "Bloom/poster.jpg"]);
    assert_eq!(
        library.beside(show, &media),
        expected([Some("Bloom/tvshow.nfo"), None, None, None])
    );
    let other = library.show("Reed");
    library.episode(other, 1, "Bloom/Reed/1.mkv");
    assert_eq!(library.beside(show, &media), expected(NOTHING));
}

#[test]
fn folders_of_two_sources_are_two_folders() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("More", "/more")
        .unwrap();
    let film = library.film("Glass", &["Glass/a.mkv"]);
    library
        .databases
        .write(UNIX_EPOCH, |batch| {
            let stat = FileStat {
                size: 1,
                modified: UNIX_EPOCH + Duration::from_secs(1),
            };
            let path = VPath::new(other, "Glass/b.mkv").unwrap();
            let copy = batch.save_file(&path, stat)?;
            batch.add_part(film, copy, 2)
        })
        .unwrap();
    let here = source(&["Glass/a.mkv"]);
    let there = source(&["Glass/b.mkv", "Glass/poster.jpg"]);
    let lookup = |id: SourceId| {
        let media: &dyn MediaSource = if id == other { &there } else { &here };
        Some(media)
    };
    let found = look(&library.databases, &lookup, &library.item(film)).unwrap();
    let poster = found.poster.unwrap();
    assert_eq!(
        (poster.source(), poster.path()),
        (other, "Glass/poster.jpg")
    );
}

#[test]
fn a_folder_that_cannot_be_asked_about_is_an_error() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "Bloom/1.mkv");
    library.film("Tide", &["Bloom/Extras/Tide.mkv"]);
    let media = source(&["Bloom/1.mkv", "Bloom/poster.jpg"]);
    let lookup = |_: SourceId| Some(&media as &dyn MediaSource);
    let item = library.item(show);
    // Whether it is shared, and then whether by another show.
    for call in [1, 2] {
        let store = InterceptStore::new(&library.databases);
        store.fail_on_call(call);
        let looked = look(&store, &lookup, &item);
        assert!(matches!(looked, Err(LookError::Store(_))), "call {call}");
    }
}

#[test]
fn a_show_in_two_folders_uses_both() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "A/Bloom/1.mkv");
    library.episode(show, 2, "B/Bloom/2.mkv");
    let media = source(&[
        "A/Bloom/1.mkv",
        "B/Bloom/2.mkv",
        "B/Bloom/poster.jpg",
        "B/Bloom/fanart.jpg",
        "A/Bloom/poster.jpg",
        "B/Bloom/tvshow.nfo",
    ]);
    // Of each kind the first folder that has one wins, in the order of the files.
    assert_eq!(
        library.beside(show, &media),
        expected([
            Some("B/Bloom/tvshow.nfo"),
            Some("A/Bloom/poster.jpg"),
            Some("B/Bloom/fanart.jpg"),
            None,
        ])
    );
}

#[test]
fn one_of_two_folders_is_away() {
    let library = Library::new();
    let show = library.show("Bloom");
    library.episode(show, 1, "A/Bloom/1.mkv");
    library.episode(show, 2, "B/Bloom/2.mkv");
    let media = source(&["B/Bloom/2.mkv", "B/Bloom/poster.jpg"]);
    assert_eq!(
        library.beside(show, &media),
        expected([None, Some("B/Bloom/poster.jpg"), None, None])
    );
    // Both away.
    let media = source(&["C/x.mkv"]);
    assert!(matches!(library.look(show, &media), Err(LookError::Away)));
}

#[test]
fn an_episode_takes_its_thumb() {
    let library = Library::new();
    let show = library.show("Bloom");
    let episode = library.episode(show, 1, "Bloom/1.mkv");
    let media = source(&["Bloom/1.mkv", "Bloom/1-thumb.jpg", "Bloom/1.nfo"]);
    assert_eq!(
        library.beside(episode, &media),
        expected([Some("Bloom/1.nfo"), None, Some("Bloom/1-thumb.jpg"), None])
    );
    // A backdrop comes before it.
    let media = source(&["Bloom/1.mkv", "Bloom/1-thumb.jpg", "Bloom/1-fanart.jpg"]);
    assert_eq!(
        library.beside(episode, &media),
        expected([None, None, Some("Bloom/1-fanart.jpg"), None])
    );
    // Also one in a later folder.
    let film = library.film("Tide", &["X/Tide.mkv", "Y/Tide.mkv"]);
    let media = source(&[
        "X/Tide.mkv",
        "Y/Tide.mkv",
        "X/Tide-thumb.jpg",
        "Y/fanart.jpg",
    ]);
    assert_eq!(
        library.beside(film, &media),
        expected([None, None, Some("Y/fanart.jpg"), None])
    );
}

#[test]
fn an_episode_never_takes_the_poster_of_the_folder() {
    let library = Library::new();
    let show = library.show("Bloom");
    let episode = library.episode(show, 1, "Bloom/1.mkv");
    let other = library.add(ItemKind::Other, "clip", &["Clips/clip.mp4"]);
    let media = source(&[
        "Bloom/1.mkv",
        "Bloom/poster.jpg",
        "Bloom/fanart.jpg",
        "Bloom/logo.png",
        "Bloom/movie.nfo",
        "Bloom/tvshow.nfo",
        "Clips/clip.mp4",
        "Clips/folder.jpg",
        "Clips/movie.nfo",
    ]);
    assert_eq!(library.beside(episode, &media), expected(NOTHING));
    assert_eq!(library.beside(other, &media), expected(NOTHING));
}

#[test]
fn a_folder_named_like_a_picture_is_none() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/Glass.mkv"]);
    let media = source(&[
        "Glass/Glass.mkv",
        "Glass/poster.jpg/a.jpg",
        "Glass/movie.nfo/b",
    ]);
    assert_eq!(library.beside(film, &media), expected(NOTHING));
}

#[test]
fn an_item_without_files_has_nothing_beside() {
    let library = Library::new();
    let show = library.show("Bloom");
    let lookup = |_: SourceId| None;
    let found = look(&library.databases, &lookup, &library.item(show));
    assert_eq!(paths(&found.ok().unwrap()), expected(NOTHING));
}

#[test]
fn a_missing_folder_is_away() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/Glass.mkv"]);
    let media = source(&["Tide/Tide.mkv"]);
    assert!(matches!(library.look(film, &media), Err(LookError::Away)));
    // So is one whose source is not there.
    let lookup = |_: SourceId| None;
    let found = look(&library.databases, &lookup, &library.item(film));
    assert!(matches!(found, Err(LookError::Away)));
}

#[test]
fn an_empty_mount_point_is_away() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass.mkv"]);
    let media = MemorySource::new().with_dir(None, Vec::new());
    assert!(matches!(library.look(film, &media), Err(LookError::Away)));
    let show = library.show("Bloom");
    library.episode(show, 1, "Bloom/Season 1/1.mkv");
    let media = source(&["Bloom/poster.jpg"]);
    assert!(matches!(library.look(show, &media), Err(LookError::Away)));
}

/// A source that fails or answers slowly where a test asks it to.
pub(crate) struct Faulty {
    pub(crate) inner: MemorySource,
    pub(crate) list: Option<SourceError>,
    pub(crate) open: Option<SourceError>,
    pub(crate) read: Option<SourceError>,
    pub(crate) size_known: bool,
    pub(crate) data: Vec<u8>,
    /// The most bytes of one read.
    pub(crate) chunk: usize,
}

pub(crate) fn faulty(inner: MemorySource) -> Faulty {
    Faulty {
        inner,
        list: None,
        open: None,
        read: None,
        size_known: true,
        data: b"0123456789".to_vec(),
        chunk: usize::MAX,
    }
}

struct Stream {
    data: Vec<u8>,
    error: Option<SourceError>,
    size_known: bool,
    chunk: usize,
}

impl RandomAccess for Stream {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        let rest = &self.data[usize::try_from(offset).unwrap().min(self.data.len())..];
        let count = rest.len().min(buf.len()).min(self.chunk);
        buf[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }

    fn size(&self) -> Option<u64> {
        self.size_known.then_some(self.data.len() as u64)
    }
}

impl MediaSource for Faulty {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        self.list
            .map_or_else(|| self.inner.list_with_stat(dir), Err)
    }

    fn open(
        &self,
        _path: &VPath,
        _interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        if let Some(error) = self.open {
            return Err(error);
        }
        Ok(Box::new(Stream {
            data: self.data.clone(),
            error: self.read,
            size_known: self.size_known,
            chunk: self.chunk,
        }))
    }
}

fn read(media: &dyn MediaSource, limit: usize) -> Result<Option<Vec<u8>>, LookError> {
    let lookup = |_: SourceId| Some(media);
    let path = VPath::new(SourceId(1), "a.nfo").unwrap();
    read_small(&lookup, &path, limit, &Interrupt::new())
}

#[test]
fn a_large_file_is_refused() {
    for size_known in [true, false] {
        let media = Faulty {
            size_known,
            chunk: 3,
            ..faulty(MemorySource::new())
        };
        assert_eq!(read(&media, 10).unwrap(), Some(b"0123456789".to_vec()));
        assert_eq!(read(&media, 9).unwrap(), None, "{size_known}");
    }
    // A known size is enough: nothing is read.
    let media = Faulty {
        read: Some(SourceError::Interrupted),
        ..faulty(MemorySource::new())
    };
    assert_eq!(read(&media, 9).unwrap(), None);
}

#[test]
fn short_reads_are_joined() {
    let media = Faulty {
        chunk: 1,
        data: (0..=255).cycle().take(200_000).collect(),
        ..faulty(MemorySource::new())
    };
    assert_eq!(read(&media, 200_000).unwrap(), Some(media.data.clone()));
}

#[test]
fn an_unreadable_folder_has_nothing_beside() {
    let library = Library::new();
    let film = library.film("Glass", &["Glass/Glass.mkv"]);
    let media = Faulty {
        list: Some(SourceError::PermissionDenied),
        ..faulty(source(&["Glass/Glass.mkv", "Glass/poster.jpg"]))
    };
    assert_eq!(library.beside(film, &media), expected(NOTHING));
}

#[test]
fn an_unreadable_file_is_none() {
    let media = Faulty {
        open: Some(SourceError::PermissionDenied),
        ..faulty(MemorySource::new())
    };
    assert_eq!(read(&media, 100).unwrap(), None);
    assert_eq!(read(&MemorySource::new(), 100).unwrap(), None);
}

#[test]
fn each_error_has_its_meaning() {
    use std::io::ErrorKind;
    #[derive(Debug, PartialEq)]
    enum Meaning {
        Nothing,
        Away,
        Interrupted,
    }
    use Meaning::{Away, Interrupted as Stopped, Nothing};
    let meaning = |error: Option<LookError>| match error {
        None => Nothing,
        Some(LookError::Away) => Away,
        Some(LookError::Interrupted) => Stopped,
        Some(LookError::ProviderAway | LookError::Store(_)) => panic!("{error:?}"),
    };
    let library = Library::new();
    let film = library.film("Glass", &["Glass/Glass.mkv"]);
    let media = || faulty(source(&["Glass/Glass.mkv"]));
    // The error, what it means for a folder and for a file.
    let table = [
        (SourceError::NotFound, Away, Nothing),
        (SourceError::PermissionDenied, Nothing, Nothing),
        (SourceError::Unavailable, Away, Away),
        (SourceError::TimedOut, Away, Away),
        (SourceError::Interrupted, Stopped, Stopped),
        (SourceError::InvalidPath, Nothing, Nothing),
        (SourceError::Panicked, Nothing, Nothing),
        (SourceError::Io(ErrorKind::Other), Nothing, Nothing),
    ];
    for (error, folder, file) in table {
        let listing = Faulty {
            list: Some(error),
            ..media()
        };
        assert_eq!(
            meaning(library.look(film, &listing).err()),
            folder,
            "{error}"
        );
        let opening = Faulty {
            open: Some(error),
            ..media()
        };
        let reading = Faulty {
            read: Some(error),
            ..media()
        };
        for broken in [opening, reading] {
            let read = read(&broken, 100);
            assert!(!matches!(read, Ok(Some(_))), "{error}");
            assert_eq!(meaning(read.err()), file, "{error}");
        }
    }
    // No source at all.
    let lookup = |_: SourceId| None;
    let path = library.path("a.nfo");
    let read = read_small(&lookup, &path, 1, &Interrupt::new());
    assert_eq!(meaning(read.err()), Away);
}
