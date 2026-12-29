use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use koma_db::Databases;

use crate::startup::Cause;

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
            let databases = Databases::open(&path).unwrap();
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
            let databases = Databases::open(&path).unwrap();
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
