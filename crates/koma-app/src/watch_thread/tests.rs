use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use koma_core::fakes::MemorySource;
use koma_core::{RootLook, ScanNow, Source, SourceError, SourceFolder, SourceNow};
use koma_db::Databases;
use koma_library::scan_queue::ScanTask;
use koma_library::source_states::{LONGEST_LISTING, LONGEST_LOOK, LONGEST_WATCH};
use tempfile::TempDir;

use super::*;
use crate::lifecycle::{StartupOutcome, join_workers, settle};
use crate::logging::tests::logged;
use crate::online::Online;
use crate::outbox::{Outbox, Updates};
use crate::run::Ended;
use crate::scan_thread::step_once;
use crate::scan_thread::tests::{
    HARBOUR, LIMIT, SIGNAL, add_sources, file_entry, folder_entry, holding, open,
};
use crate::source_root::tests::FakeRoot;
use crate::source_root::{SourceMaker, local_roots};
use crate::startup::Opened;
use crate::threads::ThreadGroup;
use crate::workers::WatchedSource;

const SEVEN: SourceId = SourceId(7);
const THREE: SourceId = SourceId(3);

const SECOND: Duration = Duration::from_secs(1);
const LOOK: Duration = Duration::from_secs(30);
const SCAN: Duration = Duration::from_hours(6);
const HOUR: Duration = Duration::from_hours(1);

/// A second before `time`.
fn before(time: Duration) -> Duration {
    time.checked_sub(SECOND).unwrap()
}

/// A look that finds a folder with something in it, on this device.
#[allow(clippy::unnecessary_wraps)]
fn seen(device: u64) -> Result<RootLook, SourceError> {
    Ok(RootLook {
        empty: false,
        device: Some(device),
    })
}

fn gone() -> Result<RootLook, SourceError> {
    Err(SourceError::NotFound)
}

fn nothing() -> WatchWork {
    WatchWork::default()
}

fn wish(visit: u64, folder: Option<&str>) -> WatchWork {
    WatchWork {
        list: Some(ListWish {
            visit,
            folder: folder.map(|folder| VPath::new(SEVEN, folder).unwrap()),
        }),
        ..nothing()
    }
}

fn ended() -> WatchWork {
    WatchWork {
        ended: true,
        ..nothing()
    }
}

/// The scan of a source that is back.
fn back(source: SourceId) -> ScanTask {
    ScanTask::Scan {
        source,
        action: WatchAction::FullRescan,
        by_user: false,
        back: true,
    }
}

/// A scan by time.
fn whole(source: SourceId) -> ScanTask {
    ScanTask::Scan {
        source,
        action: WatchAction::FullRescan,
        by_user: false,
        back: false,
    }
}

fn source(id: SourceId) -> WatchedSource {
    WatchedSource {
        source: Source {
            id,
            name: "Films".to_owned(),
            root: "/films".to_owned(),
        },
        folders: Vec::new(),
        has_files: false,
    }
}

fn workers_over(make_root: SourceMaker, outbox: Outbox) -> Arc<Workers> {
    Arc::new(Workers::new(
        Arc::new(outbox),
        Arc::new(Online::new()),
        "no such folder".into(),
        make_root,
        Times::default(),
        crate::job_thread::tests::fake_parts(),
    ))
}

/// Watch threads without their threads: each turn runs on the thread of the test, with a clock that the test moves.
struct Fixture {
    workers: Arc<Workers>,
    roots: BTreeMap<SourceId, Arc<FakeRoot>>,
    start: Instant,
    passed: Arc<Mutex<Duration>>,
}

impl Fixture {
    fn new(ids: &[SourceId]) -> Fixture {
        Fixture::with(ids, Outbox::new(|| {}))
    }

    fn with(ids: &[SourceId], outbox: Outbox) -> Fixture {
        let roots: BTreeMap<SourceId, Arc<FakeRoot>> =
            ids.iter().map(|&id| (id, Arc::default())).collect();
        let made = roots.clone();
        let workers = workers_over(
            Box::new(move |source| Arc::clone(&made[&source.id]) as Arc<dyn SourceRoot>),
            outbox,
        );
        let start = Instant::now();
        workers.set_sources(ids.iter().map(|&id| source(id)).collect(), start);
        Fixture {
            workers,
            roots,
            start,
            passed: Arc::default(),
        }
    }

    /// Source 7, whose folder is there and holds something.
    fn seven() -> Fixture {
        let fixture = Fixture::new(&[SEVEN]);
        fixture.root().looks([seen(5)]);
        fixture
    }

    fn root(&self) -> &FakeRoot {
        &self.roots[&SEVEN]
    }

    fn watch(&self, id: SourceId) -> Watch {
        let (start, passed) = (self.start, Arc::clone(&self.passed));
        Watch::new(
            id,
            self.workers.root(id).unwrap(),
            self.workers.inbox(id).unwrap(),
            Arc::clone(&self.workers),
            Box::new(move || start + *lock(&passed)),
        )
    }

    /// Moves the clock to `passed` after the start and takes a turn there.
    fn turn(&self, watch: &mut Watch, passed: Duration, work: WatchWork) {
        *lock(&self.passed) = passed;
        watch.turn(work);
    }

    /// What `koma-scan` was asked for since the last call.
    fn asked(&self) -> Vec<ScanTask> {
        asked(&self.workers)
    }

    fn take(&self) -> Updates {
        self.workers.outbox.take()
    }

    fn messages(&self) -> Vec<Message> {
        self.take().messages
    }

    /// The state of source 7, as the interface would see it now.
    fn shown(&self) -> SourceNow {
        let now = self.start + *lock(&self.passed);
        lock(&self.workers.states).all(now).sources[0]
    }
}

fn asked(workers: &Workers) -> Vec<ScanTask> {
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let Some((task, _)) = workers.scans.take(false, &[SEVEN, THREE]) else {
            break;
        };
        workers.scans.done();
        tasks.push(task);
    }
    tasks
}

#[test]
fn the_times_are_those_of_the_plan() {
    let times = Times::default();
    assert_eq!(
        (times.look, times.scan, times.hourly, times.settle),
        (LOOK, SCAN, HOUR, koma_library::watch_plan::SETTLE)
    );
}

#[test]
fn the_watcher_exists_before_the_first_scan() {
    let fixture = Fixture::seven();
    let early = Arc::new(Mutex::new(Vec::new()));
    let (workers, noted) = (Arc::downgrade(&fixture.workers), Arc::clone(&early));
    fixture.root().on_watch(move || {
        let taken = workers.upgrade().unwrap().scans.take(false, &[SEVEN]);
        lock(&noted).push(taken.is_some());
    });
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(*lock(&early), [false]);
    assert_eq!(fixture.root().took(), ["look", "watch"]);
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    assert_eq!(fixture.shown().state, SourceState::Connected);
}

#[test]
fn a_change_between_scan_and_watch_is_not_lost() {
    let folder = tempfile::tempdir().unwrap();
    let databases = open(folder.path());
    add_sources(&databases, &[SEVEN]);
    let fixture = Fixture::seven();
    fixture.root().set(holding(&[HARBOUR]));
    let root = Arc::downgrade(&fixture.roots[&SEVEN]);
    // A file arrives when the watcher cannot report it yet.
    fixture.root().on_watch(move || {
        root.upgrade().unwrap().set(holding(&[HARBOUR, SIGNAL]));
    });
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert!(step_once(&databases, &fixture.workers));
    let files: Vec<String> = databases
        .files(SEVEN)
        .unwrap()
        .into_iter()
        .map(|file| file.path.path().to_owned())
        .collect();
    assert_eq!(files, [HARBOUR.0, SIGNAL.0]);
}

#[test]
fn a_drive_that_comes_back_is_scanned_once() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root().looks([gone(), seen(5), seen(5), seen(5)]);
    let mut watch = fixture.watch(SEVEN);
    let asked: Vec<Vec<ScanTask>> = (0..4)
        .map(|round| {
            fixture.turn(&mut watch, LOOK * round, nothing());
            fixture.asked()
        })
        .collect();
    assert_eq!(asked, [vec![], vec![back(SEVEN)], vec![], vec![]]);
    assert_eq!(
        fixture.root().took(),
        ["look", "look", "watch", "look", "look"]
    );
}

#[test]
fn a_drive_mounted_over_the_folder_is_noticed() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root().looks([seen(5), seen(3), seen(7)]);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    fixture.root().took();
    fixture.turn(&mut watch, LOOK, nothing());
    assert_eq!(fixture.root().took(), ["look", "dropped", "watch"]);
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    // A third device within the hour is not counted.
    fixture.turn(&mut watch, LOOK * 2, nothing());
    assert_eq!(fixture.root().took(), ["look"]);
    assert_eq!(fixture.asked(), []);
}

#[test]
fn a_new_folder_with_the_old_name_is_watched() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    fixture.root().took();
    // The same device, long before the next look is due.
    let rewatch = WatchWork {
        rewatch: true,
        ..nothing()
    };
    fixture.turn(&mut watch, SECOND, rewatch);
    assert_eq!(fixture.root().took(), ["look", "dropped", "watch"]);
    assert_eq!(fixture.asked(), [back(SEVEN)]);

    // With real folders: the watcher of Linux says that its folder went.
    #[cfg(target_os = "linux")]
    {
        let folder = tempfile::tempdir().unwrap();
        let media = folder.path().join("media");
        fs::create_dir(&media).unwrap();
        fs::write(media.join(HARBOUR.0), b"x").unwrap();
        let (workers, mut watch) = real(&media);
        watch.turn(nothing());
        assert_eq!(asked(&workers), [back(SEVEN)]);
        fs::rename(&media, folder.path().join("old")).unwrap();
        fs::create_dir(&media).unwrap();
        fs::write(media.join(SIGNAL.0), b"x").unwrap();
        let inbox = workers.inbox(SEVEN).unwrap();
        let work = inbox.wait(Instant::now() + LIMIT);
        assert!(work.rewatch);
        watch.turn(work);
        assert_eq!(asked(&workers), [back(SEVEN)]);
    }
}

/// Source 7 with a real folder, and its watch thread without the thread.
fn real(root: &std::path::Path) -> (Arc<Workers>, Watch) {
    let workers = workers_over(local_roots(), Outbox::new(|| {}));
    let mut watched = source(SEVEN);
    watched.source.root = root.to_str().unwrap().to_owned();
    workers.set_sources(vec![watched], Instant::now());
    let watch = Watch::new(
        SEVEN,
        workers.root(SEVEN).unwrap(),
        workers.inbox(SEVEN).unwrap(),
        Arc::clone(&workers),
        Box::new(Instant::now),
    );
    (workers, watch)
}

#[test]
fn a_real_folder_is_watched_and_listed() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("Shows")).unwrap();
    let (workers, mut watch) = real(folder.path());
    watch.turn(wish(4, None));
    assert!(watch.watcher.is_some());
    assert_eq!(asked(&workers), [back(SEVEN)]);
    let listing = workers.outbox.take().listing.unwrap();
    assert_eq!(listing.folders, [VPath::new(SEVEN, "Shows").unwrap()]);
}

#[test]
fn the_limit_leads_to_hourly_scans() {
    let fixture = Fixture::seven();
    fixture.root().watches([Err(WatchError::WatchLimitReached)]);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    assert_eq!(fixture.messages(), [Message::NotWatched(SEVEN)]);
    assert!(fixture.shown().hourly);
    fixture.root().took();
    // No new try before the hour is over.
    fixture.turn(&mut watch, before(HOUR), nothing());
    assert_eq!(fixture.root().took(), ["look"]);
    assert_eq!(fixture.asked(), []);
    for hour in 1..4 {
        fixture.turn(&mut watch, HOUR * hour, nothing());
        assert!(fixture.root().took().contains(&"watch"), "hour {hour}");
        assert_eq!(fixture.asked(), [whole(SEVEN)], "hour {hour}");
        assert_eq!(fixture.messages(), [], "hour {hour}");
    }
    // Once it can be watched, it is scanned every six hours again.
    fixture.root().watches([Ok(())]);
    fixture.turn(&mut watch, HOUR * 4, nothing());
    assert!(!fixture.shown().hourly);
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
    fixture.turn(&mut watch, before(HOUR * 10), nothing());
    assert_eq!(fixture.asked(), []);
    fixture.turn(&mut watch, HOUR * 10, nothing());
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
}

#[test]
fn a_source_that_is_away_is_not_watched_at_the_hour() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root().looks([seen(5), gone()]);
    fixture
        .root()
        .watches([Err(WatchError::Failed("no".to_owned()))]);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    fixture.root().took();
    fixture.turn(&mut watch, HOUR, nothing());
    assert_eq!(fixture.root().took(), ["look"]);
    // It waits in the queue until the source can be used.
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
}

#[test]
fn a_dead_watcher_is_replaced() {
    let fixture = Fixture::seven();
    fixture.root().panic_on_drop(true);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    fixture.root().took();
    fixture.root().panic_on_drop(false);
    let ((), written) = logged(|| fixture.turn(&mut watch, SECOND, ended()));
    assert!(written.contains("a folder watcher panicked"), "{written}");
    assert!(written.contains("source=7"), "{written}");
    // No new one in the same turn.
    assert_eq!(fixture.root().took(), ["dropped"]);
    assert_eq!(fixture.messages(), [Message::NotWatched(SEVEN)]);
    assert!(fixture.shown().hourly);
    assert_eq!(fixture.asked(), []);
    fixture.turn(&mut watch, HOUR, nothing());
    assert_eq!(fixture.root().took(), ["look"]);
    fixture.turn(&mut watch, HOUR + SECOND, nothing());
    assert_eq!(fixture.root().took(), ["watch"]);
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
    assert!(!fixture.shown().hourly);
}

#[test]
fn a_dead_watcher_is_not_replaced_in_the_turn_of_a_scan_by_time() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    fixture.root().took();
    fixture.turn(&mut watch, SCAN, ended());
    assert_eq!(fixture.root().took(), ["dropped", "look"]);
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
    fixture.turn(&mut watch, before(SCAN + HOUR), nothing());
    assert_eq!(fixture.root().took(), ["look"]);
    fixture.turn(&mut watch, SCAN + HOUR, nothing());
    assert_eq!(fixture.root().took(), ["watch"]);
}

#[test]
fn an_incomplete_watcher_stays_and_the_source_is_scanned_every_hour() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    fixture.root().took();
    let incomplete = WatchWork {
        incomplete: true,
        ..nothing()
    };
    fixture.turn(&mut watch, SECOND, incomplete);
    assert_eq!(fixture.root().took(), [""; 0]);
    assert!(watch.watcher.is_some());
    assert!(fixture.shown().hourly);
    assert_eq!(fixture.messages(), [Message::NotWatched(SEVEN)]);
    fixture.turn(&mut watch, HOUR + SECOND, nothing());
    assert_eq!(fixture.root().took(), ["look", "dropped", "watch"]);
}

#[test]
fn a_folder_that_is_not_there_is_tried_again_before_the_user_is_told() {
    let fixture = Fixture::seven();
    fixture.root().watches([Err(WatchError::PathNotFound)]);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(fixture.root().took(), ["look", "watch"]);
    assert_eq!(fixture.asked(), []);
    assert_eq!(fixture.messages(), []);
    assert!(!fixture.shown().hourly);
    // Only the next look tries again, not a turn for another reason.
    fixture.turn(&mut watch, SECOND, wish(1, None));
    assert_eq!(fixture.root().took(), ["list"]);
    fixture.turn(&mut watch, LOOK, nothing());
    assert_eq!(fixture.root().took(), ["look", "watch"]);
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    assert_eq!(fixture.messages(), [Message::NotWatched(SEVEN)]);
    assert!(fixture.shown().hourly);
}

#[test]
fn a_folder_that_is_found_at_the_second_try_is_not_told() {
    let fixture = Fixture::seven();
    let not_found = Err(WatchError::PathNotFound);
    fixture
        .root()
        .watches([not_found.clone(), Ok(()), not_found, Ok(())]);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.turn(&mut watch, LOOK, nothing());
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    // After a watcher that was made, the first failure counts as the first again.
    let rewatch = WatchWork {
        rewatch: true,
        ..nothing()
    };
    fixture.turn(&mut watch, LOOK + SECOND, rewatch);
    assert_eq!(fixture.messages(), []);
    assert!(!fixture.shown().hourly);
}

#[test]
fn a_source_that_is_back_while_scanned_every_hour_is_scanned_at_once() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root().looks([seen(5), gone(), seen(5)]);
    fixture
        .root()
        .watches([Ok(()), Err(WatchError::PathNotFound)]);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.turn(&mut watch, SECOND, ended());
    fixture.asked();
    fixture.turn(&mut watch, LOOK, nothing());
    fixture.turn(&mut watch, LOOK * 2 + SECOND, nothing());
    // The next try is only in an hour, so the scan does not wait for it.
    assert_eq!(fixture.asked(), [back(SEVEN)]);
}

#[test]
fn a_listing_has_only_the_folders() {
    let fixture = Fixture::seven();
    let root = MemorySource::new().with_dir(
        None,
        vec![
            folder_entry(".hidden"),
            folder_entry("@eaDir"),
            folder_entry("Films"),
            folder_entry("Shows"),
            file_entry(HARBOUR.0, 1),
        ],
    );
    fixture
        .root()
        .set(root.with_dir(Some("Shows"), vec![folder_entry("Season 1")]));
    // The user left one out: the page shows it, with its switch.
    let left_out = SourceFolder {
        path: VPath::new(SEVEN, "Films").unwrap(),
        included: false,
        favourite: false,
    };
    let mut changed = source(SEVEN);
    changed.folders = vec![left_out];
    fixture.workers.set_sources(vec![changed], fixture.start);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, wish(4, None));
    // The list comes before the watcher, because a page waits for it.
    assert_eq!(fixture.root().took(), ["look", "list", "watch"]);
    let listing = fixture.take().listing.unwrap();
    let paths = |folders: &[VPath]| -> Vec<String> {
        folders
            .iter()
            .map(|folder| folder.path().to_owned())
            .collect()
    };
    assert_eq!(listing.visit, 4);
    assert_eq!(paths(&listing.folders), ["Films", "Shows"]);
    fixture.turn(&mut watch, SECOND, wish(5, Some("Shows")));
    let listing = fixture.take().listing.unwrap();
    assert_eq!(listing.visit, 5);
    assert_eq!(paths(&listing.folders), ["Shows/Season 1"]);
}

#[test]
fn a_listing_that_fails_or_is_of_a_source_that_is_away_sends_nothing() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root().looks([seen(5), gone()]);
    let mut watch = fixture.watch(SEVEN);
    // Nothing is in memory, so the listing fails.
    fixture.turn(&mut watch, Duration::ZERO, wish(4, None));
    assert_eq!(fixture.root().took(), ["look", "list", "watch"]);
    assert!(fixture.take().listing.is_none());
    fixture.turn(&mut watch, LOOK, wish(5, None));
    assert_eq!(fixture.root().took(), ["look"]);
    assert!(fixture.take().listing.is_none());
}

#[test]
fn nothing_is_sent_for_a_source_that_was_removed() {
    let fixture = Fixture::seven();
    fixture.root().set(holding(&[]));
    fixture.root().watches([Err(WatchError::WatchLimitReached)]);
    let workers = Arc::downgrade(&fixture.workers);
    fixture.root().on_listing(move |_| {
        workers
            .upgrade()
            .unwrap()
            .set_sources(Vec::new(), Instant::now());
    });
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, wish(4, None));
    let updates = fixture.take();
    assert!(updates.listing.is_none());
    assert_eq!(updates.messages, []);
    // A source that is gone is not told about, whatever happens to its watcher.
    watch.turn(ended());
    assert_eq!(fixture.messages(), []);

    // Removed while the watcher is made: no toast about it.
    let fixture = Fixture::seven();
    fixture.root().watches([Err(WatchError::WatchLimitReached)]);
    let workers = Arc::downgrade(&fixture.workers);
    fixture.root().on_watch(move || {
        workers
            .upgrade()
            .unwrap()
            .set_sources(Vec::new(), Instant::now());
    });
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(fixture.root().took(), ["look", "watch"]);
    assert_eq!(fixture.messages(), []);
}

#[test]
fn a_thread_that_ends_takes_back_what_it_asked_for() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.workers.inbox(SEVEN).unwrap().stop();
    fixture.root().took();
    // A look would be due.
    *lock(&fixture.passed) = LOOK;
    // On a thread of its own: a loop that does not end must fail the test.
    let (done, over) = mpsc::channel();
    thread::spawn(move || {
        watch.run();
        done.send(()).ok();
    });
    over.recv_timeout(LIMIT).unwrap();
    // It was stopped before its first turn: the watcher goes, and nothing else happens.
    assert_eq!(fixture.root().took(), ["dropped"]);
    assert_eq!(fixture.asked(), []);
}

#[test]
fn the_interface_hears_that_a_source_went_away() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root().looks([seen(5), gone()]);
    let mut watch = fixture.watch(SEVEN);
    let state = |fixture: &Fixture| fixture.take().sources.unwrap().sources[0].state;
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(state(&fixture), SourceState::Connected);
    fixture.turn(&mut watch, LOOK, nothing());
    assert_eq!(state(&fixture), SourceState::Away);
}

/// Waits until the test lets it go on, after it has said that it is there.
fn gate() -> (impl FnMut() + Send, Receiver<()>, mpsc::Sender<()>) {
    let (entered, inside) = mpsc::channel();
    let (gate, shut) = mpsc::channel::<()>();
    let call = move || {
        entered.send(()).ok();
        shut.recv_timeout(LIMIT).ok();
    };
    (call, inside, gate)
}

#[test]
fn a_hanging_look_blocks_no_other_source() {
    let fixture = Fixture::new(&[SEVEN, THREE]);
    for root in fixture.roots.values() {
        root.looks([seen(5)]);
    }
    let (hang, inside, open_gate) = gate();
    fixture.root().on_look(hang);
    let mut seven = fixture.watch(SEVEN);
    let (done, over) = mpsc::channel();
    thread::spawn(move || {
        seven.turn(nothing());
        done.send(()).ok();
    });
    inside.recv_timeout(LIMIT).unwrap();
    let mut three = fixture.watch(THREE);
    fixture.turn(&mut three, Duration::ZERO, nothing());
    assert_eq!(fixture.asked(), [back(THREE)]);
    fixture.workers.publish(fixture.start + LONGEST_LOOK);
    let states: Vec<SourceState> = fixture
        .take()
        .sources
        .unwrap()
        .sources
        .iter()
        .map(|one| one.state)
        .collect();
    assert_eq!(states, [SourceState::Away, SourceState::Connected]);
    open_gate.send(()).unwrap();
    over.recv_timeout(LIMIT).unwrap();
}

#[test]
fn a_slow_look_leaves_time_for_the_scans_of_its_source() {
    let fixture = Fixture::seven();
    let passed = Arc::clone(&fixture.passed);
    fixture
        .root()
        .on_look(move || *lock(&passed) += LOOK + SECOND);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    // The next one counts from the end of this one, so the source is not held again at once.
    assert_eq!(watch.until(), fixture.start + LOOK + SECOND + LOOK);
}

#[test]
fn a_lost_change_is_found_after_six_hours() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    fixture.root().took();
    for round in 1..3 {
        fixture.turn(&mut watch, before(SCAN * round), nothing());
        assert_eq!(fixture.asked(), [], "round {round}");
        assert_eq!(fixture.root().took(), ["look"], "round {round}");
        fixture.turn(&mut watch, SCAN * round, nothing());
        assert_eq!(fixture.asked(), [whole(SEVEN)], "round {round}");
        // A new watcher each time: one can die without saying so.
        assert_eq!(fixture.root().took(), ["dropped", "watch"], "round {round}");
    }
}

fn error() -> WatchWork {
    WatchWork {
        error: true,
        ..nothing()
    }
}

#[test]
fn an_error_of_the_watcher_brings_the_scan_by_time_forward() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    fixture.root().took();
    fixture.turn(&mut watch, SECOND, error());
    assert_eq!(fixture.root().took(), [""; 0]);
    assert_eq!(fixture.asked(), []);
    assert!(!fixture.shown().hourly);
    assert_eq!(fixture.messages(), []);
    fixture.turn(&mut watch, before(HOUR + SECOND), nothing());
    assert_eq!(fixture.root().took(), ["look"]);
    assert_eq!(fixture.asked(), []);
    fixture.turn(&mut watch, HOUR + SECOND, nothing());
    assert_eq!(fixture.root().took(), ["dropped", "watch"]);
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
    // A scan that is due sooner than in an hour stays where it is.
    let due = HOUR + SECOND + SCAN;
    fixture.turn(&mut watch, before(due), error());
    assert_eq!(fixture.asked(), []);
    fixture.turn(&mut watch, due, nothing());
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
}

#[test]
fn a_new_watcher_and_a_scan_by_time_in_one_turn_are_one() {
    let fixture = Fixture::seven();
    fixture
        .root()
        .watches([Ok(()), Err(WatchError::WatchLimitReached)]);
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    fixture.root().took();
    let rewatch = WatchWork {
        rewatch: true,
        ..nothing()
    };
    fixture.turn(&mut watch, SCAN, rewatch);
    assert_eq!(fixture.root().took(), ["look", "dropped", "watch"]);
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    // The scan by time is done, so nothing is left that is due at once.
    fixture.turn(&mut watch, SCAN + SECOND, nothing());
    assert_eq!(fixture.root().took(), [""; 0]);
    assert_eq!(fixture.asked(), []);
    fixture.turn(&mut watch, SCAN + HOUR, nothing());
    assert_eq!(fixture.root().took(), ["look", "watch"]);
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
}

#[test]
fn a_request_that_waits_runs_only_once_the_watcher_exists() {
    let fixture = Fixture::seven();
    // Asked for while the source was not looked at yet.
    fixture
        .workers
        .scans
        .ask(SEVEN, WatchAction::FullRescan, true);
    let during = Arc::new(Mutex::new(Vec::new()));
    let (workers, noted) = (Arc::downgrade(&fixture.workers), Arc::clone(&during));
    let start = fixture.start;
    // What `koma-scan` does when it wakes in the middle of the turn.
    fixture.root().on_watch(move || {
        let workers = workers.upgrade().unwrap();
        let state = lock(&workers.states).state(SEVEN, start);
        let taken = workers.scans.take(false, &[SEVEN]).is_some();
        lock(&noted).push((state, taken));
    });
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(*lock(&during), [(SourceState::Connected, false)]);
    // One scan for the wish and for the return.
    let task = ScanTask::Scan {
        source: SEVEN,
        action: WatchAction::FullRescan,
        by_user: true,
        back: true,
    };
    assert_eq!(fixture.asked(), [task]);
}

#[test]
fn a_source_that_cannot_be_reached_is_logged_when_it_goes() {
    let fixture = Fixture::new(&[SEVEN]);
    fixture.root().looks([seen(5), gone(), gone()]);
    let mut watch = fixture.watch(SEVEN);
    let ((), written) = logged(|| fixture.turn(&mut watch, Duration::ZERO, nothing()));
    assert!(!written.contains("cannot reach a source"), "{written}");
    let ((), written) = logged(|| fixture.turn(&mut watch, LOOK, nothing()));
    assert!(written.contains("cannot reach a source"), "{written}");
    assert!(written.contains("source=7"), "{written}");
    assert!(written.contains("not found"), "{written}");
    // Not at every look.
    let ((), written) = logged(|| fixture.turn(&mut watch, LOOK * 2, nothing()));
    assert!(!written.contains("cannot reach a source"), "{written}");
}

#[test]
fn a_listing_that_fails_is_logged_without_the_folder() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    let ((), written) = logged(|| fixture.turn(&mut watch, SECOND, wish(4, Some("Hidden name"))));
    assert!(written.contains("cannot list a folder"), "{written}");
    assert!(written.contains("source=7"), "{written}");
    assert!(written.contains("not found"), "{written}");
    assert!(!written.contains("Hidden name"), "{written}");
}

#[test]
fn a_look_that_is_asked_for_is_made_at_once() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.root().took();
    let look = WatchWork {
        look: true,
        ..nothing()
    };
    fixture.turn(&mut watch, SECOND, look);
    assert_eq!(fixture.root().took(), ["look"]);
}

/// The state of source 7 just before and at `limit` after the start.
fn around(fixture: &Fixture, limit: Duration) -> [SourceState; 2] {
    let states = lock(&fixture.workers.states);
    [
        states.state(SEVEN, fixture.start + before(limit)),
        states.state(SEVEN, fixture.start + limit),
    ]
}

#[test]
fn a_listing_or_a_watcher_that_hangs_makes_the_source_away() {
    for (hangs_in_list, limit) in [(true, LONGEST_LISTING), (false, LONGEST_WATCH)] {
        let fixture = Fixture::seven();
        let (mut hang, inside, open_gate) = gate();
        if hangs_in_list {
            fixture.root().on_listing(move |_| hang());
        } else {
            fixture.root().on_watch(hang);
        }
        let mut watch = fixture.watch(SEVEN);
        let (done, over) = mpsc::channel();
        thread::spawn(move || {
            watch.turn(wish(4, None));
            done.send(watch).ok();
        });
        inside.recv_timeout(LIMIT).unwrap();
        assert_eq!(
            around(&fixture, limit),
            [SourceState::Connected, SourceState::Away]
        );
        open_gate.send(()).unwrap();
        over.recv_timeout(LIMIT).unwrap();
        // Once the call has come back, the source is as the look found it.
        assert_eq!(around(&fixture, limit), [SourceState::Connected; 2]);
    }
}

#[test]
fn what_the_watcher_reports_is_asked_for() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    fixture.asked();
    let action = WatchAction::ScanFolders(vec![VPath::new(SEVEN, "Shows").unwrap()]);
    let scan = WatchWork {
        scan: Some(action.clone()),
        ..nothing()
    };
    fixture.turn(&mut watch, SECOND, scan);
    let task = ScanTask::Scan {
        source: SEVEN,
        action,
        by_user: false,
        back: false,
    };
    assert_eq!(fixture.asked(), [task]);
}

#[test]
fn a_quiet_minute_has_few_wake_ups() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    let mut wake_ups = Vec::new();
    for _ in 0..100 {
        let next = watch.until() - fixture.start;
        if next > Duration::from_mins(1) {
            break;
        }
        wake_ups.push(next);
        fixture.turn(&mut watch, next, nothing());
    }
    // At most five are allowed.
    assert_eq!(wake_ups, [LOOK, LOOK * 2]);
}

#[test]
fn the_thread_wakes_for_a_scan_that_comes_before_the_next_look() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    watch.next_look = fixture.start + LOOK;
    watch.next_scan = fixture.start + SECOND;
    assert_eq!(watch.until(), fixture.start + SECOND);
}

#[test]
fn a_turn_that_panics_does_not_end_the_thread_and_is_not_repeated_at_once() {
    let fixture = Fixture::seven();
    fixture.root().on_look(|| panic!("a look that panics"));
    let mut watch = fixture.watch(SEVEN);
    let ((), written) = logged(|| watch.turn_caught(nothing()));
    assert!(written.contains("gave up a turn"), "{written}");
    assert!(written.contains("source=7"), "{written}");
    // The turn that panicked does not hold the scans of its source.
    fixture
        .workers
        .scans
        .ask(SEVEN, WatchAction::FullRescan, false);
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
    // The call that panicked does not count as one that hangs.
    let later = fixture.start + LONGEST_LOOK;
    assert_eq!(
        lock(&fixture.workers.states).state(SEVEN, later),
        SourceState::Checking
    );
    fixture.root().took();
    fixture.turn(&mut watch, SECOND, nothing());
    assert_eq!(fixture.root().took(), [""; 0]);
    fixture.turn(&mut watch, LOOK, nothing());
    assert_eq!(fixture.root().took(), ["look", "watch"]);
    assert_eq!(fixture.shown().scan, ScanNow::No);
    assert_eq!(fixture.asked(), [back(SEVEN)]);
}

/// Source 7 with its threads. `koma-scan` is refused, so that the requests stay where the test can see them.
struct Threads {
    workers: Arc<Workers>,
    databases: Arc<Databases>,
    /// Last, so that the files are closed before it goes.
    _folder: TempDir,
}

impl Threads {
    fn new(make_root: SourceMaker, outbox: Outbox) -> Threads {
        let folder = tempfile::tempdir().unwrap();
        let databases = open(folder.path());
        let workers = workers_over(make_root, outbox);
        workers.set_writers(refusing(usize::MAX, Arc::default()));
        workers.set_sources(vec![source(SEVEN)], Instant::now());
        workers.first_frame_drawn(true);
        Threads {
            workers,
            databases,
            _folder: folder,
        }
    }

    fn start(&self) {
        self.workers.start_threads(&self.databases);
    }
}

/// A group whose first `times` starts the system refuses; `tries` counts all of them.
fn refusing(times: usize, tries: Arc<AtomicUsize>) -> ThreadGroup {
    ThreadGroup::new(Box::new(move |name, run| {
        if tries.fetch_add(1, Ordering::Relaxed) < times {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        thread::Builder::new().name(name).spawn(run)
    }))
}

/// A root that says when it is watched.
fn telling_root() -> (Arc<FakeRoot>, Receiver<()>) {
    let root = Arc::new(FakeRoot::default());
    root.looks([seen(5)]);
    let (watched, watching) = mpsc::channel();
    root.on_watch(move || {
        watched.send(()).ok();
    });
    (root, watching)
}

fn only(root: &Arc<FakeRoot>) -> SourceMaker {
    let root = Arc::clone(root);
    Box::new(move |_| Arc::clone(&root) as Arc<dyn SourceRoot>)
}

/// The thread may still be in its first turn when the wish comes; that a wish wakes one that sleeps is tested with
/// `WatchInbox` in `koma-library`.
#[test]
fn a_listing_comes_during_a_quiet_wait() {
    let (root, watching) = telling_root();
    root.set(MemorySource::new().with_dir(None, vec![folder_entry("Shows")]));
    let (wake, woken) = mpsc::channel();
    let outbox = Outbox::new(move || {
        wake.send(()).ok();
    });
    let threads = Threads::new(only(&root), outbox);
    threads.start();
    watching.recv_timeout(LIMIT).unwrap();
    threads.workers.list(
        SEVEN,
        ListWish {
            visit: 4,
            folder: None,
        },
    );
    // The first wake-ups are of the states.
    let listing = (0..10).find_map(|_| {
        woken.recv_timeout(LIMIT).unwrap();
        threads.workers.outbox.take().listing
    });
    assert_eq!(listing.unwrap().visit, 4);
    threads.workers.stop();
    assert!(threads.workers.join_watchers(LIMIT));
}

#[test]
fn a_removed_source_stops_its_thread() {
    let (root, watching) = telling_root();
    let (dropped, gone) = mpsc::channel();
    root.tell_when_dropped(dropped);
    let root = Mutex::new(Some(root));
    let threads = Threads::new(
        Box::new(move |_| lock(&root).take().unwrap() as Arc<dyn SourceRoot>),
        Outbox::new(|| {}),
    );
    threads.start();
    watching.recv_timeout(LIMIT).unwrap();
    assert!(gone.try_recv().is_err());
    threads.workers.set_sources(Vec::new(), Instant::now());
    gone.recv_timeout(LIMIT).unwrap();
    // Only the clean-up is left of what it asked for.
    assert_eq!(asked(&threads.workers), [ScanTask::CleanUp]);
    threads.workers.stop();
    assert!(threads.workers.join_watchers(LIMIT));
}

#[test]
fn a_watch_thread_that_hangs_does_not() {
    let root = Arc::new(FakeRoot::default());
    let (hang, inside, open_gate) = gate();
    root.on_look(hang);
    let threads = Threads::new(only(&root), Outbox::new(|| {}));
    threads.start();
    inside.recv_timeout(LIMIT).unwrap();
    let Threads {
        workers,
        databases,
        _folder,
    } = threads;
    workers.stop();
    let outcome = StartupOutcome::Opened(Box::new(Opened {
        databases,
        restored: None,
    }));
    let mut watchers = None;
    let (joined, outcome) = join_workers(
        Duration::ZERO,
        |_| (true, Some(outcome)),
        |limit| workers.join_writers(limit),
        |_| true,
        |limit| watchers = Some(workers.join_watchers(limit)),
    );
    assert_eq!(watchers, Some(false));
    // The run ends normally: the thread that hangs holds no databases.
    let (databases, ended) = settle(joined, outcome);
    assert!(databases.is_some());
    assert_eq!(ended.unwrap(), Ended::Normally);
    open_gate.send(()).unwrap();
}

#[test]
fn a_refused_watch_thread_is_started_by_the_next_step() {
    let (root, watching) = telling_root();
    let threads = Threads::new(only(&root), Outbox::new(|| {}));
    let tries = Arc::new(AtomicUsize::new(0));
    threads
        .workers
        .set_watchers(refusing(2, Arc::clone(&tries)));
    let ((), written) = logged(|| threads.start());
    assert!(written.contains("cannot start a thread"), "{written}");
    assert!(written.contains("koma-watch-7"), "{written}");
    assert!(written.contains("WouldBlock"), "{written}");
    // Each step tries again, and the log is not filled by it.
    let ((), written) = logged(|| threads.start());
    assert!(!written.contains("koma-watch-7"), "{written}");
    threads.start();
    watching.recv_timeout(LIMIT).unwrap();
    // A thread that runs is not started twice.
    threads.start();
    assert_eq!(tries.load(Ordering::Relaxed), 3);
    threads.workers.stop();
    assert!(threads.workers.join_watchers(LIMIT));
}

#[test]
fn timed_scan_and_renewal_wait_for_playback() {
    let fixture = Fixture::seven();
    let mut watch = fixture.watch(SEVEN);
    fixture.turn(&mut watch, Duration::ZERO, nothing());
    assert_eq!(fixture.asked(), [back(SEVEN)]);
    assert_eq!(fixture.root().took(), ["look", "watch"]);
    assert_eq!(watch.until(), fixture.start + LOOK);

    // At the 6-hour mark while playing, neither timed scan nor watcher renewal runs,
    // and `until` returns `next_look` rather than the past `next_scan`.
    fixture.workers.set_playing(true);
    fixture.root().looks([seen(5)]);
    fixture.turn(&mut watch, SCAN, nothing());
    assert_eq!(fixture.asked(), []);
    assert_eq!(fixture.root().took(), ["look"]);
    assert_eq!(watch.until(), fixture.start + SCAN + LOOK);

    // Once playback ends, `until` selects `next_scan` and the turn renews and scans.
    fixture.workers.set_playing(false);
    assert_eq!(watch.until(), fixture.start + SCAN);
    fixture.turn(&mut watch, SCAN + SECOND, nothing());
    assert_eq!(fixture.root().took(), ["dropped", "watch"]);
    assert_eq!(fixture.asked(), [whole(SEVEN)]);
}
