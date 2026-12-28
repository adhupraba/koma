use std::cell::{Cell, RefCell};
use std::sync::mpsc::{RecvTimeoutError, channel};

use super::*;

#[test]
fn stages_run_in_their_order_and_get_the_time_that_is_left() {
    let now = Cell::new(Duration::from_secs(100));
    let seen = RefCell::new(Vec::new());
    let clock = || now.get();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    let mut add = |stage, name: &'static str, takes| {
        let (now, seen) = (&now, &seen);
        shutdown.on(stage, move |left: Duration| {
            seen.borrow_mut().push((name, left.as_millis()));
            now.set(now.get() + Duration::from_millis(takes));
        });
    };
    add(Stage::End, "lock", 0);
    add(Stage::Player, "player", 2_100);
    add(Stage::Workers, "jobs", 300);
    add(Stage::Pictures, "renderer", 0);
    add(Stage::Workers, "scan", 200);
    add(Stage::Databases, "databases", 900);
    assert_eq!(shutdown.run_through(Stage::End), []);
    let expected = [
        ("jobs", 3_000),
        ("scan", 2_700),
        ("renderer", 2_500),
        ("player", 2_500),
        ("databases", 400),
        ("lock", 0),
    ];
    assert_eq!(*seen.borrow(), expected);
}

#[test]
fn a_close_request_runs_the_first_stages_and_the_rest_follows_once() {
    let now = Cell::new(Duration::ZERO);
    let seen = RefCell::new(Vec::new());
    let clock = || now.get();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    for stage in [
        Stage::Player,
        Stage::Commands,
        Stage::Pictures,
        Stage::Workers,
    ] {
        let seen = &seen;
        shutdown.on(stage, move |left: Duration| {
            seen.borrow_mut().push((stage, left.as_secs()));
        });
    }
    now.set(Duration::from_secs(50)); // the clock of the shutdown begins with its first stage
    shutdown.run_through(Stage::Workers);
    assert_eq!(*seen.borrow(), [(Stage::Commands, 3), (Stage::Workers, 3)]);
    now.set(Duration::from_secs(51));
    shutdown.run_through(Stage::Workers);
    shutdown.run_through(Stage::End);
    assert_eq!(
        seen.borrow()[2..],
        [(Stage::Pictures, 2), (Stage::Player, 2)]
    );
}

#[test]
fn the_renderer_goes_before_the_player_and_the_lock_last() {
    use Stage::{Commands, Databases, End, Pictures, Playback, Player, Window, Workers};
    let mut stages = [
        End, Window, Databases, Player, Pictures, Workers, Playback, Commands,
    ];
    stages.sort();
    assert_eq!(
        stages,
        [
            Commands, Playback, Workers, Pictures, Player, Databases, Window, End
        ]
    );
}

#[test]
fn a_panic_in_a_stage_does_not_stop_the_rest() {
    let ran = Cell::new(false);
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &|| Duration::ZERO);
    shutdown.on(Stage::Player, |_| panic!("made up"));
    shutdown.on(Stage::Player, |_| panic!("made up too"));
    shutdown.on(Stage::Databases, |_| ran.set(true));
    assert_eq!(shutdown.run_through(Stage::End), [Stage::Player]);
    assert!(ran.get());
}

#[test]
fn a_watchdog_waits_for_its_limit() {
    let (tell, told) = channel();
    start_watchdog(Duration::from_hours(1), move || tell.send(()).unwrap()).unwrap();
    // Waits a little, so that one that does not wait for its limit is seen.
    let early = told.recv_timeout(Duration::from_millis(200));
    assert_eq!(early, Err(RecvTimeoutError::Timeout));
}

#[test]
fn an_expired_watchdog_calls_its_function() {
    let (tell, told) = channel();
    start_watchdog(Duration::ZERO, move || tell.send(()).unwrap()).unwrap();
    told.recv().unwrap();
}
