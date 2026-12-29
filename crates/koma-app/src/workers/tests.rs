use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, SystemTime};

use koma_core::{RootLook, SourceState, VPath};
use koma_library::watch::WatchAction;
use koma_library::watch_plan::SETTLE;
use tempfile::TempDir;

use super::*;
use crate::logging::{self, LogThread};
use crate::store_thread::Change;

/// Far more than anything here takes, so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

const SEVEN: SourceId = SourceId(7);
const THREE: SourceId = SourceId(3);
const FIVE: SourceId = SourceId(5);

fn workers_with(outbox: Outbox) -> Arc<Workers> {
    Arc::new(Workers::new(Arc::new(outbox), Arc::new(Online::new())))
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

/// What a log thread writes, kept for the test.
#[derive(Clone, Default)]
struct Text(Arc<Mutex<Vec<u8>>>);

impl Write for Text {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        lock(&self.0).extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What `finish_store` logs, called on this thread.
fn finish_logged(workers: &Workers) -> String {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 64).unwrap();
    let subscriber = logging::subscriber(log.lines(), tracing::Level::INFO);
    tracing::subscriber::with_default(subscriber, || workers.finish_store());
    log.finish();
    String::from_utf8(lock(&text.0).clone()).unwrap()
}

#[test]
fn finish_store_drops_what_no_thread_will_do() {
    let workers = workers();
    let (answer, key) = mpsc::channel();
    workers.store().change(add());
    workers.store().change(Change::Play { item: None, answer });
    workers.stop();
    let written = finish_logged(&workers);
    // A caller that waits for the key is let go.
    assert_eq!(
        key.recv_timeout(LIMIT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    // How many were lost is told, and nothing of what they hold.
    assert!(written.contains("dropped count=2"), "{written}");
    assert!(!written.contains("Films"), "{written}");
    // With none left there is nothing to tell.
    let written = finish_logged(&workers);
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
