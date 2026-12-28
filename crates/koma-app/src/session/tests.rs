use std::fs;

use super::*;

const CLEAN: Previous = Previous {
    failed_starts: 0,
    cut_short: false,
};

#[test]
fn an_orderly_end_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (session, previous) = Session::begin(dir.path());
    assert_eq!(previous, CLEAN);
    session.started();
    session.end();
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(Session::begin(dir.path()).1, CLEAN);
}

#[test]
fn starts_that_fail_in_a_row_are_counted() {
    let dir = tempfile::tempdir().unwrap();
    let begin = || Session::begin(dir.path()).1;
    let failed = |failed_starts| Previous {
        failed_starts,
        cut_short: true,
    };
    assert_eq!([begin(), begin(), begin()], [CLEAN, failed(1), failed(2)]);
    assert_eq!(
        [CLEAN, failed(1), failed(2), failed(3)].map(Previous::offer_safe_mode),
        [false, false, true, true]
    );
}

#[test]
fn a_crash_after_the_start_ends_the_row() {
    let dir = tempfile::tempdir().unwrap();
    drop(Session::begin(dir.path()));
    Session::begin(dir.path()).0.started();
    assert_eq!(
        Session::begin(dir.path()).1,
        Previous {
            failed_starts: 0,
            cut_short: true
        }
    );
}

#[test]
fn unknown_content_is_no_failed_start() {
    for content in ["", "starting", "starting x", "starting -1", "other"] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("session"), content).unwrap();
        assert_eq!(
            Session::begin(dir.path()).1,
            Previous {
                failed_starts: 0,
                cut_short: true
            },
            "{content}"
        );
    }
}

#[test]
fn a_marker_that_cannot_be_read_is_one_that_was_left() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("session")).unwrap();
    let (session, previous) = Session::begin(dir.path());
    assert_eq!(
        previous,
        Previous {
            failed_starts: 0,
            cut_short: true
        }
    );
    session.started();
    session.end();
}

#[test]
fn a_marker_that_cannot_be_written_stops_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (session, previous) = Session::begin(&dir.path().join("missing"));
    assert_eq!(previous, CLEAN);
    session.started();
    session.end();
}
