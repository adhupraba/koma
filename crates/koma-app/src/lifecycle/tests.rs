use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::SystemTime;

use koma_artwork::{PictureId, SizeBucket, Wanted};
use koma_core::ItemId;

use crate::artwork::{Artwork, Loaded};
use crate::logging::tests::logged;
use crate::online::Online;
use crate::outbox::Outbox;
use crate::source_root::tests::fake_roots;
use crate::startup::{Cause, open_databases_in};
use crate::store_thread::Change;
use crate::workers::{Times, Workers};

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

fn quit(_: Duration) -> (bool, Option<StartupOutcome>) {
    (true, Some(StartupOutcome::Quit))
}

#[test]
fn late_artwork_and_late_watch_threads_keep_the_outcome() {
    let (joined, outcome) = join_workers(AMPLE, quit, |_| true, |_| false, |_| {});
    assert!(joined);
    assert!(matches!(outcome, Some(StartupOutcome::Quit)));
}

#[test]
fn a_late_start_up_worker_or_writer_is_told() {
    let (joined, outcome) = join_workers(AMPLE, |_| (false, None), |_| true, |_| true, |_| {});
    assert!(!joined);
    assert!(outcome.is_none());
    let (joined, outcome) = join_workers(AMPLE, quit, |_| false, |_| true, |_| {});
    assert!(!joined);
    // The outcome is still given.
    assert!(matches!(outcome, Some(StartupOutcome::Quit)));
}

#[test]
fn each_worker_is_joined_in_the_order_of_adr_74_within_one_limit() {
    let taken = Duration::from_millis(20);
    let order = Mutex::new(Vec::new());
    let note = |name: &'static str, left: Duration| {
        lock(&order).push((name, left));
        thread::sleep(taken);
    };
    let _ = join_workers(
        AMPLE,
        |left| {
            note("start-up", left);
            (true, None)
        },
        |left| {
            note("writers", left);
            true
        },
        |left| {
            note("artwork", left);
            true
        },
        |left| note("watchers", left),
    );
    let order = lock(&order).clone();
    let names: Vec<&str> = order.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["start-up", "writers", "artwork", "watchers"]);
    assert_eq!(order[0].1, AMPLE);
    // What the ones before took is gone, and only that.
    for (before, &(name, left)) in (1..).zip(&order[1..]) {
        let most = AMPLE.checked_sub(taken * before).unwrap();
        assert!(left <= most && left > AMPLE / 2, "{name}: {left:?}");
    }
}

#[test]
fn a_limit_that_is_used_up_leaves_nothing() {
    let taken = Duration::from_millis(20);
    let left = Mutex::new(Vec::new());
    let _ = join_workers(
        taken / 2,
        |_| {
            thread::sleep(taken);
            (false, None)
        },
        |limit| {
            lock(&left).push(limit);
            true
        },
        |limit| {
            lock(&left).push(limit);
            true
        },
        |limit| lock(&left).push(limit),
    );
    assert_eq!(*lock(&left), [Duration::ZERO; 3]);
}

/// Far more than anything below takes, so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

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
    // Nothing here reports damage, so nothing is written there.
    let folder = "no such folder".into();
    Arc::new(Workers::new(
        outbox,
        Arc::new(Online::new()),
        folder,
        fake_roots(),
        Times::default(),
        crate::job_thread::tests::fake_parts(),
    ))
}

fn error_of(ended: anyhow::Result<Ended>) -> String {
    format!("{:#}", ended.unwrap_err())
}

#[test]
fn opened_databases_are_served_and_are_the_outcome() {
    let folder = tempfile::tempdir().unwrap();
    let opened = opened_in(folder.path());
    let databases = Arc::clone(&opened.databases);
    let served = Mutex::new(None);
    let outcome = outcome_of(Ok(Some(opened)), &|databases| {
        *lock(&served) = Some(Arc::clone(databases));
        Ok(())
    });
    assert!(Arc::ptr_eq(&lock(&served).take().unwrap(), &databases));
    assert!(matches!(
        outcome,
        StartupOutcome::Opened(opened) if Arc::ptr_eq(&opened.databases, &databases)
    ));
}

#[test]
fn without_databases_nothing_is_served() {
    let quit = outcome_of(Ok(None), &|_| unreachable!());
    assert!(matches!(quit, StartupOutcome::Quit));
    let (failed, written) = logged(|| outcome_of(Err(DbError::NoBackup), &|_| unreachable!()));
    assert!(matches!(failed, StartupOutcome::Failed(DbError::NoBackup)));
    assert!(written.contains("cannot open the databases"), "{written}");
}

#[test]
fn koma_does_not_go_on_without_koma_store() {
    let folder = tempfile::tempdir().unwrap();
    let opened = opened_in(folder.path());
    let databases = Arc::downgrade(&opened.databases);
    let (outcome, written) = logged(|| {
        outcome_of(Ok(Some(opened)), &|_| {
            Err(io::Error::from(io::ErrorKind::WouldBlock))
        })
    });
    assert!(matches!(
        outcome,
        StartupOutcome::NoStore(io::ErrorKind::WouldBlock)
    ));
    // They are closed already.
    assert!(databases.upgrade().is_none());
    assert!(written.contains("cannot start koma-store"), "{written}");
    assert!(written.contains("WouldBlock"), "{written}");
    let (databases, ended) = settle(true, Some(outcome));
    assert!(databases.is_none());
    // No file failed, so the line for the terminal names none.
    assert_eq!(
        error_of(ended),
        format!(
            "cannot start the thread koma-store: {}",
            io::ErrorKind::WouldBlock
        )
    );
    assert!(!written.contains("cannot open the databases"), "{written}");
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

/// Runs the end with `databases`, with marks in the log around the stages.
fn end(databases: Option<Databases>) -> Vec<&'static str> {
    let ((), written) = logged(|| {
        let clock = || Duration::ZERO;
        let mut shutdown = Shutdown::new(AMPLE, &clock);
        // The stages just after and just before the one of the databases. Steps of one stage run in the order in which
        // they were added, so the later stage is added first and the earlier one last.
        shutdown.on(Stage::Window, |_| tracing::info!("the window goes"));
        close_databases(&mut shutdown, databases);
        shutdown.on(Stage::Player, |_| tracing::info!("the player goes"));
        assert!(shutdown.run_through(Stage::End).is_empty());
    });
    let marks = ["the player goes", "databases closed", "the window goes"];
    written
        .lines()
        .filter_map(|line| marks.into_iter().find(|mark| line.contains(mark)))
        .collect()
}

#[test]
fn the_databases_close_between_the_player_and_the_window() {
    let folder = tempfile::tempdir().unwrap();
    let databases = Databases::open(folder.path()).unwrap();
    assert_eq!(
        end(Some(databases)),
        ["the player goes", "databases closed", "the window goes"]
    );
    // Without databases there is nothing to close.
    assert_eq!(end(None), ["the player goes", "the window goes"]);
}

#[test]
fn a_worker_that_is_left_counts_before_an_error_of_the_window() {
    let failed = || Err(anyhow::anyhow!("cannot run the main window"));
    let (ended, written) = logged(|| ended_with(failed(), Ok(Ended::Unjoined)));
    assert_eq!(ended.unwrap(), Ended::Unjoined);
    // That the loop failed is not lost, but its text can hold a path.
    assert!(written.contains("the event loop failed"), "{written}");
    assert!(!written.contains("main window"), "{written}");
    let (ended, written) = logged(|| ended_with(Ok(()), Ok(Ended::Unjoined)));
    assert_eq!(ended.unwrap(), Ended::Unjoined);
    assert!(!written.contains("event loop"), "{written}");
    let ended = ended_with(failed(), Ok(Ended::Normally));
    assert_eq!(error_of(ended), "cannot run the main window");
    let ended = ended_with(failed(), Err(anyhow::anyhow!("another")));
    assert_eq!(error_of(ended), "cannot run the main window");
    let ended = ended_with(Ok(()), Ok(Ended::Quit));
    assert_eq!(ended.unwrap(), Ended::Quit);
    let ended = ended_with(Ok(()), Err(anyhow::anyhow!("another")));
    assert_eq!(error_of(ended), "another");
}

#[test]
fn databases_that_open_after_the_stop_are_closed() {
    let folder = tempfile::tempdir().unwrap();
    let workers = workers();
    workers.stop();
    workers.finish_store();
    let opened = opened_in(folder.path());
    let outcome = outcome_of(Ok(Some(opened)), &|databases| {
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
    let outcome = outcome_of(Ok(Some(opened)), &|databases| {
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

fn asked() -> Question {
    Question {
        cause: Cause::Damaged,
        can_restore: false,
    }
}

#[test]
fn a_panic_after_the_first_frame_keeps_the_databases() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_path_buf();
    let (ran, checked) = mpsc::channel();
    let mut driver = StartupDriver::start(
        move || outcome(open(&path)),
        |_| {},
        move |_| {
            ran.send(()).ok();
            panic!("simulated panic after the first frame");
        },
    )
    .unwrap();
    driver.signal_first_frame();
    checked.recv_timeout(LIMIT).unwrap();
    let (joined, outcome) = driver.join_within(LIMIT);
    let (databases, ended) = settle(joined, outcome);
    assert!(databases.is_some());
    assert_eq!(ended.unwrap(), Ended::Normally);
}

#[test]
fn a_panic_while_opening_is_told_at_once() {
    let (ready, told) = mpsc::channel();
    let mut driver = StartupDriver::start(
        || panic!("simulated startup panic"),
        move |outcome| {
            ready.send(matches!(outcome, StartupOutcome::Panicked)).ok();
        },
        |_| {},
    )
    .unwrap();
    // Without this the splash would stay until the user closes the window.
    assert_eq!(told.recv_timeout(LIMIT), Ok(true));
    let (joined, outcome) = driver.join_within(LIMIT);
    assert!(joined);
    assert!(matches!(outcome, Some(StartupOutcome::Panicked)));
}

#[test]
fn a_worker_that_dies_without_an_outcome_has_panicked() {
    let mut driver = StartupDriver::start(
        || StartupOutcome::Quit,
        |_| panic!("simulated panic when told"),
        |_| {},
    )
    .unwrap();
    let (joined, outcome) = driver.join_within(LIMIT);
    assert!(joined);
    assert!(matches!(outcome, Some(StartupOutcome::Panicked)));
}

/// A start as the program makes it: it opens the databases in `folder` and starts `koma-store`.
fn start_in(folder: &Path, workers: &Arc<Workers>) -> StartupDriver {
    let path = folder.to_path_buf();
    let workers = Arc::clone(workers);
    let (ready, told) = mpsc::channel();
    let driver = StartupDriver::start(
        move || {
            outcome_of(Ok(Some(opened_in(&path))), &|databases| {
                workers.databases_open(databases)
            })
        },
        move |_| {
            ready.send(()).ok();
        },
        |_| {},
    )
    .unwrap();
    told.recv_timeout(LIMIT).unwrap();
    driver
}

fn add_films() -> Change {
    Change::AddSource {
        name: "Films".to_owned(),
        root: "/films".to_owned(),
    }
}

#[test]
fn quitting_at_the_question_ends_the_start_up_worker() {
    let (asks, waiting) = mpsc::channel();
    let question = Arc::new(QuestionBridge::new(move |_| {
        asks.send(()).ok();
    }));
    let asking = Arc::clone(&question);
    let mut driver = StartupDriver::start(
        move || match asking.ask(asked()) {
            Answer::Quit => StartupOutcome::Quit,
            Answer::Restore | Answer::StartEmpty => StartupOutcome::Panicked,
        },
        |_| {},
        |_| {},
    )
    .unwrap();
    waiting.recv_timeout(LIMIT).unwrap();
    let (joined, outcome) = end_workers(&workers(), &question, &mut driver, |_| true);
    assert!(joined);
    assert!(matches!(outcome, Some(StartupOutcome::Quit)));
}

#[test]
fn the_end_saves_what_waits_and_closes_the_databases() {
    let folder = tempfile::tempdir().unwrap();
    let workers = workers();
    let mut driver = start_in(folder.path(), &workers);
    workers.store().change(add_films());
    let question = QuestionBridge::new(|_| {});
    let (joined, outcome) = end_workers(&workers, &question, &mut driver, |_| true);
    let (databases, ended) = settle(joined, outcome);
    assert_eq!(ended.unwrap(), Ended::Normally);
    assert_eq!(databases.unwrap().user().sources().unwrap().len(), 1);
}

#[test]
fn nothing_starts_after_the_end() {
    let folder = tempfile::tempdir().unwrap();
    let workers = workers();
    let mut driver = start_in(folder.path(), &workers);
    let question = QuestionBridge::new(|_| {});
    end_workers(&workers, &question, &mut driver, |_| true);
    let other_folder = tempfile::tempdir().unwrap();
    let other = open(other_folder.path());
    workers.databases_open(&other).unwrap();
    assert_eq!(Arc::strong_count(&other), 1);
}

/// Holds the library of `databases` on a thread of its own until the gate opens. The thread says whether it opened in
/// time.
fn hold_library(databases: &Arc<Databases>) -> (mpsc::Sender<()>, thread::JoinHandle<bool>) {
    let (held, holds) = mpsc::channel();
    let (gate, shut) = mpsc::channel::<()>();
    let library = Arc::clone(databases);
    let holder = thread::spawn(move || {
        let mut opened_in_time = false;
        library
            .write(SystemTime::now(), |_| {
                held.send(()).unwrap();
                opened_in_time = shut.recv_timeout(LIMIT).is_ok();
                Ok(())
            })
            .unwrap();
        opened_in_time
    });
    holds.recv_timeout(LIMIT).unwrap();
    (gate, holder)
}

#[test]
fn a_late_start_up_starts_no_thread_while_the_store_ends() {
    let folder = tempfile::tempdir().unwrap();
    let databases = open(folder.path());
    let workers = workers();
    workers.databases_open(&databases).unwrap();
    // `koma-store` is busy with a change while it is told to end.
    let (gate, holder) = hold_library(&databases);
    let (answer, key) = mpsc::channel();
    workers.store().change(Change::Play { item: None, answer });

    // A start-up worker is late: it has its databases only when the store is told to end. These have a source and a
    // busy library, so a thread that took them in spite of the end would still hold them below.
    let other_folder = tempfile::tempdir().unwrap();
    let other = open(other_folder.path());
    other.user().add_source("Films", "/films").unwrap();
    let (release, busy) = hold_library(&other);
    let question = Arc::new(QuestionBridge::new(|_| {}));
    let (asking, late, theirs) = (
        Arc::clone(&question),
        Arc::clone(&workers),
        Arc::clone(&other),
    );
    let mut driver = StartupDriver::start(
        move || {
            let _ = asking.ask(asked());
            let began = Instant::now();
            while !late.store().finishing() && began.elapsed() < LIMIT {
                thread::yield_now();
            }
            late.databases_open(&theirs).unwrap();
            gate.send(()).ok();
            StartupOutcome::Quit
        },
        |_| {},
        |_| {},
    )
    .unwrap();
    let (joined, _) = end_workers(&workers, &question, &mut driver, |_| true);
    assert!(joined);
    assert!(holder.join().unwrap());
    assert_eq!(key.try_recv(), Ok(None));
    // Only the test and the one who holds the library have them: no thread took them.
    assert_eq!(Arc::strong_count(&other), 2);
    release.send(()).unwrap();
    assert!(busy.join().unwrap());
}
