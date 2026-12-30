use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use koma_core::{FileStat, VPath};
use koma_db::{Databases, LibraryState, check_files};
use tempfile::TempDir;

use super::*;
use crate::logging::tests::logged;
use crate::startup::{Answer, Cause, Opened, Question, open_databases_in};

const PAGE: usize = 4096;
/// Enough files and sources for each database to have pages that opening it does not read.
const FILES: usize = 300;
/// Few, with long names: each source is saved on its own and put on the disk, which is slow on some systems.
const SOURCES: usize = 12;

/// A closed data folder with sources in `user.db` and files in `library.db`.
fn filled() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let databases = Databases::open(dir.path()).ok().unwrap();
    let name = "Films ".repeat(200);
    for number in 0..SOURCES {
        let root = format!("/media/{}", SOURCES - number);
        databases.user().add_source(&name, &root).unwrap();
    }
    databases
        .write(SystemTime::now(), |batch| {
            let source = databases.user().sources()?[0].id;
            for number in 0..FILES {
                let path = VPath::new(source, format!("{number}.mkv")).unwrap();
                let stat = FileStat {
                    size: 1,
                    modified: UNIX_EPOCH,
                };
                batch.save_file(&path, stat)?;
            }
            Ok(())
        })
        .unwrap();
    databases.close().unwrap();
    dir
}

/// Overwrites one page of a closed database: the last one that the check notices.
fn break_page(folder: &Path, file: DbFile) {
    let path = folder.join(file.name());
    let sound = fs::read(&path).unwrap();
    for page in (1..sound.len() / PAGE).rev() {
        let mut bytes = sound.clone();
        bytes[page * PAGE..(page + 1) * PAGE].fill(0xFF);
        fs::write(&path, bytes).unwrap();
        if check_files(folder).contains(&(file, Err(DbError::Damaged(file)))) {
            return;
        }
    }
    panic!("no page of {file} is noticed");
}

/// Opening alone does not notice what is broken deep inside a file.
fn assert_opens_as_it_is(folder: &Path) {
    let databases = Databases::open(folder).ok().unwrap();
    assert_eq!(databases.library_state(), LibraryState::Kept);
    databases.close().unwrap();
}

/// Starts, and answers every question with `answer`. Gives what was asked.
fn start(folder: &Path, answer: Answer) -> (Option<Opened>, Vec<Question>) {
    let mut asked = Vec::new();
    let opened = open_databases_in(folder, &mut |question| {
        asked.push(question);
        // A mistake that asks again and again must fail here and not run for ever.
        assert!(asked.len() < 3);
        answer
    })
    .unwrap();
    (opened, asked)
}

/// Starts where nothing may be asked, and closes what was opened.
fn start_unasked(folder: &Path) {
    let (opened, asked) = start(folder, Answer::Quit);
    assert_eq!(asked, []);
    assert!(opened.is_some());
}

fn there(folder: &Path, name: &str) -> bool {
    folder.join(name).exists()
}

/// The names in `folder` that end in `.corrupt`.
fn set_aside_files(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".corrupt"))
        .collect();
    names.sort_unstable();
    names
}

fn bytes(folder: &Path, name: &str) -> Vec<u8> {
    fs::read(folder.join(name)).unwrap()
}

fn all_sound(folder: &Path) -> bool {
    check_files(folder)
        .iter()
        .all(|(_, checked)| checked.is_ok())
}

fn damaged_question(can_restore: bool) -> Question {
    Question {
        cause: Cause::Damaged,
        can_restore,
    }
}

fn backed_up(folder: &Path) -> PathBuf {
    let backup = folder.join("backups/user-1.db");
    fs::create_dir_all(folder.join("backups")).unwrap();
    fs::copy(folder.join("user.db"), &backup).unwrap();
    backup
}

#[test]
fn deep_damage_is_repaired_at_the_next_start() {
    // The library alone: replaced without a question, and the user's data stays.
    let dir = filled();
    let folder = dir.path();
    break_page(folder, DbFile::Library);
    assert_opens_as_it_is(folder);
    let user = bytes(folder, "user.db");
    mark_damaged(folder).unwrap();
    start_unasked(folder);
    assert_eq!(set_aside_files(folder), ["library-1.corrupt"]);
    assert_eq!(bytes(folder, "user.db"), user);
    assert!(all_sound(folder));
    assert!(!there(folder, CHECK) && !there(folder, REBUILT));

    // Both files: one question, about the user's data.
    let dir = filled();
    let folder = dir.path();
    break_page(folder, DbFile::Library);
    break_page(folder, DbFile::User);
    assert_opens_as_it_is(folder);
    mark_damaged(folder).unwrap();
    let (opened, asked) = start(folder, Answer::StartEmpty);
    assert_eq!(asked, [damaged_question(false)]);
    let databases = opened.unwrap().databases;
    assert_eq!(databases.user().sources().unwrap(), []);
    assert_eq!(databases.library_state(), LibraryState::OtherUser);
    drop(databases);
    assert_eq!(set_aside_files(folder), ["user-1.corrupt"]);
    assert!(all_sound(folder));
    assert!(!there(folder, CHECK));
}

#[test]
fn a_damaged_user_file_is_asked_about_first() {
    let dir = filled();
    let folder = dir.path();
    break_page(folder, DbFile::Library);
    break_page(folder, DbFile::User);
    mark_damaged(folder).unwrap();
    let library = bytes(folder, "library.db");
    let mut asked = 0;
    let opened = open_databases_in(folder, &mut |_| {
        asked += 1;
        // Nothing was done to either file before the answer.
        assert_eq!(set_aside_files(folder), [""; 0]);
        assert_eq!(bytes(folder, "library.db"), library);
        Answer::Quit
    })
    .unwrap();
    assert!(opened.is_none());
    assert_eq!(asked, 1);
    assert_eq!(set_aside_files(folder), [""; 0]);
    assert_eq!(bytes(folder, "library.db"), library);
}

#[test]
fn a_foreign_user_file_is_asked_about_before_the_library_moves() {
    let dir = filled();
    let folder = dir.path();
    fs::copy(folder.join("library.db"), folder.join("user.db")).unwrap();
    break_page(folder, DbFile::Library);
    mark_damaged(folder).unwrap();
    let before = [bytes(folder, "library.db"), bytes(folder, "user.db")];
    let (opened, asked) = start(folder, Answer::Quit);
    assert!(opened.is_none());
    assert_eq!(asked, [damaged_question(false)]);
    assert_eq!(set_aside_files(folder), [""; 0]);
    let after = [bytes(folder, "library.db"), bytes(folder, "user.db")];
    assert_eq!(after, before);
    assert!(there(folder, CHECK));
}

#[test]
fn the_question_after_a_check_offers_the_backups() {
    let dir = filled();
    let folder = dir.path();
    backed_up(folder);
    break_page(folder, DbFile::User);
    mark_damaged(folder).unwrap();
    let (opened, asked) = start(folder, Answer::Restore);
    assert_eq!(asked, [damaged_question(true)]);
    let opened = opened.unwrap();
    assert_eq!(opened.restored.unwrap().number, 1);
    assert_eq!(opened.databases.user().sources().unwrap().len(), SOURCES);
    drop(opened);
    assert_eq!(set_aside_files(folder), ["user-1.corrupt"]);
    assert!(all_sound(folder));
    assert!(!there(folder, CHECK));
}

#[test]
fn a_log_beside_a_blank_user_file_is_kept_with_the_mark() {
    let log = b"changes that are only here";
    for case in ["missing", "empty", "restored copy"] {
        let dir = filled();
        let folder = dir.path();
        let user = folder.join("user.db");
        if case == "restored copy" {
            fs::rename(&user, folder.join("user.db.restored")).unwrap();
        } else {
            fs::remove_file(&user).unwrap();
        }
        if case == "empty" {
            fs::write(&user, "").unwrap();
        }
        fs::write(folder.join("user.db-wal"), log).unwrap();
        mark_damaged(folder).unwrap();
        assert!(!marks(folder).check, "{case}");
        start_unasked(folder);
        assert_eq!(bytes(folder, "user-1.corrupt-wal"), log, "{case}");
        assert!(!there(folder, CHECK), "{case}");
    }
}

#[test]
fn a_sound_library_is_rebuilt_only_once() {
    let dir = filled();
    let folder = dir.path();
    for session in 1..=3 {
        // The damage was reported, but both files are sound at the start.
        mark_damaged(folder).unwrap();
        let ((), written) = logged(|| start_unasked(folder));
        assert_eq!(set_aside_files(folder), ["library-1.corrupt"], "{session}");
        assert!(there(folder, REBUILT) && !there(folder, CHECK), "{session}");
        assert_eq!(
            written.contains("rebuilt before"),
            session > 1,
            "{session}: {written}"
        );
        assert!(!written.contains("cannot"), "{written}");
    }
    // Real damage is repaired whatever was done before, and the next doubt rebuilds once again.
    break_page_of_new_library(folder);
    mark_damaged(folder).unwrap();
    start_unasked(folder);
    assert_eq!(set_aside_files(folder), ["library-2.corrupt"]);
    assert!(!there(folder, REBUILT));
    mark_damaged(folder).unwrap();
    start_unasked(folder);
    assert_eq!(set_aside_files(folder), ["library-3.corrupt"]);
    assert!(there(folder, REBUILT));
}

/// A library that was just rebuilt is too small for `break_page`, so its whole text goes.
fn break_page_of_new_library(folder: &Path) {
    fs::write(folder.join("library.db"), "damaged".repeat(1000)).unwrap();
}

#[test]
fn damage_in_user_data_is_never_set_aside_unasked() {
    let dir = filled();
    let folder = dir.path();
    break_page(folder, DbFile::User);
    let user = bytes(folder, "user.db");
    mark_damaged(folder).unwrap();
    for _ in 0..2 {
        let (opened, asked) = start(folder, Answer::Quit);
        assert!(opened.is_none());
        assert_eq!(asked, [damaged_question(false)]);
        assert_eq!(bytes(folder, "user.db"), user);
        assert_eq!(set_aside_files(folder), [""; 0]);
    }
}

#[test]
fn quitting_at_the_question_asks_again() {
    let dir = filled();
    let folder = dir.path();
    break_page(folder, DbFile::User);
    mark_damaged(folder).unwrap();
    for answer in [Answer::Quit, Answer::Quit, Answer::StartEmpty] {
        assert!(there(folder, CHECK));
        assert_eq!(start(folder, answer).1, [damaged_question(false)]);
    }
    assert!(!there(folder, CHECK));
    start_unasked(folder);
}

#[test]
fn the_mark_goes_after_a_good_start() {
    let dir = filled();
    let folder = dir.path();
    mark_damaged(folder).unwrap();
    start_unasked(folder);
    assert!(!there(folder, CHECK));
    // Without a mark nothing is checked, so damage that opening does not see stays.
    break_page(folder, DbFile::User);
    let ((), written) = logged(|| start_unasked(folder));
    assert!(!written.contains("integrity"), "{written}");
}

#[test]
fn the_mark_stays_when_the_databases_do_not_open() {
    for file in [DbFile::User, DbFile::Library] {
        let dir = filled();
        let folder = dir.path();
        // The version of a later Koma, in the header of the file.
        let mut newer = bytes(folder, file.name());
        newer[60..64].copy_from_slice(&99_u32.to_be_bytes());
        fs::write(folder.join(file.name()), &newer).unwrap();
        mark_damaged(folder).unwrap();
        for _ in 0..2 {
            let error = open_databases_in(folder, &mut |_| unreachable!()).err();
            assert!(matches!(error, Some(DbError::Newer { .. })), "{error:?}");
            assert!(there(folder, CHECK));
            assert!(!there(folder, REBUILT));
            assert_eq!(set_aside_files(folder), [""; 0], "{file}");
            assert!(there(folder, "library.db"), "{file}");
            assert_eq!(bytes(folder, file.name()), newer, "{file}");
        }
    }
}

#[test]
fn a_library_that_cannot_be_set_aside_does_not_stop_the_start() {
    let dir = filled();
    let folder = dir.path();
    break_page(folder, DbFile::Library);
    // The highest number is taken, so nothing can be set aside.
    fs::write(folder.join("library-4294967295.corrupt"), "").unwrap();
    mark_damaged(folder).unwrap();
    let ((), written) = logged(|| start_unasked(folder));
    assert!(written.contains("cannot set library.db aside"), "{written}");
    assert_eq!(set_aside_files(folder), ["library-4294967295.corrupt"]);
    assert!(!there(folder, CHECK) && !there(folder, REBUILT));
}

#[test]
fn a_mark_and_a_note_that_cannot_be_changed_are_logged() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    // A folder in the place of a file can be neither written nor removed, on every system.
    fs::create_dir(folder.join(CHECK)).unwrap();
    fs::create_dir(folder.join(REBUILT)).unwrap();
    mark_damaged(folder).unwrap_err();
    for note in [Note::Write, Note::Remove] {
        let ((), written) = logged(|| opened(folder, note));
        assert!(
            written.contains("cannot note whether"),
            "{note:?}: {written}"
        );
        assert!(written.contains("cannot remove the mark"), "{written}");
        assert!(
            !written.contains(&folder.display().to_string()),
            "{written}"
        );
    }
    let ((), written) = logged(|| opened(folder, Note::Keep));
    assert!(!written.contains("cannot note"), "{written}");
}

/// After a crash between the two the note must be there, or the next start would rebuild the library again.
#[test]
fn the_note_comes_before_the_mark() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    // Both fail, so the log shows the order in which they were tried.
    fs::create_dir(folder.join(CHECK)).unwrap();
    fs::create_dir(folder.join(REBUILT)).unwrap();
    for note in [Note::Write, Note::Remove] {
        let ((), written) = logged(|| opened(folder, note));
        let at = |text| written.find(text).unwrap();
        assert!(
            at("cannot note whether") < at("cannot remove the mark"),
            "{note:?}: {written}"
        );
    }
}

#[test]
fn the_note_is_written_and_removed_and_the_mark_goes() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    for (note, noted) in [
        (Note::Write, true),
        (Note::Keep, true),
        (Note::Remove, false),
        (Note::Keep, false),
        (Note::Remove, false),
    ] {
        mark_damaged(folder).unwrap();
        let ((), written) = logged(|| opened(folder, note));
        assert_eq!(there(folder, REBUILT), noted, "{note:?}");
        assert!(!there(folder, CHECK));
        assert_eq!(written, "", "{note:?}");
    }
}

#[test]
fn a_check_is_asked_for_only_with_the_mark_and_a_user_file_with_data() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path();
    let user = folder.join("user.db");
    let asked = |check, rebuilt| assert_eq!(marks(folder), Marks { check, rebuilt });
    asked(false, false);
    fs::write(&user, "x").unwrap();
    asked(false, false);
    mark_damaged(folder).unwrap();
    asked(true, false);
    fs::write(&user, "").unwrap();
    asked(false, false);
    fs::remove_file(&user).unwrap();
    asked(false, false);
    fs::write(folder.join(REBUILT), "").unwrap();
    asked(false, true);
}

#[test]
fn only_damage_is_not_sound() {
    let sound = |library, user| is_sound(&[(DbFile::Library, library), (DbFile::User, user)]);
    let damaged = |file| Err(DbError::Damaged(file));
    let busy = || {
        Err(DbError::Sqlite {
            file: DbFile::User,
            code: 5,
        })
    };
    assert_eq!(logged(|| sound(Ok(()), Ok(()))), (true, String::new()));
    let (found, written) = logged(|| sound(busy(), busy()));
    assert!(found, "{written}");
    assert_eq!(written.matches("integrity check failed").count(), 2);
    assert!(!sound(damaged(DbFile::Library), Ok(())));
    assert!(!sound(Ok(()), damaged(DbFile::User)));
    assert!(!sound(damaged(DbFile::Library), busy()));
    assert!(!sound(damaged(DbFile::Library), damaged(DbFile::User)));
}
