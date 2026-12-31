use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use koma_core::{ItemState, MediaTime};
use rusqlite::hooks::{AuthAction, Authorization};
use tempfile::TempDir;

use super::*;
use crate::{set_aside, sqlite};

struct Library {
    // Before the folder, because Windows deletes no open file.
    databases: Databases,
    folder: TempDir,
    source: SourceId,
}

/// A time long enough after 1970 that there are 30 days before it.
fn day(number: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs((20_000 + number) * 86_400)
}

fn stat(size: u64) -> FileStat {
    FileStat {
        size,
        modified: day(0),
    }
}

/// The key of a file whose size and hash are both `content`.
fn key(content: u8) -> ItemKey {
    ItemKey::file(u64::from(content), &[content; 32])
}

fn film(id: u64) -> ItemKey {
    ItemKey::movie(id)
}

fn show_key(title: &str) -> ItemKey {
    ItemKey::unmatched_show(title, None).unwrap()
}

impl Library {
    fn new() -> Library {
        let folder = tempfile::tempdir().unwrap();
        let databases = Databases::open(folder.path()).ok().unwrap();
        let source = databases.user().add_source("Films", "/films").unwrap();
        Library {
            databases,
            folder,
            source,
        }
    }

    fn write<T>(
        &self,
        now: SystemTime,
        change: impl FnOnce(&LibraryBatch<'_>) -> Result<T, DbError>,
    ) -> T {
        self.databases.write(now, change).unwrap()
    }

    fn path(&self, path: &str) -> VPath {
        VPath::new(self.source, path).unwrap()
    }

    /// Adds a file, whose path is also the title of its item.
    fn add(&self, path: &str, content: u8, kind: ItemKind, now: SystemTime) -> (FileId, ItemId) {
        self.write(now, |batch| {
            let file = batch.save_file(&self.path(path), stat(content.into()))?;
            let item = batch.add_item(kind, path, None)?;
            batch.add_part(item, file, 1)?;
            Ok((file, item))
        })
    }

    fn fingerprint(&self, file: FileId, content: u8, now: SystemTime) {
        let hash = [content; 32];
        assert!(self.write(now, |batch| {
            batch.set_fingerprint(file, stat(content.into()), &hash)
        }));
    }

    /// Adds a film and its fingerprint.
    fn film(&self, path: &str, content: u8, now: SystemTime) -> (FileId, ItemId) {
        let added = self.add(path, content, ItemKind::Film, now);
        self.fingerprint(added.0, content, now);
        added
    }

    fn change(&self, path: &str, content: u8, now: SystemTime) -> FileId {
        self.write(now, |batch| {
            batch.save_file(&self.path(path), stat(content.into()))
        })
    }

    fn gone(&self, file: FileId, now: SystemTime) {
        self.write(now, |batch| batch.file_gone(file));
    }

    fn matched(&self, item: ItemId, key: &ItemKey, now: SystemTime) -> ItemId {
        self.write(now, |batch| batch.set_match(item, key, false))
            .unwrap()
    }

    fn listed(&self, source: SourceId, started: SystemTime) {
        self.write(started, |batch| batch.listed(source, started));
    }

    /// Lists the source and cleans up on that day.
    fn clean_up(&self, now: SystemTime) {
        self.listed(self.source, now);
        for _ in 0..10 {
            if !self.databases.clean_up(now).unwrap() {
                return;
            }
        }
        panic!("clean_up did not finish within 10 steps");
    }

    fn watch(&self, key: &ItemKey) {
        self.mark(key, true);
    }

    fn mark(&self, key: &ItemKey, watched: bool) {
        let keys = [key.as_str().to_owned()];
        self.databases.user().mark(&keys, watched, None).unwrap();
    }

    fn watched(&self, key: &ItemKey) -> bool {
        self.databases.user().item_state(key).unwrap().watched
    }

    /// The rows of an answer, with `|` between the values.
    fn rows(&self, sql: &str) -> Vec<String> {
        let library = self.databases.library.lock();
        let mut statement = library.prepare(sql).unwrap();
        let columns = statement.column_count();
        let row = |row: &Row<'_>| {
            let value = |column| row.get::<_, rusqlite::types::Value>(column).unwrap();
            let text = |value| match value {
                rusqlite::types::Value::Text(text) => text,
                rusqlite::types::Value::Integer(number) => number.to_string(),
                rusqlite::types::Value::Null => "-".to_owned(),
                other => format!("{other:?}"),
            };
            let values: Vec<_> = (0..columns).map(|column| text(value(column))).collect();
            Ok(values.join("|"))
        };
        let rows = statement.query_map([], row).unwrap();
        rows.map(Result::unwrap).collect()
    }

    /// Title, state and files of every item: `path version.part`, with a `-` before one that is gone.
    fn items(&self) -> Vec<String> {
        self.rows(
            "SELECT title, state, group_concat(iif(gone IS NULL, '', '-') || path || ' ' || version || '.' || part, ', '
                ORDER BY version, part)
            FROM items LEFT JOIN item_files ON item = items.id LEFT JOIN files ON files.id = file
            GROUP BY items.id ORDER BY items.id",
        )
    }

    fn key_of(&self, item: ItemId) -> Option<String> {
        self.rows(&format!(
            "SELECT key FROM items WHERE id = {} AND key IS NOT NULL",
            item.0
        ))
        .pop()
    }

    /// Everything in the library.
    fn dump(&self) -> Vec<Vec<String>> {
        [
            "files",
            "items",
            "item_files",
            "item_genres",
            "credits",
            "show_names",
            "listings",
            "old_keys",
            "jobs",
        ]
        .map(|table| self.rows(&format!("SELECT * FROM {table} ORDER BY 1, 2")))
        .to_vec()
    }
}

fn sqlite_error(file: DbFile, code: i32) -> DbError {
    DbError::Sqlite { file, code }
}

#[test]
fn files_keep_their_size_and_time() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("More", "/more")
        .unwrap();
    let times = [
        UNIX_EPOCH - Duration::new(3, 500),
        UNIX_EPOCH,
        day(1) + Duration::from_nanos(700),
    ];
    let mut expected = Vec::new();
    // Added in another order than that of the paths.
    for (name, modified) in ["c", "b", "a"].into_iter().zip(times) {
        let path = library.path(name);
        let stat = FileStat {
            size: u64::MAX,
            modified,
        };
        let id = library.write(day(1), |batch| batch.save_file(&path, stat));
        expected.insert(
            0,
            LibraryFile {
                id,
                path,
                stat,
                gone: false,
                fingerprinted: false,
            },
        );
    }
    let Library {
        databases,
        folder,
        source,
    } = library;
    databases.close().unwrap();
    let databases = Databases::open(folder.path()).ok().unwrap();
    assert_eq!(databases.files(source), Ok(expected));
    assert_eq!(databases.files(other), Ok(vec![]));
}

#[test]
fn a_time_that_does_not_fit_is_the_nearest_that_does() {
    let years = Duration::from_hours(300 * 365 * 24);
    assert_eq!(nanos(UNIX_EPOCH + years), i64::MAX);
    assert_eq!(nanos(UNIX_EPOCH - years), i64::MIN);
    // Windows counts in steps of 100 ns.
    assert_eq!(nanos(UNIX_EPOCH - Duration::from_nanos(500)), -500);
}

#[test]
fn a_file_that_changed_has_no_fingerprint() {
    let library = Library::new();
    let (file, _) = library.film("a", 1, day(1));
    let fingerprinted = || library.databases.files(library.source).unwrap()[0].fingerprinted;
    let save = |stat| {
        let saved = library.write(day(1), |batch| batch.save_file(&library.path("a"), stat));
        assert_eq!(saved, file);
    };
    save(stat(1));
    assert!(fingerprinted());
    let later = FileStat {
        size: 1,
        modified: day(2),
    };
    save(later);
    assert!(!fingerprinted());

    // What was read before the change.
    let set = |id, stat| library.write(day(1), |batch| batch.set_fingerprint(id, stat, &[1; 32]));
    assert!(!set(file, stat(1)));
    assert!(!set(FileId(99), later));
    assert!(!fingerprinted());
    assert!(set(file, later));
    assert!(fingerprinted());
    let larger = FileStat { size: 2, ..later };
    save(larger);
    assert!(!fingerprinted());
    assert!(!set(file, later));
    library.gone(file, day(3));
    assert!(!set(file, larger));
    assert!(!fingerprinted());
}

#[test]
fn a_file_that_comes_back_is_the_same() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    library.matched(item, &film(7), day(1));
    let before = library.dump();
    library.gone(file, day(2));
    library.gone(file, day(3));
    let since = library.rows("SELECT gone FROM files");
    assert_eq!(since, [millis(day(2)).to_string()]);
    let stored = &library.databases.files(library.source).unwrap()[0];
    assert!(stored.gone && stored.fingerprinted);
    assert_eq!(library.change("a", 1, day(4)), file);
    assert_eq!(library.dump(), before);
}

#[test]
fn a_batch_that_fails_saves_nothing() {
    let library = Library::new();
    let before = library.dump();
    let save = |batch: &LibraryBatch<'_>| batch.save_file(&library.path("a"), stat(1));
    let failed: Result<(), _> = library.databases.write(day(1), |batch| {
        save(batch)?;
        Err(DbError::NoBackup)
    });
    assert_eq!(failed, Err(DbError::NoBackup));
    assert_eq!(library.dump(), before);
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        library.databases.write(day(1), |batch| -> Result<(), _> {
            save(batch)?;
            panic!("on purpose");
        })
    }));
    assert!(panicked.is_err());
    assert_eq!(library.dump(), before);
    library.write(day(1), save);
    assert_ne!(library.dump(), before);
}

#[test]
fn a_batch_that_cannot_be_committed_is_an_error() {
    let library = Library::new();
    // SQLite checks a deferred reference when it commits.
    library.databases.library.lock()
        .execute_batch(
            "CREATE TABLE late (file INTEGER REFERENCES files DEFERRABLE INITIALLY DEFERRED);
            CREATE TRIGGER break_commit AFTER INSERT ON files BEGIN INSERT INTO late VALUES (-1); END;",
        )
        .unwrap();
    let saved = library
        .databases
        .write(day(1), |batch| batch.save_file(&library.path("a"), stat(1)));
    assert_eq!(saved, Err(sqlite_error(DbFile::Library, 787)));
    assert_eq!(library.databases.files(library.source), Ok(vec![]));
}

#[test]
fn a_position_is_saved_while_a_batch_is_open() {
    let library = Library::new();
    let user = library.databases.user();
    let position = MediaTime::from_nanos(5);
    std::thread::scope(|scope| {
        library.write(day(1), |batch| {
            batch.save_file(&library.path("a"), stat(1))?;
            let (sender, receiver) = std::sync::mpsc::channel();
            scope.spawn(move || {
                let saved = user.set_position(&film(1), position, day(1));
                sender.send(saved).unwrap();
            });
            let saved = receiver.recv_timeout(Duration::from_secs(20));
            assert_eq!(saved, Ok(Ok(())));
            Ok(())
        });
    });
    assert_eq!(user.item_state(&film(1)).unwrap().position, position);
}

#[test]
fn parts_that_are_taken_and_shows_that_are_missing_are_refused() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    let second = library.change("b", 2, day(1));
    let add = |file, part| {
        library
            .databases
            .write(day(1), |batch| batch.add_part(item, file, part))
    };
    assert_eq!(add(second, 1), Err(sqlite_error(DbFile::Library, 2067)));
    assert_eq!(add(file, 2), Err(sqlite_error(DbFile::Library, 1555)));
    let episode = ItemKind::Episode {
        show: ItemId(99),
        season: None,
        episode: 1,
    };
    let added = library
        .databases
        .write(day(1), |batch| batch.add_item(episode, "", None));
    assert_eq!(added, Err(sqlite_error(DbFile::Library, 787)));
}

#[test]
fn items_keep_what_their_name_tells() {
    let library = Library::new();
    library.write(day(1), |batch| {
        let show = batch.add_show(&show_key("static bloom"), "Static Bloom", Some(2019))?;
        let again = batch.add_show(&show_key("static bloom"), "Static bloom", None)?;
        assert_eq!(again, show);
        assert_ne!(batch.add_show(&show_key("static"), "Static", None)?, show);
        batch.add_item(ItemKind::Film, "Glass Harbour", Some(1994))?;
        let episode = |season| ItemKind::Episode {
            show,
            season,
            episode: 5,
        };
        batch.add_item(episode(Some(0)), "Pilot", None)?;
        batch.add_item(episode(None), "", None)?;
        batch.add_item(ItemKind::Other, "clip", None)
    });
    let sql = "SELECT kind, title, year, show, season, episode, key, state FROM items ORDER BY id";
    assert_eq!(
        library.rows(sql),
        [
            "show|Static Bloom|2019|-|-|-|name:show:static bloom:|none",
            "show|Static|-|-|-|-|name:show:static:|none",
            "film|Glass Harbour|1994|-|-|-|-|none",
            "episode|Pilot|-|1|0|5|-|none",
            "episode||-|1|-|5|-|none",
            "other|clip|-|-|-|-|-|none",
        ]
    );
    let added = library.rows("SELECT DISTINCT added FROM items");
    assert_eq!(added, [millis(day(1)).to_string()]);
}

#[test]
fn the_first_part_gives_the_key() {
    let library = Library::new();
    let (first, item) = library.add("cd1", 1, ItemKind::Film, day(1));
    let second = library.change("cd2", 2, day(1));
    library.write(day(1), |batch| batch.add_part(item, second, 2));
    library.fingerprint(second, 2, day(1));
    assert_eq!(library.key_of(item), None);
    library.fingerprint(first, 1, day(1));
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));

    // The second part was there first.
    let second = library.change("ii", 4, day(1));
    let item = library.write(day(1), |batch| {
        let item = batch.add_item(ItemKind::Film, "ii", None)?;
        batch.add_part(item, second, 2)?;
        Ok(item)
    });
    library.fingerprint(second, 4, day(1));
    assert_eq!(library.key_of(item).as_deref(), Some(key(4).as_str()));
    library.watch(&key(4));
    let first = library.change("i", 3, day(2));
    library.write(day(2), |batch| batch.add_part(item, first, 1));
    library.fingerprint(first, 3, day(2));
    assert_eq!(library.key_of(item).as_deref(), Some(key(3).as_str()));
    assert!(library.watched(&key(3)));
}

/// A show with the two episodes of one file.
fn double_episode(library: &Library) -> (FileId, [ItemId; 2]) {
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    let kind = |episode| ItemKind::Episode {
        show,
        season: Some(1),
        episode,
    };
    let (file, first) = library.add("e12", 1, kind(1), day(1));
    let second = library.write(day(1), |batch| {
        let second = batch.add_item(kind(2), "second", None)?;
        batch.add_part(second, file, 1)?;
        Ok(second)
    });
    library.fingerprint(file, 1, day(1));
    (file, [first, second])
}

#[test]
fn two_episodes_in_a_file_share_their_state_until_they_have_a_match() {
    let library = Library::new();
    let (file, [first, second]) = double_episode(&library);
    assert_eq!(library.key_of(first).as_deref(), Some(key(1).as_str()));
    assert_eq!(library.key_of(second), library.key_of(first));
    library.watch(&key(1));
    let keys = [1, 2].map(|episode| ItemKey::episode(7, 1, episode));
    library.matched(first, &keys[0], day(2));
    library.matched(second, &keys[1], day(2));
    assert!(keys.iter().all(|key| library.watched(key)));

    // Both turn out to be the same episode: the file is in it once.
    assert_eq!(library.matched(second, &keys[0], day(3)), first);
    assert_eq!(library.items(), ["Bloom|none|-", "e12|found|e12 1.1"]);
    library.gone(file, day(3));
    library.clean_up(day(34));
    assert_eq!(library.items(), [""; 0]);
}

#[test]
fn a_file_that_changes_in_place_keeps_its_history() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    library.watch(&key(1));
    library.change("a", 2, day(2));
    // Until the new content is known the old key counts.
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));
    library.fingerprint(file, 2, day(3));
    assert_eq!(library.key_of(item).as_deref(), Some(key(2).as_str()));
    assert!(library.watched(&key(1)) && library.watched(&key(2)));
    let old = library.rows("SELECT * FROM old_keys");
    assert_eq!(old, [format!("{}|{}", key(1).as_str(), millis(day(3)))]);

    // The same content under a new time.
    let touched = FileStat {
        modified: day(4),
        ..stat(2)
    };
    library.write(day(4), |batch| {
        batch.save_file(&library.path("a"), touched)?;
        batch.set_fingerprint(file, touched, &[2; 32])
    });
    assert_eq!(library.rows("SELECT * FROM old_keys"), old);
}

#[test]
fn renumbered_episodes_keep_their_own_history() {
    let library = Library::new();
    let first = library.film("e1", 1, day(1));
    let second = library.film("e2", 2, day(1));
    let third = library.film("e3", 3, day(1));
    library.watch(&key(3));
    // e1 goes, e2 becomes e1 and e3 becomes e2.
    library.gone(third.0, day(2));
    library.change("e1", 2, day(2));
    library.change("e2", 3, day(2));
    library.fingerprint(first.0, 2, day(2));
    library.fingerprint(second.0, 3, day(2));
    assert_eq!(library.key_of(first.1).as_deref(), Some(key(2).as_str()));
    assert_eq!(library.key_of(second.1).as_deref(), Some(key(3).as_str()));
    let watched = [1, 2, 3].map(|content| library.watched(&key(content)));
    assert_eq!(watched, [false, false, true]);

    // Back again: no item has the key of the first any more, but the library remembers it.
    library.watch(&key(2));
    library.change("e1", 1, day(3));
    library.fingerprint(first.0, 1, day(3));
    assert!(!library.watched(&key(1)));
}

#[test]
fn a_file_that_becomes_a_copy_of_another_brings_no_history() {
    let library = Library::new();
    library.film("a", 1, day(1));
    let (file, item) = library.film("b", 2, day(1));
    library.watch(&key(2));
    library.change("b", 1, day(2));
    library.fingerprint(file, 1, day(2));
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));
    assert!(!library.watched(&key(1)) && library.watched(&key(2)));
}

#[test]
fn a_renamed_file_without_a_match_takes_the_new_name() {
    let library = Library::new();
    let (file, _) = library.film("Some Flm", 1, day(1));
    library.watch(&key(1));
    library.gone(file, day(2));
    let (new, item) = library.add("Some Film", 1, ItemKind::Film, day(2));
    library.fingerprint(new, 1, day(2));
    assert_eq!(library.items(), ["Some Film|none|Some Film 1.1"]);
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));
    let files = library.databases.files(library.source).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].id, file);
    assert!(!files[0].gone && files[0].fingerprinted);
    // It was not added a second time.
    let added = library.rows("SELECT added FROM items");
    assert_eq!(added, [millis(day(1)).to_string()]);
    library.clean_up(day(90));
    assert!(library.watched(&key(1)));
}

#[test]
fn a_moved_file_is_the_one_that_went_last() {
    let library = Library::new();
    let first = library.film("a", 1, day(1)).0;
    let last = library.film("b", 1, day(1)).0;
    let middle = library.film("c", 1, day(1)).0;
    for (file, number) in [(first, 2), (last, 4), (middle, 3)] {
        library.gone(file, day(number));
    }
    library.film("d", 1, day(5));
    let files = library.rows("SELECT id FROM files WHERE path = 'd'");
    assert_eq!(files, [last.0.to_string()]);
    assert_eq!(
        library.items(),
        ["a|none|-a 1.1", "c|none|-c 1.1", "d|none|d 1.1"]
    );
}

#[test]
fn a_moved_file_keeps_its_match() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("More", "/more")
        .unwrap();
    let (file, item) = library.film("a", 1, day(1));
    library.write(day(1), |batch| batch.set_match(item, &film(7), true));
    library.gone(file, day(2));
    let path = VPath::new(other, "b").unwrap();
    let moved = FileStat {
        modified: day(3),
        ..stat(1)
    };
    library.write(day(3), |batch| {
        let new = batch.save_file(&path, moved)?;
        let item = batch.add_item(ItemKind::Film, "b", None)?;
        batch.add_part(item, new, 1)?;
        batch.set_fingerprint(new, moved, &[1; 32])
    });
    assert_eq!(library.items(), ["a|chosen|b 1.1"]);
    assert_eq!(library.key_of(item).as_deref(), Some("tmdb:movie:7"));
    let expected = LibraryFile {
        id: file,
        path,
        stat: moved,
        gone: false,
        fingerprinted: true,
    };
    assert_eq!(library.databases.files(other), Ok(vec![expected]));
    assert_eq!(library.databases.files(library.source), Ok(vec![]));
}

#[test]
fn a_renamed_show_folder_leaves_no_empty_show() {
    let library = Library::new();
    let (file, [first, _]) = double_episode(&library);
    library
        .databases
        .library
        .lock()
        .execute("UPDATE items SET added = 5 WHERE id = ?1", [first.0])
        .unwrap();
    library.gone(file, day(2));
    let new = library.write(day(2), |batch| {
        let show = batch.add_show(&show_key("static bloom"), "Static Bloom", None)?;
        let file = batch.save_file(&library.path("new"), stat(1))?;
        for episode in [1, 2] {
            let kind = ItemKind::Episode {
                show,
                season: Some(1),
                episode,
            };
            let item = batch.add_item(kind, "new", None)?;
            batch.add_part(item, file, 1)?;
        }
        Ok(file)
    });
    library.fingerprint(new, 1, day(2));
    assert_eq!(
        library.items(),
        [
            "Static Bloom|none|-",
            "new|none|new 1.1",
            "new|none|new 1.1"
        ]
    );
    // The earliest time of the items that the file had.
    let sql = "SELECT DISTINCT added FROM items WHERE kind = 'episode'";
    assert_eq!(library.rows(sql), ["5"]);
}

#[test]
fn only_a_new_file_takes_the_place_of_one_that_is_gone() {
    let library = Library::new();
    // The first is still there, so the second is a copy.
    let (first, _) = library.film("a", 1, day(1));
    let (copy, item) = library.film("b", 1, day(1));
    assert_eq!(library.items(), ["a|none|a 1.1", "b|none|b 1.1"]);
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));

    // A file that had other content before keeps its item.
    library.change("b", 2, day(2));
    library.fingerprint(copy, 2, day(2));
    library.gone(first, day(3));
    library.change("b", 1, day(3));
    library.fingerprint(copy, 1, day(3));
    assert_eq!(library.items(), ["a|none|-a 1.1", "b|none|b 1.1"]);

    // The hash alone is not the fingerprint.
    let larger = FileStat {
        size: 9,
        modified: day(0),
    };
    library.write(day(3), |batch| {
        let file = batch.save_file(&library.path("c"), larger)?;
        let item = batch.add_item(ItemKind::Film, "c", None)?;
        batch.add_part(item, file, 1)?;
        batch.set_fingerprint(file, larger, &[1; 32])
    });
    assert_eq!(library.items().len(), 3);
}

#[test]
fn a_match_takes_the_state_along() {
    let library = Library::new();
    let (_, item) = library.film("a", 1, day(1));
    library.watch(&key(1));
    library
        .databases
        .user()
        .set_favourite(&film(7), true)
        .unwrap();
    library.write(day(2), |batch| batch.needs_review(item));
    assert_eq!(library.items(), ["a|review|a 1.1"]);
    for _ in 0..2 {
        assert_eq!(library.matched(item, &film(7), day(2)), item);
        assert_eq!(library.items(), ["a|found|a 1.1"]);
    }
    let state = library.databases.user().item_state(&film(7)).unwrap();
    assert!(state.watched && state.favourite);
    let old = library.rows("SELECT * FROM old_keys");
    assert_eq!(old, [format!("{}|{}", key(1).as_str(), millis(day(2)))]);

    // A match is not taken back because of a doubt, and it does not follow the content.
    library.write(day(3), |batch| batch.needs_review(item));
    library.film("a2", 9, day(3));
    let file = library.change("a", 2, day(3));
    library.fingerprint(file, 2, day(3));
    assert_eq!(library.key_of(item).as_deref(), Some("tmdb:movie:7"));

    library.write(day(4), |batch| batch.set_match(item, &film(8), true));
    assert_eq!(library.items()[0], "a|chosen|a 1.1");
    assert!(library.watched(&film(8)));
    let missing = library.write(day(4), |batch| batch.set_match(ItemId(99), &film(8), true));
    assert_eq!(missing, None);
}

#[test]
fn files_of_one_title_are_its_versions() {
    let library = Library::new();
    let (_, first) = library.film("a", 1, day(1));
    let (_, second) = library.film("b", 2, day(1));
    let part = library.change("b2", 3, day(1));
    library.write(day(1), |batch| batch.add_part(second, part, 2));
    let (_, third) = library.film("c", 4, day(1));
    library.watch(&key(2));
    assert_eq!(library.matched(first, &film(7), day(2)), first);
    // The same file without a match does not count.
    assert_eq!(library.matched(second, &film(7), day(2)), first);
    assert_eq!(library.matched(third, &film(7), day(2)), first);
    assert_eq!(library.items(), ["a|found|a 1.1, b 2.1, b2 2.2, c 3.1"]);
    assert!(library.watched(&film(7)));
    let old = library.rows("SELECT key FROM old_keys");
    assert_eq!(old.len(), 3);
}

#[test]
fn episodes_move_to_the_show_with_the_same_match() {
    let library = Library::new();
    let (_, [first, second]) = double_episode(&library);
    let shows = library.write(day(1), |batch| {
        let other = batch.add_show(&show_key("other"), "Other", None)?;
        Ok([ItemId(1), other])
    });
    let kind = ItemKind::Episode {
        show: shows[1],
        season: Some(1),
        episode: 3,
    };
    let (_, third) = library.add("e3", 3, kind, day(1));
    assert_eq!(
        library.matched(shows[1], &ItemKey::show(7), day(2)),
        shows[1]
    );
    assert_eq!(
        library.matched(shows[0], &ItemKey::show(7), day(2)),
        shows[1]
    );
    let sql = "SELECT id FROM items WHERE show = 4 ORDER BY id";
    let expected = [first, second, third].map(|item| item.0.to_string());
    assert_eq!(
        (shows[1], library.rows(sql)),
        (ItemId(4), expected.to_vec())
    );
    assert_eq!(
        library.rows("SELECT id FROM items WHERE kind = 'show'"),
        ["4"]
    );
}

#[test]
fn what_is_missing_goes_after_thirty_days() {
    let library = Library::new();
    let user = library.databases.user();
    let (gone, [first, _]) = double_episode(&library);
    let (_, kept) = library.film("kept", 2, day(1));
    let show = show_key("bloom");
    for key in [&key(1), &key(2), &show] {
        library.watch(key);
    }
    library.gone(gone, day(10));
    library.clean_up(day(40));
    assert_eq!(library.items().len(), 4);
    assert!(library.watched(&key(1)) && library.watched(&show));
    let late = day(40) + Duration::from_millis(1);
    assert_eq!(library.databases.clean_up(late), Ok(false));
    assert_eq!(library.items(), ["kept|none|kept 1.1"]);
    // User state and `old_keys` stay after the library rows are dropped (ADR-0073).
    assert!(library.watched(&key(1)) && library.watched(&show));
    assert_eq!(library.key_of(first), None);
    assert!(library.watched(&key(2)));
    assert!(!library.rows("SELECT * FROM old_keys").is_empty());

    // The key that an item had before its match stays too.
    library.matched(kept, &film(7), day(50));
    library.clean_up(day(81));
    assert!(library.watched(&key(2)) && library.watched(&film(7)));
    assert_eq!(user.item_state(&film(7)).unwrap().position, MediaTime::ZERO);
}

#[test]
fn nothing_goes_before_every_source_was_listed_again() {
    let library = Library::new();
    let user = library.databases.user();
    let (file, _) = library.film("a", 1, day(1));
    library.watch(&key(1));
    let other = user.add_source("Drive", "/drive").unwrap();
    library.gone(file, day(10));
    let item_kept = || {
        library.databases.clean_up(day(90)).unwrap();
        assert!(library.watched(&key(1)));
        library.items().len() == 1
    };
    library.listed(library.source, day(90));
    assert!(item_kept(), "never listed");
    library.listed(other, day(10));
    assert!(item_kept(), "listed when it went");
    library.listed(other, day(11));
    library.listed(library.source, day(10));
    assert!(item_kept(), "the other source");
    library.listed(library.source, day(11));
    assert!(!item_kept());
    assert!(library.watched(&key(1)));
}

#[test]
fn a_key_that_is_still_in_use_keeps_its_state() {
    let library = Library::new();
    let user = library.databases.user();
    // A copy of the missing file, a missing file that was played outside of the library, and a key that went lately.
    let (gone, _) = library.film("a", 1, day(1));
    library.film("copy", 1, day(1));
    let (played, _) = library.film("b", 2, day(1));
    let (twin, _) = library.film("c", 3, day(1));
    let (_, late) = library.film("d", 3, day(1));
    for content in 1..=3 {
        library.watch(&key(content));
    }
    for file in [gone, played, twin] {
        library.gone(file, day(10));
    }
    user.set_position(&key(2), MediaTime::ZERO, day(70))
        .unwrap();
    library.matched(late, &film(7), day(80));
    library.clean_up(day(90));
    assert_eq!(library.items(), ["copy|none|copy 1.1", "d|found|d 1.1"]);
    assert_eq!(
        [1, 2, 3].map(|content| library.watched(&key(content))),
        [true; 3]
    );
    library.clean_up(day(111));
    assert_eq!(
        [1, 2, 3].map(|content| library.watched(&key(content))),
        [true; 3]
    );
}

#[test]
fn a_key_is_missing_since_its_last_item_lost_it() {
    let library = Library::new();
    let (first, _) = library.film("a", 1, day(1));
    let (copy, _) = library.film("b", 1, day(1));
    library.watch(&key(1));
    for (path, file, content, now) in [("a", first, 2, day(5)), ("b", copy, 3, day(50))] {
        library.change(path, content, now);
        library.fingerprint(file, content, now);
    }
    library.clean_up(day(80));
    assert!(library.watched(&key(1)));
    library.clean_up(day(81));
    assert!(library.watched(&key(1)));
    assert_eq!(library.rows("SELECT key FROM old_keys"), [key(1).as_str()]);
}

#[test]
fn the_state_of_a_match_waits_for_titles_without_one() {
    let library = Library::new();
    let (gone, item) = library.film("a", 1, day(1));
    library.matched(item, &film(7), day(1));
    library.watch(&film(7));
    library.gone(gone, day(10));
    // A better copy that could not be looked up yet, and a video that nobody looks up.
    let (_, better) = library.film("better", 2, day(10));
    let (clip, _) = library.add("clip", 3, ItemKind::Other, day(1));
    library.fingerprint(clip, 3, day(1));
    for now in [90, 91] {
        library.clean_up(day(now));
        assert_eq!(library.items().len(), 2);
        assert!(library.watched(&film(7)));
        library.write(day(90), |batch| batch.needs_review(better));
    }
    library.matched(better, &film(8), day(92));
    library.clean_up(day(92));
    assert!(library.watched(&film(7)));
}

/// A film that is there in a source.
fn film_in(library: &Library, source: SourceId, path: &str, content: u8, now: SystemTime) {
    library.write(now, |batch| {
        let file = batch.save_file(&VPath::new(source, path).unwrap(), stat(content.into()))?;
        let item = batch.add_item(ItemKind::Film, path, None)?;
        batch.add_part(item, file, 1)?;
        batch.set_fingerprint(file, stat(content.into()), &[content; 32])
    });
}

#[test]
fn removing_a_source_keeps_the_history_of_renamed_files() {
    // The only source, or one of two.
    for alone in [false, true] {
        let library = Library::new();
        let user = library.databases.user();
        let (file, _) = library.film("a", 1, day(1));
        library.watch(&key(1));
        library.gone(file, day(2));
        library.film("a renamed", 1, day(2));
        let add = || user.add_source("Drive", "/drive").unwrap();
        let other = (!alone).then(add);
        user.remove_source(library.source).unwrap();
        library.databases.clean_up(day(90)).unwrap();
        let other = other.unwrap_or_else(add);
        for now in [91, 200] {
            library.listed(other, day(now));
            library.databases.clean_up(day(now)).unwrap();
            assert!(library.watched(&key(1)));
        }
    }
}

#[test]
fn a_copy_joins_the_match_in_any_order() {
    for order in 0..4 {
        let library = Library::new();
        let other = library
            .databases
            .user()
            .add_source("Drive", "/drive")
            .unwrap();
        let (file, item) = library.add("vid", 1, ItemKind::Other, day(1));
        library.fingerprint(file, 1, day(1));
        library.watch(&key(1));
        let copy = || film_in(&library, other, "Film", 1, day(5));
        let choose = || library.write(day(5), |batch| batch.set_match(item, &film(7), true));
        let gone = || library.gone(file, day(6));
        match order {
            0 => {
                choose();
                copy();
                gone();
            }
            1 => {
                choose();
                gone();
                copy();
            }
            2 => {
                copy();
                choose();
                gone();
            }
            _ => {
                copy();
                gone();
                choose();
            }
        }
        library.listed(other, day(90));
        library.clean_up(day(90));
        assert_eq!(library.items().len(), 1, "order {order}");
        assert!(
            library.items()[0].starts_with("vid|chosen|Film "),
            "order {order}"
        );
        assert_eq!(library.key_of(item).as_deref(), Some("tmdb:movie:7"));
        assert!(library.watched(&film(7)), "order {order}");
    }
}

/// A film in two parts with the given contents.
fn two_parts(
    library: &Library,
    names: [&str; 2],
    contents: [u8; 2],
    now: SystemTime,
) -> ([FileId; 2], ItemId) {
    let (first, item) = library.add(names[0], contents[0], ItemKind::Film, now);
    let second = library.change(names[1], contents[1], now);
    library.write(now, |batch| batch.add_part(item, second, 2));
    ([first, second], item)
}

#[test]
fn copies_of_the_parts_of_a_film_are_one_version() {
    // In any order, also when a version with another first part came in between.
    for order in [[0, 1], [1, 0]] {
        let library = Library::new();
        let (files, item) = two_parts(&library, ["a1", "a2"], [1, 2], day(1));
        library.fingerprint(files[0], 1, day(1));
        library.fingerprint(files[1], 2, day(1));
        library.matched(item, &film(7), day(1));
        let (_, whole) = library.film("whole", 3, day(1));
        library.matched(whole, &film(7), day(1));
        let (copies, _) = two_parts(&library, ["b1", "b2"], [1, 2], day(2));
        for part in order {
            library.fingerprint(copies[part], [1, 2][part], day(2));
        }
        assert_eq!(
            library.items(),
            ["a1|found|a1 1.1, a2 1.2, whole 2.1, b1 3.1, b2 3.2"]
        );
    }
}

#[test]
fn two_copies_of_a_film_in_parts_are_not_mixed() {
    let library = Library::new();
    let (files, item) = two_parts(&library, ["a1", "a2"], [1, 2], day(1));
    library.fingerprint(files[0], 1, day(1));
    library.fingerprint(files[1], 2, day(1));
    library.matched(item, &film(7), day(1));
    let (first, _) = two_parts(&library, ["b1", "b2"], [1, 2], day(2));
    let (second, _) = two_parts(&library, ["c1", "c2"], [1, 2], day(2));
    for part in [0, 1] {
        for copies in [first, second] {
            library.fingerprint(copies[part], [1, 2][part], day(2));
        }
    }
    let expected = ["a1|found|a1 1.1, a2 1.2, b1 2.1, b2 2.2, c1 3.1, c2 3.2"];
    assert_eq!(library.items(), expected);

    // The hash alone does not make a copy.
    let larger = FileStat { size: 9, ..stat(1) };
    library.write(day(3), |batch| {
        let file = batch.save_file(&library.path("d"), larger)?;
        let item = batch.add_item(ItemKind::Film, "d", None)?;
        batch.add_part(item, file, 1)?;
        batch.set_fingerprint(file, larger, &[1; 32])
    });
    assert_eq!(library.items().len(), 2);

    // Of two that are gone the first version gets the new part.
    library.gone(first[0], day(4));
    library.gone(second[0], day(4));
    let new = library.change("e1", 5, day(4));
    library.write(day(4), |batch| batch.add_part(item, new, 1));
    let expected = "a1|found|a1 1.1, a2 1.2, e1 2.1, b2 2.2, -c1 3.1, c2 3.2";
    assert_eq!(library.items()[0], expected);
}

#[test]
fn a_new_file_joins_the_episodes_of_its_copy() {
    let library = Library::new();
    let (_, [first, second]) = double_episode(&library);
    library.matched(first, &ItemKey::episode(7, 1, 1), day(1));
    let (copy, _) = library.add("copy", 1, ItemKind::Other, day(2));
    library.fingerprint(copy, 1, day(2));
    let expected = [
        "Bloom|none|-",
        "e12|found|e12 1.1, copy 2.1",
        "second|none|e12 1.1, copy 2.1",
    ];
    assert_eq!(library.items(), expected);
    assert_eq!(library.key_of(second).as_deref(), Some(key(1).as_str()));
}

#[test]
fn both_parts_of_a_film_can_be_renamed() {
    for matched in [false, true] {
        for order in [[0, 1], [1, 0]] {
            let library = Library::new();
            let (files, item) = two_parts(&library, ["a1", "a2"], [1, 2], day(1));
            for (file, content) in files.into_iter().zip([1, 2]) {
                library.fingerprint(file, content, day(1));
            }
            if matched {
                library.matched(item, &film(7), day(1));
            }
            for file in files {
                library.gone(file, day(2));
            }
            let (new, _) = two_parts(&library, ["b1", "b2"], [1, 2], day(2));
            for part in order {
                library.fingerprint(new[part], [1, 2][part], day(2));
            }
            let (item, key) = if matched {
                ("a1|found", film(7))
            } else {
                ("b1|none", key(1))
            };
            assert_eq!(library.items(), [format!("{item}|b1 1.1, b2 1.2")]);
            assert_eq!(library.rows("SELECT key FROM items"), [key.as_str()]);
            assert_eq!(library.databases.files(library.source).unwrap().len(), 2);
        }
    }
}

#[test]
fn a_part_takes_the_place_of_one_that_is_gone() {
    // The same content under a new name, or other content.
    for content in [2, 3] {
        for matched in [false, true] {
            let library = Library::new();
            let (files, item) = two_parts(&library, ["cd1", "cd2"], [1, 2], day(1));
            for (file, content) in files.into_iter().zip([1, 2]) {
                library.fingerprint(file, content, day(1));
            }
            if matched {
                let (_, whole) = library.film("whole", 9, day(1));
                library.matched(whole, &film(7), day(1));
                assert_eq!(library.matched(item, &film(7), day(1)), whole);
            }
            let item = if matched { ItemId(2) } else { item };
            library.gone(files[1], day(2));
            let new = library.change("part2", content, day(2));
            library.write(day(2), |batch| batch.add_part(item, new, 2));
            library.fingerprint(new, content, day(2));
            let expected = if matched {
                "whole|found|whole 1.1, cd1 2.1, part2 2.2"
            } else {
                "cd1|none|cd1 1.1, part2 1.2"
            };
            assert_eq!(library.items(), [expected]);
            // The old one would come back as a new file.
            assert!(
                !library
                    .rows("SELECT path FROM files")
                    .contains(&"cd2".to_owned())
            );
        }
    }
}

#[test]
fn a_part_that_is_gone_stays_while_another_item_has_it() {
    let library = Library::new();
    let (file, [first, _]) = double_episode(&library);
    library.gone(file, day(2));
    let new = library.change("e1", 5, day(2));
    library.write(day(2), |batch| batch.add_part(first, new, 1));
    let expected = ["Bloom|none|-", "e12|none|e1 1.1", "second|none|-e12 1.1"];
    assert_eq!(library.items(), expected);
}

#[test]
fn an_item_of_files_that_are_known_has_a_key_at_once() {
    let library = Library::new();
    let (files, _) = two_parts(&library, ["cd1", "cd2"], [1, 2], day(1));
    library.fingerprint(files[0], 1, day(1));
    let item = library.write(day(2), |batch| {
        let item = batch.add_item(ItemKind::Film, "new", None)?;
        batch.add_part(item, files[1], 2)?;
        batch.add_part(item, files[0], 1).map(|()| item)
    });
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));

    // While the first part is gone, the second one is not taken for the film.
    library.gone(files[0], day(3));
    library.fingerprint(files[1], 2, day(3));
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));
}

#[test]
fn a_clock_that_was_set_back_forgets_nothing_early() {
    let library = Library::new();
    let (file, _) = library.film("a", 1, day(1000));
    library.watch(&key(1));
    let other = library
        .databases
        .user()
        .add_source("Drive", "/drive")
        .unwrap();
    library.listed(other, day(500));
    library.listed(library.source, day(1000));
    library.gone(file, day(1));
    library.listed(library.source, day(1));
    library.listed(other, day(1100));
    let hour = Duration::from_hours(1);
    library.clean_up(day(1000) + hour);
    library.clean_up(day(1030));
    assert_eq!(library.items().len(), 1);
    assert!(library.watched(&key(1)));
    library.clean_up(day(1030) + hour);
    assert_eq!(library.items().len(), 0);
    assert!(library.watched(&key(1)));
}

#[test]
fn the_choice_of_the_user_wins() {
    let library = Library::new();
    let (_, found) = library.film("a", 1, day(1));
    let (_, chosen) = library.film("b", 2, day(1));
    library.matched(found, &film(7), day(1));
    library.write(day(1), |batch| batch.set_match(chosen, &film(7), true));
    assert_eq!(library.items(), ["a|chosen|a 1.1, b 2.1"]);
    // A match that was only found neither replaces it nor makes it less.
    assert_eq!(library.matched(found, &film(8), day(1)), found);
    let (_, third) = library.film("c", 3, day(1));
    library.matched(third, &film(7), day(1));
    assert_eq!(library.items(), ["a|chosen|a 1.1, b 2.1, c 3.1"]);
    assert_eq!(library.key_of(found).as_deref(), Some("tmdb:movie:7"));
}

#[test]
fn a_show_with_a_match_is_found_by_its_names() {
    let library = Library::new();
    let add = |title| {
        library.write(day(1), |batch| {
            batch.add_show(&show_key(title), title, None)
        })
    };
    let (first, second) = (add("bloom"), add("static bloom"));
    library.matched(first, &ItemKey::show(7), day(1));
    assert_eq!(add("bloom"), first);
    library.matched(second, &ItemKey::show(7), day(1));
    assert_eq!(add("static bloom"), first);
    assert_eq!(library.items(), ["bloom|found|-"]);
}

/// The same databases after `library.db` was lost.
fn without_library(library: Library) -> Library {
    let Library {
        databases,
        folder,
        source,
    } = library;
    databases.close().unwrap();
    set_aside(folder.path(), DbFile::Library).unwrap();
    Library {
        databases: Databases::open(folder.path()).ok().unwrap(),
        folder,
        source,
    }
}

#[test]
fn what_the_user_chose_survives_a_lost_library() {
    let library = Library::new();
    let choose = |library: &Library, item, key: &ItemKey| {
        library
            .write(day(1), |batch| batch.set_match(item, key, true))
            .unwrap();
    };
    let (_, [first, second]) = double_episode(&library);
    let episodes = [5, 6].map(|episode| ItemKey::episode(7, 2, episode));
    choose(&library, first, &film(1));
    choose(&library, first, &episodes[0]);
    choose(&library, second, &episodes[1]);
    choose(&library, ItemId(1), &ItemKey::show(7));
    let (file, a) = library.film("a", 2, day(1));
    choose(&library, a, &film(8));
    library.change("a", 3, day(2));
    library.fingerprint(file, 3, day(2));
    let (_, found) = library.film("b", 4, day(1));
    library.matched(found, &film(9), day(1));

    let library = without_library(library);
    double_episode(&library);
    library.film("a", 3, day(3));
    library.film("b", 4, day(3));
    library.film("old", 2, day(3));
    let (changed, unmatched) = (key(3), key(4));
    let expected = [
        ("Bloom", "chosen", "tmdb:show:7"),
        ("e12", "chosen", "tmdb:episode:7:2:5"),
        ("second", "chosen", "tmdb:episode:7:2:6"),
        ("a", "none", changed.as_str()),
        ("b", "none", unmatched.as_str()),
        ("old", "chosen", "tmdb:movie:8"),
    ];
    let expected = expected.map(|(title, state, key)| format!("{title}|{state}|{key}"));
    assert_eq!(
        library.rows("SELECT title, state, key FROM items ORDER BY id"),
        expected
    );
    // A show of another name with the same match.
    let sql = "SELECT count(*) FROM items WHERE kind = 'show'";
    assert_eq!(library.rows(sql), ["1"]);
}

#[test]
fn another_film_under_the_name_of_a_chosen_one_is_not_that_film() {
    // The chosen film has another name now, or is gone, or is there as a version whose match was only found.
    for case in 0..3 {
        let library = Library::new();
        let (file, item) = library.film("movie", 1, day(1));
        library.write(day(1), |batch| batch.set_match(item, &film(7), true));
        describe(&library, item);
        library.watch(&film(7));
        if case == 2 {
            let (_, guess) = library.film("guess", 2, day(1));
            library.matched(guess, &film(7), day(1));
        }
        library.change("movie", 5, day(2));
        library.fingerprint(file, 5, day(2));
        if case == 0 {
            library.film("renamed", 1, day(2));
        }
        let expected: &[_] = match case {
            0 => &["movie|review|movie 1.1", "renamed|chosen|renamed 1.1"],
            1 => &["movie|review|movie 1.1"],
            _ => &["Provider|found|guess 2.1", "movie|review|movie 1.1"],
        };
        assert_eq!(library.items(), expected);
        let review = "SELECT title, year, overview FROM items WHERE state = 'review'";
        assert_eq!(library.rows(review), ["movie|-|-"]);
        let user = library.databases.user();
        assert_eq!(user.choice(key(5).as_str(), ":"), Ok(None));
        assert!(!library.watched(&key(5)) && library.watched(&film(7)));
        // The old content is still the chosen film.
        library.change("movie", 1, day(3));
        library.fingerprint(file, 1, day(3));
        let last = library.items().pop().unwrap();
        assert!(last.contains("|chosen|") || case == 2, "{last}");
        let chosen = library.rows("SELECT count(*) FROM items WHERE state = 'chosen'");
        assert_eq!(chosen, ["1"], "case {case}");
    }
}

#[test]
fn the_state_of_a_chosen_match_waits_while_its_file_needs_review() {
    for kind in [ItemKind::Film, ItemKind::Other] {
        let library = Library::new();
        let (file, item) = library.add("vid", 1, kind, day(1));
        library.fingerprint(file, 1, day(1));
        library.write(day(1), |batch| batch.set_match(item, &film(7), true));
        library.watch(&film(7));
        library.change("vid", 2, day(3));
        library.fingerprint(file, 2, day(3));
        assert_eq!(library.items(), ["vid|review|vid 1.1"]);
        library.clean_up(day(90));
        assert!(library.watched(&film(7)));
    }
}

#[test]
fn a_chosen_file_whose_time_changes_stays_chosen() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    library.write(day(1), |batch| batch.set_match(item, &film(7), true));
    let touched = FileStat {
        modified: day(3),
        ..stat(1)
    };
    library.write(day(3), |batch| {
        batch.save_file(&library.path("a"), touched)?;
        batch.set_fingerprint(file, touched, &[1; 32])
    });
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
    assert_eq!(library.key_of(item), Some("tmdb:movie:7".to_owned()));
}

#[test]
fn a_version_that_starts_with_a_later_part_has_its_own_first_part() {
    let library = Library::new();
    let (_, item) = library.film("whole", 1, day(1));
    library.write(day(1), |batch| batch.set_match(item, &film(7), true));
    let file = library.change("cd2", 2, day(1));
    let second = library.write(day(1), |batch| {
        let second = batch.add_item(ItemKind::Film, "cd2", None)?;
        batch.add_part(second, file, 2)?;
        Ok(second)
    });
    library.fingerprint(file, 2, day(1));
    library.film("copy", 2, day(1));
    library.write(day(1), |batch| batch.set_match(second, &film(7), true));
    library.change("cd2", 5, day(2));
    library.fingerprint(file, 5, day(2));
    assert_eq!(
        library.items(),
        ["whole|chosen|whole 1.1, copy 3.2", "cd2|review|cd2 1.2"]
    );
}

#[test]
fn a_copy_of_a_later_part_that_starts_its_version_brings_its_state() {
    let library = Library::new();
    let user = library.databases.user();
    let (_, item) = library.film("whole", 1, day(1));
    library.matched(item, &film(7), day(1));
    let file = library.change("cd2", 2, day(1));
    let second = library.write(day(1), |batch| {
        let second = batch.add_item(ItemKind::Film, "cd2", None)?;
        batch.add_part(second, file, 2)?;
        Ok(second)
    });
    library.fingerprint(file, 2, day(1));
    library.matched(second, &film(7), day(1));
    library.film("copy", 6, day(1));
    let position = MediaTime::from_nanos(40);
    user.set_position(&key(6), position, day(1)).unwrap();
    library.change("cd2", 6, day(2));
    library.fingerprint(file, 6, day(2));
    assert_eq!(
        library.items(),
        ["whole|found|whole 1.1, cd2 2.2, copy 3.2"]
    );
    assert_eq!(user.item_state(&film(7)).unwrap().position, position);
}

#[test]
fn a_new_copy_does_not_bring_back_a_mark_that_was_removed() {
    let library = Library::new();
    let (_, item) = library.film("a", 1, day(1));
    library.watch(&key(1));
    library.matched(item, &film(7), day(1));
    library.mark(&film(7), false);
    library.film("b", 1, day(2));
    assert_eq!(library.items(), ["a|found|a 1.1, b 2.1"]);
    assert!(!library.watched(&film(7)));
}

#[test]
fn the_first_part_decides_whether_a_chosen_film_is_another() {
    for changed in [0, 1] {
        let library = Library::new();
        let (files, item) = two_parts(&library, ["cd1", "cd2"], [1, 2], day(1));
        // Chosen before the fingerprints are known, and as the second version.
        let (_, whole) = library.film("whole", 9, day(1));
        library.matched(whole, &film(7), day(1));
        library.write(day(1), |batch| batch.set_match(item, &film(7), true));
        for (file, content) in files.into_iter().zip([1, 2]) {
            library.fingerprint(file, content, day(1));
        }
        library.change(["cd1", "cd2"][changed], 5, day(2));
        library.fingerprint(files[changed], 5, day(2));
        let expected: &[_] = if changed == 0 {
            &["whole|found|whole 1.1", "cd1|review|cd1 1.1, cd2 1.2"]
        } else {
            &["whole|chosen|whole 1.1, cd1 2.1, cd2 2.2"]
        };
        assert_eq!(library.items(), expected);
        let choice = |content| library.databases.user().choice(key(content).as_str(), ":");
        assert_eq!(choice(1), Ok(Some("tmdb:movie:7".to_owned())));
        assert_eq!(choice(2), Ok(Some("tmdb:movie:7".to_owned())));
        assert_eq!((choice(5), choice(9)), (Ok(None), Ok(None)));
        if changed == 0 {
            // A match that is found for it now is not a choice, for no part.
            let left = library.databases.write(day(3), |batch| {
                batch.column::<i64>("SELECT item FROM item_files WHERE file = ?1", [files[1].0])
            });
            library.matched(ItemId(left.unwrap()[0]), &film(8), day(3));
            let touched = FileStat {
                modified: day(4),
                ..stat(2)
            };
            library.write(day(4), |batch| {
                batch.save_file(&library.path("cd2"), touched)?;
                batch.set_fingerprint(files[1], touched, &[2; 32])
            });
            assert_eq!(choice(2), Ok(Some("tmdb:movie:7".to_owned())));
        }
    }
}

#[test]
fn a_guess_is_never_saved_as_the_choice_of_the_user() {
    let library = Library::new();
    let (_, item) = library.film("a", 1, day(1));
    library.write(day(1), |batch| batch.set_match(item, &film(7), true));
    let (file, guess) = library.film("b", 2, day(1));
    library.matched(guess, &film(7), day(1));
    let choice = || library.databases.user().choice(key(2).as_str(), ":");
    let touched = FileStat {
        modified: day(3),
        ..stat(2)
    };
    library.write(day(3), |batch| {
        batch.save_file(&library.path("b"), touched)?;
        batch.set_fingerprint(file, touched, &[2; 32])
    });
    assert_eq!(choice(), Ok(None));
    // Neither is a copy of it.
    let (_, copy) = library.film("c", 2, day(4));
    assert_eq!(library.key_of(copy), None);
    assert_eq!(choice(), Ok(None));
    assert_eq!(library.items(), ["a|chosen|a 1.1, b 2.1, c 3.1"]);
}

#[test]
fn a_copy_joins_the_chosen_film_before_a_found_one() {
    let library = Library::new();
    let (file, found) = library.film("a", 1, day(1));
    library.matched(found, &film(7), day(1));
    let (_, chosen) = library.film("b", 2, day(1));
    library.write(day(1), |batch| batch.set_match(chosen, &film(8), true));
    library.change("a", 2, day(2));
    library.fingerprint(file, 2, day(2));
    library.film("c", 2, day(3));
    assert_eq!(library.items(), ["a|found|a 1.1", "b|chosen|b 1.1, c 2.1"]);
}

#[test]
fn a_matched_file_that_becomes_a_copy_takes_its_state() {
    // The other file is there at once, or it still waits for its fingerprint.
    for waits in [false, true] {
        let library = Library::new();
        let user = library.databases.user();
        let (file, item) = library.film("a", 1, day(1));
        library.matched(item, &film(7), day(1));
        let (other, _) = library.film("b", 2, day(1));
        let position = MediaTime::from_nanos(40);
        user.set_position(&key(2), position, day(2)).unwrap();
        let touched = FileStat {
            modified: day(3),
            ..stat(2)
        };
        let save = || library.write(day(3), |batch| batch.save_file(&library.path("b"), touched));
        let read = || {
            library.write(day(3), |batch| {
                batch.set_fingerprint(other, touched, &[2; 32])
            })
        };
        if waits {
            save();
        }
        library.change("a", 2, day(3));
        library.fingerprint(file, 2, day(3));
        if waits {
            assert!(read());
        }
        assert_eq!(library.items(), ["a|found|a 1.1, b 2.1"]);
        library.gone(other, day(4));
        library.clean_up(day(90));
        assert_eq!(user.item_state(&film(7)).unwrap().position, position);
    }
}

#[test]
fn the_state_of_a_later_part_is_not_that_of_the_film() {
    let library = Library::new();
    library.film("alone", 2, day(1));
    library.watch(&key(2));
    let (files, item) = two_parts(&library, ["cd1", "cd2"], [1, 2], day(1));
    library.fingerprint(files[0], 1, day(1));
    library.fingerprint(files[1], 2, day(1));
    library.matched(item, &film(7), day(2));
    assert_eq!(library.items(), ["cd1|found|cd1 1.1, cd2 1.2, alone 2.2"]);
    assert!(!library.watched(&film(7)));
}

#[test]
fn an_item_stays_until_the_end_of_its_batch() {
    let library = Library::new();
    let (first, item) = library.film("cd1", 1, day(1));
    library.write(day(1), |batch| batch.set_match(item, &film(7), true));
    let second = library.change("cd2", 2, day(2));
    // The first file alone would make the new item the chosen film.
    library.write(day(2), |batch| {
        let item = batch.add_item(ItemKind::Film, "new", None)?;
        batch.add_part(item, first, 1)?;
        batch.add_part(item, second, 2)
    });
    assert_eq!(library.items().len(), 1);
    assert!(library.items()[0].contains("cd2 "));
}

#[test]
fn a_match_in_the_batch_that_adds_a_file_keeps_state_and_choice() {
    for chosen in [false, true] {
        let library = Library::new();
        let (_, item) = library.film("a", 1, day(1));
        library.watch(&key(1));
        if chosen {
            library.write(day(1), |batch| batch.set_match(item, &film(7), true));
        }
        // The library is lost, and everything is known before the item is made.
        let library = without_library(library);
        let matched = library.write(day(2), |batch| {
            let file = batch.save_file(&library.path("a"), stat(1))?;
            batch.set_fingerprint(file, stat(1), &[1; 32])?;
            let item = batch.add_item(ItemKind::Film, "a", None)?;
            batch.add_part(item, file, 1)?;
            batch.set_match(item, &film(8), false)
        });
        let expected = film(if chosen { 7 } else { 8 });
        assert_eq!(
            library.key_of(matched.unwrap()),
            Some(expected.as_str().to_owned())
        );
        assert!(library.watched(&expected));
    }
}

#[test]
fn threads_leave_the_library_sound() {
    let library = Library::new();
    std::thread::scope(|scope| {
        for thread in 0..3_u8 {
            let library = &library;
            scope.spawn(move || {
                for number in 0..40_u8 {
                    let content = number % 20 + 1 + thread * 10;
                    let path = format!("{thread}/{number}");
                    let (file, item) = library.film(&path, content, day(1));
                    if number % 3 == 0 {
                        let key = film(u64::from(content % 7));
                        library.write(day(2), |batch| batch.set_match(item, &key, false));
                    }
                    if number % 5 == 0 {
                        library.gone(file, day(3));
                        library.clean_up(day(90));
                    }
                }
            });
        }
        for _ in 0..100 {
            let user = library.databases.user();
            user.set_position(&film(1), MediaTime::ZERO, day(1))
                .unwrap();
        }
    });
    assert_eq!(library.rows("PRAGMA integrity_check"), ["ok"]);
    assert_eq!(library.rows("PRAGMA foreign_key_check"), [""; 0]);
    let lost = "SELECT id FROM files WHERE id NOT IN (SELECT file FROM item_files)";
    assert_eq!(library.rows(lost), [""; 0]);
}

#[test]
fn removing_a_source_keeps_the_history() {
    let library = Library::new();
    let user = library.databases.user();
    library.film("a", 1, day(1));
    let other = user.add_source("Drive", "/drive").unwrap();
    library.write(day(1), |batch| {
        let file = batch.save_file(&VPath::new(other, "b").unwrap(), stat(2))?;
        let item = batch.add_item(ItemKind::Film, "b", None)?;
        batch.add_part(item, file, 1)?;
        batch.set_fingerprint(file, stat(2), &[2; 32])
    });
    library.watch(&key(1));
    library.watch(&key(2));
    user.remove_source(other).unwrap();
    library.clean_up(day(2));
    assert_eq!(library.items(), ["a|none|a 1.1"]);
    library.clean_up(day(90));
    user.remove_source(library.source).unwrap();
    library.databases.clean_up(day(200)).unwrap();
    assert_eq!(library.items(), [""; 0]);
    assert!(library.watched(&key(1)) && library.watched(&key(2)));
}

#[test]
fn a_rebuilt_library_forgets_nothing() {
    let library = Library::new();
    let (file, _) = library.film("a", 1, day(1));
    library.watch(&key(1));
    library.gone(file, day(10));
    let library = without_library(library);
    library.clean_up(day(90));
    library.clean_up(day(200));
    assert!(library.watched(&key(1)));
    library.film("b", 1, day(201));
    assert!(library.watched(&key(1)));
}

#[test]
fn a_path_that_koma_does_not_write_is_an_unknown_value() {
    let library = Library::new();
    library.change("a", 1, day(1));
    library
        .databases
        .library
        .lock()
        .execute_batch("UPDATE files SET path = '../a';")
        .unwrap();
    let unknown = DbError::UnknownValue(DbFile::Library);
    let files = library.databases.files(library.source);
    assert_eq!(files, Err(unknown));
}

#[test]
fn files_that_cannot_be_read_are_an_error() {
    let library = Library::new();
    library
        .databases
        .library
        .lock()
        .execute_batch("DROP TABLE files;")
        .unwrap();
    let files = library.databases.files(library.source);
    assert_eq!(files, Err(sqlite_error(DbFile::Library, 1)));
}

/// Lets the `left`-th statement from now fail, on either file, and none after it.
/// Gives the item the title of a provider.
fn titled(library: &Library, item: ItemId, title: &str) {
    let metadata = ItemMetadata {
        title: Some(title.to_owned()),
        ..ItemMetadata::default()
    };
    library.write(day(1), |batch| batch.save_metadata(item, &metadata));
}

/// The title and the name of each file, by path.
fn names(library: &Library) -> Vec<String> {
    library.rows(
        "SELECT path, name_title FROM files LEFT JOIN item_files ON file = files.id ORDER BY path, item",
    )
}

#[test]
fn the_name_of_an_item_is_that_of_its_first_file() {
    let library = Library::new();
    // The version that becomes the second one has the lower file id.
    let (_, second) = library.film("b", 1, day(1));
    let (_, first) = library.film("a", 2, day(1));
    library.matched(first, &film(7), day(1));
    library.matched(second, &film(7), day(1));
    assert_eq!(library.items(), ["a|found|a 1.1, b 2.1"]);
    titled(&library, first, "Provider");
    let blank = ItemMetadata::default();
    library.write(day(1), |batch| batch.save_metadata(first, &blank));
    assert_eq!(library.items(), ["a|found|a 1.1, b 2.1"]);

    // The second part was there first and has the lower file id, and a name of its own.
    let file = library.change("d", 3, day(1));
    let item = library.write(day(1), |batch| {
        let item = batch.add_item(ItemKind::Film, "d", None)?;
        batch.add_part(item, file, 2)?;
        Ok(item)
    });
    let file = library.change("c", 4, day(1));
    library.write(day(1), |batch| batch.add_part(item, file, 1));
    // The names are those of the parts as they would have been stored.
    library
        .databases
        .library
        .lock()
        .execute(
            "UPDATE files SET name_title = path WHERE path IN ('c', 'd')",
            [],
        )
        .unwrap();
    library.write(day(1), |batch| batch.save_metadata(item, &blank));
    let sql = format!("SELECT title FROM items WHERE id = {}", item.0);
    assert_eq!(library.rows(&sql), ["c"]);
    // A file without a name is passed over.
    library
        .databases
        .library
        .lock()
        .execute("UPDATE files SET name_title = NULL WHERE path = 'c'", [])
        .unwrap();
    library.write(day(1), |batch| batch.save_metadata(item, &blank));
    assert_eq!(library.rows(&sql), ["d"]);
}

#[test]
fn a_show_is_named_by_the_first_of_its_names() {
    let library = Library::new();
    let shows = ["zed", "abe"].map(|name| {
        let key = show_key(name);
        library.write(day(1), |batch| {
            let show = batch.add_show(&key, name, None)?;
            let file = batch.save_file(
                &library.path(name),
                stat(name.len() as u64 + u64::from(name.as_bytes()[0])),
            )?;
            let kind = ItemKind::Episode {
                show,
                season: Some(1),
                episode: 1,
            };
            let item = batch.add_item(kind, "Part", None)?;
            batch.add_part(item, file, 1)?;
            Ok(show)
        })
    });
    for show in shows {
        library.matched(show, &ItemKey::show(7), day(1));
    }
    let sql = "SELECT count(*) FROM items WHERE kind = 'show'";
    assert_eq!(library.rows(sql), ["1"]);
    let show = ItemId(
        library.rows("SELECT id FROM items WHERE kind = 'show'")[0]
            .parse()
            .unwrap(),
    );
    titled(&library, show, "Provider");
    library.write(day(1), |batch| {
        batch.save_metadata(show, &ItemMetadata::default())
    });
    assert_eq!(
        library.rows("SELECT title FROM items WHERE kind = 'show'"),
        ["abe"]
    );
}

#[test]
fn a_later_part_of_a_matched_film_has_the_name_of_the_first() {
    let library = Library::new();
    let (_, item) = library.film("a", 1, day(1));
    library.matched(item, &film(7), day(1));
    titled(&library, item, "Provider");
    let second = library.change("b", 2, day(1));
    library.write(day(1), |batch| batch.add_part(item, second, 2));
    assert_eq!(names(&library), ["a|a", "b|a"]);

    // Also when the part that it takes the place of was the only one.
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    library.matched(item, &film(7), day(1));
    titled(&library, item, "Provider");
    library.gone(file, day(2));
    let new = library.change("b", 2, day(2));
    library.write(day(2), |batch| batch.add_part(item, new, 1));
    assert_eq!(names(&library), ["b|a"]);
}

#[test]
fn a_moved_file_brings_its_new_name() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    library.matched(item, &film(7), day(1));
    titled(&library, item, "Provider");
    library.gone(file, day(2));
    let (moved, _) = library.add("b", 1, ItemKind::Film, day(2));
    library.fingerprint(moved, 1, day(2));
    assert_eq!(library.items(), ["Provider|found|b 1.1"]);
    assert_eq!(names(&library), ["b|b"]);
}

/// The day on which each show was added, by id. It must be the day of its latest episode.
fn show_days(library: &Library) -> Vec<String> {
    library.rows(
        "SELECT added / 86400000 - 20000 FROM items i WHERE kind = 'show'
            AND added = (SELECT max(added) FROM items e WHERE e.show = i.id) ORDER BY id",
    )
}

/// Adds an episode of the show, in a file of its own with this content, and its fingerprint.
fn episode_of(
    library: &Library,
    show: ItemId,
    number: u16,
    path: &str,
    content: u8,
    now: SystemTime,
) -> (FileId, ItemId) {
    let kind = ItemKind::Episode {
        show,
        season: Some(1),
        episode: number,
    };
    let added = library.add(path, content, kind, now);
    library.fingerprint(added.0, content, now);
    added
}

#[test]
fn an_episode_that_gets_another_number_keeps_the_time_of_its_show() {
    let library = Library::new();
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    let (file, _) = episode_of(&library, show, 1, "e1", 1, day(1));
    library.gone(file, day(2));
    episode_of(&library, show, 2, "e2", 1, day(5));
    assert_eq!(show_days(&library), ["1"]);

    // Of an episode in two parts the other one stays, so no episode is deleted that would tell the show its time.
    let library = Library::new();
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    let (file, first) = episode_of(&library, show, 1, "p1", 1, day(1));
    let second = library.change("p2", 2, day(1));
    library.write(day(1), |batch| batch.add_part(first, second, 2));
    library.gone(file, day(2));
    episode_of(&library, show, 2, "e2", 1, day(5));
    assert_eq!(show_days(&library), ["1"]);
}

#[test]
fn an_episode_that_goes_to_another_show_takes_its_time_along() {
    let library = Library::new();
    let [first, second] = ["bloom", "apple"]
        .map(|name| library.write(day(1), |batch| batch.add_show(&show_key(name), name, None)));
    episode_of(&library, first, 1, "e1", 1, day(1));
    let (_, moved) = episode_of(&library, first, 2, "e2", 2, day(3));
    episode_of(&library, second, 1, "a1", 3, day(2));
    assert_eq!(show_days(&library), ["3", "2"]);
    // Episodes move only with their whole show today, so this writes what the trigger is there for.
    library
        .databases
        .library
        .lock()
        .execute(
            "UPDATE items SET show = ?1 WHERE id = ?2",
            [second.0, moved.0],
        )
        .unwrap();
    assert_eq!(show_days(&library), ["1", "3"]);
}

#[test]
fn the_time_of_a_show_is_that_of_its_latest_episode() {
    let library = Library::new();
    let add_show =
        |name: &str, now| library.write(now, |batch| batch.add_show(&show_key(name), name, None));
    let show = add_show("bloom", day(1));
    let (_, first) = episode_of(&library, show, 1, "e1", 1, day(1));
    assert_eq!(show_days(&library), ["1"]);
    let (second, _) = episode_of(&library, show, 2, "e2", 2, day(3));
    assert_eq!(show_days(&library), ["3"]);
    episode_of(&library, show, 3, "e3", 3, day(3));
    episode_of(&library, show, 4, "e4", 4, day(2));
    assert_eq!(show_days(&library), ["3"]);

    // A renamed file is a new item until its fingerprint is known, and is not news.
    library.gone(second, day(5));
    let kind = ItemKind::Episode {
        show,
        season: Some(1),
        episode: 2,
    };
    let (renamed, _) = library.add("e2 renamed", 2, kind, day(5));
    assert_eq!(show_days(&library), ["5"]);
    library.fingerprint(renamed, 2, day(5));
    assert_eq!(show_days(&library), ["3"]);

    // Nor is a better copy of an episode that joins it.
    let key = ItemKey::episode(7, 1, 1);
    library.matched(first, &key, day(5));
    let (_, copy) = episode_of(&library, show, 1, "e1 better", 11, day(7));
    assert_eq!(show_days(&library), ["7"]);
    library.matched(copy, &key, day(7));
    assert_eq!(show_days(&library), ["3"]);

    // Two shows that become one have the time of the latest episode of both.
    let other = add_show("static", day(9));
    let (last, _) = episode_of(&library, other, 9, "s9", 9, day(9));
    assert_eq!(show_days(&library), ["3", "9"]);
    library.matched(show, &ItemKey::show(7), day(9));
    library.matched(other, &ItemKey::show(7), day(9));
    assert_eq!(show_days(&library), ["9"]);

    // An episode that is forgotten takes its time with it.
    library.gone(last, day(10));
    library.clean_up(day(90));
    assert_eq!(show_days(&library), ["3"]);
}

#[test]
fn an_episode_of_the_same_scan_writes_no_show() {
    let library = Library::new();
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    episode_of(&library, show, 1, "e1", 1, day(1));
    library
        .databases
        .library
        .lock()
        .execute_batch(
            "CREATE TEMP TABLE written (show INTEGER);
            CREATE TEMP TRIGGER watch AFTER UPDATE ON items WHEN new.kind = 'show' BEGIN
                INSERT INTO written VALUES (new.id);
            END;",
        )
        .unwrap();
    let written = || library.rows("SELECT count(*) FROM temp.written")[0].clone();
    episode_of(&library, show, 2, "e2", 2, day(1));
    // An episode of an earlier time, and one that is given the time that it has.
    episode_of(&library, show, 3, "e3", 3, day(0));
    library
        .databases
        .library
        .lock()
        .execute("UPDATE items SET added = added WHERE kind = 'episode'", [])
        .unwrap();
    assert_eq!(written(), "0");
    episode_of(&library, show, 4, "e4", 4, day(2));
    assert_eq!(written(), "1");
}

/// Takes the match of an item back, or takes the item off the list.
fn keep(library: &Library, item: ItemId) -> Vec<ItemId> {
    library.write(day(2), |batch| batch.keep_name(item))
}

fn chosen_by_user(library: &Library, item: ItemId, key: &ItemKey) -> ItemId {
    library
        .write(day(1), |batch| batch.set_match(item, key, true))
        .unwrap()
}

/// A file with a title of its own name and its year, and its fingerprint.
fn named(
    library: &Library,
    kind: ItemKind,
    name: &str,
    year: u16,
    content: u8,
) -> (FileId, ItemId) {
    let added = library.write(day(1), |batch| {
        let file = batch.save_file(&library.path(name), stat(content.into()))?;
        let item = batch.add_item(kind, name, Some(year))?;
        batch.add_part(item, file, 1)?;
        Ok((file, item))
    });
    library.fingerprint(added.0, content, day(1));
    added
}

/// Everything that a provider can tell, none of which may stay after a match is taken back.
fn provided() -> ItemMetadata {
    ItemMetadata {
        title: Some("Provider".to_owned()),
        year: Some(2030),
        imdb: Some("tt0000007".to_owned()),
        tvdb: Some(70),
        released: Some("2030-01-02".to_owned()),
        overview: Some("An overview.".to_owned()),
        tagline: Some("A tagline.".to_owned()),
        rating_tenths: Some(70),
        certification: Some("PG".to_owned()),
        runtime_secs: Some(100),
        poster_hash: Some("poster".to_owned()),
        backdrop_hash: Some("backdrop".to_owned()),
        logo_hash: Some("logo".to_owned()),
        blurhash: Some("L00000".to_owned()),
        wash_rgb: Some([1, 2, 3]),
        credits: vec![koma_core::Credit {
            name: "Mara Quill".to_owned(),
            role: koma_core::CreditRole::Cast,
            character: None,
            photo_hash: None,
        }],
        genres: vec!["Drama".to_owned()],
    }
}

fn describe(library: &Library, item: ItemId) {
    library.write(day(1), |batch| batch.save_metadata(item, &provided()));
}

fn details(library: &Library, item: ItemId) -> ItemMetadata {
    library
        .databases
        .item_details(item)
        .unwrap()
        .unwrap()
        .metadata
}

/// Title and year, and nothing else.
fn only(title: &str, year: u16) -> ItemMetadata {
    ItemMetadata {
        title: Some(title.to_owned()),
        year: Some(year),
        ..ItemMetadata::default()
    }
}

/// A name that says no title, as that of an episode may, does not take away what the old name said about a film that
/// has a match.
#[test]
fn a_film_that_moves_to_a_name_without_a_title_keeps_one() {
    // The new name can also be one that no item was made for yet.
    for (matched, added) in [(true, true), (true, false), (false, true)] {
        let library = Library::new();
        let (file, item) = named(&library, ItemKind::Film, "Glass Harbour", 2001, 1);
        if matched {
            library.matched(item, &film(7), day(1));
        }
        library.gone(file, day(2));
        let moved = library.write(day(2), |batch| {
            let file = batch.save_file(&library.path("e"), stat(1))?;
            if added {
                let show = batch.add_show(&show_key("lantern"), "Lantern", None)?;
                let kind = ItemKind::Episode {
                    show,
                    season: Some(1),
                    episode: 2,
                };
                let item = batch.add_item(kind, "", None)?;
                batch.add_part(item, file, 1)?;
            }
            Ok(file)
        });
        library.fingerprint(moved, 1, day(2));
        let names = library.rows("SELECT name_title, name_year FROM files");
        if matched {
            assert_eq!(names, ["Glass Harbour|2001"]);
            keep(&library, item);
            assert_eq!(details(&library, item), only("Glass Harbour", 2001));
        } else {
            // The episode that took its place has no title, as its name says.
            assert_eq!(names, ["|-"]);
        }
    }
}

/// A new name with a title and no year says that there is no year.
#[test]
fn a_moved_file_with_a_match_takes_the_year_of_its_new_name() {
    let library = Library::new();
    let (file, item) = named(&library, ItemKind::Film, "Glass Harbour", 2001, 1);
    library.matched(item, &film(7), day(1));
    library.gone(file, day(2));
    let (moved, _) = library.add("Lantern", 1, ItemKind::Film, day(2));
    library.fingerprint(moved, 1, day(2));
    let names = library.rows("SELECT name_title, name_year FROM files");
    assert_eq!(names, ["Lantern|-"]);
}

#[test]
fn a_match_that_is_taken_back_leaves_what_the_name_says() {
    for (by_user, kind) in [
        (false, ItemKind::Film),
        (true, ItemKind::Film),
        (false, ItemKind::Other),
        (true, ItemKind::Other),
    ] {
        let library = Library::new();
        let (_, item) = named(&library, kind, "Glass Harbour", 1994, 1);
        library.write(day(1), |batch| batch.set_match(item, &film(7), by_user));
        describe(&library, item);
        assert_eq!(keep(&library, item), [item]);
        assert_eq!(library.items(), ["Glass Harbour|chosen|Glass Harbour 1.1"]);
        assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));
        assert_eq!(details(&library, item), only("Glass Harbour", 1994));
        if kind == ItemKind::Film {
            let found = library.databases.search("harbour").unwrap();
            assert_eq!(found.films, [item]);
            assert_eq!(library.databases.search("provider").unwrap().films, []);
        } else {
            assert_eq!(library.databases.other_videos().unwrap(), [item]);
        }
    }
}

#[test]
fn what_was_watched_under_a_wrong_match_stays() {
    let library = Library::new();
    let user = library.databases.user();
    let (_, item) = library.film("a", 1, day(1));
    let at = MediaTime::from_nanos;
    library.watch(&key(1));
    user.set_position(&key(1), at(5), day(1)).unwrap();
    library.matched(item, &film(7), day(1));
    user.set_favourite(&film(7), true).unwrap();
    user.set_position(&film(7), at(9), day(2)).unwrap();
    keep(&library, item);
    let state = |key: &ItemKey| user.item_state(key).unwrap();
    let expected = ItemState {
        position: at(9),
        watched: true,
        favourite: true,
    };
    assert_eq!(state(&key(1)), expected);
    user.set_position(&key(1), at(11), day(3)).unwrap();
    library.clean_up(day(90));
    assert_eq!(state(&key(1)).position, at(11));
    // User state stays under the old key too (ADR-0073).
    assert_eq!(state(&film(7)), expected);

    // A position that a mark by hand cleared does not come back with the old key.
    let library = Library::new();
    let user = library.databases.user();
    let (_, item) = library.film("a", 1, day(1));
    user.set_position(&key(1), at(5), day(1)).unwrap();
    library.matched(item, &film(7), day(1));
    library.databases.set_watched(item, true).unwrap();
    keep(&library, item);
    let state = user.item_state(&key(1)).unwrap();
    assert_eq!((state.position, state.watched), (at(0), true));
}

#[test]
fn none_while_a_file_waits_for_its_fingerprint() {
    // The content is the same, and only its time is new, or it is another.
    for hash in [1, 9] {
        let library = Library::new();
        let (file, item) = library.film("a", 1, day(1));
        chosen_by_user(&library, item, &film(7));
        library.watch(&film(7));
        let touched = FileStat {
            modified: day(3),
            ..stat(1)
        };
        library.write(day(3), |batch| batch.save_file(&library.path("a"), touched));
        assert_eq!(keep(&library, item), [item]);
        assert!(library.write(day(3), |batch| {
            batch.set_fingerprint(file, touched, &[hash; 32])
        }));
        let content = ItemKey::file(1, &[hash; 32]);
        assert_eq!(library.items(), ["a|chosen|a 1.1"], "{hash}");
        assert_eq!(library.key_of(item).as_deref(), Some(content.as_str()));
        assert!(library.watched(&content));
        let choice = library.databases.user().choice(content.as_str(), ":");
        assert_eq!(choice, Ok(Some(content.as_str().to_owned())));
    }
}

#[test]
fn each_version_is_an_item_again() {
    let library = Library::new();
    let (_, first) = named(&library, ItemKind::Film, "first", 1990, 1);
    let parts = film_in_parts(&library, ["p1", "p2"], [2, 3], "second", 1991);
    named(&library, ItemKind::Film, "copy", 1992, 1);
    for item in [first, parts] {
        library.matched(item, &film(7), day(1));
    }
    let versions = "first|found|first 1.1, copy 2.1, p1 3.1, p2 3.2";
    assert_eq!(library.items(), [versions]);
    describe(&library, first);
    library.watch(&film(7));
    let kept = keep(&library, first);
    assert_eq!(kept[0], first);
    assert_eq!(kept.len(), 2);
    assert_eq!(
        library.items(),
        [
            "first|chosen|first 1.1, copy 2.1",
            "second|chosen|p1 1.1, p2 1.2"
        ]
    );
    assert_eq!(details(&library, kept[0]), only("first", 1990));
    assert_eq!(details(&library, kept[1]), only("second", 1991));
    assert!(library.watched(&key(1)) && library.watched(&key(2)));
}

/// A film in two parts, by these names and contents, with fingerprints.
fn film_in_parts(
    library: &Library,
    paths: [&str; 2],
    contents: [u8; 2],
    name: &str,
    year: u16,
) -> ItemId {
    let item = library.write(day(1), |batch| {
        let item = batch.add_item(ItemKind::Film, name, Some(year))?;
        for (part, (path, content)) in (1..).zip(paths.into_iter().zip(contents)) {
            let file = batch.save_file(&library.path(path), stat(content.into()))?;
            batch.add_part(item, file, part)?;
        }
        Ok(item)
    });
    for (path, content) in paths.into_iter().zip(contents) {
        let file = file_id(library, path).unwrap();
        library.fingerprint(file, content, day(1));
    }
    item
}

#[test]
fn the_version_that_is_there_keeps_the_item() {
    let library = Library::new();
    let (gone, item) = library.film("a", 1, day(1));
    let (_, other) = library.film("b", 2, day(1));
    library.matched(item, &film(7), day(1));
    library.matched(other, &film(7), day(1));
    library.gone(gone, day(2));
    let kept = keep(&library, item);
    assert_eq!(kept[0], item);
    assert_eq!(kept.len(), 2);
    assert_eq!(library.items(), ["b|chosen|b 1.1", "a|chosen|-a 1.1"]);

    // One part of the first version that is there is enough.
    let library = Library::new();
    let item = film_in_parts(&library, ["p1", "p2"], [2, 3], "parts", 2000);
    let (_, other) = library.film("b", 4, day(1));
    library.matched(item, &film(7), day(1));
    library.matched(other, &film(7), day(1));
    library.gone(file_id(&library, "p1").unwrap(), day(2));
    let kept = keep(&library, item);
    assert_eq!(kept[0], item);
    assert_eq!(
        library.items(),
        ["parts|chosen|-p1 1.1, p2 1.2", "b|chosen|b 1.1"]
    );
}

/// Two versions of a film, the first of which is not to be seen because its folder is left out or its source is gone.
#[test]
fn a_version_that_is_to_be_seen_keeps_the_item() {
    for case in ["folder", "source"] {
        let library = Library::new();
        let user = library.databases.user();
        let first = if case == "source" {
            user.add_source("Old", "/old").unwrap()
        } else {
            library.source
        };
        let path = VPath::new(first, "out/a").unwrap();
        let item = library.write(day(1), |batch| {
            let file = batch.save_file(&path, stat(1))?;
            let item = batch.add_item(ItemKind::Film, "a", None)?;
            batch.add_part(item, file, 1)?;
            batch.set_fingerprint(file, stat(1), &[1; 32])?;
            Ok(item)
        });
        // A folder of the same name in the other source is left out, which says nothing about this one.
        let (_, other) = library.film("outer/b", 2, day(1));
        library.matched(item, &film(7), day(1));
        library.matched(other, &film(7), day(1));
        if case == "source" {
            user.remove_source(first).unwrap();
        } else {
            let out = library.path("out");
            user.set_folder_included(&out, false).unwrap();
        }
        let kept = keep(&library, item);
        assert_eq!(kept[0], item, "{case}");
        let items = ["outer/b|chosen|outer/b 1.1", "a|chosen|out/a 1.1"];
        assert_eq!(library.items(), items, "{case}");
    }
}

#[test]
fn a_path_that_koma_does_not_write_stops_none() {
    let library = Library::new();
    let (_, item) = library.film("a", 1, day(1));
    library.matched(item, &film(7), day(1));
    let sql = "UPDATE files SET path = '../up'";
    library.databases.library.lock().execute(sql, []).unwrap();
    let kept = library
        .databases
        .write(day(2), |batch| batch.keep_name(item));
    assert!(
        matches!(kept, Err(DbError::UnknownValue { .. })),
        "{kept:?}"
    );
}

/// Two parts of a film with the same content: a copy of one of them cannot join a version that has that part.
#[test]
fn a_copy_of_equal_parts_becomes_a_version_of_its_own() {
    let library = Library::new();
    let item = film_in_parts(&library, ["p1", "p2"], [1, 1], "parts", 2000);
    library.matched(item, &film(7), day(1));
    for name in ["c", "d"] {
        library.film(name, 1, day(2));
    }
    assert_eq!(
        library.items(),
        ["parts|found|p1 1.1, p2 1.2, c 2.1, d 3.1"]
    );
}

#[test]
fn the_versions_of_another_film_take_no_part_away() {
    let library = Library::new();
    // The other film has a version 2 with a second part.
    let other = film_in_parts(&library, ["o1", "o2"], [6, 7], "other", 2000);
    library.matched(other, &film(8), day(1));
    film_in_parts(&library, ["p1", "p2"], [6, 7], "copy of other", 2000);
    let item = film_in_parts(&library, ["a1", "a2"], [1, 2], "parts", 2000);
    library.matched(item, &film(7), day(1));
    film_in_parts(&library, ["b1", "b2"], [1, 2], "copy", 2000);
    assert_eq!(
        library.items()[1],
        "parts|found|a1 1.1, a2 1.2, b1 2.1, b2 2.2"
    );
}

#[test]
fn none_takes_a_title_off_the_list() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    library.write(day(1), |batch| batch.needs_review(item));
    assert_eq!(library.databases.to_review().unwrap().len(), 1);
    assert_eq!(keep(&library, item), [item]);
    assert_eq!(keep(&library, ItemId(99)), []);
    assert_eq!(library.databases.to_review(), Ok(vec![]));
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
    library.change("a", 1, day(3));
    library.write(day(3), |batch| batch.needs_review(item));
    library.fingerprint(file, 1, day(3));
    library.matched(item, &film(7), day(3));
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));

    let library = without_library(library);
    library.film("a", 1, day(4));
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
}

#[test]
fn a_kept_title_can_be_matched() {
    let library = Library::new();
    let (_, item) = library.film("a", 1, day(1));
    keep(&library, item);
    library.watch(&key(1));
    chosen_by_user(&library, item, &film(8));
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
    assert_eq!(library.key_of(item).as_deref(), Some(film(8).as_str()));
    assert!(library.watched(&film(8)));
    let choice = library.databases.user().choice(key(1).as_str(), ":");
    assert_eq!(choice, Ok(Some(film(8).as_str().to_owned())));
}

#[test]
fn a_kept_file_that_changes_stays_kept() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    keep(&library, item);
    library.watch(&key(1));
    let change = |content, at| {
        library.change("a", content, at);
        library.fingerprint(file, content, at);
    };
    change(5, day(2));
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
    assert_eq!(library.key_of(item).as_deref(), Some(key(5).as_str()));
    assert!(library.watched(&key(5)));
    let user = library.databases.user();
    let chosen = |content| user.choice(key(content).as_str(), ":").unwrap();
    assert_eq!(chosen(5).as_deref(), Some(key(5).as_str()));

    // Only the time changes.
    let touched = FileStat {
        modified: day(3),
        ..stat(5)
    };
    library.write(day(3), |batch| {
        batch.save_file(&library.path("a"), touched)?;
        batch.set_fingerprint(file, touched, &[5; 32])
    });
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);

    // Content that the library knows from another file brings no history, and that file joins.
    library.film("b", 6, day(3));
    change(6, day(4));
    assert_eq!(library.items(), ["a|chosen|a 1.1, b 2.1"]);
    assert!(!library.watched(&key(6)));
}

#[test]
fn an_empty_file_can_be_kept() {
    let library = Library::new();
    let (file, item) = library.add("a", 0, ItemKind::Film, day(1));
    keep(&library, item);
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
    assert_eq!(library.key_of(item), None);
    library.change("a", 4, day(2));
    library.fingerprint(file, 4, day(2));
    assert_eq!(library.items(), ["a|chosen|a 1.1"]);
    assert_eq!(library.key_of(item).as_deref(), Some(key(4).as_str()));
    let choice = library.databases.user().choice(key(4).as_str(), ":");
    assert_eq!(choice, Ok(Some(key(4).as_str().to_owned())));
}

#[test]
fn a_renamed_kept_file_has_its_new_name() {
    let library = Library::new();
    let (file, item) = named(&library, ItemKind::Film, "a", 1990, 1);
    keep(&library, item);
    library.watch(&key(1));
    library.gone(file, day(2));
    named(&library, ItemKind::Film, "b", 1991, 1);
    assert_eq!(library.items(), ["b|chosen|b 1.1"]);
    let sql = "SELECT title, year FROM items";
    assert_eq!(library.rows(sql), ["b|1991"]);
    assert!(library.watched(&key(1)));

    // The choice is stored with the number of the episode, so another number is not kept.
    let library = Library::new();
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    let (file, episode) = episode_of(&library, show, 1, "e1", 1, day(1));
    keep(&library, episode);
    library.gone(file, day(2));
    episode_of(&library, show, 2, "e2", 1, day(2));
    let sql = "SELECT title, state FROM items WHERE kind = 'episode'";
    assert_eq!(library.rows(sql), ["e2|none"]);
}

#[test]
fn a_copy_of_a_kept_file_joins_it() {
    for copy_first in [false, true] {
        let library = Library::new();
        let (_, item) = library.film("a", 1, day(1));
        if copy_first {
            library.film("copy", 1, day(1));
        }
        keep(&library, item);
        if !copy_first {
            library.film("copy", 1, day(2));
        }
        assert_eq!(
            library.items(),
            ["a|chosen|a 1.1, copy 2.1"],
            "{copy_first}"
        );
    }
}

#[test]
fn a_film_in_parts_can_be_kept() {
    let parts = |library: &Library| {
        library.write(day(1), |batch| {
            let item = batch.add_item(ItemKind::Film, "parts", None)?;
            for (part, content) in [(1, 1), (2, 2)] {
                let path = library.path(&format!("cd{part}"));
                let file = batch.save_file(&path, stat(content))?;
                batch.add_part(item, file, part)?;
            }
            Ok(item)
        })
    };
    let read = |library: &Library, part: u8| {
        let file = file_id(library, &format!("cd{part}")).unwrap();
        library.fingerprint(file, part, day(2));
    };
    let chosen = |library: &Library| {
        let user = library.databases.user();
        [1, 2].map(|content| user.choice(key(content).as_str(), ":").unwrap())
    };
    let both = [1, 2].map(|_| Some(key(1).as_str().to_owned()));

    let library = Library::new();
    let item = parts(&library);
    keep(&library, item);
    assert_eq!(library.items(), ["parts|chosen|cd1 1.1, cd2 1.2"]);
    // The second part is read first, and the film has no key yet.
    read(&library, 2);
    assert_eq!(library.key_of(item), None);
    read(&library, 1);
    assert_eq!(library.key_of(item).as_deref(), Some(key(1).as_str()));
    assert_eq!(chosen(&library), both);

    // Kept when only the second part has been read.
    let library = Library::new();
    let item = parts(&library);
    read(&library, 2);
    keep(&library, item);
    assert_eq!(library.items(), ["parts|chosen|cd1 1.1, cd2 1.2"]);
    assert_eq!(library.key_of(item), None);
    read(&library, 1);
    assert_eq!(chosen(&library), both);

    // In a new library, whichever part is read first.
    for order in [[1, 2], [2, 1]] {
        let library = Library::new();
        for content in [1, 2] {
            let user = library.databases.user();
            user.choose(key(content).as_str(), ":", key(1).as_str())
                .unwrap();
        }
        parts(&library);
        for part in order {
            read(&library, part);
        }
        assert_eq!(
            library.items(),
            ["parts|chosen|cd1 1.1, cd2 1.2"],
            "{order:?}"
        );
    }
    // Only the second part is there.
    let library = Library::new();
    let user = library.databases.user();
    user.choose(key(2).as_str(), ":", key(1).as_str()).unwrap();
    let file = library.change("cd2", 2, day(1));
    library.write(day(1), |batch| {
        let item = batch.add_item(ItemKind::Film, "parts", None)?;
        batch.add_part(item, file, 2)
    });
    library.fingerprint(file, 2, day(1));
    assert_eq!(library.items(), ["parts|chosen|cd2 1.2"]);

    // A film with a match whose first part never had a fingerprint keeps its history under that of the second.
    let library = Library::new();
    let item = parts(&library);
    read(&library, 2);
    library.matched(item, &film(7), day(1));
    library.watch(&film(7));
    keep(&library, item);
    assert_eq!(library.key_of(item).as_deref(), Some(key(2).as_str()));
    assert!(library.watched(&key(2)));
}

#[test]
fn one_episode_of_a_file_can_be_kept() {
    let library = Library::new();
    let (_, [first, second]) = double_episode(&library);
    keep(&library, first);
    let sql = "SELECT title, state FROM items WHERE kind = 'episode' ORDER BY id";
    assert_eq!(library.rows(sql), ["e12|chosen", "second|none"]);
    assert_eq!(library.key_of(second), library.key_of(first));

    let library = without_library(library);
    double_episode(&library);
    assert_eq!(library.rows(sql), ["e12|chosen", "second|none"]);
}

#[test]
fn a_show_that_is_taken_back_takes_its_episodes_along() {
    let library = Library::new();
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", Some(2019))
    });
    let user = library.databases.user();
    let (_, first) = episode_of(&library, show, 1, "e1", 1, day(1));
    let (_, better) = episode_of(&library, show, 1, "e1 better", 2, day(1));
    let (_, chosen) = episode_of(&library, show, 2, "e2", 3, day(1));
    let (_, elsewhere) = episode_of(&library, show, 3, "e3", 4, day(1));
    library.matched(show, &ItemKey::show(7), day(1));
    for item in [first, better] {
        library.matched(item, &ItemKey::episode(7, 1, 1), day(1));
    }
    chosen_by_user(&library, chosen, &ItemKey::episode(7, 1, 2));
    chosen_by_user(&library, elsewhere, &ItemKey::episode(9, 1, 3));
    // A show whose name comes first, with an episode that was matched to one of this match.
    let other = library.write(day(1), |batch| {
        batch.add_show(&show_key("apple"), "Apple", None)
    });
    let (_, strayed) = episode_of(&library, other, 9, "a1", 5, day(1));
    library.matched(strayed, &ItemKey::episode(7, 1, 9), day(1));
    user.set_favourite(&ItemKey::show(7), true).unwrap();
    library.watch(&ItemKey::episode(7, 1, 2));
    describe(&library, show);

    assert_eq!(keep(&library, show), [show]);
    let sql = "SELECT title, state, key GLOB 'tmdb:*' FROM items ORDER BY id";
    assert_eq!(
        library.rows(sql),
        [
            "Bloom|chosen|0",
            "e1|none|0",
            "e2|none|0",
            "e3|chosen|1",
            "Apple|none|0",
            "a1|found|1",
            "e1 better|none|0"
        ]
    );
    assert_eq!(details(&library, show), only("Bloom", 2019));
    assert_eq!(
        library.key_of(show).as_deref(),
        Some(show_key("bloom").as_str())
    );
    assert!(user.item_state(&show_key("bloom")).unwrap().favourite);
    assert!(library.watched(&key(3)));
    let choice = |content| user.choice(key(content).as_str(), "1:2").unwrap();
    assert_eq!(choice(3), None);
    let choice = user.choice(key(4).as_str(), "1:3");
    assert_eq!(
        choice,
        Ok(Some(ItemKey::episode(9, 1, 3).as_str().to_owned()))
    );
    let choice = user.choice(show_key("bloom").as_str(), ":");
    assert_eq!(choice, Ok(Some(show_key("bloom").as_str().to_owned())));

    chosen_by_user(&library, show, &ItemKey::show(8));
    let waiting = library.databases.show_episodes_to_match(show).unwrap();
    assert_eq!(waiting.len(), 3);

    // An episode that was taken back is not chosen any more, so new content brings no choice with it.
    let file = library.change("e2", 30, day(3));
    library.fingerprint(file, 30, day(3));
    let choice = user.choice(key(30).as_str(), "1:2");
    assert_eq!(choice, Ok(None));
}

#[test]
fn none_on_a_show_without_a_match_leaves_its_episodes() {
    let library = Library::new();
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    let (_, found) = episode_of(&library, show, 1, "e1", 1, day(1));
    let (_, chosen) = episode_of(&library, show, 2, "e2", 2, day(1));
    library.matched(found, &ItemKey::episode(7, 1, 1), day(1));
    chosen_by_user(&library, chosen, &ItemKey::episode(7, 1, 2));
    // Details without a match, as from a file beside the videos, are not those of a wrong one.
    describe(&library, show);
    keep(&library, show);
    let overview = details(&library, show).overview;
    assert_eq!(overview.as_deref(), Some("An overview."));
    let sql = "SELECT state, key FROM items ORDER BY id";
    assert_eq!(
        library.rows(sql),
        [
            "chosen|name:show:bloom:",
            "found|tmdb:episode:7:1:1",
            "chosen|tmdb:episode:7:1:2"
        ]
    );
}

#[test]
fn a_show_with_two_names_stays_one() {
    let names = ["bloom", "apple"];
    let add = |library: &Library, name: &str| {
        library.write(day(1), |batch| batch.add_show(&show_key(name), name, None))
    };
    let library = Library::new();
    let shows = names.map(|name| add(&library, name));
    for show in shows {
        library.matched(show, &ItemKey::show(7), day(1));
    }
    keep(&library, shows[0]);
    let sql = "SELECT count(*), key, state FROM items WHERE kind = 'show'";
    let expected = format!("1|{}|chosen", show_key("apple").as_str());
    assert_eq!(library.rows(sql), std::slice::from_ref(&expected));
    let choice = |library: &Library, name| {
        library
            .databases
            .user()
            .choice(show_key(name).as_str(), ":")
            .unwrap()
    };
    for name in names {
        assert_eq!(
            choice(&library, name),
            Some(show_key("apple").as_str().to_owned())
        );
    }
    for order in [names, ["apple", "bloom"]] {
        let library = Library::new();
        for name in names {
            let user = library.databases.user();
            user.choose(show_key(name).as_str(), ":", show_key("apple").as_str())
                .unwrap();
        }
        for name in order {
            add(&library, name);
        }
        assert_eq!(
            library.rows(sql),
            std::slice::from_ref(&expected),
            "{order:?}"
        );
    }
}

#[test]
fn another_match_brings_no_details_of_the_first() {
    let library = Library::new();
    let (_, item) = named(&library, ItemKind::Film, "a", 1990, 1);
    library.matched(item, &film(7), day(1));
    describe(&library, item);
    library.matched(item, &film(7), day(1));
    assert_eq!(
        details(&library, item).overview.as_deref(),
        Some("An overview.")
    );
    library.matched(item, &film(8), day(1));
    assert_eq!(details(&library, item), only("a", 1990));
}

fn fail_at(databases: &Databases, left: &Arc<AtomicUsize>) {
    let install = |connection: &mut rusqlite::Connection| {
        let left = Arc::clone(left);
        let hook = move |context: rusqlite::hooks::AuthContext<'_>| {
            let counts = matches!(
                context.action,
                AuthAction::Select
                    | AuthAction::Insert { .. }
                    | AuthAction::Update { .. }
                    | AuthAction::Delete { .. }
                    | AuthAction::Transaction { .. }
            );
            let before = |left: usize| left.checked_sub(usize::from(counts));
            match left.fetch_update(Ordering::SeqCst, Ordering::SeqCst, before) {
                Ok(1) if counts => Authorization::Deny,
                _ => Authorization::Allow,
            }
        };
        connection.authorizer(Some(hook)).unwrap();
    };
    install(&mut databases.library.lock());
    install(&mut sqlite::lock(&databases.user.0));
}

/// One of every change, each a batch or call of its own.
type Change = fn(&Library) -> Result<(), DbError>;

const CHANGES: &[Change] = &[
    |library| {
        library.databases.write(day(1), |batch| {
            let show = batch.add_show(&show_key("bloom"), "Bloom", None)?;
            for (content, name) in [(1, "a"), (2, "b"), (3, "c")] {
                let file = batch.save_file(&library.path(name), stat(content))?;
                let kind = ItemKind::Episode {
                    show,
                    season: None,
                    episode: 1,
                };
                let item = batch.add_item(kind, name, None)?;
                batch.add_part(item, file, 1)?;
                batch.needs_review(item)?;
                let _ = batch.film_for_part(file, 1)?;
            }
            batch.listed(library.source, day(1))
        })
    },
    |library| fingerprint(library, "a", 1, 1),
    |library| fingerprint(library, "b", 2, 1),
    |library| fingerprint(library, "c", 3, 1),
    // The first one changes, so its state is copied.
    |library| {
        library.databases.write(day(2), |batch| {
            batch.save_file(&library.path("a"), stat(4)).map(drop)
        })
    },
    |library| fingerprint(library, "a", 4, 2),
    // The second one gets a new name.
    |library| {
        library.databases.write(day(3), |batch| {
            batch.file_gone(FileId(2))?;
            let file = batch.save_file(&library.path("d"), stat(2))?;
            let item = batch.add_item(ItemKind::Film, "d", None)?;
            batch.add_part(item, file, 1)
        })
    },
    |library| fingerprint(library, "d", 2, 3),
    // Two become versions of one title.
    |library| set_match(library, 2),
    |library| set_match(library, 5),
    // The user chooses, and a copy joins.
    |library| choose(library, 1, &ItemKey::show(7)),
    |library| choose(library, 2, &film(9)),
    |library| add_film(library, "e", 4),
    |library| fingerprint(library, "e", 4, 4),
    // The third one is replaced by one whose match the user chose before.
    |library| {
        library.databases.write(day(4), |batch| {
            batch.file_gone(FileId(3))?;
            let file = batch.save_file(&library.path("f"), stat(5))?;
            batch.add_part(ItemId(4), file, 1)
        })
    },
    |library| fingerprint(library, "f", 5, 4),
    // A show whose match the user chose before.
    |library| {
        let added = library.databases.write(day(4), |batch| {
            batch.add_show(&show_key("static"), "Static", None)
        });
        added.map(drop)
    },
    |library| add_film(library, "g", 3),
    |library| fingerprint(library, "g", 3, 5),
    // And one is missing.
    |library| {
        let file = file_id(library, "g")?;
        library
            .databases
            .write(day(5), |batch| batch.file_gone(file))
    },
    |library| {
        library
            .databases
            .write(day(80), |batch| batch.listed(library.source, day(80)))
    },
    |library| library.databases.clean_up(day(80)).map(drop),
    // Another film under the name of a chosen one.
    |library| {
        library.databases.write(day(200), |batch| {
            batch.save_file(&library.path("d"), stat(6)).map(drop)
        })
    },
    |library| fingerprint(library, "d", 6, 200),
    // Its copy joins the match that is found for it, and brings its state.
    |library| add_film(library, "h", 6),
    |library| fingerprint(library, "h", 6, 6),
    |library| {
        let file = file_id(library, "d")?;
        library.databases.write(day(201), |batch| {
            let item = batch.items_of(file.0)?[0];
            batch.set_match(ItemId(item), &film(10), false).map(drop)
        })
    },
    // Probe results and persistent job queue operations.
    |library| {
        let file = file_id(library, "d")?;
        let info = koma_core::ProbeInfo {
            duration: MediaTime::from_millis(120_000),
            width: Some(1920),
            height: Some(1080),
            video_codec: Some("hevc".to_owned()),
            hdr: koma_core::HdrKind::Hdr10,
            details_json: None,
        };
        library.databases.write(day(202), |batch| {
            batch.set_probe(file, stat(6), &info)?;
            batch.enqueue_job(koma_core::JobTarget::Probe(file), 0)
        })
    },
    |library| {
        let file = file_id(library, "d")?;
        library.databases.write(day(203), |batch| {
            batch.set_probe_error(file, stat(6), "unreadable").map(drop)
        })
    },
    |library| {
        let file = file_id(library, "d")?;
        let seeded = ItemMetadata {
            genres: vec!["Sci-Fi".to_owned()],
            ..ItemMetadata::default()
        };
        let metadata = ItemMetadata {
            overview: Some("A quiet lighthouse.".to_owned()),
            tagline: Some("Light in the fog.".to_owned()),
            rating_tenths: Some(82),
            certification: Some("PG-13".to_owned()),
            runtime_secs: Some(6120),
            poster_hash: Some("poster_sha".to_owned()),
            backdrop_hash: Some("backdrop_sha".to_owned()),
            logo_hash: Some("logo_sha".to_owned()),
            blurhash: Some("L00000".to_owned()),
            wash_rgb: Some([0x33, 0x2d, 0x30]),
            genres: vec!["Drama".to_owned(), "  ".to_owned()],
            title: Some("The Quiet Lighthouse".to_owned()),
            year: Some(2032),
            imdb: Some("tt0000007".to_owned()),
            tvdb: Some(70),
            released: Some("2032-01-02".to_owned()),
            credits: vec![koma_core::Credit {
                name: "Mara Quill".to_owned(),
                role: koma_core::CreditRole::Director,
                character: None,
                photo_hash: Some("photo_sha".to_owned()),
            }],
        };
        library.databases.write(day(204), |batch| {
            let item = batch.items_of(file.0)?[0];
            batch.save_metadata(ItemId(item), &seeded)?;
            batch.save_metadata(ItemId(item), &metadata).map(drop)
        })
    },
    |library| {
        let job = library
            .databases
            .next_job(day(203), &[koma_core::JobKind::Probe], None)?
            .unwrap();
        library.databases.write(day(203), |batch| {
            batch.fail_job(job.id, job.attempts, day(204))
        })
    },
    |library| {
        let job = library
            .databases
            .next_job(day(204), &[koma_core::JobKind::Probe], None)?
            .unwrap();
        library
            .databases
            .write(day(204), |batch| batch.complete_job(job.id))
    },
    |library| {
        let path = library.path("d");
        library.databases.write(day(205), |batch| {
            let _ = batch.item_key(ItemId(1))?;
            let _ = batch.item_is(ItemId(1), None, koma_core::MatchState::None)?;
            batch.enqueue_matches_for_file(&path)
        })
    },
    |library| {
        let file = file_id(library, "d")?;
        let beside = BesideFile {
            path: library.path("d/poster.jpg"),
            stat: stat(17),
        };
        library.databases.write(day(206), |batch| {
            batch.save_beside(&beside)?;
            batch.beside_changed(&[file])?;
            batch.forget_beside(&beside.path)
        })
    },
    // Marks by hand and at the end of a video, with their undo. The second mark is the same as the first, so that it
    // can be made again when its undo fails.
    |library| {
        let item = item_of(library, "d")?;
        let marked = library.databases.set_watched(item, true)?;
        assert_eq!(marked.marked(), 1);
        Ok(())
    },
    |library| {
        let item = item_of(library, "d")?;
        let marked = library.databases.set_watched(item, true)?;
        library.databases.undo(&marked)
    },
    |library| {
        let file = file_id(library, "d")?;
        let finished = library.databases.finish(file, day(206))?;
        assert!(finished);
        Ok(())
    },
    // A film with two versions and a show, taken back.
    |library| add_film(library, "two1", 20),
    |library| fingerprint(library, "two1", 20, 7),
    |library| add_film(library, "two2", 21),
    |library| fingerprint(library, "two2", 21, 7),
    |library| choose_file(library, "two1", &film(20)),
    |library| choose_file(library, "two2", &film(20)),
    |library| take_back(library, "two1", 2),
    |library| {
        library.databases.write(day(207), |batch| {
            let show = batch.add_show(&show_key("tide"), "Tide", None)?;
            for (content, number, name) in [(22, 1, "t1"), (23, 2, "t2")] {
                let file = batch.save_file(&library.path(name), stat(content))?;
                let kind = ItemKind::Episode {
                    show,
                    season: Some(1),
                    episode: number,
                };
                let item = batch.add_item(kind, name, None)?;
                batch.add_part(item, file, 1)?;
            }
            Ok(())
        })
    },
    |library| fingerprint(library, "t1", 22, 7),
    |library| fingerprint(library, "t2", 23, 7),
    |library| {
        library.databases.write(day(207), |batch| {
            let show = batch.add_show(&show_key("tide"), "Tide", None)?;
            batch.set_match(show, &ItemKey::show(20), true).map(drop)
        })
    },
    |library| choose_file(library, "t1", &ItemKey::episode(20, 1, 1)),
    |library| choose_file(library, "t2", &ItemKey::episode(20, 1, 2)),
    |library| {
        library.databases.write(day(208), |batch| {
            let show = batch.add_show(&show_key("tide"), "Tide", None)?;
            assert_eq!(batch.keep_name(show)?, [show]);
            Ok(())
        })
    },
    // A kept file changes, and another one moves.
    |library| {
        library.databases.write(day(209), |batch| {
            batch.save_file(&library.path("two1"), stat(24)).map(drop)
        })
    },
    |library| fingerprint(library, "two1", 24, 209),
    |library| {
        let file = file_id(library, "two2")?;
        library.databases.write(day(210), |batch| {
            batch.file_gone(file)?;
            let file = batch.save_file(&library.path("two3"), stat(21))?;
            let item = batch.add_item(ItemKind::Film, "two3", None)?;
            batch.add_part(item, file, 1)
        })
    },
    |library| fingerprint(library, "two3", 21, 210),
    // Details of a match, and the job that fetches them again when they are old.
    |library| {
        let item = item_of(library, "d")?;
        library.databases.write(day(211), |batch| {
            let metadata = ItemMetadata {
                title: Some("The Quiet Lighthouse".to_owned()),
                overview: Some("An overview.".to_owned()),
                ..ItemMetadata::default()
            };
            batch.save_details(item, &metadata, Saved::Provider(day(211)))
        })
    },
    |library| library.databases.queue_old_details(day(400)),
    |library| {
        let job = library
            .databases
            .next_job(day(400), &[koma_core::JobKind::Enrich], None)?
            .unwrap();
        library
            .databases
            .write(day(400), |batch| batch.count_miss(job.id))
    },
];

/// Gives the item of the file at this path a match that the user chose.
fn choose_file(library: &Library, path: &str, key: &ItemKey) -> Result<(), DbError> {
    let item = item_of(library, path)?;
    choose(library, item.0, key)
}

/// Takes the match of the item of the file at this path back, which leaves this many items.
fn take_back(library: &Library, path: &str, items: usize) -> Result<(), DbError> {
    let item = item_of(library, path)?;
    let kept = library
        .databases
        .write(day(207), |batch| batch.keep_name(item));
    kept.map(|kept| assert_eq!(kept.len(), items))
}

/// The first item of the file at this path.
fn item_of(library: &Library, path: &str) -> Result<ItemId, DbError> {
    let file = file_id(library, path)?;
    let items = library
        .databases
        .write(day(206), |batch| batch.items_of(file.0))?;
    Ok(ItemId(items[0]))
}

fn file_id(library: &Library, path: &str) -> Result<FileId, DbError> {
    let files = library.databases.files(library.source)?;
    let path = library.path(path);
    Ok(files.iter().find(|file| file.path == path).unwrap().id)
}

fn fingerprint(library: &Library, path: &str, content: u8, at: u64) -> Result<(), DbError> {
    let file = file_id(library, path)?;
    let set = library.databases.write(day(at), |batch| {
        batch.set_fingerprint(file, stat(content.into()), &[content; 32])
    });
    set.map(|set| assert!(set))
}

fn set_match(library: &Library, item: i64) -> Result<(), DbError> {
    let matched = library.databases.write(day(4), |batch| {
        batch.set_match(ItemId(item), &film(7), false)
    });
    matched.map(|matched| assert!(matched.is_some()))
}

fn choose(library: &Library, item: i64, key: &ItemKey) -> Result<(), DbError> {
    let chosen = library
        .databases
        .write(day(4), |batch| batch.set_match(ItemId(item), key, true));
    chosen.map(|chosen| assert!(chosen.is_some()))
}

fn add_film(library: &Library, path: &str, content: u8) -> Result<(), DbError> {
    library.databases.write(day(4), |batch| {
        let file = batch.save_file(&library.path(path), stat(content.into()))?;
        let item = batch.add_item(ItemKind::Film, path, None)?;
        batch.add_part(item, file, 1)
    })
}

/// Everything that is stored about the keys of the test above.
fn states(library: &Library) -> Vec<ItemState> {
    let mut keys = vec![film(7), film(10), show_key("bloom")];
    keys.extend([film(20), ItemKey::show(20), show_key("tide")]);
    keys.extend((1..=4).chain(20..=24).map(key));
    keys.iter()
        .map(|key| library.databases.user().item_state(key).unwrap())
        .collect()
}

/// More statements than any change of `CHANGES` makes, with those of the triggers.
const LIMIT: usize = 1000;

#[test]
fn whatever_statement_fails_nothing_is_half_done_and_it_can_be_done_again() {
    let (smooth, rough) = (Library::new(), Library::new());
    for library in [&smooth, &rough] {
        for content in 1..=3 {
            library.watch(&key(content));
        }
        let user = library.databases.user();
        user.choose(key(5).as_str(), ":1", film(7).as_str())
            .unwrap();
        user.choose(show_key("static").as_str(), ":", "tmdb:show:7")
            .unwrap();
    }
    let left = Arc::new(AtomicUsize::new(0));
    fail_at(&rough.databases, &left);
    for (number, change) in CHANGES.iter().enumerate() {
        change(&smooth).unwrap();
        let before = rough.dump();
        let mut failures = 0;
        for statement in 1..LIMIT {
            left.store(statement, Ordering::SeqCst);
            let result = change(&rough);
            left.store(0, Ordering::SeqCst);
            let Err(error) = result else { break };
            assert!(
                matches!(error, DbError::Sqlite { code: 23, .. }),
                "change {number}, statement {statement}: {error:?}"
            );
            assert_eq!(
                rough.dump(),
                before,
                "change {number}, statement {statement}"
            );
            failures = statement;
        }
        // At least the start, one statement and the commit, and it did succeed in the end.
        assert!(
            (3..LIMIT - 1).contains(&failures),
            "change {number}: {failures}"
        );
        assert_eq!(rough.dump(), smooth.dump(), "change {number}");
        assert_eq!(states(&rough), states(&smooth), "change {number}");
    }
    assert_eq!(
        smooth.items(),
        [
            "Bloom|chosen|-",
            "a|chosen|a 1.1, e 3.1",
            "c|chosen|f 1.1",
            "The Quiet Lighthouse|found|d 1.1, h 2.1",
            "two1|chosen|two1 1.1",
            "Tide|chosen|-",
            "t1|none|t1 1.1",
            "t2|none|t2 1.1",
            "two3|chosen|two3 1.1"
        ]
    );
    assert!(smooth.watched(&film(9)) && smooth.watched(&key(3)));
}

#[test]
fn film_for_part_finds_only_films_with_an_open_or_gone_part_slot() {
    let library = Library::new();
    let (file_a, film_1, file_b, episode_file, other_file) = library.write(day(1), |batch| {
        let file_a = batch.save_file(&library.path("part1.mkv"), stat(10))?;
        let film_1 = batch.add_item(ItemKind::Film, "Glass Harbour", Some(1994))?;
        batch.add_part(film_1, file_a, 1)?;

        let file_b = batch.save_file(&library.path("part2.mkv"), stat(20))?;
        let film_2 = batch.add_item(ItemKind::Film, "Glass Harbour", Some(1994))?;
        batch.add_part(film_2, file_b, 1)?;

        // Merge film_2 into film_1 as version 2 with part 2 gone.
        let file_c = batch.save_file(&library.path("v2p2.mkv"), stat(30))?;
        batch.add_part(film_2, file_c, 2)?;
        batch.file_gone(file_c)?;
        let merged = batch.set_match(film_1, &film(42), false)?;
        assert_eq!(merged, Some(film_1));
        batch.set_match(film_2, &film(42), false)?;

        let show = batch.add_show(&show_key("signal"), "Signal", None)?;
        let ep_file = batch.save_file(&library.path("s01e01.mkv"), stat(40))?;
        let ep = batch.add_item(
            ItemKind::Episode {
                show,
                season: Some(1),
                episode: 1,
            },
            "Pilot",
            None,
        )?;
        batch.add_part(ep, ep_file, 1)?;

        let other_file = batch.save_file(&library.path("clip.mkv"), stat(50))?;
        let other = batch.add_item(ItemKind::Other, "clip.mkv", None)?;
        batch.add_part(other, other_file, 1)?;

        Ok((file_a, film_1, file_b, ep_file, other_file))
    });

    library.write(day(2), |batch| {
        // Part 1 is live in version 1 and no part 1 is gone.
        assert_eq!(batch.film_for_part(file_a, 1)?, None);
        // Part 2 is gone in version 2 and also absent in version 1.
        assert_eq!(batch.film_for_part(file_a, 2)?, Some(film_1));
        // Part 3 is absent in version 1.
        assert_eq!(batch.film_for_part(file_a, 3)?, Some(film_1));
        // film_2 merged into film_1, so file_b now belongs to film_1.
        assert_eq!(batch.film_for_part(file_b, 1)?, None);
        assert_eq!(batch.film_for_part(file_b, 2)?, Some(film_1));
        // Episodes, other videos and unknown files never match.
        assert_eq!(batch.film_for_part(episode_file, 2)?, None);
        assert_eq!(batch.film_for_part(other_file, 2)?, None);
        assert_eq!(batch.film_for_part(FileId(999), 1)?, None);
        Ok(())
    });

    // Live part 2 in version 1 and gone part 2 in version 2: still open until the gone slot is replaced.
    let (v1_p1, v1_p2, v12_film) = library.write(day(3), |batch| {
        let a = batch.save_file(&library.path("two-v1-p1.mkv"), stat(61))?;
        let b = batch.save_file(&library.path("two-v1-p2.mkv"), stat(62))?;
        let item_a = batch.add_item(ItemKind::Film, "Two Versions", Some(2021))?;
        batch.add_part(item_a, a, 1)?;
        batch.add_part(item_a, b, 2)?;

        let c = batch.save_file(&library.path("two-v2-p1.mkv"), stat(63))?;
        let d = batch.save_file(&library.path("two-v2-p2.mkv"), stat(64))?;
        let item_b = batch.add_item(ItemKind::Film, "Two Versions", Some(2021))?;
        batch.add_part(item_b, c, 1)?;
        batch.add_part(item_b, d, 2)?;
        batch.file_gone(d)?;

        batch.set_match(item_a, &film(43), false)?;
        batch.set_match(item_b, &film(43), false)?;
        assert_eq!(batch.film_for_part(a, 2)?, Some(item_a));
        assert_eq!(batch.film_for_part(b, 2)?, Some(item_a));
        Ok((a, b, item_a))
    });
    // Replacing the gone part 2 leaves no gone part 2 and a live part 2 in version 1.
    library.write(day(4), |batch| {
        let replacement = batch.save_file(&library.path("two-v2-p2-new.mkv"), stat(70))?;
        batch.add_part(v12_film, replacement, 2)?;
        assert_eq!(batch.film_for_part(v1_p1, 2)?, None);
        assert_eq!(batch.film_for_part(v1_p2, 2)?, None);
        Ok(())
    });

    // Version 2 has part 2 live while version 1 has no part 2 -> still accepts part 2 (into version 1).
    let (v2only_p1, v2only_film) = library.write(day(4), |batch| {
        let a = batch.save_file(&library.path("v1only-p1.mkv"), stat(71))?;
        let item_a = batch.add_item(ItemKind::Film, "Version Split", Some(2022))?;
        batch.add_part(item_a, a, 1)?;

        let b = batch.save_file(&library.path("v2only-p1.mkv"), stat(72))?;
        let c = batch.save_file(&library.path("v2only-p2.mkv"), stat(73))?;
        let item_b = batch.add_item(ItemKind::Film, "Version Split", Some(2022))?;
        batch.add_part(item_b, b, 1)?;
        batch.add_part(item_b, c, 2)?;

        batch.set_match(item_a, &film(44), false)?;
        batch.set_match(item_b, &film(44), false)?;
        Ok((b, item_a))
    });
    assert_eq!(
        library.write(day(4), |batch| batch.film_for_part(v2only_p1, 2)),
        Some(v2only_film)
    );

    // A film where only version 1 part 2 exists and is gone also accepts part 2.
    let (solo_p1, solo_film) = library.write(day(5), |batch| {
        let f1 = batch.save_file(&library.path("solo-p1.mkv"), stat(80))?;
        let f2 = batch.save_file(&library.path("solo-p2.mkv"), stat(90))?;
        let item = batch.add_item(ItemKind::Film, "Solo", Some(2020))?;
        batch.add_part(item, f1, 1)?;
        batch.add_part(item, f2, 2)?;
        assert_eq!(batch.film_for_part(f1, 2)?, None);
        batch.file_gone(f2)?;
        assert_eq!(batch.film_for_part(f1, 2)?, Some(item));
        Ok((f1, item))
    });
    assert_eq!(
        library.write(day(5), |batch| batch.film_for_part(solo_p1, 2)),
        Some(solo_film)
    );
}

#[test]
fn databases_work_through_the_library_store_trait() {
    fn roundtrip(store: &dyn LibraryStore, source: SourceId) {
        let folders = store.source_folders(source).unwrap();
        assert_eq!(folders.len(), 1);
        let path = VPath::new(source, "Harbour (1994).mkv").unwrap();
        let mut saved_file = None;
        store
            .write(day(1), &mut |batch| {
                let file = batch.save_file(&path, stat(12))?;
                saved_file = Some(file);
                let show = batch.add_show(&show_key("beacon"), "Beacon", None)?;
                let movie = batch.add_item(ItemKind::Film, "Harbour", Some(1994))?;
                batch.add_part(movie, file, 1)?;
                assert_eq!(batch.film_for_part(file, 2)?, Some(movie));
                let ep_path = VPath::new(source, "Beacon/S01E01.mkv").unwrap();
                let ep_file = batch.save_file(&ep_path, stat(24))?;
                let ep = batch.add_item(
                    ItemKind::Episode {
                        show,
                        season: Some(1),
                        episode: 1,
                    },
                    "Pilot",
                    None,
                )?;
                batch.add_part(ep, ep_file, 1)?;
                batch.enqueue_job(koma_core::JobTarget::Probe(file), 0)?;
                batch.file_gone(ep_file)?;
                batch.listed(source, day(1))?;
                Ok(())
            })
            .unwrap();
        let file = saved_file.unwrap();
        let files = store.files(source).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files.iter().any(|f| f.id == file && !f.gone));
        assert!(files.iter().any(|f| f.id != file && f.gone));

        // Returning an error from the closure rolls the transaction back.
        let rolled_back = VPath::new(source, "Rollback (1995).mkv").unwrap();
        let err = store
            .write(day(2), &mut |batch| {
                batch.save_file(&rolled_back, stat(5))?;
                Err(StoreError::Failed("abort".to_owned()))
            })
            .unwrap_err();
        assert_eq!(err, StoreError::Failed("abort".to_owned()));
        assert_eq!(store.files(source).unwrap().len(), 2);
    }

    assert_eq!(
        to_store_error(DbError::Damaged(DbFile::Library)),
        StoreError::Damaged
    );
    assert_eq!(
        to_store_error(DbError::NoBackup),
        StoreError::Failed(DbError::NoBackup.to_string())
    );

    let library = Library::new();
    library
        .databases
        .user()
        .set_folder_included(&library.path("Skip"), false)
        .unwrap();
    roundtrip(&library.databases, library.source);
    assert!(library.databases.library_counts().unwrap().listed.is_some());
    assert_eq!(
        library
            .databases
            .next_job(day(1), &[koma_core::JobKind::Probe], None)
            .unwrap()
            .unwrap()
            .target,
        koma_core::JobTarget::Probe(FileId(1))
    );

    // An error while beginning the transaction is converted to `StoreError`.
    let left = Arc::new(AtomicUsize::new(0));
    fail_at(&library.databases, &left);
    left.store(1, Ordering::SeqCst);
    let dyn_store: &dyn LibraryStore = &library.databases;
    assert!(matches!(
        dyn_store.write(day(3), &mut |_| Ok(())),
        Err(StoreError::Failed(_))
    ));
    left.store(0, Ordering::SeqCst);
}

/// The column of every item that is no show is what the view says. Returns the lengths, by id.
fn lengths(library: &Library) -> Vec<String> {
    let differing = library.rows(
        "SELECT i.id, i.length, l.length FROM items i JOIN item_lengths l ON l.item = i.id
        WHERE i.kind <> 'show' AND i.length IS NOT l.length",
    );
    assert_eq!(differing, [""; 0]);
    library.rows("SELECT id, length FROM items ORDER BY id")
}

fn probed(seconds: i64) -> koma_core::ProbeInfo {
    koma_core::ProbeInfo {
        duration: Some(MediaTime::from_nanos(seconds * 1_000_000_000)),
        width: None,
        height: None,
        video_codec: None,
        hdr: koma_core::HdrKind::Sdr,
        details_json: None,
    }
}

fn running_time(secs: Option<u32>) -> ItemMetadata {
    ItemMetadata {
        runtime_secs: secs,
        ..ItemMetadata::default()
    }
}

#[test]
fn the_length_follows_the_files_and_the_metadata() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    assert_eq!(lengths(&library), ["1|-"]);
    let probe = |file: FileId, content: u64, seconds| {
        let set = library.write(day(1), |batch| {
            batch.set_probe(file, stat(content), &probed(seconds))
        });
        assert!(set);
    };
    probe(file, 1, 90);
    assert_eq!(lengths(&library), ["1|90000000000"]);
    // A failed probe takes the length away, and the running time of the metadata stands in.
    library.write(day(1), |batch| {
        batch.set_probe_error(file, stat(1), "unreadable").map(drop)
    });
    assert_eq!(lengths(&library), ["1|-"]);
    let save = |item, secs| {
        library.write(day(1), |batch| {
            batch.save_metadata(item, &running_time(secs)).map(drop)
        });
    };
    save(item, Some(100));
    assert_eq!(lengths(&library), ["1|100000000000"]);
    probe(file, 1, 90);
    assert_eq!(lengths(&library), ["1|90000000000"]);
    save(item, None);
    assert_eq!(lengths(&library), ["1|90000000000"]);
    save(item, Some(100));
    // A file that changed has no duration until it is probed again.
    library.change("a", 2, day(2));
    assert_eq!(lengths(&library), ["1|100000000000"]);
    probe(file, 2, 90);
    // A second part adds to the first.
    let second = library.write(day(2), |batch| {
        let second = batch.save_file(&library.path("b"), stat(3))?;
        batch.add_part(item, second, 2).map(|()| second)
    });
    assert_eq!(lengths(&library), ["1|100000000000"]);
    probe(second, 3, 60);
    assert_eq!(lengths(&library), ["1|150000000000"]);
    // A copy joins as a second version and changes nothing.
    let (copy, other) = library.film("c", 4, day(3));
    probe(copy, 4, 500);
    let joined = library.matched(item, &film(7), day(3));
    library.matched(other, &film(7), day(3));
    assert_eq!(joined, item);
    assert_eq!(library.items().len(), 1);
    assert_eq!(lengths(&library), ["1|150000000000"]);
    // A part that is gone and comes back elsewhere keeps its duration.
    library.fingerprint(second, 3, day(3));
    library.gone(second, day(4));
    let moved = library.change("d", 3, day(4));
    library.fingerprint(moved, 3, day(4));
    assert_eq!(library.databases.files(library.source).unwrap().len(), 3);
    assert_eq!(lengths(&library), ["1|150000000000"]);
    // Other content under the name of a chosen file takes it out of its item.
    library
        .write(day(5), |batch| batch.set_match(item, &film(7), true))
        .unwrap();
    library.change("a", 5, day(5));
    library.fingerprint(file, 5, day(5));
    let after = lengths(&library);
    assert_eq!(after.len(), 2, "{after:?}");
    // What has been missing for 30 days goes, and with it its part of the length.
    library.gone(moved, day(6));
    library.clean_up(day(90));
    let after = lengths(&library);
    assert!(after.contains(&"1|500000000000".to_owned()), "{after:?}");
}

#[test]
fn two_huge_parts_do_not_overflow() {
    let library = Library::new();
    let (file, item) = library.film("a", 1, day(1));
    let second = library.write(day(1), |batch| {
        let second = batch.save_file(&library.path("b"), stat(2))?;
        batch.add_part(item, second, 2).map(|()| second)
    });
    let huge = koma_core::ProbeInfo {
        duration: Some(MediaTime::from_nanos(i64::MAX)),
        ..probed(1)
    };
    for (file, content) in [(file, 1), (second, 2)] {
        library.write(day(1), |batch| {
            batch.set_probe(file, stat(content), &huge).map(drop)
        });
    }
    assert_eq!(lengths(&library), ["1|9000000000000000000"]);
    // Without its parts, the running time of the metadata stands, and without that nothing.
    library.write(day(1), |batch| {
        batch
            .save_metadata(item, &running_time(Some(100)))
            .map(drop)
    });
    let drop_part = |file: FileId| {
        let sql = "DELETE FROM item_files WHERE file = ?1";
        library
            .databases
            .library
            .lock()
            .execute(sql, [file.0])
            .unwrap();
    };
    drop_part(file);
    assert_eq!(lengths(&library), ["1|9000000000000000000"]);
    drop_part(second);
    assert_eq!(lengths(&library), ["1|100000000000"]);
    library.write(day(1), |batch| {
        batch.save_metadata(item, &running_time(None)).map(drop)
    });
    assert_eq!(lengths(&library), ["1|-"]);
}

#[test]
fn a_show_has_no_length() {
    let library = Library::new();
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    library.write(day(1), |batch| {
        batch
            .save_metadata(show, &running_time(Some(1500)))
            .map(drop)
    });
    assert_eq!(
        library.rows("SELECT kind, runtime_secs, length FROM items"),
        ["show|1500|-"]
    );
}

#[test]
fn a_part_that_moves_or_changes_takes_the_length_with_it() {
    let library = Library::new();
    let (first, item) = library.film("a", 1, day(1));
    let (other, second) = library.film("b", 2, day(1));
    let (part, spare) = library.write(day(1), |batch| {
        let part = batch.save_file(&library.path("c"), stat(3))?;
        batch.add_part(item, part, 2)?;
        let spare = batch.save_file(&library.path("d"), stat(4))?;
        Ok((part, spare))
    });
    for (file, content, seconds) in [
        (first, 1, 90),
        (other, 2, 30),
        (part, 3, 60),
        (spare, 4, 500),
    ] {
        library.write(day(1), |batch| {
            batch
                .set_probe(file, stat(content), &probed(seconds))
                .map(drop)
        });
    }
    // `lengths` compares each column with the view.
    let change = |sql: &str, values: [i64; 2]| {
        library
            .databases
            .library
            .lock()
            .execute(sql, values)
            .unwrap();
        lengths(&library)
    };
    let moved = change(
        "UPDATE item_files SET item = ?2, part = 2 WHERE file = ?1",
        [part.0, second.0],
    );
    assert_eq!(moved, ["1|90000000000", "2|90000000000"]);
    let replaced = change(
        "UPDATE item_files SET file = ?2 WHERE file = ?1",
        [part.0, spare.0],
    );
    assert_eq!(replaced, ["1|90000000000", "2|530000000000"]);
    let later = change(
        "UPDATE item_files SET version = ?2 WHERE file = ?1",
        [spare.0, 2],
    );
    assert_eq!(later, ["1|90000000000", "2|30000000000"]);
}

#[test]
fn a_change_recomputes_only_the_lengths_that_it_touches() {
    let library = Library::new();
    let (first, item) = library.film("a", 1, day(1));
    let (other, second) = library.film("b", 2, day(1));
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key("bloom"), "Bloom", None)
    });
    let save = |item, secs| {
        library.write(day(1), |batch| {
            batch.save_metadata(item, &running_time(secs)).map(drop)
        });
    };
    save(show, Some(1500));
    save(second, Some(100));
    let probe = |file: FileId, content: u64| {
        library.write(day(1), |batch| {
            batch.set_probe(file, stat(content), &probed(90)).map(drop)
        });
    };
    probe(other, 2);
    // Every other item keeps a mark that no recomputing would leave.
    let mark = || {
        library
            .databases
            .library
            .lock()
            .execute_batch("UPDATE items SET length = 1 WHERE kind <> 'show';")
            .unwrap();
    };
    let lengths = || library.rows("SELECT id, length FROM items WHERE length IS NOT 1 ORDER BY id");
    let untouched = [format!("{}|-", show.0)];
    mark();
    probe(first, 1);
    assert_eq!(
        lengths(),
        [&["1|90000000000".to_owned()][..], &untouched].concat()
    );
    mark();
    // The same running time again changes nothing.
    save(second, Some(100));
    assert_eq!(lengths(), untouched);
    save(item, Some(100));
    assert_eq!(
        lengths(),
        [&["1|90000000000".to_owned()][..], &untouched].concat()
    );
    mark();
    let part = library.write(day(1), |batch| {
        let part = batch.save_file(&library.path("c"), stat(3))?;
        batch.add_part(item, part, 2).map(|()| part)
    });
    assert_eq!(
        lengths(),
        [&["1|100000000000".to_owned()][..], &untouched].concat()
    );
    mark();
    library
        .databases
        .library
        .lock()
        .execute("DELETE FROM item_files WHERE file = ?1", [part.0])
        .unwrap();
    assert_eq!(
        lengths(),
        [&["1|90000000000".to_owned()][..], &untouched].concat()
    );
}

#[test]
fn a_length_of_nothing_is_refused() {
    let library = Library::new();
    library.film("a", 1, day(1));
    let set = library
        .databases
        .library
        .lock()
        .execute("UPDATE items SET length = 0", []);
    assert!(set.is_err());
}

#[test]
fn a_listing_without_changes_does_not_touch_the_length() {
    let library = Library::new();
    let (file, _) = library.film("a", 1, day(1));
    library.write(day(1), |batch| {
        batch.set_probe(file, stat(1), &probed(90)).map(drop)
    });
    library
        .databases
        .library
        .lock()
        .execute_batch("UPDATE items SET length = 1;")
        .unwrap();
    library.change("a", 1, day(2));
    assert_eq!(library.rows("SELECT length FROM items"), ["1"]);
}

#[test]
fn state_outlives_the_file() {
    let library = Library::new();
    let user = library.databases.user();
    let (matched_file, matched_item) = library.film("matched", 1, day(1));
    let (unmatched_file, _) = library.film("unmatched", 2, day(1));
    let (ep_file, [ep_item, _]) = double_episode(&library);
    let show = show_key("bloom");
    library.write(day(1), |batch| {
        batch.set_match(matched_item, &film(7), true)
    });
    library.write(day(1), |batch| {
        batch.set_match(ep_item, &ItemKey::episode(9, 1, 1), true)
    });
    let pos = MediaTime::from_millis(12_000).unwrap();
    for k in [film(7), key(2), ItemKey::episode(9, 1, 1), show.clone()] {
        library.watch(&k);
        user.set_position(&k, pos, day(2)).unwrap();
        user.set_favourite(&k, true).unwrap();
    }
    for f in [matched_file, unmatched_file, ep_file] {
        library.gone(f, day(10));
    }
    library.clean_up(day(90));
    assert!(library.items().is_empty());
    for k in [film(7), key(2), ItemKey::episode(9, 1, 1), show] {
        let state = user.item_state(&k).unwrap();
        assert_eq!(state.position, pos);
        assert!(state.watched && state.favourite);
    }
    assert!(user.choice(key(1).as_str(), ":").unwrap().is_some());
}

#[test]
fn a_file_that_comes_back_finds_its_state() {
    let library = Library::new();
    let user = library.databases.user();
    let other = user.add_source("Drive", "/drive").unwrap();
    let pos = MediaTime::from_millis(33_000).unwrap();

    // Unmatched, matched, and user-chosen films all go missing for 40 days.
    let (f_un, _) = library.film("un", 1, day(1));
    let (f_m, i_m) = library.film("ma", 2, day(1));
    let (f_ch, i_ch) = library.film("ch", 3, day(1));
    library.matched(i_m, &film(7), day(1));
    library.write(day(1), |batch| batch.set_match(i_ch, &film(8), true));
    for k in [key(1), film(7), film(8)] {
        library.watch(&k);
        user.set_position(&k, pos, day(2)).unwrap();
    }
    for f in [f_un, f_m, f_ch] {
        library.gone(f, day(10));
    }
    library.listed(other, day(60));
    library.clean_up(day(60));
    assert!(library.items().is_empty());

    // They return on another source under different paths and new item ids.
    let add_back = |name, content: u8| {
        let mut id = ItemId(0);
        library.write(day(61), |batch| {
            let file = batch.save_file(&VPath::new(other, name).unwrap(), stat(content.into()))?;
            id = batch.add_item(ItemKind::Film, name, None)?;
            batch.add_part(id, file, 1)?;
            batch.set_fingerprint(file, stat(content.into()), &[content; 32])
        });
        id
    };
    let back_un = add_back("moved/un", 1);
    let back_m = add_back("moved/ma", 2);
    let back_ch = add_back("moved/ch", 3);
    assert!(back_un != ItemId(1));
    // Unmatched finds its state after fingerprinting.
    assert_eq!(
        user.item_state(
            &library
                .databases
                .match_item(back_un)
                .unwrap()
                .unwrap()
                .key
                .unwrap()
        )
        .unwrap()
        .position,
        pos
    );
    // Matched finds its state after matching again.
    library.matched(back_m, &film(7), day(62));
    assert_eq!(user.item_state(&film(7)).unwrap().position, pos);
    // Chosen finds its match and state immediately via `choices`, without a search.
    let ch_item = library.databases.match_item(back_ch).unwrap().unwrap();
    assert_eq!(ch_item.key, Some(film(8)));
    assert_eq!(ch_item.state, koma_core::MatchState::Chosen);
    assert_eq!(user.item_state(&film(8)).unwrap().position, pos);
}

#[test]
fn a_drive_inside_a_source_loses_nothing() {
    let library = Library::new();
    let user = library.databases.user();
    let (file, item) = library.film("Archive/film", 1, day(1));
    library.matched(item, &film(7), day(1));
    let pos = MediaTime::from_millis(21_000).unwrap();
    library.watch(&film(7));
    user.set_position(&film(7), pos, day(2)).unwrap();
    library.film("local", 2, day(1));
    // Unplugged nested drive looks like missing files under Archive.
    library.gone(file, day(10));
    library.clean_up(day(90));
    assert_eq!(library.items().len(), 1);
    let state = user.item_state(&film(7)).unwrap();
    assert_eq!(state.position, pos);
    assert!(state.watched);
}

#[test]
fn a_wrong_clock_loses_nothing() {
    let library = Library::new();
    let (file, _) = library.film("a", 1, day(1));
    library.watch(&key(1));
    library.gone(file, day(10));
    library.clean_up(day(5_000));
    assert!(library.items().is_empty());
    assert!(library.watched(&key(1)));
}

#[test]
fn old_state_does_not_mix_with_a_file_that_gets_known_content() {
    let library = Library::new();
    let (retired, _) = library.film("retired", 1, day(1));
    library.gone(retired, day(10));
    library.clean_up(day(90));
    assert!(library.items().is_empty());

    // After clean-up, `old_keys` still remembers content 1 so key(2)'s state is not copied onto key(1).
    let (live, _) = library.film("live", 2, day(91));
    library.watch(&key(2));
    library.change("live", 1, day(92));
    library.fingerprint(live, 1, day(92));
    assert!(!library.watched(&key(1)));
    assert!(library.watched(&key(2)));
}

#[test]
fn two_hundred_files_a_step() {
    let library = Library::new();
    for idx in 0..200_u64 {
        let name = format!("f{idx}");
        library.write(day(1), |batch| {
            let file = batch.save_file(&library.path(&name), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)?;
            batch.file_gone(file)
        });
    }
    library.listed(library.source, day(90));
    assert_eq!(library.databases.clean_up(day(90)), Ok(false));
    assert!(library.items().is_empty());

    // 201 files take two steps.
    let library = Library::new();
    for idx in 0..201_u64 {
        let name = format!("g{idx}");
        library.write(day(1), |batch| {
            let file = batch.save_file(&library.path(&name), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)?;
            batch.file_gone(file)
        });
    }
    library.listed(library.source, day(90));
    assert_eq!(library.databases.clean_up(day(90)), Ok(true));
    assert_eq!(library.items().len(), 1);
    assert_eq!(library.databases.clean_up(day(90)), Ok(false));
    assert!(library.items().is_empty());

    // 200 removed-source files alone finish in one step.
    let library = Library::new();
    let other = library.databases.user().add_source("Old", "/old").unwrap();
    for idx in 0..200_u64 {
        let name = format!("q{idx}");
        library.write(day(1), |batch| {
            let file = batch.save_file(&VPath::new(other, &name).unwrap(), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)
        });
    }
    library.databases.user().remove_source(other).unwrap();
    library.listed(library.source, day(90));
    assert_eq!(library.databases.clean_up(day(90)), Ok(false));
    assert!(library.items().is_empty());

    // 200 removed-source files + 1 missing file returns `true` and cleans the missing file next.
    let library = Library::new();
    let other = library.databases.user().add_source("Old", "/old").unwrap();
    for idx in 0..200_u64 {
        let name = format!("r{idx}");
        library.write(day(1), |batch| {
            let file = batch.save_file(&VPath::new(other, &name).unwrap(), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)
        });
    }
    library.write(day(1), |batch| {
        let file = batch.save_file(&library.path("m1"), stat(1))?;
        let item = batch.add_item(ItemKind::Film, "m1", None)?;
        batch.add_part(item, file, 1)?;
        batch.file_gone(file)
    });
    library.databases.user().remove_source(other).unwrap();
    library.listed(library.source, day(90));
    assert_eq!(library.databases.clean_up(day(90)), Ok(true));
    assert_eq!(library.items().len(), 1);
    assert_eq!(library.databases.clean_up(day(90)), Ok(false));
    assert!(library.items().is_empty());

    // 201 removed-source files take two steps on the removed-source branch too.
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("Old2", "/old2")
        .unwrap();
    for idx in 0..201_u64 {
        let name = format!("z{idx}");
        library.write(day(1), |batch| {
            let file = batch.save_file(&VPath::new(other, &name).unwrap(), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)
        });
    }
    library.databases.user().remove_source(other).unwrap();
    assert_eq!(library.databases.clean_up(day(2)), Ok(true));
    assert_eq!(library.items().len(), 1);
    assert_eq!(library.databases.clean_up(day(2)), Ok(false));
    assert!(library.items().is_empty());
}

#[test]
fn a_stop_between_two_steps_is_made_up_for() {
    let library = Library::new();
    for idx in 0..205_u64 {
        let name = format!("s{idx}");
        library.write(day(1), |batch| {
            let file = batch.save_file(&library.path(&name), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)?;
            batch.file_gone(file)
        });
    }
    library.listed(library.source, day(90));
    assert_eq!(library.databases.clean_up(day(90)), Ok(true));
    assert_eq!(library.items().len(), 5);
    assert_eq!(library.databases.clean_up(day(90)), Ok(false));
    assert!(library.items().is_empty());
}

#[test]
fn a_removed_source_goes_at_once() {
    let library = Library::new();
    let user = library.databases.user();
    let other = user.add_source("Gone", "/gone").unwrap();
    library.write(day(1), |batch| {
        let file = batch.save_file(&VPath::new(other, "a").unwrap(), stat(1))?;
        let item = batch.add_item(ItemKind::Film, "a", None)?;
        batch.add_part(item, file, 1)?;
        batch.set_fingerprint(file, stat(1), &[1; 32])
    });
    library.watch(&key(1));
    user.remove_source(other).unwrap();
    // Removed source files go even without a complete listing or 30-day wait, and state stays.
    assert_eq!(library.databases.clean_up(day(2)), Ok(false));
    assert!(library.items().is_empty());
    assert!(library.watched(&key(1)));
}

#[test]
fn beside_files_round_trip_update_forget_and_isolate_sources() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("Archive", "/archive")
        .unwrap();
    let path_a = VPath::new(library.source, "Alpha/poster.jpg").unwrap();
    let path_b = VPath::new(other, "Alpha/poster.jpg").unwrap();
    let nfo_a = VPath::new(library.source, "Alpha/Alpha.nfo").unwrap();
    let file_a = BesideFile {
        path: path_a.clone(),
        stat: FileStat {
            size: 100,
            modified: day(1),
        },
    };
    let file_b = BesideFile {
        path: path_b.clone(),
        stat: FileStat {
            size: 200,
            modified: day(2),
        },
    };
    let file_nfo = BesideFile {
        path: nfo_a.clone(),
        stat: FileStat {
            size: 300,
            modified: day(3),
        },
    };
    library.write(day(1), |batch| {
        batch.save_beside(&file_nfo)?;
        batch.save_beside(&file_a)?;
        batch.save_beside(&file_b)
    });
    // Ordered by path within each source, never mixing sources with equal relative paths.
    assert_eq!(
        library.databases.beside_files(library.source),
        Ok(vec![file_nfo.clone(), file_a])
    );
    assert_eq!(library.databases.beside_files(other), Ok(vec![file_b]));

    let updated_a = BesideFile {
        path: path_a.clone(),
        stat: FileStat {
            size: 150,
            modified: day(5),
        },
    };
    library.write(day(5), |batch| batch.save_beside(&updated_a));
    assert_eq!(
        library.databases.beside_files(library.source),
        Ok(vec![file_nfo.clone(), updated_a])
    );

    library.write(day(6), |batch| batch.forget_beside(&path_a));
    assert_eq!(
        library.databases.beside_files(library.source),
        Ok(vec![file_nfo])
    );
    assert_eq!(library.databases.beside_files(other).unwrap().len(), 1);
}

fn add_show_episode(
    library: &Library,
    name: &str,
    title: &str,
    year: u16,
    ep_path: &str,
    content: u8,
) -> (ItemId, FileId, ItemId) {
    let show = library.write(day(1), |batch| {
        batch.add_show(&show_key(name), title, Some(year))
    });
    let (file, ep) = library.add(
        ep_path,
        content,
        ItemKind::Episode {
            show,
            season: Some(1),
            episode: 1,
        },
        day(1),
    );
    (show, file, ep)
}

#[test]
fn beside_changed_queues_enrich_and_match_by_state_and_kind() {
    use koma_core::{JobKind, JobTarget, job_priority};

    let library = Library::new();
    // Empty and unknown file ids are no-ops.
    library.write(day(1), |batch| {
        batch.beside_changed(&[])?;
        batch.beside_changed(&[FileId(9999)])
    });

    // Matched film: Enrich only.
    let (matched_file, matched_item) = library.film("Matched/a.mkv", 1, day(1));
    let matched_item = library.matched(matched_item, &film(11), day(1));
    // Chosen film: Enrich only.
    let (chosen_file, chosen_item) = library.film("Chosen/b.mkv", 2, day(1));
    library.write(day(1), |batch| {
        batch.set_match(chosen_item, &film(12), true).map(drop)
    });
    // Film in review, fingerprinted: Match only (no Enrich).
    let (review_file, review_item) = library.film("Review/c.mkv", 3, day(1));
    library.write(day(1), |batch| batch.needs_review(review_item));
    // Film in none, un-fingerprinted non-empty: neither Match nor Enrich.
    let (unfp_file, unfp_item) = library.add("Unfp/d.mkv", 4, ItemKind::Film, day(1));
    // Film in none, 0-byte file: Match only (0-byte does not block Match).
    let (empty_file, empty_item) = library.write(day(1), |batch| {
        let f = batch.save_file(&library.path("Empty/e.mkv"), stat(0))?;
        let i = batch.add_item(ItemKind::Film, "Empty", None)?;
        batch.add_part(i, f, 1)?;
        Ok((f, i))
    });
    // Other video: Enrich only.
    let (other_file, other_item) = library.add("Other/clip.mkv", 5, ItemKind::Other, day(1));
    let (show_found, ep_found_file, ep_found_item) = add_show_episode(
        &library,
        "found show",
        "Found Show",
        2020,
        "FoundShow/s01e01.mkv",
        6,
    );
    let show_found = library.matched(show_found, &ItemKey::show(21), day(1));
    let (show_none, ep_none_file, ep_none_item) = add_show_episode(
        &library,
        "none show",
        "None Show",
        2021,
        "NoneShow/s01e01.mkv",
        7,
    );
    library.fingerprint(ep_none_file, 7, day(1));
    let (show_blocked, ep_blocked_file, ep_blocked_item) = add_show_episode(
        &library,
        "blocked show",
        "Blocked Show",
        2022,
        "BlockedShow/s01e01.mkv",
        8,
    );
    library.write(day(1), |batch| batch.needs_review(show_blocked));
    let files = [
        matched_file,
        chosen_file,
        review_file,
        unfp_file,
        empty_file,
        other_file,
        ep_found_file,
        ep_none_file,
        ep_blocked_file,
    ];
    library
        .databases
        .library
        .lock()
        .execute("DELETE FROM jobs", [])
        .unwrap();
    library.write(day(2), |batch| batch.beside_changed(&files));
    let conn = library.databases.library.lock();
    let sql = "SELECT kind, target, priority FROM jobs ORDER BY kind, target";
    let jobs = all(&conn, sql, [], |row| <(String, i64, i32)>::try_from(row)).unwrap();
    drop(conn);
    let mut expected = vec![
        ("enrich".to_owned(), matched_item.0, job_priority::DETAILS),
        ("enrich".to_owned(), chosen_item.0, job_priority::DETAILS),
        ("enrich".to_owned(), other_item.0, job_priority::DETAILS),
        ("enrich".to_owned(), show_found.0, job_priority::DETAILS),
        ("enrich".to_owned(), ep_found_item.0, job_priority::DETAILS),
        ("enrich".to_owned(), ep_none_item.0, job_priority::DETAILS),
        (
            "enrich".to_owned(),
            ep_blocked_item.0,
            job_priority::DETAILS,
        ),
        ("match".to_owned(), review_item.0, job_priority::NORMAL),
        ("match".to_owned(), empty_item.0, job_priority::NORMAL),
        ("match".to_owned(), show_none.0, job_priority::NORMAL),
    ];
    expected.sort();
    assert_eq!(jobs, expected);
    assert!(
        !jobs
            .iter()
            .any(|(_, target, _)| *target == unfp_item.0 || *target == show_blocked.0)
    );
    let _ = (JobKind::Enrich, JobTarget::Enrich(matched_item));
}

#[test]
fn a_change_during_the_job_is_not_lost() {
    use koma_core::{JobKind, job_priority};

    let library = Library::new();
    let (file, item) = library.film("Harbour/a.mkv", 1, day(1));
    let item = library.matched(item, &film(77), day(1));
    library.write(day(1), |batch| {
        batch.enqueue_job(koma_core::JobTarget::Enrich(item), job_priority::VISIBLE)
    });
    let old = library
        .databases
        .next_job(day(1), &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    library.write(day(1), |batch| {
        batch.count_miss(old.id)?;
        batch.fail_job(old.id, old.attempts, day(2))
    });
    // Change arrives while the old job is running.
    library.write(day(1), |batch| batch.beside_changed(&[file]));
    // Completing the old job must not remove the newly inserted row.
    library.write(day(1), |batch| batch.complete_job(old.id));

    let fresh = library
        .databases
        .next_job(day(1), &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    assert!(fresh.id.0 > old.id.0, "expected fresh row id > old row id");
    assert_eq!(fresh.target, koma_core::JobTarget::Enrich(item));
    assert_eq!(fresh.priority, job_priority::VISIBLE);
    assert_eq!(fresh.attempts, 0);
    assert_eq!(fresh.not_before, UNIX_EPOCH);
    assert_eq!(fresh.misses, 0);

    // If deleting or inserting a job fails, beside_changed propagates the error and rolls back.
    let (rev_file, rev_item) = library.film("RevErr/r.mkv", 9, day(1));
    library.write(day(1), |batch| {
        batch.needs_review(rev_item)?;
        batch.enqueue_job(koma_core::JobTarget::Match(rev_item), 0)
    });
    library
        .databases
        .library
        .lock()
        .execute_batch(
            "CREATE TRIGGER block_job_delete BEFORE DELETE ON jobs
             BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .unwrap();
    for target in [file, rev_file] {
        let err = library
            .databases
            .write(day(2), |batch| batch.beside_changed(&[target]))
            .unwrap_err();
        assert!(matches!(err, DbError::Sqlite { file: FILE, .. }), "{err:?}");
    }
    library
        .databases
        .library
        .lock()
        .execute_batch(
            "DROP TRIGGER block_job_delete;
             CREATE TRIGGER block_job_insert BEFORE INSERT ON jobs
             BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .unwrap();
    let err = library
        .databases
        .write(day(2), |batch| batch.beside_changed(&[file]))
        .unwrap_err();
    assert!(matches!(err, DbError::Sqlite { file: FILE, .. }), "{err:?}");

    // An invalid stored path in beside_files returns UnknownValue.
    library
        .databases
        .library
        .lock()
        .execute(
            "INSERT INTO beside_files (source, path, size, modified) VALUES (?1, ?2, 1, 0)",
            (library.source.0, "../bad"),
        )
        .unwrap();
    let err = library.databases.beside_files(library.source).unwrap_err();
    assert_eq!(err, DbError::UnknownValue(FILE));
}

#[test]
fn clean_up_drops_beside_files_of_removed_sources_in_steps() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("Removed", "/removed")
        .unwrap();
    let kept_beside = BesideFile {
        path: library.path("Keep/poster.jpg"),
        stat: stat(10),
    };
    library.write(day(1), |batch| batch.save_beside(&kept_beside));

    // 200 beside files from a removed source finish in one step.
    library.write(day(1), |batch| {
        for idx in 0..200_u64 {
            batch.save_beside(&BesideFile {
                path: VPath::new(other, format!("f{idx}/poster.jpg")).unwrap(),
                stat: stat(idx + 1),
            })?;
        }
        Ok(())
    });
    library.databases.user().remove_source(other).unwrap();
    assert_eq!(library.databases.clean_up(day(2)), Ok(false));
    assert_eq!(library.databases.beside_files(other), Ok(Vec::new()));
    assert_eq!(
        library.databases.beside_files(library.source),
        Ok(vec![kept_beside.clone()])
    );

    // 201 beside files from a removed source take two steps.
    let other2 = library
        .databases
        .user()
        .add_source("Removed2", "/removed2")
        .unwrap();
    library.write(day(1), |batch| {
        for idx in 0..201_u64 {
            batch.save_beside(&BesideFile {
                path: VPath::new(other2, format!("g{idx}/poster.jpg")).unwrap(),
                stat: stat(idx + 1),
            })?;
        }
        Ok(())
    });
    library.databases.user().remove_source(other2).unwrap();
    assert_eq!(library.databases.clean_up(day(2)), Ok(true));
    assert_eq!(library.databases.beside_files(other2).unwrap().len(), 1);
    assert_eq!(library.databases.clean_up(day(2)), Ok(false));
    assert_eq!(library.databases.beside_files(other2), Ok(Vec::new()));
    assert_eq!(
        library.databases.beside_files(library.source),
        Ok(vec![kept_beside.clone()])
    );

    // 200 removed-source files + 1 removed-source beside file return `true`.
    let other3 = library
        .databases
        .user()
        .add_source("Removed3", "/removed3")
        .unwrap();
    library.write(day(1), |batch| {
        for idx in 0..200_u64 {
            let name = format!("h{idx}.mkv");
            let file = batch.save_file(&VPath::new(other3, &name).unwrap(), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)?;
        }
        batch.save_beside(&BesideFile {
            path: VPath::new(other3, "h0/poster.jpg").unwrap(),
            stat: stat(99),
        })
    });
    library.databases.user().remove_source(other3).unwrap();
    assert_eq!(library.databases.clean_up(day(2)), Ok(true));
    assert!(library.items().is_empty());
    assert_eq!(library.databases.beside_files(other3).unwrap().len(), 1);
    assert_eq!(library.databases.clean_up(day(2)), Ok(false));
    assert_eq!(library.databases.beside_files(other3), Ok(Vec::new()));
    assert_eq!(
        library.databases.beside_files(library.source),
        Ok(vec![kept_beside])
    );
}

#[test]
fn clean_up_surfaces_beside_delete_error() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("Removed", "/removed")
        .unwrap();
    library.write(day(1), |batch| {
        batch.save_beside(&BesideFile {
            path: VPath::new(other, "x/poster.jpg").unwrap(),
            stat: stat(1),
        })
    });
    library.databases.user().remove_source(other).unwrap();
    library
        .databases
        .library
        .lock()
        .execute_batch(
            "CREATE TRIGGER block_beside_delete BEFORE DELETE ON beside_files
             BEGIN SELECT RAISE(ABORT, 'blocked'); END;",
        )
        .unwrap();
    let err = library.databases.clean_up(day(2)).unwrap_err();
    assert!(matches!(err, DbError::Sqlite { file: FILE, .. }), "{err:?}");
    library
        .databases
        .library
        .lock()
        .execute_batch("DROP TABLE beside_files;")
        .unwrap();
    let err = library.databases.beside_files(library.source).unwrap_err();
    assert!(matches!(err, DbError::Sqlite { file: FILE, .. }), "{err:?}");
}

#[test]
fn clean_up_caps_combined_beside_and_missing_files() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("Removed", "/removed")
        .unwrap();
    library.write(day(1), |batch| {
        for idx in 0..100_u64 {
            batch.save_beside(&BesideFile {
                path: VPath::new(other, format!("b{idx}/poster.jpg")).unwrap(),
                stat: stat(idx + 1),
            })?;
        }
        for idx in 0..101_u64 {
            let name = format!("m{idx}.mkv");
            let file = batch.save_file(&library.path(&name), stat(idx + 1))?;
            let item = batch.add_item(ItemKind::Film, &name, None)?;
            batch.add_part(item, file, 1)?;
            batch.file_gone(file)?;
        }
        Ok(())
    });
    library.databases.user().remove_source(other).unwrap();
    library.listed(library.source, day(90));
    assert_eq!(library.databases.clean_up(day(90)), Ok(true));
    assert_eq!(library.databases.beside_files(other), Ok(Vec::new()));
    assert_eq!(library.items().len(), 1);
    assert_eq!(library.databases.clean_up(day(90)), Ok(false));
    assert!(library.items().is_empty());
}

#[test]
fn store_and_write_traits_forward_beside_methods() {
    let library = Library::new();
    let (file, item) = library.film("Trait/a.mkv", 1, day(1));
    let item = library.matched(item, &film(55), day(1));
    let beside = BesideFile {
        path: library.path("Trait/poster.jpg"),
        stat: stat(12),
    };
    let store: &dyn LibraryStore = &library.databases;
    library
        .databases
        .library
        .lock()
        .execute("DELETE FROM jobs", [])
        .unwrap();
    store
        .write(day(2), &mut |batch: &dyn LibraryWrite| {
            batch.save_beside(&beside)?;
            batch.beside_changed(&[file])
        })
        .unwrap();
    assert_eq!(store.beside_files(library.source), Ok(vec![beside.clone()]));
    let job = library
        .databases
        .next_job(day(2), &[koma_core::JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    assert_eq!(job.target, koma_core::JobTarget::Enrich(item));
    store
        .write(day(3), &mut |batch: &dyn LibraryWrite| {
            batch.forget_beside(&beside.path)
        })
        .unwrap();
    assert_eq!(store.beside_files(library.source), Ok(Vec::new()));
}
