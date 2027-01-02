//! A fake of the system's services, which tells the test each call.

use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use koma_platform::{MediaControlsError, NowPlaying, PlaybackStatus, SleepError};

use super::*;
use crate::logging::tests::logged;

/// How long a test waits for what has to happen.
const LIMIT: Duration = Duration::from_secs(10);
const NOTHING: [&str; 0] = [];

/// What the system does not give.
#[derive(Clone, Copy, Default)]
struct Refusals {
    connect: Option<MediaControlsError>,
    show: Option<MediaControlsError>,
    status: Option<MediaControlsError>,
    position: Option<MediaControlsError>,
    sleep: Option<SleepError>,
    /// The first call that starts with this panics, once.
    panic: Option<&'static str>,
}

struct Fake {
    calls: Sender<String>,
    refusals: Arc<Mutex<Refusals>>,
    /// `connect` returns when this gives something or is closed.
    hold: Option<Receiver<()>>,
}

impl Fake {
    fn tell(&self, call: String) {
        let panics = lock(&self.refusals)
            .panic
            .take_if(|start| call.starts_with(*start))
            .is_some();
        self.calls.send(call).ok();
        assert!(!panics, "the port panics");
    }

    fn refusals(&self) -> Refusals {
        *lock(&self.refusals)
    }
}

impl MediaPort for Fake {
    fn connect(&mut self) -> Result<(), MediaControlsError> {
        self.tell("connect".to_owned());
        if let Some(hold) = &self.hold {
            hold.recv().ok();
        }
        self.refusals().connect.map_or(Ok(()), Err)
    }

    fn show(&mut self, now: &NowPlaying) -> Result<(), MediaControlsError> {
        self.tell(format!("show {}", now.title.as_deref().unwrap_or("-")));
        self.refusals().show.map_or(Ok(()), Err)
    }

    fn status(&mut self, status: PlaybackStatus) -> Result<(), MediaControlsError> {
        self.tell(format!("status {status:?}"));
        self.refusals().status.map_or(Ok(()), Err)
    }

    fn position(&mut self, position: Duration) -> Result<(), MediaControlsError> {
        self.tell(format!("position {}", position.as_secs()));
        self.refusals().position.map_or(Ok(()), Err)
    }

    fn stay_awake(&mut self, awake: bool) -> Result<(), SleepError> {
        self.tell(format!("awake {awake}"));
        self.refusals().sleep.map_or(Ok(()), Err)
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let thread = thread::current();
        let name = thread.name().unwrap_or_default();
        // Only the thread of the program is to let go of it.
        let on_media = if name == "koma-media" { name } else { "a test" };
        self.tell(format!("dropped on {on_media}"));
    }
}

/// A fake, what it was asked, and what it is to refuse.
fn fake() -> (Fake, Receiver<String>, Arc<Mutex<Refusals>>) {
    let (calls, called) = mpsc::channel();
    let refusals = Arc::new(Mutex::new(Refusals::default()));
    let fake = Fake {
        calls,
        refusals: Arc::clone(&refusals),
        hold: None,
    };
    (fake, called, refusals)
}

/// What the thread does, without the thread.
struct Told {
    teller: Teller,
    calls: Receiver<String>,
    refusals: Arc<Mutex<Refusals>>,
    log: String,
}

impl Told {
    fn new() -> Self {
        let (port, calls, refusals) = fake();
        let teller = Teller::new(Box::new(port));
        Self {
            teller,
            calls,
            refusals,
            log: String::new(),
        }
    }

    /// Tells under a log, also where no test reads it: tracing can leave out for good a line that a thread without a
    /// subscriber reaches first, and the tests run side by side.
    fn tell(&mut self, state: MediaState) -> Vec<String> {
        let ((), log) = logged(|| self.teller.tell(state));
        self.log.push_str(&log);
        self.calls.try_iter().collect()
    }

    fn refuse(&self, change: impl FnOnce(&mut Refusals)) {
        change(&mut lock(&self.refusals));
    }
}

/// The film `title`, playing at this second.
fn playing(title: &str, second: u64) -> MediaState {
    MediaState {
        now: Some(NowPlaying {
            title: Some(title.to_owned()),
            ..NowPlaying::default()
        }),
        status: PlaybackStatus::Playing,
        position: Duration::from_secs(second),
        awake: true,
    }
}

fn paused(title: &str, second: u64) -> MediaState {
    MediaState {
        status: PlaybackStatus::Paused,
        awake: false,
        ..playing(title, second)
    }
}

fn all_of_a(second: u64) -> [String; 5] {
    let position = format!("position {second}");
    [
        "awake true",
        "connect",
        "show A",
        "status Playing",
        &position,
    ]
    .map(str::to_owned)
}

#[test]
fn nothing_connects_before_the_first_film() {
    let mut told = Told::new();
    assert_eq!(told.tell(MediaState::default()), NOTHING);
    assert_eq!(told.tell(playing("A", 0)), all_of_a(0));
}

#[test]
fn only_what_changed_is_told() {
    let mut told = Told::new();
    told.tell(playing("A", 0));
    assert_eq!(told.tell(playing("A", 0)), NOTHING);
    assert_eq!(told.tell(playing("A", 1)), ["position 1"]);
    let calls = told.tell(paused("A", 1));
    assert_eq!(calls, ["awake false", "status Paused"]);
    // Another film that is paused asks for no sleep inhibition.
    assert_eq!(told.tell(paused("B", 1)), ["show B"]);
}

#[test]
fn sleep_is_let_go_when_paused_and_at_the_end() {
    let mut told = Told::new();
    told.tell(playing("A", 0));
    assert_eq!(told.tell(paused("A", 0))[0], "awake false");
    assert_eq!(told.tell(playing("A", 0))[0], "awake true");
    // Another film that plays asks again, also without a pause in between.
    assert_eq!(told.tell(playing("B", 0)), ["awake true", "show B"]);
    let calls = told.tell(MediaState::default());
    assert_eq!(calls, ["awake false", "show -", "status Stopped"]);
}

#[test]
fn a_refused_service_is_tried_again_with_the_next_film() {
    let mut told = Told::new();
    told.refuse(|it| {
        it.connect = Some(MediaControlsError::Unavailable);
        it.sleep = Some(SleepError::Unavailable);
    });
    assert_eq!(told.tell(playing("A", 0)), ["awake true", "connect"]);
    assert_eq!(told.tell(playing("A", 1)), NOTHING, "not with each state");
    told.refuse(|it| *it = Refusals::default());
    told.tell(MediaState::default());
    assert_eq!(told.tell(playing("A", 0)), all_of_a(0));
}

#[test]
fn a_lost_connection_is_made_again_with_the_next_film() {
    let lost = Some(MediaControlsError::Disconnected);
    let refuse: [fn(&mut Refusals, Option<MediaControlsError>); 3] = [
        |it, error| it.show = error,
        |it, error| it.status = error,
        |it, error| it.position = error,
    ];
    for (done, refuse) in refuse.into_iter().enumerate() {
        let mut told = Told::new();
        told.refuse(|it| refuse(it, lost));
        // What comes after the call that fails is not tried.
        assert_eq!(told.tell(playing("A", 0)), all_of_a(0)[..done + 3]);
        told.refuse(|it| refuse(it, None));
        assert_eq!(told.tell(playing("A", 1)), NOTHING, "not connected");
        // All is told again, also what did not change.
        let calls = told.tell(playing("B", 1));
        let all = [
            "awake true",
            "connect",
            "show B",
            "status Playing",
            "position 1",
        ];
        assert_eq!(calls, all);
    }
}

#[test]
fn a_panic_of_the_port_ends_only_that_state() {
    let calls = ["awake", "connect", "show", "status", "position"];
    for (done, call) in calls.into_iter().enumerate() {
        let mut told = Told::new();
        told.refuse(|it| it.panic = Some(call));
        // What comes after the call that panics is not tried.
        assert_eq!(told.tell(playing("A", 0)), all_of_a(0)[..=done]);
        assert!(told.log.contains("ERROR"), "{call}: {}", told.log);
        let line = "telling the system panicked";
        assert!(told.log.contains(line), "{call}: {}", told.log);
        // Positions come four times a second; each try would panic again.
        assert_eq!(told.tell(playing("A", 1)), NOTHING, "{call}");
        let next = [
            "awake true",
            "connect",
            "show B",
            "status Playing",
            "position 1",
        ];
        assert_eq!(told.tell(playing("B", 1)), next, "{call}");
    }

    let mut told = Told::new();
    told.refuse(|it| it.panic = Some("show"));
    told.tell(playing("Quiet Harbour", 0));
    assert!(!told.log.contains("Quiet Harbour"), "{}", told.log);
}

#[test]
fn a_refusal_is_logged_by_its_kind() {
    let refusal = |connect, sleep| {
        let mut told = Told::new();
        told.refuse(|it| {
            it.connect = Some(connect);
            it.sleep = Some(sleep);
        });
        told.tell(playing("A", 0));
        told.log
    };
    let log = refusal(MediaControlsError::Unsupported, SleepError::Unsupported);
    assert_eq!(log, "", "a system without the services is no news");
    let log = refusal(MediaControlsError::Unavailable, SleepError::Unavailable);
    assert!(log.contains("WARN") && log.contains("Unavailable"), "{log}");
    assert!(log.contains("the media controls failed"), "{log}");
    assert!(log.contains("sleep cannot be prevented"), "{log}");

    let mut told = Told::new();
    told.refuse(|it| it.position = Some(MediaControlsError::Disconnected));
    told.tell(playing("A", 0));
    assert!(told.log.contains("Disconnected"), "{}", told.log);
}

/// The calls of the thread up to `last`.
fn until(calls: &Receiver<String>, last: &str) -> Vec<String> {
    let mut seen = Vec::new();
    while seen.last().is_none_or(|call| call != last) {
        seen.push(calls.recv_timeout(LIMIT).unwrap());
    }
    seen
}

/// Whether the thread has to wait depends on how the threads are run, so the decision is tested without them.
#[test]
fn the_thread_waits_only_while_there_is_nothing_to_do() {
    let mut slot = Slot::default();
    assert!(slot.is_idle());
    slot.state = Some(MediaState::default());
    assert!(!slot.is_idle(), "a state to tell");
    slot.stopped = true;
    assert!(!slot.is_idle(), "the end");
    slot.state = None;
    assert!(!slot.is_idle(), "the end, without a state");
}

#[test]
fn joining_ends_the_thread() {
    let (port, calls, _) = fake();
    let mut media = MediaThread::start(Box::new(port)).unwrap();
    media.set(playing("A", 0));
    assert_eq!(until(&calls, "position 0"), all_of_a(0));
    assert!(media.join_within(LIMIT));
    // It ends only once the port is gone, which the thread itself drops.
    let end: Vec<String> = calls.try_iter().collect();
    assert_eq!(end, ["dropped on koma-media"]);
    assert!(media.join_within(Duration::ZERO), "nothing is left");
}

#[test]
fn a_slow_service_gets_the_newest_state() {
    let (mut port, calls, _) = fake();
    let (release, hold) = mpsc::channel();
    port.hold = Some(hold);
    let mut media = MediaThread::start(Box::new(port)).unwrap();
    media.set(playing("A", 0));
    until(&calls, "connect");
    media.set(playing("A", 1));
    media.set(playing("A", 2));
    release.send(()).unwrap();
    until(&calls, "position 0");
    assert_eq!(calls.recv_timeout(LIMIT).unwrap(), "position 2");
    assert!(media.join_within(LIMIT));
}

#[test]
fn a_hanging_service_does_not_hold_the_end() {
    let (mut port, calls, _) = fake();
    let (release, hold) = mpsc::channel();
    port.hold = Some(hold);
    let mut media = MediaThread::start(Box::new(port)).unwrap();
    media.set(playing("A", 0));
    until(&calls, "connect");
    // A state that still waits at the end is not told.
    media.set(playing("B", 1));
    assert!(!media.join_within(Duration::from_millis(10)));
    drop(release);
    let rest = until(&calls, "dropped on koma-media");
    assert!(!rest.contains(&"show B".to_owned()), "{rest:?}");
}

#[test]
fn a_system_without_threads_is_an_error() {
    let (port, calls, _) = fake();
    let refusing = ThreadGroup::new(Box::new(|_, _| Err(io::Error::other("no thread"))));
    assert!(MediaThread::start_in(refusing, Box::new(port)).is_err());
    // The port is let go at once.
    assert_eq!(calls.try_iter().collect::<Vec<_>>(), ["dropped on a test"]);
}
