use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use super::*;
use crate::logging::tests::logged;

/// Far more than anything here takes, so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

/// What a thread waits at until the test opens it, or drops the sender.
fn gate() -> (Sender<()>, Receiver<()>) {
    mpsc::channel()
}

fn wait_at(gate: Receiver<()>) -> Box<dyn FnOnce() + Send> {
    Box::new(move || {
        gate.recv_timeout(LIMIT).ok();
    })
}

/// `join_within` on a thread of its own, so that a test of broken code ends too.
fn joined(group: ThreadGroup, limit: Duration) -> Receiver<bool> {
    let (done, result) = mpsc::channel();
    thread::spawn(move || {
        done.send(group.join_within(limit)).ok();
    });
    result
}

#[test]
fn threads_that_end_are_joined() {
    let mut group = ThreadGroup::system();
    let (ran, names) = mpsc::channel();
    for name in ["koma-watch-7", "koma-watch-3"] {
        let ran = ran.clone();
        group
            .start(
                name.to_owned(),
                Box::new(move || {
                    ran.send(thread::current().name().map(str::to_owned))
                        .unwrap();
                }),
            )
            .unwrap();
    }
    assert_eq!(joined(group, LIMIT).recv_timeout(LIMIT), Ok(true));
    // Joined, so both have run.
    let mut ran: Vec<Option<String>> = names.try_iter().collect();
    ran.sort();
    assert_eq!(
        ran,
        [
            Some("koma-watch-3".to_owned()),
            Some("koma-watch-7".to_owned())
        ]
    );
}

#[test]
fn a_late_thread_is_logged_by_its_name_and_not_waited_for() {
    let mut group = ThreadGroup::system();
    let (open, shut) = gate();
    group
        .start("koma-watch-7".to_owned(), wait_at(shut))
        .unwrap();
    let (done, ended) = gate();
    group
        .start(
            "koma-watch-3".to_owned(),
            Box::new(move || {
                done.send(()).unwrap();
            }),
        )
        .unwrap();
    ended.recv_timeout(LIMIT).unwrap();
    let began = Instant::now();
    while !group.handles[1].is_finished() {
        assert!(began.elapsed() < LIMIT, "the thread did not end");
        thread::yield_now();
    }
    let (result, written) = logged(|| group.join_within(Duration::from_millis(10)));
    assert!(!result);
    assert!(written.contains("koma-watch-7"), "{written}");
    assert!(!written.contains("koma-watch-3"), "{written}");
    drop(open);
}

#[test]
fn a_thread_counts_as_running_while_what_it_holds_is_dropped() {
    /// Its drop waits, as the last clone of something that closes can.
    struct Slow(Receiver<()>);
    impl Drop for Slow {
        fn drop(&mut self) {
            self.0.recv_timeout(LIMIT).ok();
        }
    }
    let mut group = ThreadGroup::system();
    let (open, shut) = gate();
    let held = Slow(shut);
    group
        .start(
            "koma-scan".to_owned(),
            Box::new(move || {
                let _held = held;
            }),
        )
        .unwrap();
    // A `join` without a limit would follow if the thread counted as ended too early.
    let result = joined(group, Duration::from_millis(10));
    assert_eq!(result.recv_timeout(LIMIT / 2), Ok(false));
    drop(open);
}

#[test]
fn finished_threads_leave_no_handles() {
    let mut group = ThreadGroup::system();
    for number in 0..100 {
        group
            .start(format!("koma-watch-{number}"), Box::new(|| {}))
            .unwrap();
    }
    let began = Instant::now();
    while !group.handles.iter().all(JoinHandle::is_finished) {
        assert!(began.elapsed() < LIMIT, "a thread did not end");
        thread::yield_now();
    }
    let (open, shut) = gate();
    group
        .start("koma-watch-7".to_owned(), wait_at(shut))
        .unwrap();
    assert_eq!(group.handles.len(), 1);
    // A running one is kept.
    group
        .start("koma-watch-3".to_owned(), Box::new(|| {}))
        .unwrap();
    assert_eq!(group.handles.len(), 2);
    drop(open);
    assert_eq!(joined(group, LIMIT).recv_timeout(LIMIT), Ok(true));
}

#[test]
fn a_refused_thread_drops_what_it_would_have_run() {
    let mut group = ThreadGroup::new(Box::new(|_, _| {
        Err(io::Error::from(io::ErrorKind::WouldBlock))
    }));
    let (kept, dropped) = gate();
    let error = group
        .start(
            "koma-scan".to_owned(),
            Box::new(move || {
                kept.send(()).ok();
            }),
        )
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    assert!(group.handles.is_empty());
    assert_eq!(dropped.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    assert_eq!(joined(group, Duration::ZERO).recv_timeout(LIMIT), Ok(true));
}
