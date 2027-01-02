use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use koma_core::fakes::{MemoryRandomAccess, MemorySource};
use koma_core::{CardKind, Entry, EntryKind, FileStat, ItemKind, TrackSource};
use koma_db::{DbFile, LibraryBatch};
use tempfile::TempDir;

use super::*;
use crate::online::Online;
use crate::outbox::Outbox;
use crate::source_root::SourceMaker;
use crate::source_root::tests::{FakeRoot, not_unicode_name};
use crate::store_thread::Work;
use crate::workers::{Times, WatchedSource};

/// A film of 320 by 240 pixels with sound.
const CLIP: &[u8] = include_bytes!("../../../koma-ffmpeg/tests/media/h264-aac.mp4");
const SRT: &[u8] = b"1\n00:00:00,000 --> 00:00:01,000\nHello\n";
/// Far more than anything here takes, so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

type Opened = Result<Box<OpenedFilm>, (u64, OpenError)>;

struct Fixture {
    databases: Arc<Databases>,
    workers: Arc<Workers>,
    /// Stands for the folder of the one source.
    root: Arc<FakeRoot>,
    source: SourceId,
    /// Last, so that the files are closed before it goes.
    folder: TempDir,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture::at("/films")
    }

    /// With the source `Films` in the folder `at`.
    fn at(at: &str) -> Fixture {
        let folder = tempfile::tempdir().unwrap();
        let databases = Arc::new(Databases::open(folder.path()).ok().unwrap());
        let root = Arc::new(FakeRoot::default());
        let made = Arc::clone(&root);
        let maker: SourceMaker = Box::new(move |_| Arc::clone(&made) as Arc<dyn SourceRoot>);
        let workers = Arc::new(Workers::new(
            Arc::new(Outbox::new(|| {})),
            Arc::new(Online::new()),
            folder.path().to_path_buf(),
            maker,
            Times::default(),
            crate::job_thread::tests::fake_parts(),
        ));
        let source = databases.user().add_source("Films", at).unwrap();
        let watched = WatchedSource {
            source: Source {
                id: source,
                name: "Films".to_owned(),
                root: at.to_owned(),
            },
            folders: Vec::new(),
            has_files: true,
        };
        workers.set_sources(vec![watched], Instant::now());
        Fixture {
            databases,
            workers,
            root,
            source,
            folder,
        }
    }

    fn path(&self, path: &str) -> VPath {
        VPath::new(self.source, path).unwrap()
    }

    /// What the folder of the source holds from now on, all in its root.
    fn holds(&self, files: &[(&str, &[u8])]) {
        let entries = files
            .iter()
            .map(|(name, _)| {
                let entry = Entry {
                    name: (*name).to_owned(),
                    kind: EntryKind::File,
                };
                (entry, None)
            })
            .collect();
        let media = files.iter().fold(
            MemorySource::new().with_dir(None, entries),
            |media, (name, bytes)| media.with_file(name, bytes.to_vec()),
        );
        self.root.set(media);
    }

    fn write<T>(&self, change: impl FnOnce(&LibraryBatch<'_>) -> Result<T, DbError>) -> T {
        self.databases.write(UNIX_EPOCH, change).unwrap()
    }

    /// A film with the file at `path`, which holds `bytes` and has no fingerprint.
    fn film(&self, path: &str, bytes: &[u8]) -> (ItemId, FileId) {
        self.write(|batch| {
            let file = batch.save_file(&self.path(path), stat(bytes))?;
            let item = batch.add_item(ItemKind::Film, "Zebra", Some(1999))?;
            batch.add_part(item, file, 1)?;
            Ok((item, file))
        })
    }

    /// The same with a fingerprint that the number gives, and its key.
    fn read_film(&self, path: &str, number: u8) -> (ItemId, FileId, ItemKey) {
        let (item, file) = self.film(path, CLIP);
        self.write(|batch| batch.set_fingerprint(file, stat(CLIP), &[number; 32]));
        (item, file, ItemKey::file(CLIP.len() as u64, &[number; 32]))
    }

    fn save_position(&self, key: &ItemKey) -> MediaTime {
        let position = MediaTime::from_millis(500).unwrap();
        let user = self.databases.user();
        user.set_position(key, position, UNIX_EPOCH).unwrap();
        position
    }

    fn opening(&self) -> Opening {
        Opening {
            databases: Arc::clone(&self.databases),
            workers: Arc::clone(&self.workers),
        }
    }

    /// Does what `koma-store` does with a wish to play that comes within `wait`, and notes the item of it.
    fn serve(&self, wait: Duration, noted: &mut Vec<Option<ItemId>>) {
        match self.workers.store().next(Instant::now() + wait) {
            Work::Change(Change::Play { item, answer }) => {
                answer.send(self.databases.set_playing(item).unwrap()).ok();
                noted.push(item);
            }
            Work::Change(_) => panic!("another change"),
            _ => {}
        }
    }

    /// Answers a wish for `target` and gives what was noted as playing meanwhile.
    fn open(&self, target: PlayTarget) -> (Opened, Vec<Option<ItemId>>) {
        let wish = wish(target);
        let mut noted = Vec::new();
        thread::scope(|scope| {
            let answered = scope.spawn(|| self.opening().answer(&wish));
            while !answered.is_finished() {
                self.serve(Duration::from_millis(5), &mut noted);
            }
        });
        (self.workers.outbox.take().opened.unwrap(), noted)
    }

    fn opened(&self, item: ItemId, path: &str) -> Box<OpenedFilm> {
        let target = PlayTarget::Video {
            item,
            path: self.path(path),
        };
        self.open(target).0.unwrap()
    }

    fn error(&self, target: PlayTarget) -> OpenError {
        let (opened, noted) = self.open(target);
        assert_eq!(noted, []);
        let (number, error) = opened.unwrap_err();
        assert_eq!(number, 3);
        error
    }

    /// Overwrites the first page of `table`, so that what reads it meets a damaged database.
    fn break_table(&mut self, file: DbFile, table: &str) {
        const PAGE: usize = 4096;
        // Closed, so that SQLite has written its log into the file and holds no page of it.
        let elsewhere = tempfile::tempdir().unwrap();
        self.databases = Arc::new(Databases::open(elsewhere.path()).ok().unwrap());
        let path = self.folder.path().join(file.name());
        let connection = rusqlite::Connection::open(&path).unwrap();
        let sql = "SELECT rootpage FROM sqlite_master WHERE name = ?1";
        let page: u32 = connection
            .query_row(sql, [table], |row| row.get(0))
            .unwrap();
        drop(connection);
        let mut bytes = std::fs::read(&path).unwrap();
        let end = page as usize * PAGE;
        bytes[end - PAGE..end].fill(0xFF);
        std::fs::write(&path, bytes).unwrap();
        self.databases = Arc::new(Databases::open(self.folder.path()).ok().unwrap());
    }

    /// Whether the damage is noted for the next start.
    fn marked(&self) -> bool {
        self.folder.path().join("check-databases").exists()
    }

    /// Takes a table or a column out of a database, so that what reads it fails.
    fn drop_from(&self, file: DbFile, what: &str) {
        let connection = rusqlite::Connection::open(self.folder.path().join(file.name())).unwrap();
        connection.execute_batch(what).unwrap();
    }
}

fn wish(target: PlayTarget) -> Wish {
    Wish {
        number: 3,
        target,
        interrupt: Interrupt::new(),
    }
}

fn stat(bytes: &[u8]) -> FileStat {
    FileStat {
        size: bytes.len() as u64,
        modified: UNIX_EPOCH,
    }
}

/// The hash that the fingerprint of `bytes` holds.
fn hash_of(bytes: &[u8]) -> [u8; 32] {
    let mut stream = MemoryRandomAccess::new(bytes.to_vec(), Interrupt::new());
    let hash = koma_library::fingerprint::compute(&mut stream, bytes.len() as u64);
    hash.unwrap().unwrap()
}

/// The key that the fingerprint of `bytes` gives.
fn file_key(bytes: &[u8]) -> ItemKey {
    ItemKey::file(bytes.len() as u64, &hash_of(bytes))
}

fn locations(film: &OpenedFilm) -> Vec<&str> {
    let segments = film.playable.segments();
    segments.iter().map(|one| one.location.path()).collect()
}

fn sidecars(film: &OpenedFilm) -> Vec<&str> {
    film.playable
        .tracks()
        .iter()
        .filter_map(|track| match &track.source {
            TrackSource::Sidecar(path) => Some(path.path()),
            TrackSource::Embedded(_) => None,
        })
        .collect()
}

#[test]
fn a_video_opens_with_its_key_and_position() {
    let fixture = Fixture::new();
    let (item, file, key) = fixture.read_film("a.mp4", 7);
    let position = fixture.save_position(&key);
    fixture.holds(&[("a.mp4", CLIP), ("a.en.srt", SRT)]);
    let target = PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    };
    let (opened, noted) = fixture.open(target);
    let shown = opened.unwrap();
    assert_eq!(noted, [Some(item)]);
    assert_eq!(shown.number, 3);
    assert_eq!((shown.item, shown.key.as_ref()), (Some(item), Some(&key)));
    assert_eq!(shown.position, position);
    assert_eq!(shown.last_file, Some(file));
    assert_eq!(shown.file_name, "a.mp4");
    assert_eq!(shown.source_name, "Films");
    assert_eq!(shown.film_size, (320, 240));
    assert_eq!(shown.sample_aspect, (1, 1));
    assert_eq!(shown.length, Some(shown.playable.duration()));
    let card = shown.card.as_ref().unwrap();
    assert_eq!((card.id, card.title.as_str()), (item, "Zebra"));
    assert_eq!(card.kind, CardKind::Film);
    assert_eq!(locations(&shown), ["a.mp4"]);
    assert_eq!(sidecars(&shown), ["a.en.srt"]);
    let sources: Vec<SourceId> = shown.sources.iter().map(|(id, _)| *id).collect();
    assert_eq!(sources, [fixture.source]);
}

#[test]
fn a_video_without_a_key_gets_one() {
    let fixture = Fixture::new();
    let (item, _) = fixture.film("a.mp4", CLIP);
    fixture.holds(&[("a.mp4", CLIP)]);
    let shown = fixture.opened(item, "a.mp4");
    assert_eq!(shown.key, Some(file_key(CLIP)));
    let on_disk = fixture.databases.file_at(&fixture.path("a.mp4"));
    assert!(on_disk.unwrap().unwrap().fingerprinted);
}

#[test]
fn a_video_plays_when_its_fingerprint_cannot_be_stored() {
    let fixture = Fixture::new();
    let (item, _) = fixture.film("a.mp4", CLIP);
    fixture.holds(&[("a.mp4", CLIP)]);
    // Storing it queues the jobs that match the file.
    fixture.drop_from(DbFile::Library, "DROP TABLE jobs");
    let shown = fixture.opened(item, "a.mp4");
    assert_eq!((shown.item, shown.key.as_ref()), (Some(item), None));
    assert_eq!(shown.position, MediaTime::ZERO);
}

#[test]
fn a_copy_plays_as_the_item_it_joined() {
    let fixture = Fixture::new();
    let (first, file) = fixture.film("a.mp4", CLIP);
    let (second, copy) = fixture.film("b.mp4", CLIP);
    let key = ItemKey::movie(5);
    fixture.write(|batch| {
        batch.set_fingerprint(file, stat(CLIP), &hash_of(CLIP))?;
        batch.set_match(first, &key, false)
    });
    fixture.holds(&[("a.mp4", CLIP), ("b.mp4", CLIP)]);
    let shown = fixture.opened(second, "b.mp4");
    assert_eq!((shown.item, shown.key.as_ref()), (Some(first), Some(&key)));
    assert_eq!(locations(&shown), ["b.mp4"]);
    assert_eq!(shown.last_file, Some(copy));
}

#[test]
fn a_renamed_film_goes_on_where_it_was() {
    let fixture = Fixture::new();
    let (first, old) = fixture.film("a.mp4", CLIP);
    let key = ItemKey::movie(5);
    fixture.write(|batch| {
        batch.set_fingerprint(old, stat(CLIP), &hash_of(CLIP))?;
        batch.set_match(first, &key, false)?;
        batch.file_gone(old)
    });
    let position = fixture.save_position(&key);
    // The scan met the new name, and no job has read the file yet.
    let (second, _) = fixture.film("new.mp4", CLIP);
    fixture.holds(&[("new.mp4", CLIP)]);
    let (opened, noted) = fixture.open(PlayTarget::Video {
        item: second,
        path: fixture.path("new.mp4"),
    });
    let shown = opened.unwrap();
    assert_eq!(noted, [Some(first)]);
    assert_eq!((shown.item, shown.key.as_ref()), (Some(first), Some(&key)));
    assert_eq!(shown.position, position);
    assert_eq!(shown.last_file, Some(old));
}

#[test]
fn the_version_of_the_chosen_file_plays_whole() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a cd1.mp4", 1);
    let second = fixture.write(|batch| {
        let file = batch.save_file(&fixture.path("a cd2.mp4"), stat(CLIP))?;
        batch.add_part(item, file, 2)?;
        batch.set_fingerprint(file, stat(CLIP), &[2; 32])?;
        Ok(file)
    });
    let (other, whole, _) = fixture.read_film("b.mp4", 3);
    // The same film twice: the later one becomes a second version.
    for one in [item, other] {
        fixture.write(|batch| batch.set_match(one, &ItemKey::movie(5), false));
    }
    fixture.holds(&[
        ("a cd1.mp4", CLIP),
        ("a cd2.mp4", CLIP),
        ("b.mp4", CLIP),
        ("a cd1.en.srt", SRT),
        ("b.en.srt", SRT),
    ]);

    let shown = fixture.opened(item, "a cd2.mp4");
    assert_eq!(locations(&shown), ["a cd1.mp4", "a cd2.mp4"]);
    assert_eq!(shown.last_file, Some(second));
    assert_eq!(shown.file_name, "a cd2.mp4");
    // Parts have no sidecars.
    assert_eq!(sidecars(&shown), [""; 0]);

    // The item of the row is gone; the one that holds the file plays.
    let shown = fixture.opened(other, "b.mp4");
    assert_eq!(shown.item, Some(item));
    assert_eq!(locations(&shown), ["b.mp4"]);
    assert_eq!(shown.last_file, Some(whole));
    assert_eq!(sidecars(&shown), ["b.en.srt"]);
}

#[test]
fn the_wished_item_plays_when_it_holds_the_file() {
    let fixture = Fixture::new();
    let (first, file, _) = fixture.read_film("a.mp4", 1);
    let second = fixture.write(|batch| {
        let item = batch.add_item(ItemKind::Film, "Yak", None)?;
        batch.add_part(item, file, 1)?;
        Ok(item)
    });
    fixture.holds(&[("a.mp4", CLIP)]);
    assert_eq!(fixture.opened(second, "a.mp4").item, Some(second));
    assert_eq!(fixture.opened(first, "a.mp4").item, Some(first));
    assert_eq!(fixture.opened(ItemId(99), "a.mp4").item, Some(first));
}

#[test]
fn a_file_of_a_folder_that_is_left_out_plays_alone() {
    let fixture = Fixture::new();
    let (item, file, _) = fixture.read_film("Extras/a.mp4", 1);
    let user = fixture.databases.user();
    let folder = fixture.path("Extras");
    user.set_folder_included(&folder, false).unwrap();
    fixture
        .root
        .set(MemorySource::new().with_file("Extras/a.mp4", CLIP.to_vec()));
    let shown = fixture.opened(item, "Extras/a.mp4");
    assert_eq!((shown.item, shown.key.as_ref()), (None, None));
    assert_eq!(shown.card, None);
    assert_eq!(shown.last_file, Some(file));
    assert_eq!(locations(&shown), ["Extras/a.mp4"]);
}

#[test]
fn a_file_without_an_item_plays_alone() {
    let fixture = Fixture::new();
    let file = fixture.write(|batch| batch.save_file(&fixture.path("a.mp4"), stat(CLIP)));
    fixture.holds(&[("a.mp4", CLIP)]);
    let shown = fixture.opened(ItemId(1), "a.mp4");
    assert_eq!((shown.item, shown.last_file), (None, Some(file)));
    assert_eq!(locations(&shown), ["a.mp4"]);
}

#[test]
fn a_file_that_cannot_be_opened_is_an_error() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    let video = |path: VPath| PlayTarget::Video { item, path };
    // Not in the library, of a source that is not watched, and not on the disk.
    assert_eq!(
        fixture.error(video(fixture.path("b.mp4"))),
        OpenError::Missing
    );
    let elsewhere = VPath::new(SourceId(99), "a.mp4").unwrap();
    assert_eq!(fixture.error(video(elsewhere)), OpenError::Missing);
    assert_eq!(
        fixture.error(video(fixture.path("a.mp4"))),
        OpenError::Missing
    );
    // Text, and subtitles without a film.
    for bytes in [&b"just some words"[..], SRT] {
        fixture.holds(&[("a.mp4", bytes)]);
        let error = fixture.error(video(fixture.path("a.mp4")));
        assert_eq!(error, OpenError::NotPlayable);
    }
    let missing = fixture.folder.path().join("no such file.mkv");
    assert_eq!(fixture.error(PlayTarget::File(missing)), OpenError::Missing);
}

#[cfg(unix)]
#[test]
fn a_launched_file_whose_name_is_no_path_is_an_error() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let fixture = Fixture::new();
    for name in [b"a\\b.mp4".to_vec(), b"a\xff.mp4".to_vec()] {
        let file = fixture.folder.path().join(OsString::from_vec(name));
        // Some file systems refuse a name that is not Unicode.
        if std::fs::write(&file, CLIP).is_ok() {
            assert_eq!(fixture.error(PlayTarget::File(file)), OpenError::Unreadable);
        }
    }
}

/// Asked without a disk, which on some systems holds no such name.
#[test]
fn a_path_without_a_name_in_unicode_is_no_loose_film() {
    for file in [PathBuf::from(".."), Path::new("a").join(not_unicode_name())] {
        let found = loose(&file);
        assert!(matches!(found, Err(OpenError::Unreadable)), "{file:?}");
    }
}

/// A folder with the clip under this name, and its canonical path.
fn disk(name: &str) -> (TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join(name), CLIP).unwrap();
    let path = std::fs::canonicalize(folder.path()).unwrap();
    (folder, path)
}

#[test]
fn a_launched_file_of_a_source_is_its_video() {
    let (_films, path) = disk("a.mp4");
    let fixture = Fixture::at(path.to_str().unwrap());
    let (item, file, key) = fixture.read_film("a.mp4", 7);
    let position = fixture.save_position(&key);
    fixture.holds(&[("a.mp4", CLIP)]);
    let (opened, noted) = fixture.open(PlayTarget::File(path.join("a.mp4")));
    let shown = opened.unwrap();
    assert_eq!(noted, [Some(item)]);
    assert_eq!((shown.item, shown.key.as_ref()), (Some(item), Some(&key)));
    assert_eq!(shown.position, position);
    assert_eq!(shown.last_file, Some(file));
    assert_eq!(shown.source_name, "Films");
    assert_eq!(locations(&shown), ["a.mp4"]);

    // One that the library does not know yet plays from the disk.
    std::fs::write(path.join("new.mp4"), CLIP).unwrap();
    let (opened, noted) = fixture.open(PlayTarget::File(path.join("new.mp4")));
    let shown = opened.unwrap();
    assert_eq!(noted, [None]);
    assert_eq!((shown.item, shown.sources[0].0), (None, LOOSE));
}

#[test]
fn a_launched_file_elsewhere_has_no_key() {
    let (_films, path) = disk("Film.mp4");
    std::fs::write(path.join("Film.en.srt"), SRT).unwrap();
    let fixture = Fixture::new();
    let (opened, noted) = fixture.open(PlayTarget::File(path.join("Film.mp4")));
    let shown = opened.unwrap();
    assert_eq!(noted, [None]);
    assert_eq!((shown.item, shown.key.as_ref()), (None, None));
    assert_eq!((shown.card.as_ref(), shown.last_file), (None, None));
    assert_eq!(shown.position, MediaTime::ZERO);
    assert_eq!(shown.file_name, "Film.mp4");
    assert_eq!(shown.source_name, "");
    assert_eq!(locations(&shown), ["Film.mp4"]);
    assert_eq!(sidecars(&shown), ["Film.en.srt"]);
    // Its source reads from the folder of the file.
    let (id, root) = &shown.sources[0];
    // No source of the library has a negative id.
    assert_eq!(*id, SourceId(-1));
    let file = VPath::new(*id, "Film.mp4").unwrap();
    assert!(root.media().open(&file, Interrupt::new()).is_ok());
}

/// It plays as one from outside the library (D6).
#[test]
fn a_launched_file_plays_when_the_databases_cannot_be_read() {
    // The sources, the files, and for a file that both know its item and its card.
    for (file, what) in [
        (DbFile::User, "ALTER TABLE sources DROP COLUMN name"),
        (DbFile::Library, "DROP TABLE files"),
        (DbFile::Library, "DROP TABLE item_genres"),
    ] {
        let (_films, path) = disk("a.mp4");
        let fixture = Fixture::at(path.to_str().unwrap());
        fixture.read_film("a.mp4", 1);
        fixture.holds(&[("a.mp4", CLIP)]);
        fixture.drop_from(file, what);
        let (opened, noted) = fixture.open(PlayTarget::File(path.join("a.mp4")));
        let shown = opened.unwrap();
        assert_eq!(noted, [None]);
        assert_eq!((shown.item, shown.key.as_ref()), (None, None));
        assert_eq!((shown.card.as_ref(), shown.sources[0].0), (None, LOOSE));
    }
}

/// The wish that waits. Without one, `next` would wait without end, and the test would hang instead of failing.
fn waiting(inbox: &OpenInbox) -> Wish {
    assert!(lock(&inbox.state).wish.is_some(), "no wish waits");
    inbox.next().unwrap()
}

#[test]
fn a_newer_wish_interrupts_the_older() {
    let inbox = OpenInbox::default();
    let target = || PlayTarget::File(PathBuf::from("a"));
    inbox.ask(1, target());
    let first = waiting(&inbox);
    assert_eq!(first.number, 1);
    assert!(!first.interrupt.is_triggered());
    inbox.ask(2, target());
    assert!(first.interrupt.is_triggered());
    inbox.ask(3, target());
    // The newest only.
    let third = waiting(&inbox);
    assert_eq!(third.number, 3);
    assert!(!third.interrupt.is_triggered());
    inbox.cancel();
    assert!(third.interrupt.is_triggered());
    inbox.ask(4, target());
    inbox.cancel();
    assert!(lock(&inbox.state).wish.is_none());
    inbox.ask(5, target());
    inbox.stop();
    assert!(inbox.next().is_none());
}

#[test]
fn a_late_answer_opens_nothing() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    fixture.holds(&[("a.mp4", CLIP)]);
    for path in ["a.mp4", "gone.mp4"] {
        let wish = wish(PlayTarget::Video {
            item,
            path: fixture.path(path),
        });
        wish.interrupt.trigger();
        fixture.opening().answer(&wish);
        assert_eq!(fixture.workers.outbox.take().opened, None);
        let mut noted = Vec::new();
        fixture.serve(Duration::ZERO, &mut noted);
        assert_eq!(noted, []);
    }
}

#[test]
fn a_wish_that_ends_while_it_is_prepared_notes_nothing() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    fixture.holds(&[("a.mp4", CLIP)]);
    let wish = wish(PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    });
    // Looking for subtitles comes after the file was read.
    let interrupt = wish.interrupt.clone();
    fixture.root.on_listing(move |_| interrupt.trigger());
    fixture.opening().answer(&wish);
    let mut noted = Vec::new();
    fixture.serve(Duration::ZERO, &mut noted);
    assert_eq!(noted, []);
    assert_eq!(fixture.workers.outbox.take().opened, None);
}

#[test]
fn a_cancelled_film_does_not_stay_playing() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    fixture.holds(&[("a.mp4", CLIP)]);
    let wish = wish(PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    });
    thread::scope(|scope| {
        let answered = scope.spawn(|| fixture.opening().answer(&wish));
        let work = fixture.workers.store().next(Instant::now() + LIMIT);
        let Work::Change(Change::Play {
            item: noted,
            answer,
        }) = work
        else {
            panic!("nothing was noted as playing");
        };
        assert_eq!(noted, Some(item));
        wish.interrupt.trigger();
        answer.send(None).unwrap();
        answered.join().unwrap();
    });
    let mut noted = Vec::new();
    fixture.serve(Duration::ZERO, &mut noted);
    assert_eq!(noted, [None]);
    assert_eq!(fixture.workers.outbox.take().opened, None);
}

#[test]
fn a_closed_store_ends_the_wait() {
    let fixture = Fixture::new();
    let (item, _, key) = fixture.read_film("a.mp4", 1);
    fixture.save_position(&key);
    fixture.holds(&[("a.mp4", CLIP)]);
    fixture.workers.store().finish();
    let wish = wish(PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    });
    fixture.opening().answer(&wish);
    let shown = fixture.workers.outbox.take().opened.unwrap().unwrap();
    assert_eq!(
        (shown.key.as_ref(), shown.position),
        (None, MediaTime::ZERO)
    );
}

#[test]
fn a_panic_is_answered_with_an_error() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    fixture.holds(&[("a.mp4", CLIP)]);
    fixture.root.on_listing(|_| panic!("a source that panics"));
    let video = PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    };
    assert_eq!(fixture.error(video), OpenError::Unreadable);
}

#[test]
fn a_database_that_cannot_be_read_is_an_error() {
    let video = |fixture: &Fixture, item| PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    };
    // The card, and the names of the sources, which the file's item needs.
    for (file, what) in [
        (DbFile::Library, "DROP TABLE item_genres"),
        (DbFile::User, "ALTER TABLE sources DROP COLUMN name"),
    ] {
        let fixture = Fixture::new();
        let (item, _, _) = fixture.read_film("a.mp4", 1);
        fixture.holds(&[("a.mp4", CLIP)]);
        fixture.drop_from(file, what);
        assert_eq!(fixture.error(video(&fixture, item)), OpenError::Unreadable);
    }
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    fixture.drop_from(DbFile::Library, "DROP TABLE files");
    assert_eq!(fixture.error(video(&fixture, item)), OpenError::Unreadable);
}

/// Without a key, so that no save writes over the position.
#[test]
fn a_position_that_cannot_be_read_leaves_no_key() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    fixture.holds(&[("a.mp4", CLIP)]);
    let wish = wish(PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    });
    thread::scope(|scope| {
        let answered = scope.spawn(|| fixture.opening().answer(&wish));
        let work = fixture.workers.store().next(Instant::now() + LIMIT);
        let Work::Change(Change::Play { item, answer }) = work else {
            panic!("nothing was noted as playing");
        };
        // Only now: the card, which needs the same table, is read already.
        fixture.drop_from(DbFile::User, "DROP TABLE user_state");
        answer
            .send(fixture.databases.set_playing(item).unwrap())
            .ok();
        answered.join().unwrap();
    });
    let shown = fixture.workers.outbox.take().opened.unwrap().unwrap();
    assert_eq!((shown.item, shown.key.as_ref()), (Some(item), None));
    assert_eq!(shown.position, MediaTime::ZERO);
}

#[test]
fn damage_is_told_to_the_workers() {
    let fixture = Fixture::new();
    let opening = fixture.opening();
    let other = opening.read::<()>(Err(DbError::UnknownValue(DbFile::Library)));
    assert_eq!(other, Err(OpenError::Unreadable));
    assert!(!fixture.marked());
    let damaged = opening.read::<()>(Err(DbError::Damaged(DbFile::Library)));
    assert_eq!(damaged, Err(OpenError::Unreadable));
    assert!(fixture.marked());
}

#[test]
fn damage_met_while_a_position_is_read_is_noted() {
    let mut fixture = Fixture::new();
    let (_, _, key) = fixture.read_film("a.mp4", 1);
    fixture.save_position(&key);
    fixture.break_table(DbFile::User, "user_state");
    assert!(fixture.opening().position(Some(&key)).is_err());
    assert!(fixture.marked());
}

#[test]
fn damage_met_while_a_fingerprint_is_stored_is_noted() {
    let mut fixture = Fixture::new();
    let (item, _) = fixture.film("a.mp4", CLIP);
    fixture.holds(&[("a.mp4", CLIP)]);
    // Storing it queues the jobs that match the file.
    fixture.break_table(DbFile::Library, "jobs");
    let shown = fixture.opened(item, "a.mp4");
    assert_eq!((shown.item, shown.key.as_ref()), (Some(item), None));
    assert!(fixture.marked());
}

#[test]
fn a_demux_error_says_what_went_wrong() {
    let source = FfmpegError::Source(SourceError::PermissionDenied);
    assert_eq!(demux_error(&source), OpenError::Unreadable);
    assert_eq!(
        demux_error(&FfmpegError::Interrupted),
        OpenError::Interrupted
    );
    assert_eq!(
        demux_error(&FfmpegError::InvalidData),
        OpenError::NotPlayable
    );
}

#[test]
fn without_a_duration_the_length_is_unknown() {
    let path = VPath::new(LOOSE, "a.mp4").unwrap();
    let stream = Box::new(MemoryRandomAccess::new(CLIP.to_vec(), Interrupt::new()));
    let info = Demuxer::open(stream, Interrupt::new())
        .unwrap()
        .info()
        .clone();
    let length = |infos: &[&MediaInfo]| {
        let parts: Vec<(VPath, MediaInfo)> = infos
            .iter()
            .map(|&info| (path.clone(), info.clone()))
            .collect();
        let playable = playable(&parts, &[]).unwrap();
        known_length(&parts, &playable).map(|length| (length, playable.duration()))
    };
    assert!(length(&[&info]).is_some_and(|(length, all)| length == all));
    // The streams say it when the file does not.
    let mut streams_only = info.clone();
    streams_only.duration = None;
    assert!(length(&[&streams_only]).is_some());
    let mut none = streams_only.clone();
    for stream in &mut none.streams {
        stream.duration = None;
    }
    assert_eq!(length(&[&none]), None);
    assert_eq!(length(&[&info, &none]), None);
}

#[test]
fn a_picture_that_is_artwork_is_not_the_film() {
    assert_eq!(picture(None), ((0, 0), (0, 1)));
    let stream = Box::new(MemoryRandomAccess::new(CLIP.to_vec(), Interrupt::new()));
    let mut info = Demuxer::open(stream, Interrupt::new())
        .unwrap()
        .info()
        .clone();
    for stream in &mut info.streams {
        stream.disposition.attached_pic = true;
    }
    assert_eq!(picture(Some(&info)), ((0, 0), (0, 1)));
}

/// The real thread, ended by `Workers::stop`.
#[test]
fn the_thread_opens_what_is_asked() {
    let fixture = Fixture::new();
    let (item, _, _) = fixture.read_film("a.mp4", 1);
    fixture.holds(&[("a.mp4", CLIP)]);
    let target = PlayTarget::Video {
        item,
        path: fixture.path("a.mp4"),
    };
    let (databases, workers) = (Arc::clone(&fixture.databases), Arc::clone(&fixture.workers));
    let thread = thread::spawn(move || run(databases, workers));
    fixture.workers.open_film(9, target.clone());
    let mut noted = Vec::new();
    fixture.serve(LIMIT, &mut noted);
    assert_eq!(noted, [Some(item)]);
    let began = Instant::now();
    let opened = loop {
        if let Some(opened) = fixture.workers.outbox.take().opened {
            break opened;
        }
        assert!(began.elapsed() < LIMIT, "no answer came");
        thread::yield_now();
    };
    assert_eq!(opened.unwrap().number, 9);
    fixture.workers.cancel_open();
    assert!(lock(&fixture.workers.opens.state).last.is_triggered());
    fixture.workers.stop();
    let began = Instant::now();
    while !thread.is_finished() {
        assert!(began.elapsed() < LIMIT, "the thread did not end");
        thread::yield_now();
    }
    thread.join().unwrap();
}
