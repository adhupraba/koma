use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use super::*;

/// Far more than anything here takes, so that only broken code reaches it.
const LIMIT: Duration = Duration::from_secs(20);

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
