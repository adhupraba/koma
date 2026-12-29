use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use koma_artwork::{PictureId, SizeBucket, Wanted};
use koma_core::ItemId;

use crate::artwork::{Artwork, Loaded};
use crate::logging::{self, LogThread};
use crate::online::Online;
use crate::outbox::Outbox;
use crate::startup::{Cause, open_databases_in};
use crate::workers::Workers;

use super::*;

#[test]
fn no_gpu_message_names_each_platform_api_and_links_docs() {
    for (os, api) in [
        ("linux", "Vulkan"),
        ("windows", "Direct3D 12"),
        ("macos", "Metal"),
        ("freebsd", "Vulkan"),
    ] {
        let (title, body) = no_gpu_message(os);
        assert_eq!(title, "Koma cannot start");
        assert!(body.contains(api), "{os}: {body}");
        assert!(body.contains(PLATFORMS_DOC_URL), "{os}: {body}");
    }
}

#[test]
fn question_bridge_answers_sequential_questions() {
    let (asked_tx, asked_rx) = mpsc::channel();
    let bridge = Arc::new(QuestionBridge::new(move |q| {
        let _ = asked_tx.send(q);
    }));
    let worker_bridge = Arc::clone(&bridge);
    let (done_tx, done_rx) = mpsc::channel();
    let worker = thread::spawn(move || {
        let first = worker_bridge.ask(Question {
            cause: Cause::Damaged,
            can_restore: true,
        });
        let second = worker_bridge.ask(Question {
            cause: Cause::Damaged,
            can_restore: false,
        });
        let _ = done_tx.send((first, second));
    });

    assert_eq!(
        asked_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        Question {
            cause: Cause::Damaged,
            can_restore: true,
        }
    );
    bridge.answer(Answer::Restore);
    assert_eq!(
        asked_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        Question {
            cause: Cause::Damaged,
            can_restore: false,
        }
    );
    bridge.answer(Answer::StartEmpty);
    assert_eq!(
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        (Answer::Restore, Answer::StartEmpty)
    );
    worker.join().unwrap();
    // Extra answer with no pending question is a no-op.
    bridge.answer(Answer::Quit);
}

#[test]
fn question_bridge_cancel_unblocks_waiting_and_rejects_future_questions() {
    let (asked_tx, asked_rx) = mpsc::channel();
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_cb = Arc::clone(&calls);
    let bridge = Arc::new(QuestionBridge::new(move |_| {
        calls_cb.fetch_add(1, Ordering::SeqCst);
        let _ = asked_tx.send(());
    }));
    let worker_bridge = Arc::clone(&bridge);
    let worker = thread::spawn(move || {
        worker_bridge.ask(Question {
            cause: Cause::Missing,
            can_restore: true,
        })
    });
    asked_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!bridge.is_cancelled());
    bridge.cancel();
    assert!(bridge.is_cancelled());
    // Calling cancel again with no pending question is a no-op.
    bridge.cancel();
    assert_eq!(worker.join().unwrap(), Answer::Quit);
    assert_eq!(
        bridge.ask(Question {
            cause: Cause::Damaged,
            can_restore: true,
        }),
        Answer::Quit
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn startup_driver_runs_after_first_frame_and_joins_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let ready = Arc::new(AtomicBool::new(false));
    let ready_cb = Arc::clone(&ready);
    let checked = Arc::new(AtomicBool::new(false));
    let checked_cb = Arc::clone(&checked);
    let (ready_tx, ready_rx) = mpsc::channel();

    let mut driver = StartupDriver::start(
        move || {
            let databases = Arc::new(Databases::open(&path).unwrap());
            StartupOutcome::Opened(Box::new(Opened {
                databases,
                restored: None,
            }))
        },
        move |outcome| {
            assert!(matches!(outcome, StartupOutcome::Opened(_)));
            ready_cb.store(true, Ordering::SeqCst);
            let _ = ready_tx.send(());
        },
        move |_opened| {
            checked_cb.store(true, Ordering::SeqCst);
        },
    )
    .unwrap();

    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(ready.load(Ordering::SeqCst));
    assert!(!checked.load(Ordering::SeqCst));
    driver.signal_first_frame();
    // Second signal is a no-op.
    driver.signal_first_frame();
    let (joined, outcome) = driver.join_within(Duration::from_secs(5));
    assert!(joined);
    assert!(checked.load(Ordering::SeqCst));
    assert!(matches!(outcome, Some(StartupOutcome::Opened(_))));
    // Calling join again after already joined returns (true, None).
    assert!(matches!(driver.join_within(Duration::ZERO), (true, None)));
}

#[test]
fn startup_driver_cancel_skips_after_first_frame() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_path_buf();
    let checked = Arc::new(AtomicBool::new(false));
    let checked_cb = Arc::clone(&checked);
    let (ready_tx, ready_rx) = mpsc::channel();

    let mut driver = StartupDriver::start(
        move || {
            let databases = Arc::new(Databases::open(&path).unwrap());
            StartupOutcome::Opened(Box::new(Opened {
                databases,
                restored: None,
            }))
        },
        move |_| {
            let _ = ready_tx.send(());
        },
        move |_| {
            checked_cb.store(true, Ordering::SeqCst);
        },
    )
    .unwrap();

    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (joined, outcome) = driver.join_within(Duration::from_secs(5));
    assert!(joined);
    assert!(!checked.load(Ordering::SeqCst));
    assert!(matches!(outcome, Some(StartupOutcome::Opened(_))));
}

#[test]
fn startup_driver_reports_timeout_and_panic() {
    let (release_tx, release_rx) = mpsc::channel();
    let mut stuck = StartupDriver::start(
        move || {
            let _ = release_rx.recv();
            StartupOutcome::Quit
        },
        |_| {},
        |_| {},
    )
    .unwrap();
    let (joined, outcome) = stuck.join_within(Duration::from_millis(50));
    assert!(!joined);
    assert!(outcome.is_none());
    let _ = release_tx.send(());
    let (joined, outcome) = stuck.join_within(Duration::from_secs(5));
    assert!(joined);
    assert!(matches!(outcome, Some(StartupOutcome::Quit)));

    let mut panicked =
        StartupDriver::start(|| panic!("simulated startup panic"), |_| {}, |_| {}).unwrap();
    let (joined, outcome) = panicked.join_within(Duration::from_secs(5));
    assert!(joined);
    assert!(matches!(outcome, Some(StartupOutcome::Panicked)));
}

/// Longer than any test takes.
const AMPLE: Duration = Duration::from_mins(1);

#[test]
fn late_artwork_keeps_the_outcome() {
    let (joined, outcome) = join_workers(AMPLE, |_| (true, Some(StartupOutcome::Quit)), |_| false);
    assert!(joined);
    assert!(matches!(outcome, Some(StartupOutcome::Quit)));
}

#[test]
fn a_late_start_up_worker_stays_late() {
    let (joined, outcome) = join_workers(AMPLE, |_| (false, None), |_| true);
    assert!(!joined);
    assert!(outcome.is_none());
}

#[test]
fn the_limit_is_shared() {
    let taken = Duration::from_millis(20);
    let mut left = None;
    let _ = join_workers(
        AMPLE,
        |limit| {
            assert_eq!(limit, AMPLE);
            thread::sleep(taken);
            (true, None)
        },
        |limit| {
            left = Some(limit);
            true
        },
    );
    // What the start-up worker took is gone, and only that.
    let left = left.unwrap();
    let most = AMPLE.checked_sub(taken).unwrap();
    assert!(left <= most && left > AMPLE / 2, "{left:?}");

    let mut left = None;
    let _ = join_workers(
        taken / 2,
        |_| {
            thread::sleep(taken);
            (false, None)
        },
        |limit| {
            left = Some(limit);
            true
        },
    );
    assert_eq!(left, Some(Duration::ZERO));
}

/// Far more than anything below takes, so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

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

/// What `run` logs on this thread.
fn logged<T>(run: impl FnOnce() -> T) -> (T, String) {
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 64).unwrap();
    let subscriber = logging::subscriber(log.lines(), tracing::Level::INFO);
    let result = tracing::subscriber::with_default(subscriber, run);
    log.finish();
    let written = String::from_utf8(lock(&text.0).clone()).unwrap();
    (result, written)
}

fn opened_in(folder: &Path) -> Opened {
    open_databases_in(folder, &mut |_| unreachable!())
        .unwrap()
        .unwrap()
}

fn outcome(databases: Arc<Databases>) -> StartupOutcome {
    StartupOutcome::Opened(Box::new(Opened {
        databases,
        restored: None,
    }))
}

fn open(folder: &Path) -> Arc<Databases> {
    Arc::new(Databases::open(folder).unwrap())
}

fn workers() -> Arc<Workers> {
    let outbox = Arc::new(Outbox::new(|| {}));
    Arc::new(Workers::new(outbox, Arc::new(Online::new())))
}

fn error_of(ended: anyhow::Result<Ended>) -> String {
    format!("{:#}", ended.unwrap_err())
}

#[test]
fn opened_databases_are_served_and_are_the_outcome() {
    let folder = tempfile::tempdir().unwrap();
    let opened = opened_in(folder.path());
    let databases = Arc::clone(&opened.databases);
    let mut served = None;
    let outcome = outcome_of(Ok(Some(opened)), |databases| {
        served = Some(Arc::clone(databases));
        Ok(())
    });
    assert!(Arc::ptr_eq(&served.unwrap(), &databases));
    assert!(matches!(
        outcome,
        StartupOutcome::Opened(opened) if Arc::ptr_eq(&opened.databases, &databases)
    ));
}

#[test]
fn without_databases_nothing_is_served() {
    let quit = outcome_of(Ok(None), |_| unreachable!());
    assert!(matches!(quit, StartupOutcome::Quit));
    let (failed, written) = logged(|| outcome_of(Err(DbError::NoBackup), |_| unreachable!()));
    assert!(matches!(failed, StartupOutcome::Failed(DbError::NoBackup)));
    assert!(written.contains("cannot open the databases"), "{written}");
}

#[test]
fn koma_does_not_go_on_without_koma_store() {
    let folder = tempfile::tempdir().unwrap();
    let opened = opened_in(folder.path());
    let databases = Arc::downgrade(&opened.databases);
    let (outcome, written) = logged(|| {
        outcome_of(Ok(Some(opened)), |_| {
            Err(io::Error::from(io::ErrorKind::WouldBlock))
        })
    });
    assert!(matches!(
        outcome,
        StartupOutcome::Failed(DbError::Io(io::ErrorKind::WouldBlock))
    ));
    // They are closed already.
    assert!(databases.upgrade().is_none());
    assert!(written.contains("cannot start koma-store"), "{written}");
    assert!(written.contains("WouldBlock"), "{written}");
    let (databases, ended) = settle(true, Some(outcome));
    assert!(databases.is_none());
    let error = error_of(ended);
    assert!(error.starts_with("cannot open the databases"), "{error}");
}

#[test]
fn the_databases_come_back_to_be_closed() {
    let folder = tempfile::tempdir().unwrap();
    let (databases, ended) = settle(true, Some(outcome(open(folder.path()))));
    assert!(databases.is_some());
    assert_eq!(ended.unwrap(), Ended::Normally);
}

#[test]
fn a_forgotten_clone_is_unjoined() {
    let folder = tempfile::tempdir().unwrap();
    let databases = open(folder.path());
    let kept = Arc::clone(&databases);
    let ((taken, ended), written) = logged(|| settle(true, Some(outcome(databases))));
    assert!(taken.is_none());
    assert_eq!(ended.unwrap(), Ended::Unjoined);
    assert!(written.contains("still holds the databases"), "{written}");
    // They stay open for whoever holds them.
    assert!(kept.user().sources().is_ok());
}

#[test]
fn a_late_worker_leaves_the_run_unjoined() {
    let folder = tempfile::tempdir().unwrap();
    for outcome in [None, Some(outcome(open(folder.path())))] {
        let ((databases, ended), written) = logged(|| settle(false, outcome));
        assert!(databases.is_none());
        assert_eq!(ended.unwrap(), Ended::Unjoined);
        assert!(
            written.contains("a worker did not exit in time"),
            "{written}"
        );
    }
}

#[test]
fn quitting_leaves_nothing_to_close() {
    for outcome in [None, Some(StartupOutcome::Quit)] {
        let (databases, ended) = settle(true, outcome);
        assert!(databases.is_none());
        assert_eq!(ended.unwrap(), Ended::Quit);
    }
}

#[test]
fn a_start_that_went_wrong_is_an_error() {
    let (databases, ended) = settle(true, Some(StartupOutcome::Panicked));
    assert!(databases.is_none());
    assert_eq!(error_of(ended), "database startup worker panicked");
    let (databases, ended) = settle(true, Some(StartupOutcome::Failed(DbError::NoBackup)));
    assert!(databases.is_none());
    assert_eq!(
        error_of(ended),
        format!("cannot open the databases: {}", DbError::NoBackup)
    );
}

/// Runs the end of a run that ended as `ended`, with marks in the log around the stages.
fn end(databases: Option<Databases>, ended: &anyhow::Result<Ended>) -> Vec<&'static str> {
    let ((), written) = logged(|| {
        let clock = || Duration::ZERO;
        let mut shutdown = Shutdown::new(AMPLE, &clock);
        // The stages just after and just before the one of the databases. Steps of one stage run in the order in which
        // they were added, so the later stage is added first and the earlier one last.
        shutdown.on(Stage::Window, |_| tracing::info!("the window goes"));
        end_stages(&mut shutdown, databases, ended, || {
            tracing::info!("the session ends");
        });
        shutdown.on(Stage::Player, |_| tracing::info!("the player goes"));
        assert!(shutdown.run_through(Stage::End).is_empty());
    });
    let marks = [
        "the player goes",
        "databases closed",
        "the window goes",
        "the session ends",
    ];
    written
        .lines()
        .filter_map(|line| marks.into_iter().find(|mark| line.contains(mark)))
        .collect()
}

#[test]
fn the_databases_close_before_the_window_and_the_session() {
    let folder = tempfile::tempdir().unwrap();
    let databases = Databases::open(folder.path()).unwrap();
    assert_eq!(
        end(Some(databases), &Ok(Ended::Normally)),
        [
            "the player goes",
            "databases closed",
            "the window goes",
            "the session ends",
        ]
    );
}

#[test]
fn the_session_ends_unless_a_worker_is_left() {
    let without = ["the player goes", "the window goes"];
    for ended in [Ok(Ended::Quit), Err(anyhow::anyhow!("made up"))] {
        assert_eq!(
            end(None, &ended),
            [without[0], without[1], "the session ends"]
        );
    }
    // The marker stays, so the next start tells that this run was cut short.
    assert_eq!(end(None, &Ok(Ended::Unjoined)), without);
}

#[test]
fn databases_that_open_after_the_stop_are_closed() {
    let folder = tempfile::tempdir().unwrap();
    let workers = workers();
    workers.stop();
    workers.finish_store();
    let opened = opened_in(folder.path());
    let outcome = outcome_of(Ok(Some(opened)), |databases| {
        workers.databases_open(databases)
    });
    let (databases, ended) = settle(true, Some(outcome));
    assert!(databases.is_some());
    assert_eq!(ended.unwrap(), Ended::Normally);
}

#[test]
fn a_late_artwork_worker_holds_no_databases() {
    let folder = tempfile::tempdir().unwrap();
    let workers = workers();
    let opened = opened_in(folder.path());
    let outcome = outcome_of(Ok(Some(opened)), |databases| {
        workers.databases_open(databases)
    });

    let (started, loads) = mpsc::channel();
    let (gate, open) = mpsc::channel::<()>();
    let open = Mutex::new(open);
    // What `wake` and `missing` will reach: the workers, which hold no database.
    let (woken, named) = (Arc::clone(&workers), Arc::clone(&workers));
    let mut artwork: Artwork<(), ()> = Artwork::start(
        move |_, _| {
            started.send(()).ok();
            lock(&open).recv_timeout(LIMIT).ok();
            Loaded::Failed
        },
        move || {
            let _ = woken.store();
        },
        move |_| {
            let _ = named.store();
        },
    )
    .unwrap();
    artwork.want(
        7,
        vec![Wanted {
            id: PictureId::new("poster".into(), SizeBucket::Row, 1.0),
            item: ItemId(3),
        }],
    );
    loads.recv_timeout(LIMIT).unwrap();

    artwork.stop();
    workers.stop();
    workers.finish_store();
    // It still hangs.
    assert!(!artwork.join_within(Duration::ZERO));
    let (databases, ended) = settle(true, Some(outcome));
    assert!(databases.is_some());
    assert_eq!(ended.unwrap(), Ended::Normally);
    gate.send(()).unwrap();
    assert!(artwork.join_within(LIMIT));
}
