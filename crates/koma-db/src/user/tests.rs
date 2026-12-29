use std::time::Duration;

use tempfile::TempDir;

use super::*;
use crate::Databases;

struct Folder(TempDir);

impl Folder {
    fn new() -> Folder {
        Folder(tempfile::tempdir().unwrap())
    }

    /// Opens the files anew, so that what a test reads comes from the disk.
    fn open(&self) -> Databases {
        Databases::open(self.0.path()).ok().unwrap()
    }
}

fn path(source: SourceId, path: &str) -> VPath {
    VPath::new(source, path).unwrap()
}

/// A change and what is stored after it.
type Step<'a> = (&'a dyn Fn(&UserDb), ItemState);

/// Marks one item as watched or not, without a time.
fn mark(user: &UserDb, key: &ItemKey, watched: bool) {
    user.mark(&[key.as_str().to_owned()], watched, None)
        .unwrap();
}

/// When the position of an item was saved.
fn played(user: &UserDb, key: &ItemKey) -> Option<i64> {
    let sql = "SELECT played FROM user_state WHERE key = ?1";
    user.connection()
        .query_row(sql, [key.as_str()], |row| row.get(0))
        .unwrap()
}

#[test]
fn sources_are_kept_in_the_order_they_were_added() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    assert_eq!(user.sources(), Ok(vec![]));
    let films = user.add_source("Films", "/z/films").unwrap();
    let shows = user.add_source("Shows", "/a/shows").unwrap();
    drop(databases);
    let source = |id, name: &str, root: &str| Source {
        id,
        name: name.to_owned(),
        root: root.to_owned(),
    };
    let both = vec![
        source(films, "Films", "/z/films"),
        source(shows, "Shows", "/a/shows"),
    ];
    assert_eq!(folder.open().user().sources(), Ok(both));
}

#[test]
fn the_id_of_a_removed_source_is_not_used_again() {
    let folder = Folder::new();
    let first = folder.open().user().add_source("Films", "/films").unwrap();
    folder.open().user().remove_source(first).unwrap();
    let databases = folder.open();
    let user = databases.user();
    assert_eq!(user.sources(), Ok(vec![]));
    assert_ne!(user.add_source("Films", "/films").unwrap(), first);
}

#[test]
fn a_source_that_cannot_be_committed_is_an_error() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    // SQLite checks a deferred reference when it commits, after the new id was returned.
    user.connection()
        .execute_batch(
            "CREATE TABLE late (source INTEGER REFERENCES sources DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER break_commit AFTER INSERT ON sources
            BEGIN INSERT INTO late VALUES (-1); END;",
        )
        .unwrap();
    let error = Err(DbError::Sqlite {
        file: DbFile::User,
        code: 787,
    });
    assert_eq!(user.add_source("Films", "/films"), error);
    assert_eq!(user.sources(), Ok(vec![]));
}

#[test]
fn values_that_make_no_sense_are_refused() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let refused = DbError::Sqlite {
        file: DbFile::User,
        code: 275,
    };
    assert_eq!(user.add_source("Films", ""), Err(refused.clone()));
    assert_eq!(user.sources(), Ok(vec![]));
    let film = ItemKey::movie(1);
    let save = |nanos| user.set_position(&film, MediaTime::from_nanos(nanos), UNIX_EPOCH);
    assert_eq!(save(-1), Err(refused.clone()));
    save(5).unwrap();
    assert_eq!(save(-1), Err(refused));
    let position = user.item_state(&film).unwrap().position;
    assert_eq!(position, MediaTime::from_nanos(5));
}

#[test]
fn saving_a_position_keeps_the_marks() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let film = ItemKey::movie(1);
    mark(user, &film, true);
    user.set_favourite(&film, true).unwrap();
    let position = MediaTime::from_nanos(5);
    user.set_position(&film, position, UNIX_EPOCH).unwrap();
    let state = ItemState {
        position,
        watched: true,
        favourite: true,
    };
    assert_eq!(user.item_state(&film), Ok(state));
}

#[test]
fn a_root_that_is_added_again_stays_one_source() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let id = user.add_source("Films", "/films").unwrap();
    user.set_folder_favourite(&path(id, "Noir"), true).unwrap();
    assert_eq!(user.add_source("Old films", "/films"), Ok(id));
    let sources = user.sources().unwrap();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].name, "Old films");
    assert_eq!(user.source_folders(id).unwrap().len(), 1);
}

#[test]
fn the_choices_for_a_folder_do_not_touch_each_other() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let id = user.add_source("Films", "/films").unwrap();
    let other = user.add_source("Shows", "/shows").unwrap();
    let (noir, trips) = (path(id, "Noir"), path(id, "Home/Trips"));
    user.set_folder_favourite(&noir, true).unwrap();
    user.set_folder_included(&trips, false).unwrap();
    let choice = |path: &VPath, included, favourite| SourceFolder {
        path: path.clone(),
        included,
        favourite,
    };
    let expected = vec![choice(&trips, false, false), choice(&noir, true, true)];
    assert_eq!(user.source_folders(id), Ok(expected));
    assert_eq!(user.source_folders(other), Ok(vec![]));

    user.set_folder_included(&noir, false).unwrap();
    user.set_folder_favourite(&trips, true).unwrap();
    let expected = vec![choice(&trips, false, true), choice(&noir, false, true)];
    assert_eq!(user.source_folders(id), Ok(expected));

    user.set_folder_included(&trips, true).unwrap();
    user.set_folder_favourite(&noir, false).unwrap();
    let expected = vec![choice(&trips, true, true), choice(&noir, false, false)];
    assert_eq!(user.source_folders(id), Ok(expected));
}

#[test]
fn folders_go_with_their_source_and_item_state_stays() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let gone = user.add_source("Films", "/films").unwrap();
    let kept = user.add_source("Shows", "/shows").unwrap();
    for source in [gone, kept] {
        user.set_folder_included(&path(source, "Noir"), false)
            .unwrap();
    }
    let film = ItemKey::movie(1);
    mark(user, &film, true);
    user.remove_source(gone).unwrap();
    assert_eq!(user.source_folders(gone), Ok(vec![]));
    assert_eq!(user.source_folders(kept).unwrap().len(), 1);
    assert!(user.item_state(&film).unwrap().watched);
}

#[test]
fn a_folder_of_no_source_is_an_error() {
    let folder = Folder::new();
    let databases = folder.open();
    let folder = path(SourceId(7), "Noir");
    let error = Err(DbError::Sqlite {
        file: DbFile::User,
        code: 787,
    });
    assert_eq!(databases.user().set_folder_included(&folder, true), error);
    assert_eq!(databases.user().set_folder_favourite(&folder, true), error);
}

#[test]
fn a_path_that_koma_does_not_write_is_an_error_of_its_own() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let id = user.add_source("Films", "/films").unwrap();
    user.connection()
        .execute_batch("INSERT INTO source_folders (source, path) VALUES (1, '../up');")
        .unwrap();
    let unknown = Err(DbError::UnknownValue(DbFile::User));
    assert_eq!(user.source_folders(id), unknown);
}

#[test]
fn each_part_of_an_item_state_is_kept_on_its_own() {
    let folder = Folder::new();
    let (film, other) = (ItemKey::movie(1), ItemKey::movie(2));
    let minute = MediaTime::from_nanos(60_000_000_001);
    let now = UNIX_EPOCH + Duration::from_millis(1_500);
    let steps: [Step; 6] = [
        (&|_| (), ItemState::default()),
        (
            &|user| user.set_favourite(&film, true).unwrap(),
            ItemState {
                favourite: true,
                ..ItemState::default()
            },
        ),
        (
            &|user| user.set_position(&film, minute, now).unwrap(),
            ItemState {
                favourite: true,
                position: minute,
                watched: false,
            },
        ),
        (
            &|user| mark(user, &film, true),
            ItemState {
                favourite: true,
                position: MediaTime::ZERO,
                watched: true,
            },
        ),
        (
            &|user| user.set_favourite(&film, false).unwrap(),
            ItemState {
                favourite: false,
                position: MediaTime::ZERO,
                watched: true,
            },
        ),
        (
            &|user| {
                mark(user, &film, false);
                user.set_position(&film, MediaTime::ZERO, now).unwrap();
            },
            ItemState::default(),
        ),
    ];
    for (number, (change, expected)) in steps.iter().enumerate() {
        change(folder.open().user());
        let state = folder.open().user().item_state(&film);
        assert_eq!(state, Ok(*expected), "step {number}");
    }
    let untouched = folder.open().user().item_state(&other);
    assert_eq!(untouched, Ok(ItemState::default()));
}

#[test]
fn only_a_position_sets_when_an_item_was_played() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let film = ItemKey::movie(1);
    mark(user, &film, true);
    assert_eq!(played(user, &film), None);
    let second = Duration::from_secs(1);
    let save = |time| {
        user.set_position(&film, MediaTime::ZERO, time).unwrap();
        played(user, &film)
    };
    assert_eq!(save(UNIX_EPOCH + second), Some(1_000));
    assert_eq!(save(UNIX_EPOCH + second * 3), Some(3_000));
    user.set_favourite(&film, true).unwrap();
    mark(user, &film, false);
    assert_eq!(played(user, &film), Some(3_000));
    // A mark with a time, as the end of a video, sets it.
    let keys = [film.as_str().to_owned()];
    user.mark(&keys, true, Some(UNIX_EPOCH + second * 4))
        .unwrap();
    assert_eq!(played(user, &film), Some(4_000));
    assert_eq!(save(UNIX_EPOCH - second), Some(0));
}

#[test]
fn the_state_that_is_copied_adds_to_the_one_that_is_there() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let (from, to, fresh) = (ItemKey::movie(1), ItemKey::movie(2), ItemKey::movie(3));
    let copy = |to: &ItemKey| user.copy_state(from.as_str(), to.as_str()).unwrap();
    // Nothing stored: nothing copied.
    copy(&to);
    assert_eq!(count(user), 0);

    let second = Duration::from_secs(1);
    let save = |key, nanos, seconds| {
        let position = MediaTime::from_nanos(nanos);
        user.set_position(key, position, UNIX_EPOCH + second * seconds)
            .unwrap();
    };
    let state = |key| {
        let state = user.item_state(key).unwrap();
        (state.position.as_nanos(), state.watched, state.favourite)
    };
    // The mark of one and the position of the other, which was never played before.
    mark(user, &from, true);
    save(&to, 5, 0);
    copy(&to);
    assert_eq!((state(&to), played(user, &to)), ((5, true, false), Some(0)));
    // A position that was saved later wins, one that was saved earlier or at the same time does not.
    for (nanos, seconds, expected) in [
        (7, 2, (7, 2)),
        (8, 2, (7, 2)),
        (9, 1, (7, 2)),
        (6, 3, (6, 3)),
    ] {
        save(&from, nanos, seconds);
        copy(&to);
        let stored = (state(&to).0, played(user, &to).unwrap() / 1_000);
        assert_eq!(stored, expected);
    }
    mark(user, &from, false);
    save(&from, 6, 3);
    user.set_favourite(&from, true).unwrap();
    for _ in 0..2 {
        copy(&to);
        copy(&fresh);
        copy(&from);
        assert_eq!(state(&to), (6, true, true));
        assert_eq!(state(&fresh), (6, false, true));
        assert_eq!(state(&from), (6, false, true));
    }
    // Never played at all, onto a mark.
    let marked = ItemKey::movie(4);
    user.set_favourite(&marked, true).unwrap();
    user.copy_state(marked.as_str(), "other").unwrap();
    user.copy_state(marked.as_str(), "other").unwrap();
    assert_eq!(played(user, &marked), None);
}

fn count(user: &UserDb) -> i64 {
    let sql = "SELECT count(*) FROM user_state";
    let connection = user.connection();
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

#[test]
fn a_forgotten_state_is_gone_unless_it_was_played_since() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let keys = [1, 2, 3, 4].map(ItemKey::movie);
    mark(user, &keys[0], true);
    for (key, millis) in keys[1..].iter().zip([999, 1_000, 5]) {
        let time = UNIX_EPOCH + Duration::from_millis(millis);
        user.set_position(key, MediaTime::from_nanos(1), time)
            .unwrap();
    }
    let forget: Vec<_> = keys[..3]
        .iter()
        .map(|key| key.as_str().to_owned())
        .collect();
    user.forget(&forget, 1_000).unwrap();
    let left = keys.map(|key| user.item_state(&key).unwrap() != ItemState::default());
    assert_eq!(left, [false, false, true, true]);
}

#[test]
fn offline_mode_is_off_until_it_is_turned_on() {
    let folder = Folder::new();
    assert_eq!(folder.open().user().offline_mode(), Ok(false));
    for on in [true, false] {
        folder.open().user().set_offline_mode(on).unwrap();
        assert_eq!(folder.open().user().offline_mode(), Ok(on));
    }
    let databases = folder.open();
    let user = databases.user();
    user.connection()
        .execute_batch("UPDATE settings SET value = 'later';")
        .unwrap();
    assert_eq!(user.offline_mode(), Ok(true));
}

#[test]
fn first_start_notice_seen_defaults_false_and_persists() {
    let folder = Folder::new();
    assert_eq!(folder.open().user().first_start_notice_seen(), Ok(false));
    for seen in [true, false] {
        folder
            .open()
            .user()
            .set_first_start_notice_seen(seen)
            .unwrap();
        assert_eq!(folder.open().user().first_start_notice_seen(), Ok(seen));
    }
    let databases = folder.open();
    let user = databases.user();
    user.connection()
        .execute_batch(
            "UPDATE settings SET value = 'later' WHERE name = 'first-start-notice-seen';",
        )
        .unwrap();
    assert_eq!(user.first_start_notice_seen(), Ok(false));
}

#[test]
fn every_subtitle_style_is_kept() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    assert_eq!(user.subtitle_style(), Ok(TextStyle::default()));
    for size in [
        SubtitleSize::Small,
        SubtitleSize::Medium,
        SubtitleSize::Large,
    ] {
        for colour in [SubtitleColour::White, SubtitleColour::Yellow] {
            for background in [SubtitleBackground::Outline, SubtitleBackground::Box] {
                let style = TextStyle {
                    size,
                    colour,
                    background,
                };
                user.set_subtitle_style(style).unwrap();
                assert_eq!(user.subtitle_style(), Ok(style));
            }
        }
    }
    user.connection()
        .execute_batch("UPDATE settings SET value = 'huge' WHERE name = 'subtitle-size';")
        .unwrap();
    let expected = TextStyle {
        size: SubtitleSize::Medium,
        colour: SubtitleColour::Yellow,
        background: SubtitleBackground::Box,
    };
    assert_eq!(user.subtitle_style(), Ok(expected));
}

#[test]
fn every_call_reports_a_table_that_is_missing() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    user.connection().execute_batch(
            "DROP TABLE source_folders; DROP TABLE sources; DROP TABLE user_state; DROP TABLE settings;",
        )
        .unwrap();
    let (id, film) = (SourceId(1), ItemKey::movie(1));
    let noir = path(id, "Noir");
    let results = [
        user.add_source("Films", "/films").map(drop),
        user.sources().map(drop),
        user.remove_source(id),
        user.source_folders(id).map(drop),
        user.set_folder_included(&noir, true),
        user.set_folder_favourite(&noir, true),
        user.item_state(&film).map(drop),
        user.set_position(&film, MediaTime::ZERO, UNIX_EPOCH),
        user.mark(&[film.as_str().to_owned()], true, None).map(drop),
        user.restore(&[(film.as_str(), Before::default())], &[], true),
        user.restore(&[], &[(film.as_str(), Before::default())], true),
        user.set_favourite(&film, true),
        user.offline_mode().map(drop),
        user.set_offline_mode(true),
        user.first_start_notice_seen().map(drop),
        user.set_first_start_notice_seen(true),
        user.subtitle_style().map(drop),
        user.set_subtitle_style(TextStyle::default()),
    ];
    let missing = Err(DbError::Sqlite {
        file: DbFile::User,
        code: 1,
    });
    for (number, result) in results.into_iter().enumerate() {
        assert_eq!(result, missing, "call {number}");
    }
}

#[test]
fn a_mark_clears_the_position_and_keeps_the_time() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let film = ItemKey::movie(1);
    let time = UNIX_EPOCH + Duration::from_secs(5);
    user.set_favourite(&film, true).unwrap();
    for watched in [true, false] {
        user.set_position(&film, MediaTime::from_nanos(9), time)
            .unwrap();
        mark(user, &film, watched);
        let state = ItemState {
            position: MediaTime::ZERO,
            watched,
            favourite: true,
        };
        assert_eq!(user.item_state(&film), Ok(state));
        assert_eq!(played(user, &film), Some(5_000));
    }
}

#[test]
fn restore_brings_everything_back() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let (film, fresh) = (ItemKey::movie(1), ItemKey::movie(2));
    let time = UNIX_EPOCH + Duration::from_secs(5);
    user.set_position(&film, MediaTime::from_nanos(9), time)
        .unwrap();
    let keys = [film.as_str().to_owned(), fresh.as_str().to_owned()];
    let before = user
        .mark(&keys, true, Some(UNIX_EPOCH + Duration::from_secs(8)))
        .unwrap();
    // A favourite that was made meanwhile stays.
    user.set_favourite(&film, true).unwrap();
    let entries: Vec<_> = keys.iter().map(String::as_str).zip(before).collect();
    user.restore(&entries, &[], true).unwrap();
    let state = ItemState {
        position: MediaTime::from_nanos(9),
        watched: false,
        favourite: true,
    };
    assert_eq!(user.item_state(&film), Ok(state));
    assert_eq!(played(user, &film), Some(5_000));
    assert_eq!(user.item_state(&fresh), Ok(ItemState::default()));
    assert_eq!(played(user, &fresh), None);
}

#[test]
fn two_items_of_one_key_restore_what_was_there() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let film = ItemKey::movie(1);
    user.set_position(&film, MediaTime::from_nanos(9), UNIX_EPOCH)
        .unwrap();
    let keys = [film.as_str().to_owned(), film.as_str().to_owned()];
    let before = user.mark(&keys, true, None).unwrap();
    let entries: Vec<_> = keys.iter().map(String::as_str).zip(before).collect();
    user.restore(&entries, &[], true).unwrap();
    let state = user.item_state(&film).unwrap();
    assert_eq!(
        (state.position.as_nanos(), state.watched),
        (9, false),
        "read before the first of them was marked"
    );
}

#[test]
fn what_was_marked_wins_over_what_another_item_got_since() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let (watched, other) = (ItemKey::movie(1), ItemKey::movie(2));
    let keys = [&watched, &other].map(|key| key.as_str().to_owned());
    user.mark(&keys[..1], true, None).unwrap();
    let before = user.mark(&keys, true, None).unwrap();
    // The other item has the key of the watched one now.
    let marked = [(keys[0].as_str(), before[0])];
    let changed = [(keys[0].as_str(), before[1])];
    user.restore(&marked, &changed, true).unwrap();
    assert!(user.item_state(&watched).unwrap().watched);
}

#[test]
fn a_mark_is_made_for_all_keys_or_none() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let keys = [1, 2].map(|id| ItemKey::movie(id).as_str().to_owned());
    let inserts = std::sync::atomic::AtomicUsize::new(0);
    let deny = move |context: rusqlite::hooks::AuthContext<'_>| {
        let insert = matches!(context.action, rusqlite::hooks::AuthAction::Insert { .. });
        if insert && inserts.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            rusqlite::hooks::Authorization::Deny
        } else {
            rusqlite::hooks::Authorization::Allow
        }
    };
    user.connection().authorizer(Some(deny)).unwrap();
    // The statement is prepared for each key, so the second one is refused.
    let marked = user.mark(&keys, true, None).map(drop);
    assert_eq!(
        marked,
        Err(DbError::Sqlite {
            file: DbFile::User,
            code: 23
        })
    );
    assert_eq!(count(user), 0);
}

#[test]
fn of_two_positions_of_one_time_the_smaller_counts() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let time = UNIX_EPOCH + Duration::from_secs(5);
    let (small, large) = (ItemKey::movie(1), ItemKey::movie(2));
    for (key, nanos) in [(&small, 3), (&large, 8)] {
        user.set_position(key, MediaTime::from_nanos(nanos), time)
            .unwrap();
    }
    let position = |key| user.item_state(key).unwrap().position.as_nanos();
    user.copy_state(large.as_str(), small.as_str()).unwrap();
    assert_eq!(position(&small), 3);
    user.copy_state(small.as_str(), large.as_str()).unwrap();
    assert_eq!(position(&large), 3);
}

#[test]
fn debug_output_of_a_mark_holds_no_key() {
    let marked = Marked {
        items: vec![MarkedItem {
            item: 1,
            key: "file:1001:secret".to_owned(),
            before: Before::default(),
        }],
        watched: true,
        without_key: 2,
    };
    assert_eq!(
        format!("{marked:?}"),
        "Marked { marked: 1, without_key: 2, .. }"
    );
    assert_eq!((marked.marked(), marked.without_key()), (1, 2));
}

#[test]
fn a_match_is_taken_back_as_a_whole_or_not_at_all() {
    let folder = Folder::new();
    let databases = folder.open();
    let user = databases.user();
    let film = ItemKey::movie(1);
    mark(user, &film, true);
    user.choose("file:1:aa", ":", film.as_str()).unwrap();
    // These stay: another episode of the same content, and other content.
    let other = [("file:1:aa", "1:2"), ("file:2:bb", ":")];
    for (item, episode) in other {
        user.choose(item, episode, film.as_str()).unwrap();
    }
    let back = TakenBack {
        choices: vec![("file:1:aa".to_owned(), ":".to_owned())],
        states: vec![(film.as_str().to_owned(), "file:1:aa".to_owned())],
    };
    let deny = |context: rusqlite::hooks::AuthContext<'_>| match context.action {
        rusqlite::hooks::AuthAction::Insert { .. } => rusqlite::hooks::Authorization::Deny,
        _ => rusqlite::hooks::Authorization::Allow,
    };
    user.connection().authorizer(Some(deny)).unwrap();
    assert_eq!(
        user.take_back(&back),
        Err(DbError::Sqlite {
            file: DbFile::User,
            code: 23
        })
    );
    user.connection()
        .authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization>)
        .unwrap();
    let choice = |user: &UserDb| user.choice("file:1:aa", ":").unwrap();
    assert_eq!(choice(user).as_deref(), Some(film.as_str()));
    assert_eq!(count(user), 1);
    user.take_back(&back).unwrap();
    assert_eq!(choice(user), None);
    assert_eq!(count(user), 2);
    for (item, episode) in other {
        let choice = user.choice(item, episode).unwrap();
        assert_eq!(choice.as_deref(), Some(film.as_str()));
    }
}
