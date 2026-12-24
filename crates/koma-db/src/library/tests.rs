use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use koma_core::{ItemState, MediaTime};
use rusqlite::hooks::{AuthAction, Authorization};
use tempfile::TempDir;

use super::*;
use crate::set_aside;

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
        self.databases.clean_up(now).unwrap();
    }

    fn watch(&self, key: &ItemKey) {
        self.databases.user().set_watched(key, true).unwrap();
    }

    fn watched(&self, key: &ItemKey) -> bool {
        self.databases.user().item_state(key).unwrap().watched
    }

    /// The rows of an answer, with `|` between the values.
    fn rows(&self, sql: &str) -> Vec<String> {
        let library = sqlite::lock(&self.databases.library);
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
        ["files", "items", "item_files", "listings", "old_keys"]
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
    sqlite::lock(&library.databases.library)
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
    let first = library.film("a", 1, day(1));
    let last = library.film("b", 1, day(1));
    let middle = library.film("c", 1, day(1));
    for ((file, item), number) in [(first, 2), (last, 4), (middle, 3)] {
        library.matched(item, &film(number), day(1));
        library.gone(file, day(number));
    }
    library.film("d", 1, day(5));
    let items = ["a|found|-a 1.1", "b|found|d 1.1", "c|found|-c 1.1"];
    assert_eq!(library.items(), items);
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
    let (file, _) = double_episode(&library);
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
    library.databases.clean_up(late).unwrap();
    assert_eq!(library.items(), ["kept|none|kept 1.1"]);
    assert!(!library.watched(&key(1)) && !library.watched(&show));
    assert_eq!(library.key_of(first), None);
    assert!(library.watched(&key(2)));
    assert_eq!(library.rows("SELECT * FROM old_keys"), [""; 0]);

    // The key that an item had before its match.
    library.matched(kept, &film(7), day(50));
    library.clean_up(day(80));
    assert!(library.watched(&key(2)));
    library.clean_up(day(81));
    assert!(!library.watched(&key(2)) && library.watched(&film(7)));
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
    let kept = || {
        library.databases.clean_up(day(90)).unwrap();
        library.items().len() == 1 && library.watched(&key(1))
    };
    library.listed(library.source, day(90));
    assert!(kept(), "never listed");
    library.listed(other, day(10));
    assert!(kept(), "listed when it went");
    library.listed(other, day(11));
    library.listed(library.source, day(10));
    assert!(kept(), "the other source");
    library.listed(library.source, day(11));
    assert!(!kept());
}

#[test]
fn nothing_goes_while_a_file_waits_for_its_fingerprint() {
    let library = Library::new();
    let user = library.databases.user();
    let (file, _) = library.film("a", 1, day(1));
    library.gone(file, day(10));
    // Neither an empty file, nor one that is gone too, nor one in a folder that is left out counts.
    library.add("empty", 0, ItemKind::Other, day(1));
    let (other, _) = library.add("gone", 3, ItemKind::Film, day(1));
    library.gone(other, day(85));
    library.add("Noir/a", 4, ItemKind::Film, day(1));
    let (waiting, _) = library.add("Noir 2/a", 5, ItemKind::Film, day(1));
    let kept = || {
        library.clean_up(day(90));
        library.items()[0].starts_with("a|")
    };
    user.set_folder_included(&library.path("Noir 2"), false)
        .unwrap();
    assert!(kept());
    user.set_folder_included(&library.path("Noir"), false)
        .unwrap();
    user.set_folder_included(&library.path("Noir 2"), true)
        .unwrap();
    assert!(kept());
    library.fingerprint(waiting, 5, day(1));
    assert!(!kept());
    // Files in a folder that is left out stay.
    assert_eq!(library.items().len(), 4);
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
        [true, true, false]
    );
}

#[test]
fn a_key_is_missing_since_its_last_item_lost_it() {
    let library = Library::new();
    let (_, first) = library.film("a", 1, day(1));
    let (_, copy) = library.film("b", 1, day(1));
    library.watch(&key(1));
    library.matched(first, &film(7), day(5));
    library.matched(copy, &film(8), day(50));
    library.clean_up(day(80));
    assert!(library.watched(&key(1)));
    library.clean_up(day(81));
    assert!(!library.watched(&key(1)));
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
    assert!(!library.watched(&film(7)));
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
    let Library {
        databases,
        folder,
        source,
    } = library;
    databases.close().unwrap();
    set_aside(folder.path(), DbFile::Library).unwrap();
    let library = Library {
        databases: Databases::open(folder.path()).ok().unwrap(),
        folder,
        source,
    };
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
    sqlite::lock(&library.databases.library)
        .execute_batch("UPDATE files SET path = '../a';")
        .unwrap();
    let unknown = DbError::UnknownValue(DbFile::Library);
    let files = library.databases.files(library.source);
    assert_eq!(files, Err(unknown.clone()));
    assert_eq!(library.databases.clean_up(day(1)), Err(unknown));
}

#[test]
fn files_that_cannot_be_read_are_an_error() {
    let library = Library::new();
    sqlite::lock(&library.databases.library)
        .execute_batch("DROP TABLE files;")
        .unwrap();
    let files = library.databases.files(library.source);
    assert_eq!(files, Err(sqlite_error(DbFile::Library, 1)));
}

/// Lets the `left`-th statement from now fail, on either file, and none after it.
fn fail_at(databases: &Databases, left: &Arc<AtomicUsize>) {
    for connection in [&databases.library, &databases.user.0] {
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
        sqlite::lock(connection).authorizer(Some(hook)).unwrap();
    }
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
    // And one is missing.
    |library| {
        library
            .databases
            .write(day(5), |batch| batch.file_gone(FileId(3)))
    },
    |library| {
        library
            .databases
            .write(day(80), |batch| batch.listed(library.source, day(80)))
    },
    |library| library.databases.clean_up(day(80)),
];

fn fingerprint(library: &Library, path: &str, content: u8, at: u64) -> Result<(), DbError> {
    let files = library.databases.files(library.source)?;
    let path = library.path(path);
    let file = files.iter().find(|file| file.path == path).unwrap().id;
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

/// Everything that is stored about the keys of the test above.
fn states(library: &Library) -> Vec<ItemState> {
    let mut keys = vec![film(7), show_key("bloom")];
    keys.extend((1..=4).map(key));
    keys.iter()
        .map(|key| library.databases.user().item_state(key).unwrap())
        .collect()
}

#[test]
fn whatever_statement_fails_nothing_is_half_done_and_it_can_be_done_again() {
    let (smooth, rough) = (Library::new(), Library::new());
    for content in 1..=3 {
        smooth.watch(&key(content));
        rough.watch(&key(content));
    }
    let left = Arc::new(AtomicUsize::new(0));
    fail_at(&rough.databases, &left);
    for (number, change) in CHANGES.iter().enumerate() {
        change(&smooth).unwrap();
        let before = rough.dump();
        let mut failures = 0;
        for statement in 1..200 {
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
        assert!((3..199).contains(&failures), "change {number}: {failures}");
        assert_eq!(rough.dump(), smooth.dump(), "change {number}");
        assert_eq!(states(&rough), states(&smooth), "change {number}");
    }
    assert_eq!(smooth.items(), ["Bloom|none|-", "a|found|a 1.1, d 2.1"]);
    assert!(smooth.watched(&film(7)) && !smooth.watched(&key(3)));
}
