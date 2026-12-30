use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use koma_core::fakes::MemorySource;
use koma_core::{
    Entry, EntryKind, FileStat, ItemId, JobKind, MediaSource, RootLook, ScanNow, SourceState,
};
use koma_ui::data::ScanSummary;
use tempfile::TempDir;

use super::*;
use crate::lifecycle::{join_workers, settle};
use crate::logging::tests::logged;
use crate::online::Online;
use crate::outbox::{Outbox, Updates};
use crate::run::Ended;
use crate::source_root::tests::FakeRoot;
use crate::source_root::{SourceRoot, local_roots};
use crate::store_thread::tests::{break_pages, break_text};
use crate::threads::ThreadGroup;
use crate::workers::{Times, WatchedSource};

/// Far more than anything here takes, so that only broken code reaches it.
pub(crate) const LIMIT: Duration = Duration::from_secs(20);

const SEVEN: SourceId = SourceId(7);
const THREE: SourceId = SourceId(3);
const FIVE: SourceId = SourceId(5);

fn whole(source: SourceId, by_user: bool) -> ScanTask {
    ScanTask::Scan {
        source,
        action: WatchAction::FullRescan,
        by_user,
        back: false,
    }
}

/// Takes the next task with all three sources usable.
fn take(inbox: &ScanInbox) -> Option<(ScanTask, Interrupt)> {
    inbox.take(false, &[SEVEN, THREE, FIVE])
}

#[test]
fn what_is_taken_runs_until_it_is_done() {
    let inbox = ScanInbox::default();
    inbox.ask_clean_up();
    inbox.ask(SEVEN, WatchAction::FullRescan, true);
    let (task, first) = take(&inbox).unwrap();
    assert_eq!(task, ScanTask::CleanUp);
    assert!(matches!(lock(&inbox.state).running, Some((None, _))));
    inbox.done();
    assert!(lock(&inbox.state).running.is_none());
    let (task, second) = take(&inbox).unwrap();
    assert_eq!(task, whole(SEVEN, true));
    assert!(matches!(lock(&inbox.state).running, Some((Some(SEVEN), _))));
    // Each has a flag of its own, and the noted one is the one that was given.
    inbox.stop();
    assert!(!first.is_triggered());
    assert!(second.is_triggered());
}

#[test]
fn only_a_usable_source_is_taken_and_playback_is_asked() {
    let inbox = ScanInbox::default();
    inbox.ask(SEVEN, WatchAction::FullRescan, false);
    inbox.ask(THREE, WatchAction::FullRescan, false);
    assert!(inbox.take(false, &[FIVE]).is_none());
    assert!(inbox.take(true, &[SEVEN, THREE]).is_none());
    let taken = inbox.take(false, &[THREE]).map(|(task, _)| task);
    assert_eq!(taken, Some(whole(THREE, false)));
}

#[test]
fn a_removed_source_is_forgotten_and_its_scan_ends() {
    let inbox = ScanInbox::default();
    inbox.ask(SEVEN, WatchAction::FullRescan, false);
    let (_, running) = take(&inbox).unwrap();
    inbox.ask(SEVEN, WatchAction::FullRescan, false);
    inbox.ask(THREE, WatchAction::FullRescan, false);
    inbox.forget(THREE);
    assert!(!running.is_triggered());
    inbox.forget(SEVEN);
    assert!(running.is_triggered());
    // Neither waits any more.
    inbox.done();
    assert!(take(&inbox).is_none());
    // The clean-up belongs to no source.
    inbox.ask_clean_up();
    let (_, cleaning) = take(&inbox).unwrap();
    inbox.forget(SEVEN);
    assert!(!cleaning.is_triggered());
}

#[test]
fn nothing_is_taken_or_asked_after_stop() {
    let inbox = ScanInbox::default();
    inbox.ask(SEVEN, WatchAction::FullRescan, true);
    inbox.stop();
    assert!(take(&inbox).is_none());
    inbox.ask(THREE, WatchAction::FullRescan, true);
    inbox.ask_back(THREE);
    inbox.ask_clean_up();
    let mut slots = lock(&inbox.state);
    // Only what was asked before is there.
    assert_eq!(slots.queue.next(false, |_| true), Some(whole(SEVEN, true)));
    assert_eq!(slots.queue.next(false, |_| true), None);
}

/// Whether `wait` ended because of the thread, and how long it took.
fn waited(inbox: &ScanInbox, rest: Duration) -> (bool, Duration) {
    let began = Instant::now();
    let goes_on = inbox.wait(began + rest);
    (goes_on, began.elapsed())
}

#[test]
fn a_wait_ends_with_news_with_its_time_or_with_stop() {
    let short = Duration::from_millis(30);
    let inbox = ScanInbox::default();
    let (goes_on, took) = waited(&inbox, short);
    assert!(goes_on && took >= short, "{took:?}");
    inbox.ask_clean_up();
    let (goes_on, took) = waited(&inbox, LIMIT);
    assert!(goes_on && took < LIMIT / 2, "{took:?}");
    // The news was taken.
    let (goes_on, took) = waited(&inbox, short);
    assert!(goes_on && took >= short, "{took:?}");
    // What was taken is news for the next wait: the queue is looked at again.
    assert!(take(&inbox).is_some());
    let (goes_on, took) = waited(&inbox, LIMIT);
    assert!(goes_on && took < LIMIT / 2, "{took:?}");
    inbox.stop();
    let (goes_on, took) = waited(&inbox, LIMIT);
    assert!(!goes_on && took < LIMIT / 2, "{took:?}");
}

/// Waits on a thread of its own, and returns once it sleeps.
fn sleeper(inbox: &Arc<ScanInbox>) -> Receiver<bool> {
    let (done, result) = mpsc::channel();
    let waiting = Arc::clone(inbox);
    lock(&inbox.state).asleep = false;
    thread::spawn(move || {
        done.send(waiting.wait(Instant::now() + LIMIT * 3)).ok();
    });
    let began = Instant::now();
    while !lock(&inbox.state).asleep {
        assert!(began.elapsed() < LIMIT, "it never slept");
        thread::yield_now();
    }
    result
}

#[test]
fn a_request_and_stop_wake_the_thread_that_waits() {
    let inbox = Arc::new(ScanInbox::default());
    let woken = sleeper(&inbox);
    inbox.ask(SEVEN, WatchAction::FullRescan, false);
    assert_eq!(woken.recv_timeout(LIMIT), Ok(true));
    let woken = sleeper(&inbox);
    inbox.stop();
    assert_eq!(woken.recv_timeout(LIMIT), Ok(false));
}

#[test]
fn a_source_that_is_held_is_given_once_it_is_let_go() {
    let inbox = Arc::new(ScanInbox::default());
    let held = inbox.hold(SEVEN);
    inbox.ask(SEVEN, WatchAction::FullRescan, false);
    inbox.ask(THREE, WatchAction::FullRescan, false);
    // The one that is held is passed over, although it is older.
    let source_of = |task| match task {
        Some((ScanTask::Scan { source, .. }, _)) => Some(source),
        _ => None,
    };
    assert_eq!(source_of(take(&inbox)), Some(THREE));
    inbox.done();
    assert_eq!(source_of(take(&inbox)), None);
    // The news are taken, so that the thread sleeps.
    assert!(inbox.wait(Instant::now()));
    let woken = sleeper(&inbox);
    drop(held);
    assert_eq!(woken.recv_timeout(LIMIT), Ok(true));
    assert_eq!(source_of(take(&inbox)), Some(SEVEN));
}

#[test]
fn a_source_that_is_let_go_with_nothing_waiting_wakes_nobody() {
    let inbox = ScanInbox::default();
    let held = inbox.hold(FIVE);
    inbox.ask(SEVEN, WatchAction::FullRescan, false);
    assert!(inbox.wait(Instant::now()));
    drop(held);
    assert!(!lock(&inbox.state).news);
    // Held no longer.
    inbox.ask(FIVE, WatchAction::FullRescan, true);
    assert!(take(&inbox).is_some());
}

pub(crate) fn file_entry(name: &str, size: u64) -> (Entry, Option<FileStat>) {
    let entry = Entry {
        name: name.to_owned(),
        kind: EntryKind::File,
    };
    let stat = FileStat {
        size,
        modified: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
    };
    (entry, Some(stat))
}

pub(crate) fn folder_entry(name: &str) -> (Entry, Option<FileStat>) {
    let entry = Entry {
        name: name.to_owned(),
        kind: EntryKind::Folder,
    };
    (entry, None)
}

/// A source with these files at its root, each with its size.
pub(crate) fn holding(files: &[(&str, u64)]) -> MemorySource {
    let entries = files
        .iter()
        .map(|&(name, size)| file_entry(name, size))
        .collect();
    MemorySource::new().with_dir(None, entries)
}

pub(crate) const HARBOUR: (&str, u64) = ("Glass Harbour (2001).mkv", 10);
pub(crate) const SIGNAL: (&str, u64) = ("Night Signal (1999).mkv", 20);

/// More files than one step of the clean-up takes.
fn many() -> MemorySource {
    let entries = (0..201)
        .map(|number| file_entry(&format!("Film {number:03} (2000).mkv"), 1))
        .collect();
    MemorySource::new().with_dir(None, entries)
}

/// Two folders with two files each.
fn two_folders() -> MemorySource {
    let files = |one: &str, other: &str| vec![file_entry(one, 1), file_entry(other, 1)];
    MemorySource::new()
        .with_dir(None, vec![folder_entry("A"), folder_entry("B")])
        .with_dir(Some("A"), files("One (2001).mkv", "Two (2002).mkv"))
        .with_dir(Some("B"), files("Three (2003).mkv", "Four (2004).mkv"))
}

fn folders(source: SourceId, paths: &[&str]) -> WatchAction {
    let paths = paths
        .iter()
        .map(|path| VPath::new(source, *path).unwrap())
        .collect();
    WatchAction::ScanFolders(paths)
}

/// Adds sources until the ids in `ids` exist, and removes the others.
pub(crate) fn add_sources(databases: &Databases, ids: &[SourceId]) {
    let most = ids.iter().map(|id| id.0).max().unwrap_or(0);
    for number in 1..=most {
        let user = databases.user();
        let name = format!("Source number {number}");
        let id = user.add_source(&name, &format!("/s{number}")).unwrap();
        assert_eq!(id, SourceId(number));
        if !ids.contains(&id) {
            user.remove_source(id).unwrap();
        }
    }
}

type Roots = BTreeMap<SourceId, Arc<FakeRoot>>;

pub(crate) fn open(folder: &Path) -> Arc<Databases> {
    Arc::new(Databases::open(folder).ok().unwrap())
}

/// `koma-scan` without its thread: each step runs on the thread of the test and never rests.
struct Fixture {
    databases: Arc<Databases>,
    workers: Arc<Workers>,
    roots: Roots,
    scans: Scans,
    /// Last, so that the files are closed before it goes.
    folder: TempDir,
}

impl Fixture {
    /// These sources, all Connected, in an empty library.
    fn new(ids: &[SourceId]) -> Fixture {
        Fixture::with(ids, Outbox::new(|| {}))
    }

    fn with(ids: &[SourceId], outbox: Outbox) -> Fixture {
        let folder = tempfile::tempdir().unwrap();
        let databases = open(folder.path());
        add_sources(&databases, ids);
        let roots = ids.iter().map(|&id| (id, Arc::default())).collect();
        Fixture::over(folder, databases, roots, outbox)
    }

    fn over(folder: TempDir, databases: Arc<Databases>, roots: Roots, outbox: Outbox) -> Fixture {
        let made = roots.clone();
        let workers = Arc::new(Workers::new(
            Arc::new(outbox),
            Arc::new(Online::new()),
            folder.path().to_path_buf(),
            Box::new(move |source| Arc::clone(&made[&source.id]) as Arc<dyn SourceRoot>),
            Times::default(),
            crate::job_thread::tests::fake_parts(),
        ));
        let scans = Scans {
            databases: Arc::clone(&databases),
            workers: Arc::clone(&workers),
            rest: Duration::ZERO,
        };
        let fixture = Fixture {
            databases,
            workers,
            roots,
            scans,
            folder,
        };
        fixture.read_sources();
        for &id in fixture.roots.keys() {
            fixture.look(id, Some(false));
        }
        fixture
    }

    /// Ends Koma, lets `then` work on the closed files, and starts again with the same sources and folders.
    fn restarted(self, then: impl FnOnce(&Path)) -> Fixture {
        let Fixture {
            databases,
            workers,
            roots,
            scans,
            folder,
        } = self;
        drop((scans, workers));
        Arc::into_inner(databases).unwrap().close().unwrap();
        then(folder.path());
        let databases = open(folder.path());
        Fixture::over(folder, databases, roots, Outbox::new(|| {}))
    }

    /// As `koma-store` does it.
    fn read_sources(&self) {
        // A test that broke the file reads nothing.
        let Ok(sources) = self.databases.user().sources() else {
            return;
        };
        let watched = sources
            .into_iter()
            .map(|source| WatchedSource {
                folders: Vec::new(),
                has_files: self.databases.has_files(source.id).unwrap_or(false),
                source,
            })
            .collect();
        self.workers.set_sources(watched, Instant::now());
    }

    /// A look at the root: whether it is empty, or `None` when it cannot be listed.
    fn look(&self, id: SourceId, empty: Option<bool>) {
        let look = empty.map(|empty| RootLook {
            empty,
            device: None,
        });
        lock(&self.workers.states).look_ended(id, look, Instant::now());
    }

    fn state(&self, id: SourceId) -> SourceState {
        lock(&self.workers.states).state(id, Instant::now())
    }

    /// Whether the states were told that the library has files of `id`: an empty root then makes it Empty.
    fn has_files(&self, id: SourceId) -> bool {
        self.look(id, Some(true));
        let empty = self.state(id) == SourceState::Empty;
        self.look(id, Some(false));
        empty
    }

    fn root(&self, id: SourceId) -> &FakeRoot {
        &self.roots[&id]
    }

    fn step(&self) {
        assert!(self.scans.step_caught());
    }

    fn ask(&self, id: SourceId, by_user: bool) {
        self.workers.scans.ask(id, WatchAction::FullRescan, by_user);
    }

    /// One scan of the whole source that nobody is told of.
    fn scanned(&self, id: SourceId, media: MemorySource) {
        self.root(id).set(media);
        self.ask(id, false);
        self.step();
        let _ = self.take();
    }

    fn take(&self) -> Updates {
        self.workers.outbox.take()
    }

    /// The paths of the files that are not missing.
    fn files(&self, id: SourceId) -> Vec<String> {
        let files = self.databases.files(id).unwrap();
        files
            .into_iter()
            .filter(|file| !file.gone)
            .map(|file| file.path.path().to_owned())
            .collect()
    }

    fn marked(&self) -> bool {
        self.folder.path().join("check-databases").exists()
    }

    /// Whether the watch thread of `id` was asked to look at its root.
    fn look_asked(&self, id: SourceId) -> bool {
        self.workers.inbox(id).unwrap().wait(Instant::now()).look
    }

    /// Nothing runs and no state says that something does.
    fn assert_rests(&self) {
        assert!(lock(&self.workers.scans.state).running.is_none());
        let states = lock(&self.workers.states).all(Instant::now());
        assert!(states.sources.iter().all(|one| one.scan == ScanNow::No));
    }

    /// Runs one step on a thread of its own, which waits in the listing of `folder` until the gate opens.
    fn stuck_in(&self, id: SourceId, folder: Option<&'static str>) -> (Sender<()>, Receiver<bool>) {
        let (entered, inside) = mpsc::channel();
        let (gate, shut) = mpsc::channel::<()>();
        self.root(id).on_listing(move |listed| {
            if listed == folder {
                entered.send(()).ok();
                shut.recv_timeout(LIMIT).ok();
            }
        });
        let scans = Scans {
            databases: Arc::clone(&self.databases),
            workers: Arc::clone(&self.workers),
            rest: Duration::ZERO,
        };
        let (done, ended) = mpsc::channel();
        thread::spawn(move || {
            done.send(scans.step_caught()).ok();
        });
        inside.recv_timeout(LIMIT).unwrap();
        (gate, ended)
    }

    /// The state and the scan of `id` as the interface was last given them.
    fn shown(&self, id: SourceId) -> (SourceState, ScanNow) {
        let states = self.take().sources.unwrap();
        let one = states.sources.iter().find(|one| one.id == id).unwrap();
        (one.state, one.scan)
    }
}

/// A scan that reached its source.
fn done(source: SourceId, added: usize, returned: usize, missing: usize) -> Message {
    Message::ScanDone(ScanSummary {
        source,
        available: true,
        added,
        returned,
        missing,
        complete: true,
    })
}

fn incomplete(source: SourceId, added: usize) -> Message {
    Message::ScanDone(ScanSummary {
        source,
        available: true,
        added,
        returned: 0,
        missing: 0,
        complete: false,
    })
}

fn unavailable(source: SourceId, added: usize) -> Message {
    Message::ScanDone(ScanSummary {
        source,
        available: false,
        added,
        returned: 0,
        missing: 0,
        complete: false,
    })
}

#[test]
fn a_scan_tells_the_user_what_it_found_and_that_the_library_changed() {
    let fixture = Fixture::new(&[SEVEN]);
    let scan = |files: &[(&str, u64)]| {
        fixture.root(SEVEN).set(holding(files));
        fixture.workers.scan(Some(SEVEN));
        fixture.step();
        fixture.assert_rests();
        let updates = fixture.take();
        (updates.messages, updates.library_changed)
    };
    // New.
    assert_eq!(scan(&[HARBOUR, SIGNAL]), (vec![done(SEVEN, 2, 0, 0)], true));
    // Nothing new.
    assert_eq!(
        scan(&[HARBOUR, SIGNAL]),
        (vec![done(SEVEN, 0, 0, 0)], false)
    );
    // Another size.
    assert_eq!(
        scan(&[(HARBOUR.0, 11), SIGNAL]),
        (vec![done(SEVEN, 0, 0, 0)], true)
    );
    // One is missing.
    assert_eq!(scan(&[SIGNAL]), (vec![done(SEVEN, 0, 0, 1)], true));
    // It is back.
    assert_eq!(
        scan(&[(HARBOUR.0, 11), SIGNAL]),
        (vec![done(SEVEN, 0, 1, 0)], true)
    );
}

#[test]
fn a_scan_that_nobody_asked_for_tells_no_toast() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root(SEVEN).set(holding(&[HARBOUR]));
    fixture.ask(SEVEN, false);
    fixture.step();
    let updates = fixture.take();
    assert_eq!(updates.messages, []);
    assert!(updates.library_changed);
}

#[test]
fn the_states_learn_whether_the_library_has_files_of_the_source() {
    let fixture = Fixture::new(&[SEVEN, THREE]);
    assert!(!fixture.has_files(SEVEN));
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    assert!(fixture.has_files(SEVEN));
    assert!(!fixture.has_files(THREE));
    // Only a scan takes it back.
    lock(&fixture.workers.states).set_has_files(THREE, true);
    fixture.scanned(THREE, holding(&[]));
    assert!(!fixture.has_files(THREE));
}

#[test]
fn a_scan_that_cannot_read_a_folder_is_not_complete_and_is_not_repeated() {
    let fixture = Fixture::new(&[SEVEN]);
    let media = MemorySource::new()
        .with_dir(None, vec![folder_entry("Closed"), file_entry(HARBOUR.0, 1)])
        .with_dir_error(Some("Closed"), koma_core::SourceError::PermissionDenied);
    fixture.root(SEVEN).set(media);
    fixture.workers.scan(Some(SEVEN));
    fixture.step();
    assert_eq!(fixture.take().messages, [incomplete(SEVEN, 1)]);
    assert!(fixture.has_files(SEVEN));
    fixture.step();
    assert_eq!(fixture.take().messages, []);
}

#[test]
fn folders_that_were_saved_before_the_root_went_are_told() {
    let fixture = Fixture::new(&[SEVEN]);
    let media = two_folders().with_dir_error(None, koma_core::SourceError::Unavailable);
    let root = Arc::downgrade(&fixture.roots[&SEVEN]);
    fixture.root(SEVEN).set(two_folders());
    // The root goes while the first folder is listed.
    fixture.root(SEVEN).on_listing(move |listed| {
        if listed == Some("A") {
            root.upgrade().unwrap().set(media.clone());
        }
    });
    let action = folders(SEVEN, &["A", "B"]);
    fixture.workers.scans.ask(SEVEN, action, true);
    fixture.step();
    let updates = fixture.take();
    assert_eq!(updates.messages, [unavailable(SEVEN, 2)]);
    assert!(updates.library_changed);
    assert!(fixture.look_asked(SEVEN));
    // The library was not asked: the source may be gone.
    assert!(!fixture.has_files(SEVEN));
}

#[test]
fn an_empty_mount_point_is_not_nothing_new() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    assert!(!fixture.look_asked(SEVEN));
    fixture.root(SEVEN).set(holding(&[]));
    fixture.workers.scan(Some(SEVEN));
    fixture.step();
    let updates = fixture.take();
    assert_eq!(updates.messages, [unavailable(SEVEN, 0)]);
    assert!(!updates.library_changed);
    assert_eq!(fixture.files(SEVEN), [HARBOUR.0]);
    // Looked at again at once; the scan sets no state.
    assert!(fixture.look_asked(SEVEN));
    assert_eq!(fixture.state(SEVEN), SourceState::Connected);
}

#[test]
fn a_stopped_scan_does_not_make_a_source_away() {
    // Stopped while it lists.
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    fixture.root(SEVEN).set(holding(&[HARBOUR, SIGNAL]));
    let workers = Arc::downgrade(&fixture.workers);
    fixture.root(SEVEN).on_listing(move |_| {
        workers.upgrade().unwrap().scans.stop();
    });
    fixture.workers.scan(Some(SEVEN));
    assert_stopped_without_a_word(&fixture);

    // Stopped before it begins, when a scan looks like a source that is away.
    let armed = Arc::new(AtomicBool::new(false));
    let stops = Arc::new(OnceLock::<Weak<Workers>>::new());
    let (stop_now, workers) = (Arc::clone(&armed), Arc::clone(&stops));
    let outbox = Outbox::new(move || {
        if stop_now.swap(false, Ordering::Relaxed) {
            workers.get().unwrap().upgrade().unwrap().scans.stop();
        }
    });
    let fixture = Fixture::with(&[SEVEN], outbox);
    stops.set(Arc::downgrade(&fixture.workers)).unwrap();
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    fixture.workers.scan(Some(SEVEN));
    // The next wake-up is the one that says that the scan runs.
    armed.store(true, Ordering::Relaxed);
    assert_stopped_without_a_word(&fixture);
    assert!(!armed.load(Ordering::Relaxed));
}

fn assert_stopped_without_a_word(fixture: &Fixture) {
    fixture.step();
    assert!(!fixture.scans.step_caught());
    let updates = fixture.take();
    assert_eq!(updates.messages, []);
    assert!(!updates.library_changed);
    assert!(!fixture.look_asked(SEVEN));
    assert_eq!(fixture.state(SEVEN), SourceState::Connected);
    fixture.assert_rests();
}

#[test]
fn removing_a_source_ends_its_scan_and_cleans_up_after_it() {
    let fixture = Fixture::new(&[SEVEN, THREE]);
    fixture.scanned(SEVEN, many());
    fixture.scanned(THREE, many());
    let whole = fixture.files(THREE);
    assert_eq!((fixture.files(SEVEN).len(), whole.len()), (201, 201));
    // The source is removed inside a listing of its scan, as `koma-store` does it on its thread.
    fixture.root(SEVEN).set(holding(&[HARBOUR]));
    let (databases, workers) = (
        Arc::downgrade(&fixture.databases),
        Arc::downgrade(&fixture.workers),
    );
    fixture.root(SEVEN).on_listing(move |_| {
        let databases = databases.upgrade().unwrap();
        databases.user().remove_source(SEVEN).unwrap();
        let workers = workers.upgrade().unwrap();
        let watched = databases.user().sources().unwrap().into_iter();
        let watched = watched
            .map(|source| WatchedSource {
                source,
                folders: Vec::new(),
                has_files: true,
            })
            .collect();
        workers.set_sources(watched, Instant::now());
    });
    fixture.workers.scan(Some(SEVEN));
    // The scan, and the two steps of the clean-up; the rest find nothing to do.
    for _ in 0..10 {
        fixture.step();
    }
    let updates = fixture.take();
    assert_eq!(updates.messages, []);
    assert!(!updates.library_changed);
    assert_eq!(fixture.databases.files(SEVEN).unwrap(), []);
    assert_eq!(fixture.files(THREE), whole);
    fixture.assert_rests();
}

/// Sources 7 and 3 without their files of 7, which was removed: the clean-up is asked for.
fn removed_with_many_files() -> Fixture {
    let fixture = Fixture::new(&[SEVEN, THREE]);
    fixture.scanned(SEVEN, many());
    fixture.databases.user().remove_source(SEVEN).unwrap();
    fixture.read_sources();
    fixture
}

#[test]
fn a_clean_up_stops_between_two_steps() {
    let fixture = removed_with_many_files();
    fixture.step();
    assert_eq!(fixture.databases.files(SEVEN).unwrap().len(), 1);
    fixture.workers.scans.stop();
    assert!(!fixture.scans.step_caught());
    assert_eq!(fixture.databases.files(SEVEN).unwrap().len(), 1);
}

#[test]
fn a_clean_up_goes_on_until_nothing_is_left() {
    let fixture = removed_with_many_files();
    fixture.step();
    fixture.step();
    assert_eq!(fixture.databases.files(SEVEN).unwrap(), []);
    // The second step was the last.
    let mut slots = lock(&fixture.workers.scans.state);
    assert_eq!(slots.queue.next(false, |_| true), None);
    assert!(slots.running.is_none());
}

#[test]
fn stop_ends_a_scan_between_batches() {
    let fixture = Fixture::new(&[SEVEN]);
    stop_in_the_second_folder(&fixture);
    assert!(!fixture.scans.step_caught());
}

/// A scan of two folders, stopped while the second one is listed: only the first is saved.
fn stop_in_the_second_folder(fixture: &Fixture) {
    fixture.root(SEVEN).set(two_folders());
    let workers = Arc::downgrade(&fixture.workers);
    fixture.root(SEVEN).on_listing(move |listed| {
        if listed == Some("B") {
            workers.upgrade().unwrap().scans.stop();
        }
    });
    let action = folders(SEVEN, &["A", "B"]);
    fixture.workers.scans.ask(SEVEN, action, false);
    fixture.step();
    assert_eq!(
        fixture.files(SEVEN),
        ["A/One (2001).mkv", "A/Two (2002).mkv"]
    );
}

#[test]
fn a_scan_that_was_stopped_runs_at_the_next_start() {
    let fixture = Fixture::new(&[SEVEN]);
    stop_in_the_second_folder(&fixture);
    fixture.root(SEVEN).on_listing(|_| {});
    let fixture = fixture.restarted(|_| {});
    // As the watch thread asks after its first look.
    fixture.ask(SEVEN, false);
    fixture.step();
    assert_eq!(fixture.files(SEVEN).len(), 4);
}

#[test]
fn a_scan_that_hangs_ends_the_spinner() {
    let fixture = Fixture::new(&[SEVEN, THREE]);
    fixture.root(SEVEN).set(holding(&[HARBOUR]));
    fixture.ask(SEVEN, true);
    let (gate, ended) = fixture.stuck_in(SEVEN, None);
    assert_eq!(
        fixture.shown(SEVEN),
        (SourceState::Connected, ScanNow::Runs)
    );
    // The look of the watch thread hangs too.
    let began = Instant::now();
    lock(&fixture.workers.states).look_begins(SEVEN, began);
    fixture.workers.publish(began + Duration::from_secs(10));
    let updates = fixture.take();
    assert_eq!(updates.messages, []);
    let states = updates.sources.unwrap().sources;
    let found: Vec<(SourceId, SourceState, ScanNow)> = states
        .iter()
        .map(|one| (one.id, one.state, one.scan))
        .collect();
    assert_eq!(
        found,
        [
            (THREE, SourceState::Connected, ScanNow::No),
            (SEVEN, SourceState::Away, ScanNow::Stuck),
        ]
    );
    gate.send(()).unwrap();
    assert_eq!(ended.recv_timeout(LIMIT), Ok(true));
}

#[test]
fn a_scan_that_hangs_below_a_good_root_ends_the_spinner() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root(SEVEN).set(two_folders());
    fixture.ask(SEVEN, false);
    let began = Instant::now();
    let (gate, ended) = fixture.stuck_in(SEVEN, Some("A"));
    let _ = fixture.take();
    let states = lock(&fixture.workers.states).all(began + Duration::from_secs(29));
    assert_eq!(states.sources[0].scan, ScanNow::Runs);
    fixture
        .workers
        .publish(Instant::now() + Duration::from_secs(30));
    assert_eq!(
        fixture.shown(SEVEN),
        (SourceState::Connected, ScanNow::Stuck)
    );
    gate.send(()).unwrap();
    assert_eq!(ended.recv_timeout(LIMIT), Ok(true));
}

#[test]
fn a_listing_that_has_returned_is_not_one_that_hangs() {
    let fixture = Fixture::new(&[SEVEN]);
    let media = holding(&[HARBOUR]).with_file("Film.mkv", vec![7]);
    let timed = Timed {
        media: &media,
        states: &fixture.workers.states,
    };
    lock(&fixture.workers.states).set_scanning(Some(SEVEN));
    assert_eq!(timed.list_with_stat(None).unwrap().len(), 1);
    let later = Instant::now() + Duration::from_mins(1);
    let states = lock(&fixture.workers.states).all(later);
    assert_eq!(states.sources[0].scan, ScanNow::Runs);
    // Reading a file is passed on.
    let path = VPath::new(SEVEN, "Film.mkv").unwrap();
    let file = timed.open(&path, Interrupt::new()).unwrap();
    assert_eq!(file.size(), Some(1));
}

/// Puts every job far into the future.
fn defer_all_jobs(databases: &Databases) {
    let kinds = [JobKind::Fingerprint, JobKind::Probe, JobKind::Match];
    let later = SystemTime::now() + Duration::from_hours(1);
    for _ in 0..10 {
        let Some(job) = databases.next_job(SystemTime::now(), &kinds, None).unwrap() else {
            return;
        };
        databases
            .write(SystemTime::now(), |batch| {
                batch.fail_job(job.id, job.attempts, later)
            })
            .unwrap();
    }
    panic!("jobs are left");
}

#[test]
fn a_source_that_is_back_resets_its_jobs_first() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    defer_all_jobs(&fixture.databases);
    let ready = |fixture: &Fixture| {
        let (found, seen) = mpsc::channel();
        let databases = Arc::downgrade(&fixture.databases);
        fixture.root(SEVEN).on_listing(move |_| {
            let databases = databases.upgrade().unwrap();
            let job = databases.next_job(SystemTime::now(), &[JobKind::Probe], None);
            found.send(job.unwrap().is_some()).ok();
        });
        fixture.step();
        seen.recv_timeout(LIMIT).unwrap()
    };
    fixture.ask(SEVEN, false);
    assert!(!ready(&fixture));
    // As the watch thread asks for a source that is back.
    lock(&fixture.workers.scans.state).queue.ask_back(SEVEN);
    assert!(ready(&fixture));
}

#[test]
fn a_writer_that_hangs_keeps_the_databases() {
    let fixture = Fixture::new(&[SEVEN]);
    let (finished, over) = mpsc::channel();
    let spawn = ThreadGroup::new(Box::new(move |name, run| {
        let finished = finished.clone();
        thread::Builder::new().name(name).spawn(move || {
            run();
            finished.send(()).ok();
        })
    }));
    fixture.workers.set_writers(spawn);
    // A watch thread would find no folder in the fake and could make the source away before it is scanned.
    fixture
        .workers
        .set_watchers(ThreadGroup::new(Box::new(|_, _| {
            Err(io::ErrorKind::WouldBlock.into())
        })));
    let (entered, inside) = mpsc::channel();
    let (gate, shut) = mpsc::channel::<()>();
    fixture.root(SEVEN).on_listing(move |_| {
        entered.send(()).ok();
        shut.recv_timeout(LIMIT).ok();
    });
    fixture.workers.first_frame_drawn(true);
    fixture.workers.start_threads(&fixture.databases);
    fixture.workers.scan(Some(SEVEN));
    inside.recv_timeout(LIMIT).unwrap();
    fixture.workers.stop();
    let (joined, outcome) = join_workers(
        Duration::ZERO,
        |_| (true, None),
        |limit| fixture.workers.join_writers(limit),
        |_| true,
        |_| {},
    );
    let (databases, ended) = settle(joined, outcome);
    assert!(databases.is_none());
    assert_eq!(ended.unwrap(), Ended::Unjoined);
    gate.send(()).unwrap();
    over.recv_timeout(LIMIT).unwrap();
}

#[test]
fn during_playback_only_a_scan_of_the_user_runs() {
    let fixture = Fixture::new(&[SEVEN, THREE]);
    fixture.root(SEVEN).set(holding(&[HARBOUR]));
    fixture.root(THREE).set(holding(&[SIGNAL]));
    fixture.databases.set_playing(Some(ItemId(7))).unwrap();
    fixture.ask(SEVEN, false);
    fixture.step();
    assert_eq!(fixture.files(SEVEN), [""; 0]);
    fixture.workers.scan(Some(THREE));
    fixture.step();
    assert_eq!(fixture.files(THREE), [SIGNAL.0]);
    fixture.databases.set_playing(None).unwrap();
    fixture.step();
    assert_eq!(fixture.files(SEVEN), [HARBOUR.0]);
}

#[test]
fn only_a_connected_source_is_scanned_and_a_wish_waits_for_it() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root(SEVEN).set(holding(&[HARBOUR]));
    fixture.look(SEVEN, None);
    fixture.workers.scan(Some(SEVEN));
    fixture.step();
    assert_eq!(fixture.take().messages, []);
    assert_eq!(fixture.files(SEVEN), [""; 0]);
    fixture.look(SEVEN, Some(false));
    fixture.step();
    assert_eq!(fixture.take().messages, [done(SEVEN, 1, 0, 0)]);
}

#[test]
fn a_step_rests_until_there_is_news() {
    let fixture = Fixture::new(&[SEVEN]);
    // The sources were just read, so there is nothing to do and no news.
    let scans = Scans {
        databases: Arc::clone(&fixture.databases),
        workers: Arc::clone(&fixture.workers),
        rest: Duration::from_millis(100),
    };
    let began = Instant::now();
    assert!(scans.step_caught());
    assert!(began.elapsed() >= Duration::from_millis(100));
}

#[test]
fn a_request_that_waits_is_taken_without_a_rest() {
    let fixture = Fixture::new(&[SEVEN, THREE]);
    fixture.root(SEVEN).set(holding(&[HARBOUR]));
    fixture.root(THREE).set(holding(&[SIGNAL]));
    fixture.ask(SEVEN, false);
    fixture.ask(THREE, false);
    let scans = Scans {
        databases: Arc::clone(&fixture.databases),
        workers: Arc::clone(&fixture.workers),
        rest: LIMIT * 3,
    };
    let (done, ended) = mpsc::channel();
    thread::spawn(move || {
        done.send((scans.step_caught(), scans.step_caught())).ok();
    });
    assert_eq!(ended.recv_timeout(LIMIT), Ok((true, true)));
    assert_eq!(fixture.files(THREE), [SIGNAL.0]);
}

#[test]
fn a_source_that_was_removed_after_it_was_taken_is_not_scanned() {
    let fixture = Fixture::new(&[SEVEN]);
    let interrupt = Interrupt::new();
    fixture
        .scans
        .scan(FIVE, &WatchAction::FullRescan, true, false, &interrupt);
    let updates = fixture.take();
    assert_eq!((updates.messages, updates.sources), (vec![], None));
}

#[test]
fn a_damaged_library_ends_the_scans() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    let fixture = fixture.restarted(|folder| break_pages(folder, "library.db", HARBOUR.0));
    fixture.workers.scan(Some(SEVEN));
    fixture.step();
    let updates = fixture.take();
    assert_eq!(updates.messages, [Message::Damaged]);
    assert!(updates.library_changed);
    assert!(fixture.marked());
    assert!(!fixture.scans.step_caught());
}

#[test]
fn a_scan_that_was_stopped_still_notes_the_damage() {
    let fixture = Fixture::new(&[SEVEN]);
    let interrupt = Interrupt::new();
    interrupt.trigger();
    fixture
        .scans
        .ended_scan(SEVEN, true, Ok(Err(StoreError::Damaged)), &interrupt);
    assert_eq!(fixture.take().messages, [Message::Damaged]);
    assert!(fixture.marked());
    assert!(!fixture.scans.step_caught());
}

#[test]
fn damage_met_when_the_jobs_are_reset_ends_the_scan_without_a_word_of_it() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    let fixture = fixture.restarted(|folder| break_pages(folder, "library.db", "fingerprint"));
    fixture.ask(SEVEN, true);
    lock(&fixture.workers.scans.state).queue.ask_back(SEVEN);
    fixture.step();
    assert_eq!(fixture.take().messages, [Message::Damaged]);
    assert!(fixture.marked());
    assert!(!fixture.look_asked(SEVEN));
}

#[test]
fn a_scan_that_the_database_refuses_says_that_it_is_not_complete() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    let fixture = fixture.restarted(|folder| break_text(folder, "library.db", HARBOUR.0));
    lock(&fixture.workers.states).set_has_files(SEVEN, false);
    fixture.workers.scan(Some(SEVEN));
    let ((), written) = logged(|| fixture.step());
    let updates = fixture.take();
    assert_eq!(updates.messages, [incomplete(SEVEN, 0)]);
    assert!(updates.library_changed);
    assert!(fixture.has_files(SEVEN));
    assert!(!fixture.marked());
    assert!(written.contains("the scan failed"), "{written}");
    assert!(written.contains("source=7"), "{written}");
    assert!(!written.contains("Harbour"), "{written}");
}

#[test]
fn a_panic_in_a_scan_ends_only_that_scan() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    lock(&fixture.workers.states).set_has_files(SEVEN, false);
    fixture.root(SEVEN).on_listing(|_| panic!("simulated"));
    fixture.workers.scan(Some(SEVEN));
    let ((), written) = logged(|| fixture.step());
    let updates = fixture.take();
    assert_eq!(updates.messages, [incomplete(SEVEN, 0)]);
    assert!(updates.library_changed);
    assert!(fixture.has_files(SEVEN));
    fixture.assert_rests();
    assert!(written.contains("the scan panicked"), "{written}");
    assert!(written.contains("source=7"), "{written}");
    fixture.workers.scan(Some(SEVEN));
    fixture.step();
    assert_eq!(fixture.take().messages, [done(SEVEN, 0, 0, 0)]);
}

#[test]
fn a_library_that_cannot_say_whether_it_has_files_changes_nothing() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    let fixture = fixture.restarted(|_| {});
    lock(&fixture.workers.states).set_has_files(SEVEN, false);
    let (databases, folder) = (
        Arc::downgrade(&fixture.databases),
        fixture.folder.path().to_path_buf(),
    );
    fixture.root(SEVEN).on_listing(move |_| {
        // The pages of the files go bad on the disk, and a write makes the reader read them again.
        break_pages(&folder, "library.db", HARBOUR.0);
        let databases = databases.upgrade().unwrap();
        let now = SystemTime::now();
        databases
            .write(now, |batch| batch.listed(SEVEN, now))
            .unwrap();
        panic!("simulated");
    });
    fixture.workers.scan(Some(SEVEN));
    let ((), written) = logged(|| fixture.step());
    assert_eq!(
        fixture.take().messages,
        [Message::Damaged, incomplete(SEVEN, 0)]
    );
    let line = written
        .lines()
        .find(|line| line.contains("could not use the databases"));
    assert!(
        line.is_some_and(|line| line.contains("source=7")),
        "{written}"
    );
    assert!(!written.contains("Harbour"), "{written}");
    assert!(fixture.marked());
    assert!(!fixture.has_files(SEVEN));
}

#[test]
fn a_panic_outside_a_scan_does_not_end_the_thread() {
    let armed = Arc::new(AtomicBool::new(false));
    let panics = Arc::clone(&armed);
    let outbox = Outbox::new(move || {
        assert!(!panics.swap(false, Ordering::Relaxed), "simulated");
    });
    let fixture = Fixture::with(&[SEVEN], outbox);
    let _ = fixture.take();
    fixture.ask(SEVEN, false);
    // At the wake-up that says that the scan runs.
    armed.store(true, Ordering::Relaxed);
    fixture.step();
    assert!(!armed.load(Ordering::Relaxed));
    fixture.assert_rests();
    fixture.scanned(SEVEN, holding(&[HARBOUR]));
    assert_eq!(fixture.files(SEVEN), [HARBOUR.0]);
}

#[test]
fn a_clean_up_that_fails_is_not_asked_for_again() {
    let fixture = Fixture::new(&[SEVEN]);
    let fixture = fixture.restarted(|folder| break_text(folder, "user.db", "Source number 7"));
    fixture.workers.scans.ask_clean_up();
    let ((), written) = logged(|| fixture.step());
    assert!(
        written.contains("koma-scan could not use the databases"),
        "{written}"
    );
    assert!(!written.contains("Source number"), "{written}");
    assert_eq!(fixture.take().messages, []);
    assert!(!fixture.marked());
    let mut slots = lock(&fixture.workers.scans.state);
    assert_eq!(slots.queue.next(false, |_| true), None);
}

#[test]
fn a_clean_up_that_meets_damage_notes_it() {
    let fixture = removed_with_many_files();
    let fixture = fixture.restarted(|folder| break_pages(folder, "library.db", "Film 000"));
    fixture.workers.scans.ask_clean_up();
    fixture.step();
    assert_eq!(fixture.take().messages, [Message::Damaged]);
    assert!(fixture.marked());
    assert!(!fixture.scans.step_caught());
}

#[test]
fn a_folder_on_the_disk_is_scanned() {
    let folder = tempfile::tempdir().unwrap();
    let films = tempfile::tempdir().unwrap();
    fs::write(films.path().join(HARBOUR.0), b"film").unwrap();
    fs::create_dir(films.path().join("Shows")).unwrap();
    fs::write(films.path().join("Shows").join(SIGNAL.0), b"film").unwrap();
    let databases = open(folder.path());
    let root = films.path().to_str().unwrap();
    let id = databases.user().add_source("Films", root).unwrap();
    let workers = Arc::new(Workers::new(
        Arc::new(Outbox::new(|| {})),
        Arc::new(Online::new()),
        folder.path().to_path_buf(),
        local_roots(),
        Times::default(),
        crate::job_thread::tests::fake_parts(),
    ));
    let watched = databases.user().sources().unwrap().into_iter();
    let watched = watched.map(|source| WatchedSource {
        source,
        folders: Vec::new(),
        has_files: false,
    });
    workers.set_sources(watched.collect(), Instant::now());
    let look = RootLook {
        empty: false,
        device: None,
    };
    lock(&workers.states).look_ended(id, Some(look), Instant::now());
    let scans = Scans {
        databases: Arc::clone(&databases),
        workers: Arc::clone(&workers),
        rest: Duration::ZERO,
    };
    workers.scan(Some(id));
    assert!(scans.step_caught());
    assert_eq!(workers.outbox.take().messages, [done(id, 2, 0, 0)]);
}

#[test]
fn a_scan_wakes_the_jobs() {
    let fixture = Fixture::with(&[SEVEN], Outbox::new(|| {}));
    // A scan with a new file wakes the job thread via library_changed.
    fixture.roots[&SEVEN].set(holding(&[HARBOUR]));
    fixture
        .workers
        .scans
        .ask(SEVEN, WatchAction::FullRescan, false);
    assert!(fixture.scans.step_caught());
    let began = Instant::now();
    assert!(fixture.workers.jobs.wait(LIMIT));
    assert!(began.elapsed() < Duration::from_secs(2));
    // A source that is back wakes the job thread even when the scan finds nothing new.
    fixture.workers.scans.ask_back(SEVEN);
    assert!(fixture.scans.step_caught());
    let began = Instant::now();
    assert!(fixture.workers.jobs.wait(LIMIT));
    assert!(began.elapsed() < Duration::from_secs(2));
}
