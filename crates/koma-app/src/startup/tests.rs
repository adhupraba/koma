use std::fs;
use std::io;
use std::sync::Arc;
use std::time::SystemTime;

use koma_db::{DbFile, UserFile};
use koma_platform::InstanceError;
use tempfile::TempDir;

use super::*;
use crate::damage::{Marks, Note};

const USER: DbError = DbError::Damaged(DbFile::User);
const FULL: DbError = DbError::Io(io::ErrorKind::StorageFull);
const BACKUP: Backup = Backup {
    number: 1,
    made: SystemTime::UNIX_EPOCH,
};

fn newer() -> DbError {
    DbError::Newer {
        file: DbFile::User,
        schema: 9,
        koma: "9.0.0".to_owned(),
    }
}

fn steps(events: &[Event]) -> Vec<Step> {
    steps_with(Marks::default(), events).0
}
/// The steps with these marks, and the note that the last event left.
fn steps_with(marks: Marks, events: &[Event]) -> (Vec<Step>, Note) {
    let mut startup = Startup::new(marks);
    let steps = events
        .iter()
        .map(|event| startup.next(event.clone()))
        .collect();
    (steps, startup.note())
}
const CHECK: Marks = Marks {
    check: true,
    rebuilt: false,
};
const CHECK_AGAIN: Marks = Marks {
    check: true,
    rebuilt: true,
};
fn checked(library: Result<(), DbError>, user: Result<(), DbError>) -> Event {
    Event::Checked { library, user }
}
const LIBRARY: DbError = DbError::Damaged(DbFile::Library);
const CANNOT_OPEN: DbError = DbError::Sqlite {
    file: DbFile::Library,
    code: 14,
};
fn looked(missing: bool, backups: usize) -> Event {
    Event::Looked(Ok(UserFile { missing, backups }))
}
fn ask(cause: Cause, can_restore: bool) -> Step {
    Step::Ask(Question { cause, can_restore })
}

#[test]
fn sound_files_open_without_a_question() {
    for start in [looked(false, 0), looked(false, 3), looked(true, 0)] {
        assert_eq!(
            steps(&[start, Event::Opened(Ok(()))]),
            [Step::Open, Step::Run(None)]
        );
    }
}

#[test]
fn a_missing_file_with_backups_is_asked_for_first() {
    let asked = ask(Cause::Missing, true);
    let restored = [
        looked(true, 1),
        Event::Answered(Answer::Restore),
        Event::Restored(Ok(BACKUP)),
        Event::Opened(Ok(())),
    ];
    assert_eq!(
        steps(&restored),
        [
            asked.clone(),
            Step::Restore,
            Step::Open,
            Step::Run(Some(BACKUP))
        ]
    );
    assert_eq!(
        steps(&[looked(true, 1), Event::Answered(Answer::StartEmpty)]),
        [asked.clone(), Step::Open]
    );
    assert_eq!(
        steps(&[looked(true, 1), Event::Answered(Answer::Quit)]),
        [asked, Step::Quit]
    );
}

#[test]
fn a_damaged_file_is_set_aside_only_when_the_user_says_so() {
    for error in [USER, DbError::Foreign(DbFile::User)] {
        let events = [
            looked(false, 0),
            Event::Opened(Err(error)),
            Event::Answered(Answer::Restore),
            Event::Answered(Answer::StartEmpty),
            Event::SetAside(Ok(())),
        ];
        let asked = ask(Cause::Damaged, false);
        assert_eq!(
            steps(&events),
            [Step::Open, asked.clone(), asked, Step::SetAside, Step::Open]
        );
    }
}

/// Both causes, each with backups, up to the answer that asks for a restore.
fn restoring() -> [(Cause, Vec<Event>); 2] {
    let restore = Event::Answered(Answer::Restore);
    [
        (Cause::Missing, vec![looked(true, 2), restore.clone()]),
        (
            Cause::Damaged,
            vec![looked(false, 2), Event::Opened(Err(USER)), restore],
        ),
    ]
}

#[test]
fn backups_that_cannot_be_used_are_not_offered_again() {
    for (cause, start) in restoring() {
        for error in [
            DbError::NoBackup,
            USER,
            DbError::Foreign(DbFile::User),
            newer(),
        ] {
            let events = [start.clone(), vec![Event::Restored(Err(error.clone()))]].concat();
            assert_eq!(steps(&events).last(), Some(&ask(cause, false)), "{error:?}");
        }
    }
}

#[test]
fn a_restore_that_may_work_later_is_offered_again() {
    for (cause, start) in restoring() {
        for error in [
            FULL,
            DbError::Sqlite {
                file: DbFile::User,
                code: 5,
            },
        ] {
            let again = [
                start.clone(),
                vec![
                    Event::Restored(Err(error)),
                    Event::Answered(Answer::Restore),
                    Event::Restored(Ok(BACKUP)),
                    Event::Opened(Ok(())),
                ],
            ]
            .concat();
            assert_eq!(
                steps(&again)[start.len()..],
                [
                    ask(cause, true),
                    Step::Restore,
                    Step::Open,
                    Step::Run(Some(BACKUP))
                ]
            );
        }
    }
}

#[test]
fn starting_empty_after_a_failed_restore_goes_through_set_aside() {
    for (_, start) in restoring() {
        for error in [FULL, DbError::NoBackup] {
            let events = [
                start.clone(),
                vec![
                    Event::Restored(Err(error)),
                    Event::Answered(Answer::StartEmpty),
                    Event::SetAside(Ok(())),
                    Event::Opened(Ok(())),
                ],
            ]
            .concat();
            assert_eq!(
                steps(&events)[start.len() + 1..],
                [Step::SetAside, Step::Open, Step::Run(None)]
            );
        }
    }
}

#[test]
fn a_restored_file_that_is_damaged_is_not_restored_again() {
    for (_, start) in restoring() {
        let events = [
            start.clone(),
            vec![
                Event::Restored(Ok(BACKUP)),
                Event::Opened(Err(USER)),
                Event::Answered(Answer::StartEmpty),
                Event::SetAside(Ok(())),
                Event::Opened(Ok(())),
            ],
        ]
        .concat();
        assert_eq!(
            steps(&events)[start.len()..],
            [
                Step::Open,
                ask(Cause::Damaged, false),
                Step::SetAside,
                Step::Open,
                Step::Run(None)
            ]
        );
    }
}

#[test]
fn an_event_that_no_step_can_cause_ends_in_quit() {
    for event in [Event::Answered(Answer::Restore), Event::Restored(Err(FULL))] {
        assert_eq!(steps(&[event]), [Step::Quit]);
    }
}

#[test]
fn other_errors_end_the_start() {
    assert_eq!(steps(&[Event::Looked(Err(FULL))]), [Step::Fail(FULL)]);
    for error in [FULL, newer(), DbError::Damaged(DbFile::Library)] {
        assert_eq!(
            steps(&[looked(false, 1), Event::Opened(Err(error.clone()))])[1],
            Step::Fail(error)
        );
    }
    let aside = [
        looked(false, 0),
        Event::Opened(Err(USER)),
        Event::Answered(Answer::StartEmpty),
        Event::SetAside(Err(FULL)),
    ];
    assert_eq!(steps(&aside)[3], Step::Fail(FULL));
}

#[test]
fn the_mark_has_the_files_checked_after_the_look() {
    for start in [looked(false, 0), looked(false, 3), looked(true, 0)] {
        assert_eq!(steps_with(CHECK, &[start]), (vec![Step::Check], Note::Keep));
    }
    // A lost file with backups is asked about as ever.
    assert_eq!(
        steps_with(CHECK, &[looked(true, 1)]).0,
        [ask(Cause::Missing, true)]
    );
    let rebuilt = Marks {
        check: false,
        rebuilt: true,
    };
    assert_eq!(steps_with(rebuilt, &[looked(false, 0)]).0, [Step::Open]);
}

#[test]
fn a_damaged_user_file_is_only_asked_about() {
    let foreign = DbError::Foreign(DbFile::User);
    for marks in [CHECK, CHECK_AGAIN] {
        for user in [USER, foreign.clone()] {
            for library in [Ok(()), Err(LIBRARY), Err(CANNOT_OPEN)] {
                for backups in [0, 2] {
                    let checked = checked(library.clone(), Err(user.clone()));
                    let events = [looked(false, backups), checked];
                    let (steps, note) = steps_with(marks, &events);
                    let asked = ask(Cause::Damaged, backups > 0);
                    assert_eq!(steps[1], asked, "{library:?} {user:?}");
                    assert_eq!(note, Note::Remove);
                }
            }
        }
    }
    let answers = [
        (Answer::Restore, Step::Restore),
        (Answer::StartEmpty, Step::SetAside),
        (Answer::Quit, Step::Quit),
    ];
    for (answer, step) in answers {
        let events = [
            looked(false, 1),
            checked(Ok(()), Err(USER)),
            Event::Answered(answer),
        ];
        assert_eq!(steps_with(CHECK, &events).0[2], step);
    }
}

#[test]
fn a_damaged_library_alone_is_set_aside() {
    for marks in [CHECK, CHECK_AGAIN] {
        for user in [Ok(()), Err(FULL)] {
            let events = [looked(false, 1), checked(Err(LIBRARY), user)];
            assert_eq!(
                steps_with(marks, &events),
                (vec![Step::Check, Step::SetLibraryAside], Note::Remove)
            );
        }
    }
}

#[test]
fn a_sound_library_is_set_aside_only_without_the_note() {
    let events = [looked(false, 0), checked(Ok(()), Ok(()))];
    assert_eq!(
        steps_with(CHECK, &events),
        (vec![Step::Check, Step::SetLibraryAside], Note::Write)
    );
    assert_eq!(
        steps_with(CHECK_AGAIN, &events),
        (vec![Step::Check, Step::Open], Note::Keep)
    );
}

#[test]
fn an_error_of_the_check_that_is_no_damage_changes_nothing() {
    // `open` sets a library of something else aside itself.
    let foreign = DbError::Foreign(DbFile::Library);
    for (library, user) in [
        (Err(CANNOT_OPEN), Ok(())),
        (Ok(()), Err(FULL)),
        (Err(foreign), Ok(())),
        (Err(FULL), Err(newer())),
    ] {
        let events = [looked(false, 2), checked(library, user)];
        assert_eq!(
            steps_with(CHECK, &events),
            (vec![Step::Check, Step::Open], Note::Keep)
        );
    }
}

#[test]
fn a_file_of_a_newer_koma_leaves_both_files_to_open() {
    let library = DbError::Newer {
        file: DbFile::Library,
        schema: 9,
        koma: "9.0.0".to_owned(),
    };
    for (library, user) in [
        (Err(library.clone()), Ok(())),
        (Ok(()), Err(newer())),
        // Also beside a damaged one: nothing is set aside or asked before `open` has refused.
        (Err(LIBRARY), Err(newer())),
        (Err(library), Err(USER)),
    ] {
        for marks in [CHECK, CHECK_AGAIN] {
            let events = [looked(false, 2), checked(library.clone(), user.clone())];
            assert_eq!(
                steps_with(marks, &events),
                (vec![Step::Check, Step::Open], Note::Keep),
                "{library:?} {user:?}"
            );
        }
    }
}

#[test]
fn the_start_goes_on_after_the_library_was_set_aside_or_not() {
    let sound = (checked(Ok(()), Ok(())), Note::Write);
    let damaged = (checked(Err(LIBRARY), Ok(())), Note::Remove);
    for (check, note) in [sound, damaged] {
        let done = [
            looked(false, 0),
            check.clone(),
            Event::LibrarySetAside(Ok(())),
        ];
        let (steps, kept) = steps_with(CHECK, &done);
        assert_eq!((&steps[2], kept), (&Step::Open, note));
        // Nothing was rebuilt, so nothing is noted.
        let failed = [looked(false, 0), check, Event::LibrarySetAside(Err(FULL))];
        let (steps, kept) = steps_with(CHECK, &failed);
        assert_eq!((&steps[2], kept), (&Step::Open, Note::Keep));
    }
}

/// A data folder whose `user.db` is marked, with a backup of it.
fn marked() -> (TempDir, DataFolder) {
    let dir = tempfile::tempdir().unwrap();
    let data = DataFolder::take(dir.path()).unwrap();
    let databases = open_databases(&data, &mut |_| unreachable!())
        .unwrap()
        .unwrap()
        .databases;
    databases.user().set_first_start_notice_seen(true).unwrap();
    Arc::into_inner(databases).unwrap().close().unwrap();
    fs::create_dir_all(dir.path().join("backups")).unwrap();
    fs::copy(
        dir.path().join("user.db"),
        dir.path().join("backups/user-1.db"),
    )
    .unwrap();
    (dir, data)
}
fn is_marked(data: &DataFolder) -> bool {
    open_databases(data, &mut |_| unreachable!())
        .unwrap()
        .unwrap()
        .databases
        .user()
        .first_start_notice_seen()
        .unwrap()
}

#[test]
fn a_damaged_file_is_restored() {
    let (dir, data) = marked();
    fs::write(dir.path().join("user.db"), "damaged".repeat(1000)).unwrap();
    let mut asked = Vec::new();
    let opened = open_databases(&data, &mut |question| {
        asked.push(question);
        // A mistake that asks again and again must fail here and not run for ever.
        assert_eq!(asked.len(), 1);
        Answer::Restore
    })
    .unwrap()
    .unwrap();
    assert!(opened.databases.user().first_start_notice_seen().unwrap());
    assert_eq!(opened.restored.unwrap().number, 1);
    assert_eq!(
        asked,
        [Question {
            cause: Cause::Damaged,
            can_restore: true
        }]
    );
    assert!(dir.path().join("user-1.corrupt").exists());
}

#[test]
fn starting_empty_after_a_failed_restore_sets_everything_aside() {
    let (dir, data) = marked();
    fs::remove_file(dir.path().join("user.db")).unwrap();
    // The highest number is taken, so nothing can be set aside and the restore fails with `Io`.
    let in_the_way = dir.path().join("user-4294967295.corrupt");
    fs::write(&in_the_way, "").unwrap();
    let left_over = dir.path().join("user.db.restored");
    let mut asked = Vec::new();
    let opened = open_databases(&data, &mut |question| {
        asked.push(question);
        assert!(asked.len() <= 2);
        if asked.len() == 1 {
            return Answer::Restore;
        }
        fs::remove_file(&in_the_way).unwrap();
        // As after a restore whose last step failed.
        fs::copy(dir.path().join("backups/user-1.db"), &left_over).unwrap();
        Answer::StartEmpty
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        asked,
        [Question {
            cause: Cause::Missing,
            can_restore: true
        }; 2]
    );
    assert!(!opened.databases.user().first_start_notice_seen().unwrap());
    assert!(opened.restored.is_none() && !left_over.exists());
}

#[test]
fn starting_empty_asks_only_once() {
    let (dir, data) = marked();
    fs::remove_file(dir.path().join("user.db")).unwrap();
    let mut asked = 0;
    let opened = open_databases(&data, &mut |_| {
        asked += 1;
        assert_eq!(asked, 1);
        Answer::StartEmpty
    });
    drop(opened.unwrap().unwrap());
    assert!(!is_marked(&data));
}

#[test]
fn quitting_at_the_question_changes_nothing() {
    let (dir, data) = marked();
    fs::remove_file(dir.path().join("user.db")).unwrap();
    for _ in 0..2 {
        let mut asked = 0;
        assert!(
            open_databases(&data, &mut |_| {
                asked += 1;
                assert_eq!(asked, 1);
                Answer::Quit
            })
            .unwrap()
            .is_none()
        );
        assert_eq!(asked, 1, "the question comes again at the next start");
        assert!(!dir.path().join("user.db").exists());
    }
}

#[cfg(unix)]
#[test]
fn the_data_folder_is_only_for_its_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("new").join("data");
    DataFolder::take(&folder).unwrap();
    for made in [&folder, &dir.path().join("new")] {
        let mode = fs::metadata(made).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "{}", made.display());
    }
}

#[test]
fn only_one_process_takes_the_folder_and_debug_hides_it() {
    let dir = tempfile::tempdir().unwrap();
    let data = DataFolder::take(dir.path()).unwrap();
    assert_eq!(data.path(), dir.path());
    assert_eq!(format!("{data:?}"), "DataFolder { .. }");
    assert_eq!(
        DataFolder::take(dir.path()).unwrap_err(),
        InstanceError::AlreadyRunning
    );
    drop(data);
    assert!(DataFolder::take(dir.path()).is_ok());
}

#[test]
fn an_error_of_the_disk_ends_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let data = DataFolder::take(dir.path()).unwrap();
    fs::write(dir.path().join("backups"), "").unwrap();
    let opened = open_databases(&data, &mut |_| unreachable!());
    assert!(matches!(opened, Err(DbError::Io(_))));
    assert!(!dir.path().join("user.db").exists());
}
