use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, SystemTime};

use koma_core::{Interrupt, ItemId, RootLook, SourceState, VPath};
use koma_library::scan_queue::ScanTask;
use koma_library::watch::WatchAction;
use koma_library::watch_plan::SETTLE;
use tempfile::TempDir;

use super::*;
use crate::logging::tests::logged;
use crate::outbox::Message;
use crate::source_root::tests::fake_roots;
use crate::store_thread::{Change, Work};

/// Far more than anything here takes, so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

const SEVEN: SourceId = SourceId(7);
const THREE: SourceId = SourceId(3);
const FIVE: SourceId = SourceId(5);

fn workers_with(outbox: Outbox) -> Arc<Workers> {
    // Nothing here reports damage, so nothing is written there.
    workers_in(outbox, PathBuf::from("no such folder"))
}

fn workers_in(outbox: Outbox, folder: PathBuf) -> Arc<Workers> {
    Arc::new(Workers::new(
        Arc::new(outbox),
        Arc::new(Online::new()),
        folder,
        fake_roots(),
        Times::default(),
        crate::job_thread::tests::fake_parts(),
    ))
}

fn workers() -> Arc<Workers> {
    workers_with(Outbox::new(|| {}))
}

fn databases() -> (Arc<Databases>, TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let databases = Databases::open(folder.path()).ok().unwrap();
    (Arc::new(databases), folder)
}

fn watched(id: SourceId) -> WatchedSource {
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

fn sources(ids: &[SourceId]) -> Vec<WatchedSource> {
    ids.iter().map(|&id| watched(id)).collect()
}

fn add() -> Change {
    Change::AddSource {
        name: "Films".to_owned(),
        root: "/films".to_owned(),
    }
}

fn finish_elsewhere(workers: &Arc<Workers>) -> Receiver<()> {
    let (done, ended) = mpsc::channel();
    let workers = Arc::clone(workers);
    thread::spawn(move || {
        workers.finish_store();
        // Before the answer: a test counts who holds them.
        drop(workers);
        done.send(()).ok();
    });
    ended
}

fn finish(workers: &Arc<Workers>) {
    finish_elsewhere(workers).recv_timeout(LIMIT).unwrap();
}

fn stopped(inbox: &WatchInbox) -> bool {
    inbox.wait(Instant::now()).stop
}

#[test]
fn the_titles_on_screen_reach_koma_jobs() {
    let workers = workers();
    workers.visible(&[ItemId(8), ItemId(3)]);
    assert_eq!(
        workers.jobs.take().visible,
        Some(vec![ItemId(8), ItemId(3)])
    );
}

#[test]
fn nothing_starts_after_stop() {
    let (databases, _folder) = databases();
    let workers = workers();
    workers.stop();
    workers.databases_open(&databases).unwrap();
    assert!(lock(&workers.state).store.is_none());
    workers.store().change(add());
    finish(&workers);
    assert!(databases.user().sources().unwrap().is_empty());
    workers.set_sources(sources(&[SEVEN]), Instant::now());
    assert!(workers.inbox(SEVEN).is_none());

    // And between two readings of the sources.
    let workers = self::workers();
    workers.set_sources(sources(&[SEVEN]), Instant::now());
    let inbox = workers.inbox(SEVEN).unwrap();
    assert!(!stopped(&inbox));
    workers.stop();
    assert!(stopped(&inbox));
    workers.set_sources(sources(&[SEVEN]), Instant::now());
    assert!(workers.inbox(SEVEN).is_none());
}

#[test]
fn stop_with_a_waiting_add_source_ends() {
    let (databases, _folder) = databases();
    let workers = workers();
    // A batch holds the library, so that a first change waits and the second one behind it.
    let (held, holds) = mpsc::channel();
    let (gate, open) = mpsc::channel::<()>();
    let library = Arc::clone(&databases);
    let holder = thread::spawn(move || {
        library
            .write(SystemTime::now(), |_| {
                held.send(()).unwrap();
                open.recv_timeout(LIMIT).ok();
                Ok(())
            })
            .is_ok()
    });
    holds.recv_timeout(LIMIT).unwrap();
    workers.databases_open(&databases).unwrap();
    let (answer, key) = mpsc::channel();
    workers.store().change(Change::Play { item: None, answer });
    workers.store().change(add());
    workers.stop();
    let ended = finish_elsewhere(&workers);
    gate.send(()).unwrap();
    ended.recv_timeout(LIMIT).unwrap();
    assert!(holder.join().unwrap());
    assert_eq!(key.try_recv(), Ok(None));
    assert_eq!(databases.user().sources().unwrap().len(), 1);
    assert!(lock(&workers.state).watched.is_empty());
}

#[test]
fn finish_store_waits_for_the_thread_and_can_be_called_again() {
    let (databases, _folder) = databases();
    let workers = workers();
    // Without a thread there is nothing to wait for.
    finish(&workers);
    let workers = self::workers();
    workers.databases_open(&databases).unwrap();
    finish(&workers);
    // The thread is gone, and with it its hold of the databases.
    assert_eq!(Arc::strong_count(&databases), 1);
    assert_eq!(Arc::strong_count(&workers), 1);
    finish(&workers);
}

#[test]
fn a_second_start_does_nothing() {
    let (databases, _folder) = databases();
    let (other, _other_folder) = self::databases();
    let workers = workers();
    workers.databases_open(&databases).unwrap();
    workers.databases_open(&other).unwrap();
    // No second thread took them.
    assert_eq!(Arc::strong_count(&other), 1);
    finish(&workers);
    assert_eq!(Arc::strong_count(&databases), 1);
}

#[test]
fn finish_store_drops_what_no_thread_will_do() {
    let workers = workers();
    let (answer, key) = mpsc::channel();
    workers.store().change(add());
    workers.store().change(Change::Play { item: None, answer });
    workers.stop();
    let written = logged(|| workers.finish_store()).1;
    // A caller that waits for the key is let go.
    assert_eq!(
        key.recv_timeout(LIMIT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    // How many were lost is told, and nothing of what they hold.
    assert!(written.contains("dropped count=2"), "{written}");
    assert!(!written.contains("Films"), "{written}");
    // With none left there is nothing to tell.
    let written = logged(|| workers.finish_store()).1;
    assert!(!written.contains("dropped"), "{written}");
}

#[test]
fn the_threads_have_their_names() {
    let (on_wake, woken_on) = mpsc::channel();
    let workers = workers_with(Outbox::new(move || {
        on_wake
            .send(thread::current().name().map(str::to_owned))
            .ok();
    }));
    let (databases, _folder) = databases();
    workers.databases_open(&databases).unwrap();
    let name = woken_on.recv_timeout(LIMIT).unwrap();
    workers.stop();
    finish(&workers);
    assert_eq!(name.as_deref(), Some("koma-store"));
}

#[test]
fn the_inboxes_follow_the_sources() {
    let workers = workers();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    let seven = workers.inbox(SEVEN).unwrap();
    let three = workers.inbox(THREE).unwrap();
    assert!(workers.inbox(FIVE).is_none());
    workers.set_sources(sources(&[FIVE, THREE]), Instant::now());
    assert!(stopped(&seven));
    assert!(!stopped(&three));
    assert!(workers.inbox(SEVEN).is_none());
    assert!(Arc::ptr_eq(&workers.inbox(THREE).unwrap(), &three));
    assert!(!stopped(&workers.inbox(FIVE).unwrap()));
}

#[test]
fn new_left_out_folders_reach_the_inboxes_that_stay() {
    let workers = workers();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    let mut three = watched(THREE);
    three.folders = vec![SourceFolder {
        path: VPath::new(THREE, "Out").unwrap(),
        included: false,
        favourite: false,
    }];
    // So long ago that the scan is due at once.
    let changed = Instant::now().checked_sub(SETTLE * 2).unwrap();
    workers.set_sources(vec![watched(SEVEN), three], changed);
    let scan = |id| workers.inbox(id).unwrap().wait(Instant::now()).scan;
    assert_eq!(scan(THREE), Some(WatchAction::FullRescan));
    assert_eq!(scan(SEVEN), None);
}

#[test]
fn a_wish_reaches_the_inbox_of_its_source() {
    let workers = workers();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    let wish = ListWish {
        visit: 5,
        folder: Some(VPath::new(THREE, "Films").unwrap()),
    };
    // Nothing happens for a source that is not watched.
    workers.list(FIVE, wish.clone());
    workers.list(THREE, wish.clone());
    let list = |id| workers.inbox(id).unwrap().wait(Instant::now()).list;
    assert_eq!(list(SEVEN), None);
    assert_eq!(list(THREE), Some(wish));
}

#[test]
fn a_source_with_files_keeps_them() {
    let workers = workers();
    let mut seven = watched(SEVEN);
    seven.has_files = true;
    workers.set_sources(vec![seven, watched(THREE)], Instant::now());
    // A later read that found none does not take that back.
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    let empty = RootLook {
        empty: true,
        device: None,
    };
    let mut states = lock(&workers.states);
    let now = Instant::now();
    for (id, state) in [(SEVEN, SourceState::Empty), (THREE, SourceState::Connected)] {
        states.look_ended(id, Some(empty), now);
        assert_eq!(states.state(id, now), state);
    }
}

#[test]
fn the_states_go_to_the_outbox() {
    let workers = workers();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    workers.publish(Instant::now());
    let states = workers.outbox.take().sources.unwrap();
    let ids: Vec<SourceId> = states.sources.iter().map(|one| one.id).collect();
    assert_eq!(ids, [SEVEN, THREE]);
}

#[test]
fn damage_is_told_once() {
    let folder = tempfile::tempdir().unwrap();
    let mark = folder.path().join("check-databases");
    let workers = workers_in(Outbox::new(|| {}), folder.path().to_path_buf());
    // A folder in the place of the mark, so that it cannot be written.
    fs::create_dir(&mark).unwrap();
    let ((), written) = logged(|| workers.damaged());
    assert!(written.contains("cannot note the damage"), "{written}");
    assert!(
        !written.contains(&folder.path().display().to_string()),
        "{written}"
    );
    assert_eq!(workers.outbox.take().messages, [Message::Damaged]);
    // The next damage writes it, and tells nothing.
    fs::remove_dir(&mark).unwrap();
    let ((), written) = logged(|| workers.damaged());
    assert_eq!(written, "");
    assert!(mark.is_file());
    assert_eq!(workers.outbox.take().messages, []);
    // Once written it is not written again.
    fs::remove_file(&mark).unwrap();
    workers.damaged();
    assert!(!mark.exists());
    assert_eq!(workers.outbox.take().messages, []);
}

#[test]
fn damage_is_told_once_from_several_threads_also_after_stop() {
    let folder = tempfile::tempdir().unwrap();
    let (told, tells) = mpsc::channel();
    let outbox = Outbox::new(move || {
        told.send(()).ok();
    });
    let workers = workers_in(outbox, folder.path().to_path_buf());
    workers.stop();
    let (done, ended) = mpsc::channel();
    for _ in 0..8 {
        let (workers, done) = (Arc::clone(&workers), done.clone());
        thread::spawn(move || {
            workers.damaged();
            done.send(()).ok();
        });
    }
    for _ in 0..8 {
        ended.recv_timeout(LIMIT).unwrap();
    }
    assert_eq!(workers.outbox.take().messages, [Message::Damaged]);
    assert!(folder.path().join("check-databases").is_file());
    // `take` opened the way for another wake-up: none came after the first one.
    assert_eq!(tells.try_iter().count(), 1);
}

#[test]
fn a_check_after_the_first_frame_reports_damage_only() {
    let folder = tempfile::tempdir().unwrap();
    let mark = folder.path().join("check-databases");
    let workers = workers_in(Outbox::new(|| {}), folder.path().to_path_buf());
    workers.first_frame_drawn(true);
    assert!(!mark.exists());
    assert_eq!(workers.outbox.take().messages, []);
    workers.first_frame_drawn(false);
    assert!(mark.is_file());
    assert_eq!(workers.outbox.take().messages, [Message::Damaged]);
}

/// A root for each call, so that a test can tell which one a source has.
fn counted() -> (Arc<Workers>, Arc<AtomicUsize>) {
    let made = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&made);
    let workers = Arc::new(Workers::new(
        Arc::new(Outbox::new(|| {})),
        Arc::new(Online::new()),
        PathBuf::from("no such folder"),
        Box::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            fake_roots()(&watched(SEVEN).source)
        }),
        Times::default(),
        crate::job_thread::tests::fake_parts(),
    ));
    (workers, made)
}

#[test]
fn each_source_gets_a_root_and_keeps_it() {
    let (workers, made) = counted();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    let seven = workers.root(SEVEN).unwrap();
    let three = workers.root(THREE).unwrap();
    assert!(!Arc::ptr_eq(&seven, &three));
    assert!(workers.root(FIVE).is_none());
    workers.set_sources(sources(&[FIVE, SEVEN]), Instant::now());
    assert!(Arc::ptr_eq(&workers.root(SEVEN).unwrap(), &seven));
    assert!(workers.root(THREE).is_none());
    assert!(!Arc::ptr_eq(&workers.root(FIVE).unwrap(), &seven));
    // Made before the lock is taken, for each source that is given.
    assert_eq!(made.load(Ordering::Relaxed), 4);
}

/// What the scan inbox would give now, with all sources usable.
fn taken(workers: &Workers) -> Option<(ScanTask, Interrupt)> {
    workers.scans.take(false, &[SEVEN, THREE, FIVE])
}

#[test]
fn a_removed_source_loses_its_scan_and_the_clean_up_is_asked_for() {
    let workers = workers();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    // The same sources again: nothing to clean up.
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    assert!(taken(&workers).is_none());
    workers.scans.ask(SEVEN, WatchAction::FullRescan, true);
    let (_, running) = taken(&workers).unwrap();
    workers.scans.ask(SEVEN, WatchAction::FullRescan, true);
    workers.set_sources(sources(&[THREE]), Instant::now());
    assert!(running.is_triggered());
    workers.scans.done();
    assert_eq!(
        taken(&workers).map(|(task, _)| task),
        Some(ScanTask::CleanUp)
    );
    // What waited for the removed source is gone.
    assert!(taken(&workers).is_none());
}

#[test]
fn stop_ends_the_scan_that_runs() {
    let workers = workers();
    workers.scans.ask(SEVEN, WatchAction::FullRescan, true);
    let (_, running) = taken(&workers).unwrap();
    workers.stop();
    assert!(running.is_triggered());
    workers.scans.ask(SEVEN, WatchAction::FullRescan, true);
    assert!(taken(&workers).is_none());
}

/// A group with one thread that waits until the test opens its gate.
fn hanging(name: &str) -> (ThreadGroup, mpsc::Sender<()>) {
    let (open, shut) = mpsc::channel::<()>();
    let mut group = ThreadGroup::system();
    group
        .start(
            name.to_owned(),
            Box::new(move || {
                shut.recv_timeout(LIMIT).ok();
            }),
        )
        .unwrap();
    (group, open)
}

#[test]
fn the_writers_and_the_watch_threads_are_waited_for() {
    let workers = workers();
    assert!(workers.join_writers(Duration::ZERO));
    assert!(workers.join_watchers(Duration::ZERO));
    let (writers, open_writer) = hanging("koma-scan");
    let (watchers, open_watcher) = hanging("koma-watch-7");
    lock(&workers.state).writers = Some(writers);
    lock(&workers.state).watchers = Some(watchers);
    let ((), written) = logged(|| assert!(!workers.join_writers(Duration::ZERO)));
    assert!(written.contains("koma-scan"), "{written}");
    let ((), written) = logged(|| assert!(!workers.join_watchers(Duration::ZERO)));
    assert!(written.contains("koma-watch-7"), "{written}");
    // They are taken out, so a second call waits for nothing.
    assert!(workers.join_writers(Duration::ZERO));
    assert!(workers.join_watchers(Duration::ZERO));
    let (writers, open) = hanging("koma-scan");
    lock(&workers.state).writers = Some(writers);
    drop((open, open_writer, open_watcher));
    assert!(workers.join_writers(LIMIT));
}

/// Ends the threads of a test, and fails when they do not end.
fn end(workers: &Workers) {
    workers.stop();
    assert!(workers.join_writers(LIMIT));
}

/// Notes the names of the threads that are started, and can refuse them. Nothing runs.
fn noted_starts(workers: &Workers, refused: usize) -> Receiver<String> {
    let (note, names) = mpsc::channel();
    let left = AtomicUsize::new(refused);
    workers.set_writers(ThreadGroup::new(Box::new(move |name, _| {
        note.send(name).ok();
        if left.load(Ordering::Relaxed) > 0 {
            left.fetch_sub(1, Ordering::Relaxed);
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        thread::Builder::new().spawn(|| {})
    })));
    names
}

fn names(started: &Receiver<String>) -> Vec<String> {
    started.try_iter().collect()
}

#[test]
fn koma_scan_starts_after_the_first_frame_and_once() {
    let (databases, _folder) = databases();
    let workers = workers();
    let started = noted_starts(&workers, 0);
    workers.start_threads(&databases);
    assert_eq!(names(&started), [""; 0]);
    workers.first_frame_drawn(true);
    workers.start_threads(&databases);
    workers.start_threads(&databases);
    assert_eq!(names(&started), ["koma-scan", "koma-jobs", "koma-open"]);
}

#[test]
fn no_thread_starts_after_stop_has_been_asked_for() {
    let (databases, _folder) = databases();
    let workers = workers();
    workers.stop();
    let started = noted_starts(&workers, 0);
    workers.first_frame_drawn(true);
    workers.start_threads(&databases);
    assert_eq!(names(&started), [""; 0]);
    // Nothing kept the databases.
    assert_eq!(Arc::strong_count(&databases), 1);
}

#[test]
fn a_thread_that_the_system_refuses_is_started_at_the_next_try() {
    let (databases, _folder) = databases();
    let workers = workers();
    let started = noted_starts(&workers, 3);
    workers.first_frame_drawn(true);
    let ((), written) = logged(|| workers.start_threads(&databases));
    assert!(written.contains("cannot start a thread"), "{written}");
    assert!(written.contains("koma-scan"), "{written}");
    assert!(written.contains("koma-jobs"), "{written}");
    assert!(written.contains("koma-open"), "{written}");
    assert!(written.contains("WouldBlock"), "{written}");
    // Each step tries again, and the log is not filled by it.
    let ((), written) = logged(|| workers.start_threads(&databases));
    assert!(!written.contains("cannot start a thread"), "{written}");
    workers.start_threads(&databases);
    workers.start_threads(&databases);
    assert_eq!(
        names(&started),
        [
            "koma-scan",
            "koma-jobs",
            "koma-open",
            "koma-scan",
            "koma-jobs",
            "koma-open"
        ]
    );
}

#[test]
fn koma_scan_ends_at_stop_and_lets_the_databases_go() {
    let (databases, _folder) = databases();
    let workers = workers();
    workers.first_frame_drawn(true);
    workers.start_threads(&databases);
    // This one, and those of `koma-scan`, `koma-jobs` and `koma-open`.
    assert_eq!(Arc::strong_count(&databases), 4);
    end(&workers);
    assert_eq!(Arc::strong_count(&databases), 1);
    assert_eq!(Arc::strong_count(&workers), 1);
}

#[test]
fn damage_ends_koma_scan() {
    let folder = tempfile::tempdir().unwrap();
    let (databases, _folder) = databases();
    let workers = workers_in(Outbox::new(|| {}), folder.path().to_path_buf());
    workers.first_frame_drawn(true);
    workers.start_threads(&databases);
    workers.damaged();
    // Without a call to `stop`, `koma-scan` and `koma-jobs` end. `koma-open` goes on, so that films still play.
    let began = Instant::now();
    while Arc::strong_count(&databases) > 2 {
        assert!(began.elapsed() < LIMIT, "a writer did not end");
        thread::yield_now();
    }
    end(&workers);
    assert_eq!(Arc::strong_count(&databases), 1);
}

/// What waits for `koma-scan`, with all sources usable and nothing playing.
fn waiting(workers: &Workers) -> Vec<ScanTask> {
    let mut tasks = Vec::new();
    for _ in 0..5 {
        let Some((task, _)) = taken(workers) else {
            break;
        };
        tasks.push(task);
        workers.scans.done();
    }
    tasks
}

fn wished(source: SourceId) -> ScanTask {
    ScanTask::Scan {
        source,
        action: WatchAction::FullRescan,
        by_user: true,
        back: false,
    }
}

#[test]
fn a_wish_to_scan_counts_for_the_sources_that_are_watched() {
    let workers = workers();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    workers.scan(Some(FIVE));
    assert_eq!(waiting(&workers), []);
    workers.scan(Some(THREE));
    assert_eq!(waiting(&workers), [wished(THREE)]);
    workers.scan(None);
    assert_eq!(waiting(&workers), [wished(SEVEN), wished(THREE)]);
    assert_eq!(workers.outbox.take().messages, []);
}

#[test]
fn a_wish_to_scan_after_damage_is_answered_and_after_stop_is_not() {
    let folder = tempfile::tempdir().unwrap();
    let workers = workers_in(Outbox::new(|| {}), folder.path().to_path_buf());
    workers.set_sources(sources(&[SEVEN]), Instant::now());
    workers.damaged();
    assert_eq!(workers.outbox.take().messages, [Message::Damaged]);
    workers.scan(Some(SEVEN));
    assert_eq!(workers.outbox.take().messages, [Message::Damaged]);
    assert_eq!(waiting(&workers), []);
    workers.stop();
    workers.scan(None);
    assert_eq!(workers.outbox.take().messages, []);
}

#[test]
fn a_look_again_reaches_the_watch_thread_of_the_source() {
    let workers = workers();
    workers.set_sources(sources(&[SEVEN, THREE]), Instant::now());
    workers.look_again(FIVE);
    workers.look_again(THREE);
    let look = |id| workers.inbox(id).unwrap().wait(Instant::now()).look;
    assert!(look(THREE));
    assert!(!look(SEVEN));
}

#[test]
fn the_first_frame_wakes_koma_store() {
    let workers = workers();
    workers.first_frame_drawn(true);
    let began = Instant::now();
    assert!(matches!(workers.store().next(began + LIMIT), Work::Idle));
    assert!(began.elapsed() < LIMIT / 2);
}

#[allow(clippy::unnecessary_wraps)] // matches pick_folder_with's spawner signature
fn run_sync(_name: String, task: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    task();
    Ok(())
}

#[test]
fn pick_folder_posts_chosen_refused_cancelled_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let films = dir.path().join("Films");
    let nested = films.join("Action");
    fs::create_dir_all(&nested).unwrap();
    let workers = workers();
    let stored = fs::canonicalize(&films)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    workers.set_sources(
        vec![WatchedSource {
            source: Source {
                id: SEVEN,
                name: "Films".to_owned(),
                root: stored.clone(),
            },
            folders: Vec::new(),
            has_files: false,
        }],
        Instant::now(),
    );

    // Chosen valid folder (same root is allowed) — exercises the real detached picker thread.
    let chosen_path = films.clone();
    workers.pick_folder("Choose".to_owned(), move |_| Ok(Some(chosen_path)));
    let start = Instant::now();
    while workers.picking.load(Ordering::Acquire) {
        assert!(start.elapsed() < LIMIT, "picking flag never cleared");
        thread::yield_now();
    }
    let updates = workers.outbox.take();
    assert_eq!(
        updates.picked,
        Some(PickedFolder::Chosen {
            path: stored,
            default_name: "Films".to_owned(),
        })
    );
    assert_eq!(updates.messages, []);

    // Refused nested folder.
    workers.pick_folder_with(
        "Choose".to_owned(),
        Box::new(move |_| Ok(Some(nested))),
        run_sync,
    );
    let updates = workers.outbox.take();
    assert_eq!(updates.picked, Some(PickedFolder::Cancelled));
    assert_eq!(
        updates.messages,
        [Message::FolderRefused(new_source::Refused::InsideSource(
            SEVEN
        ))]
    );

    // Cancelled by user.
    workers.pick_folder_with("Choose".to_owned(), Box::new(|_| Ok(None)), run_sync);
    let updates = workers.outbox.take();
    assert_eq!(updates.picked, Some(PickedFolder::Cancelled));
    assert_eq!(updates.messages, []);

    // Portal error.
    workers.pick_folder_with(
        "Choose".to_owned(),
        Box::new(|_| Err(PickError::Unavailable)),
        run_sync,
    );
    let updates = workers.outbox.take();
    assert_eq!(updates.picked, Some(PickedFolder::Cancelled));
    assert_eq!(updates.messages, [Message::CannotPickFolder]);

    // Panic inside picker resets flag and reports error.
    workers.pick_folder_with("Choose".to_owned(), Box::new(|_| panic!("boom")), run_sync);
    let updates = workers.outbox.take();
    assert_eq!(updates.picked, Some(PickedFolder::Cancelled));
    assert_eq!(updates.messages, [Message::CannotPickFolder]);

    // Spawn failure resets flag and reports error.
    let ((), written) = logged(|| {
        workers.pick_folder_with("Choose".to_owned(), Box::new(|_| Ok(None)), |_, _| {
            Err(io::Error::from(io::ErrorKind::WouldBlock))
        });
    });
    assert!(
        written.contains("cannot start the folder picker thread"),
        "{written}"
    );
    let updates = workers.outbox.take();
    assert_eq!(updates.picked, Some(PickedFolder::Cancelled));
    assert_eq!(updates.messages, [Message::CannotPickFolder]);
}

#[test]
fn pick_folder_ignores_duplicate_click_and_stopped_workers() {
    let workers = workers();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let thread_workers = Arc::clone(&workers);
    let handle = thread::spawn(move || {
        thread_workers.pick_folder("Choose".to_owned(), move |_| {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(LIMIT).unwrap();
            Ok(None)
        });
    });
    entered_rx.recv_timeout(LIMIT).unwrap();
    // Second click while open does nothing.
    workers.pick_folder("Choose".to_owned(), |_| {
        panic!("duplicate picker must not spawn");
    });
    release_tx.send(()).unwrap();
    handle.join().unwrap();
    // Wait until detached thread posts Cancelled and clears `picking`.
    let start = Instant::now();
    while workers.picking.load(Ordering::Acquire) {
        assert!(start.elapsed() < LIMIT, "picking flag never cleared");
        thread::yield_now();
    }
    assert_eq!(workers.outbox.take().picked, Some(PickedFolder::Cancelled));

    // After stop, picking is ignored.
    workers.stop();
    workers.pick_folder("Choose".to_owned(), |_| {
        panic!("stopped workers must not spawn picker");
    });
    assert_eq!(workers.outbox.take().picked, None);
}
