use std::path::PathBuf;

use tempfile::TempDir;

use super::*;

/// One more version of both files, as a later Koma would bring.
const LATER: Schemas = Schemas {
    library: &[
        CURRENT.library[0],
        CURRENT.library[1],
        CURRENT.library[2],
        CURRENT.library[3],
        CURRENT.library[4],
        FILMS,
    ],
    user: &[CURRENT.user[0], FILMS],
};
const FILMS: &str = "CREATE TABLE films (title TEXT);";
/// A `library.db` of version 1, as it was released, with synthetic rows.
const VERSION_1: &str = include_str!("../../tests/fixtures/library-v1.sql");
const VERSION_2: &str = include_str!("../../tests/fixtures/library-v2.sql");
const VERSION_3: &str = include_str!("../../tests/fixtures/library-v3.sql");
const VERSION_4: &str = include_str!("../../tests/fixtures/library-v4.sql");

struct Folder(TempDir);

impl Folder {
    fn new() -> Folder {
        Folder(tempfile::tempdir().unwrap())
    }

    fn data(&self) -> PathBuf {
        self.0.path().join("new").join("data")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.data().join(name)
    }

    fn open(&self) -> Databases {
        Databases::open(&self.data()).ok().unwrap()
    }

    /// Opens the files and closes them again.
    fn state(&self) -> LibraryState {
        self.open().library_state()
    }

    fn mark(&self) -> Option<String> {
        sqlite::meta(&self.open().user.connection(), DbFile::User, "mark").unwrap()
    }

    fn set_mark(&self, value: &str) {
        sqlite::set_meta(&self.open().user.connection(), DbFile::User, "mark", value).unwrap();
    }

    fn overwrite(&self, name: &str) {
        fs::write(self.path(name), "damaged".repeat(1000)).unwrap();
    }

    /// Breaks a page in the middle, which opening the file does not notice.
    fn break_inside(&self, file: DbFile) {
        let connection = Connection::open(self.path(file.name())).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE many (a); WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n LIMIT 500)
                INSERT INTO many SELECT randomblob(100) FROM n; PRAGMA wal_checkpoint(TRUNCATE);",
            )
            .unwrap();
        drop(connection);
        let mut bytes = fs::read(self.path(file.name())).unwrap();
        let last = bytes.len() - 4096;
        bytes[last..].fill(0xFF);
        fs::write(self.path(file.name()), bytes).unwrap();
    }

    /// A `user.db` of a later version with a backup of this one.
    fn with_backup(mark: &str) -> Folder {
        let folder = Folder::new();
        folder.set_mark(mark);
        drop(Databases::open_with(&folder.data(), LATER).ok().unwrap());
        // Of the later version too, and this Koma would refuse it.
        fs::remove_file(folder.path("library.db")).unwrap();
        folder
    }
}

#[test]
fn the_folder_and_both_files_are_created_and_kept() {
    let folder = Folder::new();
    assert_eq!(folder.state(), LibraryState::Created);
    folder.set_mark("mine");
    assert_eq!(folder.state(), LibraryState::Kept);
    assert_eq!(folder.mark().as_deref(), Some("mine"));
    let sound = [(DbFile::Library, Ok(())), (DbFile::User, Ok(()))];
    assert_eq!(check_files(&folder.data()), sound);
}

#[test]
fn any_thread_can_use_the_databases() {
    fn check<T: Send + Sync>() {}
    check::<Databases>();
}

#[test]
fn closing_empties_the_logs() {
    let folder = Folder::new();
    let databases = folder.open();
    // Other connections, so that closing the last one is not what empties the logs.
    let others = [DbFile::Library, DbFile::User].map(|file| {
        let connection = sqlite::open_read_only(&folder.path(file.name()), file).unwrap();
        sqlite::check(&connection, file).unwrap();
        connection
    });
    let logs = ["library.db-wal", "user.db-wal"].map(|name| folder.path(name));
    let sizes = || logs.each_ref().map(|log| fs::metadata(log).unwrap().len());
    assert!(sizes().iter().all(|size| *size > 0));
    databases.close().unwrap();
    assert_eq!(sizes(), [0, 0]);
    drop(others);
}

#[test]
fn a_folder_that_cannot_be_made_is_an_error() {
    let folder = Folder::new();
    fs::write(folder.0.path().join("new"), "").unwrap();
    let error = Databases::open(&folder.data()).err().unwrap();
    assert!(matches!(error, DbError::Io(_)), "{error:?}");
}

#[test]
fn a_damaged_library_is_set_aside_and_made_anew() {
    let folder = Folder::new();
    folder.set_mark("mine");
    for number in 1..=2 {
        folder.overwrite("library.db");
        assert_eq!(folder.state(), LibraryState::WasDamaged);
        assert!(folder.path(&format!("library-{number}.corrupt")).exists());
        assert_eq!(folder.state(), LibraryState::Kept);
    }
    assert!(!folder.path("library-1.corrupt").exists());
    assert_eq!(folder.mark().as_deref(), Some("mine"));
}

#[test]
fn a_foreign_library_is_set_aside_too() {
    let folder = Folder::new();
    drop(folder.open());
    fs::copy(folder.path("user.db"), folder.path("library.db")).unwrap();
    assert_eq!(folder.state(), LibraryState::WasDamaged);
    assert!(folder.path("library-1.corrupt").exists());
}

#[test]
fn a_damaged_library_that_cannot_be_moved_is_an_error() {
    let folder = Folder::new();
    drop(folder.open());
    folder.overwrite("library.db");
    fs::write(folder.path("library-4294967295.corrupt"), "").unwrap();
    let error = Databases::open(&folder.data()).err().unwrap();
    assert_eq!(error, DbError::Io(io::ErrorKind::AlreadyExists));
}

#[test]
fn a_newer_library_is_refused() {
    let folder = Folder::new();
    drop(Databases::open_with(&folder.data(), LATER).ok().unwrap());
    let current_user = Schemas {
        library: CURRENT.library,
        user: LATER.user,
    };
    let error = Databases::open_with(&folder.data(), current_user).err();
    let newer = DbError::Newer {
        file: DbFile::Library,
        schema: 6,
        koma: env!("CARGO_PKG_VERSION").to_owned(),
    };
    assert_eq!(error, Some(newer));
    assert!(folder.path("library.db").exists());
}

/// The name and the text of everything in the schema.
fn schema_of(sql: &str) -> Vec<(String, Option<String>)> {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch(sql).unwrap();
    let mut statement = connection
        .prepare("SELECT name, sql FROM sqlite_schema ORDER BY name")
        .unwrap();
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
    rows.unwrap().map(Result::unwrap).collect()
}

#[test]
fn version_1_of_the_library_is_what_was_released() {
    assert_eq!(schema_of(VERSION_1), schema_of(CURRENT.library[0]));
}

/// A folder whose `library.db` was made by `sql`, with a `user.db` that has the source of its rows, and how many rows
/// each of `tables` had then.
fn released(sql: &str, tables: &[&str]) -> (Folder, Vec<i64>) {
    let folder = Folder::new();
    // The source of the rows of the fixtures.
    let source = folder.open().user().add_source("Films", "/films").unwrap();
    assert_eq!(source.0, 1);
    let id = sqlite::meta(&folder.open().user.connection(), DbFile::User, "id")
        .unwrap()
        .unwrap();
    for name in ["library.db", "library.db-wal", "library.db-shm"] {
        files::remove(&folder.path(name)).unwrap();
    }
    let connection = Connection::open(folder.path("library.db")).unwrap();
    connection.execute_batch(sql).unwrap();
    sqlite::set_meta(&connection, DbFile::Library, "user", &id).unwrap();
    let before = tables
        .iter()
        .map(|table| count(&connection, table))
        .collect();
    (folder, before)
}

fn count(connection: &Connection, table: &str) -> i64 {
    let sql = format!("SELECT count(*) FROM {table}");
    connection.query_row(&sql, [], |row| row.get(0)).unwrap()
}

/// The rows of an answer, with `|` between the values.
fn table(connection: &Connection, sql: &str) -> Vec<String> {
    let mut statement = connection.prepare(sql).unwrap();
    let columns = statement.column_count();
    let rows = statement.query_map([], |row| {
        let values: rusqlite::Result<Vec<_>> = (0..columns)
            .map(|column| {
                row.get::<_, rusqlite::types::Value>(column)
                    .map(|value| match value {
                        rusqlite::types::Value::Text(text) => text,
                        rusqlite::types::Value::Integer(number) => number.to_string(),
                        rusqlite::types::Value::Null => "-".to_owned(),
                        other => format!("{other:?}"),
                    })
            })
            .collect();
        values.map(|values| values.join("|"))
    });
    rows.unwrap().map(Result::unwrap).collect()
}

fn version_of(connection: &Connection) -> u32 {
    connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn a_library_of_version_1_is_brought_to_the_current_version() {
    let tables = ["items", "files", "item_files", "item_genres"];
    let (folder, before) = released(VERSION_1, &tables);

    let databases = folder.open();
    assert_eq!(databases.library_state(), LibraryState::Kept);
    let library = databases.library.lock();
    assert_eq!(version_of(&library), 5);
    // `episodes_by_show` has taken the place of the index by show.
    let old: i64 = library
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name = 'items_by_show'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(old, 0);
    let mut statement = library
        .prepare("SELECT length FROM items ORDER BY id")
        .unwrap();
    let lengths: Vec<Option<i64>> = statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let seconds = |seconds: i64| Some(seconds * 1_000_000_000);
    // The parts of a film add up, a part without a duration leaves the running time, and a show has none.
    assert_eq!(
        lengths,
        [
            seconds(6200),
            seconds(5500),
            seconds(5400),
            None,
            seconds(42),
            None,
            seconds(1400),
            seconds(900)
        ]
    );
    let after: Vec<_> = tables.iter().map(|table| count(&library, table)).collect();
    assert_eq!(after, before);
    drop(statement);
    drop(library);
    assert_eq!(databases.search("harbour").unwrap().films.len(), 1);
    assert!(!folder.path("backups").exists());
}

#[test]
fn version_2_of_the_library_is_what_was_released() {
    let released = format!("{}\n{}", CURRENT.library[0], CURRENT.library[1]);
    assert_eq!(schema_of(VERSION_2), schema_of(&released));
}

#[test]
fn a_library_of_version_2_is_brought_to_the_current_version() {
    let tables = ["items", "files", "item_files", "item_genres", "show_names"];
    let (folder, before) = released(VERSION_2, &tables);
    let lengths = "SELECT id, length FROM items ORDER BY id";
    let length = {
        let connection = Connection::open(folder.path("library.db")).unwrap();
        table(&connection, lengths)
    };

    let databases = folder.open();
    assert_eq!(databases.library_state(), LibraryState::Kept);
    let library = databases.library.lock();
    assert_eq!(version_of(&library), 5);
    let names = "SELECT id, name_title, name_year FROM files ORDER BY id";
    assert_eq!(
        table(&library, names),
        [
            "1|Glass Harbour|1994",
            "2|The Paper Tide|2001",
            "3|The Paper Tide|2001",
            "4|Part 1|-",
            "5|Part 2|-",
            // Of the two episodes of one file, the one that was added first.
            "6|First Half|2010",
            "7|clip|-",
            "8|-|-",
        ]
    );
    let shows = "SELECT name, title, year FROM show_names ORDER BY name";
    assert_eq!(
        table(&library, shows),
        [
            "name:show:lantern bay uk:|Lantern Bay|2015",
            "name:show:lantern bay:|Lantern Bay|2015",
            "name:show:static bloom:|Static Bloom|-",
        ]
    );
    // A show has the time of the latest of its episodes, whether that is newer or older than its own.
    let times = "SELECT id, added FROM items ORDER BY id";
    assert_eq!(
        table(&library, times),
        [
            "1|1000", "2|2000", "10|9000", "11|9000", "12|7000", "13|3000", "14|2000", "15|3000",
            "20|5000",
        ]
    );
    let after: Vec<_> = tables.iter().map(|name| count(&library, name)).collect();
    assert_eq!(after, before);
    assert_eq!(table(&library, lengths), length);
    let new = "SELECT count(imdb), count(tvdb), count(released), (SELECT count(*) FROM credits) FROM items";
    assert_eq!(table(&library, new), ["0|0|0|0"]);
    let json = "SELECT count(*) FROM pragma_table_info('items') WHERE name = 'credits_json'";
    assert_eq!(table(&library, json), ["0"]);
    let check = "PRAGMA foreign_key_check";
    assert_eq!(table(&library, check), Vec::<String>::new());
    drop(library);
    assert_eq!(databases.search("harbour").unwrap().films.len(), 1);
    assert!(!folder.path("backups").exists());
}

#[test]
fn version_3_of_the_library_is_what_was_released() {
    let released = format!(
        "{}\n{}\n{}",
        CURRENT.library[0], CURRENT.library[1], CURRENT.library[2]
    );
    assert_eq!(schema_of(VERSION_3), schema_of(&released));
}

const JOBS: &str = "SELECT id, kind, target, priority, attempts, not_before FROM jobs
    WHERE kind <> 'enrich' ORDER BY id";

#[test]
fn version_3_keeps_its_jobs() {
    let tables = ["items", "files", "item_files", "item_genres", "credits"];
    let (folder, before) = released(VERSION_3, &tables);
    let databases = folder.open();
    assert_eq!(databases.library_state(), LibraryState::Kept);
    let library = databases.library.lock();
    assert_eq!(version_of(&library), 5);
    assert_eq!(
        table(&library, JOBS),
        [
            "2|fingerprint|12|10|0|0",
            "5|probe|13|0|3|1700000000000",
            "6|match|9|0|0|0",
            "9|match|3|100|1|1600000000000",
        ]
    );
    let after: Vec<_> = tables.iter().map(|name| count(&library, name)).collect();
    assert_eq!(after, before);
    // No details were saved yet, and the ids of new jobs go on after the old ones.
    let saved = "SELECT count(enriched), count(*) FROM items";
    assert_eq!(table(&library, saved), ["0|7"]);
    let older = "SELECT count(*) FROM jobs WHERE kind = 'enrich' AND id <= 9";
    assert_eq!(table(&library, older), ["0"]);
    let index = "SELECT count(*) FROM sqlite_schema WHERE type = 'index' AND name = 'jobs_order'";
    assert_eq!(table(&library, index), ["1"]);
}

#[test]
fn version_4_queues_what_has_no_details_yet() {
    let (folder, _) = released(VERSION_3, &[]);
    let databases = folder.open();
    let library = databases.library.lock();
    let queued = "SELECT target, priority, attempts, not_before FROM jobs
        WHERE kind = 'enrich' ORDER BY target";
    // The "other" video, the kept show, the matched film and the episode; not the show and the films that are in review
    // or have no match.
    assert_eq!(
        table(&library, queued),
        ["2|-10|0|0", "5|-10|0|0", "7|-10|0|0", "8|-10|0|0"]
    );
}

#[test]
fn version_4_of_the_library_is_what_was_released() {
    let released = format!(
        "{}\n{}\n{}\n{}",
        CURRENT.library[0], CURRENT.library[1], CURRENT.library[2], CURRENT.library[3]
    );
    assert_eq!(schema_of(VERSION_4), schema_of(&released));
}

#[test]
fn version_4_becomes_5() {
    let tables = ["items", "files", "item_files", "item_genres", "credits"];
    let (folder, before) = released(VERSION_4, &tables);
    let databases = folder.open();
    assert_eq!(databases.library_state(), LibraryState::Kept);
    {
        let library = databases.library.lock();
        assert_eq!(version_of(&library), 5);
        assert_eq!(
            table(&library, JOBS),
            [
                "2|fingerprint|12|10|0|0",
                "5|probe|13|0|3|1700000000000",
                "6|match|9|0|0|0",
                "9|match|3|100|1|1600000000000",
            ]
        );
        let enrich =
            "SELECT id, target, priority, attempts, not_before, misses FROM jobs WHERE kind = 'enrich'";
        assert_eq!(table(&library, enrich), ["14|7|-10|2|1700000005000|3"]);
        let after: Vec<_> = tables.iter().map(|name| count(&library, name)).collect();
        assert_eq!(after, before);
        let check = "PRAGMA foreign_key_check";
        assert_eq!(table(&library, check), Vec::<String>::new());
        assert_eq!(count(&library, "beside_files"), 0);
    }
    let source = koma_core::SourceId(1);
    assert_eq!(databases.beside_files(source), Ok(Vec::new()));
    let path = koma_core::VPath::new(source, "Glass Harbour/poster.jpg").unwrap();
    let beside = koma_core::BesideFile {
        path: path.clone(),
        stat: koma_core::FileStat {
            size: 512,
            modified: std::time::UNIX_EPOCH + std::time::Duration::from_secs(10),
        },
    };
    databases
        .write(std::time::UNIX_EPOCH, |batch| batch.save_beside(&beside))
        .unwrap();
    assert_eq!(databases.beside_files(source), Ok(vec![beside]));
    databases
        .write(std::time::UNIX_EPOCH, |batch| batch.forget_beside(&path))
        .unwrap();
    assert_eq!(databases.beside_files(source), Ok(Vec::new()));
}

#[test]
fn old_jobs_still_go_with_their_file_and_item() {
    let (folder, _) = released(VERSION_3, &[]);
    let databases = folder.open();
    let library = databases.library.lock();
    library
        .execute_batch("DELETE FROM files WHERE id IN (12, 13); DELETE FROM items WHERE id = 9;")
        .unwrap();
    // The fingerprint and probe jobs went with their files and the match job with its item.
    assert_eq!(table(&library, JOBS), ["9|match|3|100|1|1600000000000"]);
    library
        .execute_batch("DELETE FROM items WHERE id = 7;")
        .unwrap();
    let left = "SELECT target FROM jobs WHERE kind = 'enrich' ORDER BY target";
    assert_eq!(table(&library, left), ["2", "5", "8"]);
}

#[test]
fn a_changed_file_still_starts_its_jobs_anew() {
    let (folder, _) = released(VERSION_3, &[]);
    let databases = folder.open();
    let library = databases.library.lock();
    library
        .execute_batch("UPDATE files SET size = 9000 WHERE id = 13;")
        .unwrap();
    assert_eq!(table(&library, JOBS)[1], "5|probe|13|0|0|0");
}

#[test]
fn a_file_without_its_table_is_an_error() {
    for (file, name) in [(DbFile::Library, "library.db"), (DbFile::User, "user.db")] {
        let folder = Folder::new();
        drop(folder.open());
        let connection = Connection::open(folder.path(name)).unwrap();
        connection.execute_batch("DROP TABLE meta;").unwrap();
        drop(connection);
        let error = Databases::open(&folder.data()).err();
        assert_eq!(error, Some(DbError::Sqlite { file, code: 1 }));
    }
}

#[test]
fn the_library_of_another_user_file_is_made_anew() {
    let folder = Folder::new();
    let databases = folder.open();
    sqlite::set_meta(&databases.library.lock(), DbFile::Library, "mark", "old").unwrap();
    drop(databases);
    fs::remove_file(folder.path("user.db")).unwrap();
    let databases = folder.open();
    assert_eq!(databases.library_state(), LibraryState::OtherUser);
    let mark = sqlite::meta(&databases.library.lock(), DbFile::Library, "mark");
    assert_eq!(mark, Ok(None));
    drop(databases);
    assert_eq!(folder.state(), LibraryState::Kept);
}

#[test]
fn the_check_names_files_that_are_broken_inside() {
    let folder = Folder::new();
    drop(folder.open());
    folder.break_inside(DbFile::User);
    assert_eq!(folder.state(), LibraryState::Kept);
    let damaged = |file| (file, Err(DbError::Damaged(file)));
    let user = damaged(DbFile::User);
    let sound = (DbFile::Library, Ok(()));
    assert_eq!(check_files(&folder.data()), [sound, user.clone()]);
    folder.overwrite("library.db");
    let both = [damaged(DbFile::Library), user.clone()];
    assert_eq!(check_files(&folder.data()), both);
    // An error with one file does not hide the damage of the other.
    fs::remove_file(folder.path("library.db")).unwrap();
    let missing = DbError::Sqlite {
        file: DbFile::Library,
        code: 14,
    };
    let library = (DbFile::Library, Err(missing));
    assert_eq!(check_files(&folder.data()), [library, user]);
}

#[test]
fn a_damaged_user_file_stays_until_someone_decides() {
    let folder = Folder::new();
    folder.set_mark("mine");
    folder.overwrite("user.db");
    let before = fs::read(folder.path("user.db")).unwrap();
    let damaged = Some(DbError::Damaged(DbFile::User));
    assert_eq!(Databases::open(&folder.data()).err(), damaged);
    assert_eq!(restore_backup(&folder.data()), Err(DbError::NoBackup));
    assert_eq!(fs::read(folder.path("user.db")).unwrap(), before);

    set_aside(&folder.data(), DbFile::User).unwrap();
    assert_eq!(folder.state(), LibraryState::OtherUser);
    assert_eq!(folder.mark(), None);
    assert_eq!(fs::read(folder.path("user-1.corrupt")).unwrap(), before);
}

#[test]
fn the_last_three_damaged_user_files_stay() {
    let folder = Folder::new();
    for _ in 0..4 {
        drop(folder.open());
        set_aside(&folder.data(), DbFile::User).unwrap();
    }
    let exists = |number| folder.path(&format!("user-{number}.corrupt")).exists();
    assert_eq!([1, 2, 3, 4].map(exists), [false, true, true, true]);
}

#[test]
fn a_file_that_cannot_be_moved_stays() {
    let folder = Folder::new();
    drop(folder.open());
    fs::write(folder.path("user-4294967295.corrupt"), "an older one").unwrap();
    let error = set_aside(&folder.data(), DbFile::User).unwrap_err();
    assert_eq!(error, DbError::Io(io::ErrorKind::AlreadyExists));
    assert!(folder.path("user.db").exists());
}

#[test]
fn nothing_is_replaced_while_another_process_works_on_the_files() {
    let folder = Folder::with_backup("old");
    let calls: [fn(&Path) -> bool; 3] = [
        |folder| set_aside(folder, DbFile::User).is_ok(),
        |folder| restore_backup(folder).is_ok(),
        |folder| Databases::open(folder).is_ok(),
    ];
    for call in calls {
        let held = files::lock(&folder.data()).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| sender.send(call(&folder.data())).unwrap());
            let early = receiver.recv_timeout(std::time::Duration::from_millis(50));
            drop(held);
            assert!(early.is_err());
            assert_eq!(receiver.recv(), Ok(true));
        });
    }
}

#[test]
fn a_folder_that_cannot_be_locked_is_an_error() {
    let folder = Folder::new();
    fs::create_dir_all(folder.path("koma-db.lock")).unwrap();
    let io = |error: Option<DbError>| matches!(error, Some(DbError::Io(_)));
    assert!(io(Databases::open(&folder.data()).err()));
    assert!(io(set_aside(&folder.data(), DbFile::User).err()));
    assert!(io(restore_backup(&folder.data()).err()));
}

#[test]
fn an_empty_user_file_tells_that_there_are_backups() {
    let folder = Folder::new();
    let created = UserState::Created { backups: 0 };
    assert_eq!(folder.open().user_state(), created);
    let folder = Folder::with_backup("old");
    fs::write(folder.path("user.db"), "").unwrap();
    let created = UserState::Created { backups: 1 };
    assert_eq!(folder.open().user_state(), created);
    assert_eq!(folder.open().user_state(), UserState::Kept);

    fs::remove_dir_all(folder.path("backups")).unwrap();
    fs::write(folder.path("backups"), "").unwrap();
    fs::remove_file(folder.path("user.db")).unwrap();
    assert!(Databases::open(&folder.data()).is_err());
}

#[test]
fn the_newest_usable_backup_is_restored() {
    let folder = Folder::with_backup("old");
    folder.overwrite("user.db");
    // Newer ones: one that a crash cut short, and one of a later Koma.
    fs::write(folder.path("backups").join("user-2.db"), "").unwrap();
    let later = Folder::with_backup("later");
    fs::copy(
        later.path("user.db"),
        folder.path("backups").join("user-3.db"),
    )
    .unwrap();

    let path = folder.path("backups").join("user-1.db");
    let made = fs::metadata(path).unwrap().modified().unwrap();
    let restored = restore_backup(&folder.data());
    assert_eq!(restored, Ok(Backup { number: 1, made }));
    assert!(folder.path("user-1.corrupt").exists());
    assert!(!folder.path(RESTORED).exists());
    assert_eq!(folder.state(), LibraryState::Created);
    assert_eq!(folder.mark().as_deref(), Some("old"));

    let restored = restore_with(&folder.data(), LATER.user).unwrap();
    assert_eq!(restored.number, 3);
    let databases = Databases::open_with(&folder.data(), LATER).ok().unwrap();
    assert_eq!(databases.library_state(), LibraryState::OtherUser);
    let mark = sqlite::meta(&databases.user.connection(), DbFile::User, "mark").unwrap();
    assert_eq!(mark.as_deref(), Some("later"));
}

#[test]
fn without_a_usable_backup_the_newest_tells_why() {
    let folder = Folder::with_backup("old");
    fs::write(folder.path("backups").join("user-1.db"), "").unwrap();
    let later = folder.path("backups").join("user-2.db");
    fs::copy(folder.path("user.db"), later).unwrap();
    let error = restore_backup(&folder.data()).err().unwrap();
    assert!(
        matches!(error, DbError::Newer { schema: 2, .. }),
        "{error:?}"
    );
    assert!(folder.path("user.db").exists());
    assert!(!folder.path(RESTORED).exists());
}

#[test]
fn a_restore_that_was_cut_short_is_finished() {
    let folder = Folder::with_backup("old");
    let backup = folder.path("backups").join("user-1.db");
    sqlite::copy_backup(&backup, &folder.path(RESTORED), CURRENT.user).unwrap();
    // Before the damaged file was moved: it is still the one in use.
    folder.overwrite("user.db");
    assert!(Databases::open(&folder.data()).is_err());
    // After it was moved.
    move_aside(&folder.data(), DbFile::User).unwrap();
    assert_eq!(folder.mark().as_deref(), Some("old"));
    assert!(!folder.path(RESTORED).exists());
}

#[test]
fn starting_empty_forgets_a_restore_that_was_cut_short() {
    let folder = Folder::with_backup("old");
    let backup = folder.path("backups").join("user-1.db");
    sqlite::copy_backup(&backup, &folder.path(RESTORED), CURRENT.user).unwrap();
    set_aside(&folder.data(), DbFile::User).unwrap();
    assert_eq!(folder.mark(), None);
}

/// Marks `user.db` with a schema that this `SQLite` cannot read, as one with newer syntax would be.
fn write_unknown_schema(path: &Path) {
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE later (a); PRAGMA writable_schema = ON;
            UPDATE sqlite_schema SET sql = 'CREATE TABLE later (a) FUTURE' WHERE name = 'later';",
        )
        .unwrap();
}

#[test]
fn a_newer_file_with_unknown_syntax_is_newer_and_not_damaged() {
    for (file, schemas) in [
        (DbFile::User, CURRENT),
        (
            DbFile::Library,
            Schemas {
                user: LATER.user,
                ..CURRENT
            },
        ),
    ] {
        let folder = Folder::new();
        drop(Databases::open_with(&folder.data(), LATER).ok().unwrap());
        write_unknown_schema(&folder.path(file.name()));
        let error = Databases::open_with(&folder.data(), schemas).err();
        let newer = DbError::Newer {
            file,
            schema: match file {
                DbFile::Library => 6,
                DbFile::User => 2,
            },
            koma: "unknown".to_owned(),
        };
        assert_eq!(error, Some(newer));
        assert!(!folder.path("library-1.corrupt").exists());
    }
}

/// A file of a later Koma must not pass for a damaged one, which would be set aside or asked about.
#[test]
fn the_check_tells_a_newer_file_from_a_damaged_one() {
    let newer = |file, koma: &str| {
        let schema = match file {
            DbFile::Library => 6,
            DbFile::User => 2,
        };
        let koma = koma.to_owned();
        (file, Err(DbError::Newer { file, schema, koma }))
    };
    let later_library = Schemas {
        library: LATER.library,
        user: CURRENT.user,
    };
    let later_user = Schemas {
        library: CURRENT.library,
        user: LATER.user,
    };
    let this = env!("CARGO_PKG_VERSION");
    for (schemas, file, expected) in [
        (
            later_user,
            DbFile::User,
            [(DbFile::Library, Ok(())), newer(DbFile::User, this)],
        ),
        (
            later_library,
            DbFile::Library,
            [newer(DbFile::Library, this), (DbFile::User, Ok(()))],
        ),
    ] {
        let folder = Folder::new();
        drop(Databases::open_with(&folder.data(), schemas).ok().unwrap());
        assert_eq!(check_files(&folder.data()), expected);
        // With syntax that this `SQLite` does not know, and so cannot read who wrote it.
        write_unknown_schema(&folder.path(file.name()));
        let [library, user] = check_files(&folder.data());
        let unknown = if file == DbFile::Library {
            library
        } else {
            user
        };
        assert_eq!(unknown, newer(file, "unknown"));
    }
}

#[test]
fn the_check_tells_a_foreign_file_from_a_sound_one() {
    let folder = Folder::new();
    drop(folder.open());
    // Each is a sound database, in the place of the other one.
    fs::rename(folder.path("user.db"), folder.path("kept")).unwrap();
    fs::rename(folder.path("library.db"), folder.path("user.db")).unwrap();
    fs::rename(folder.path("kept"), folder.path("library.db")).unwrap();
    let foreign = |file| (file, Err(DbError::Foreign(file)));
    let both = [foreign(DbFile::Library), foreign(DbFile::User)];
    assert_eq!(check_files(&folder.data()), both);
}

#[test]
fn an_unmarked_file_with_an_unreadable_schema_is_damaged() {
    let folder = Folder::new();
    fs::create_dir_all(folder.data()).unwrap();
    write_unknown_schema(&folder.path("user.db"));
    let error = Databases::open(&folder.data()).err();
    assert_eq!(error, Some(DbError::Damaged(DbFile::User)));
}

#[test]
fn two_opens_at_once_migrate_after_one_sound_backup() {
    for _ in 0..20 {
        let folder = Folder::new();
        folder.set_mark("mine");
        let start = std::sync::Barrier::new(2);
        let open = || {
            start.wait();
            Databases::open_with(&folder.data(), LATER).err()
        };
        let errors = std::thread::scope(|scope| {
            [scope.spawn(open), scope.spawn(open)].map(|thread| thread.join().unwrap())
        });
        assert_eq!(errors, [None, None]);
        let backup = folder.path("backups").join("user-1.db");
        let backup = sqlite::open_read_only(&backup, DbFile::User).unwrap();
        let mark = sqlite::meta(&backup, DbFile::User, "mark").unwrap();
        assert_eq!(mark.as_deref(), Some("mine"));
        assert!(!folder.path("backups").join("user-2.db").exists());
    }
}

/// A folder that can be written but not listed.
#[cfg(unix)]
fn hide(folder: &Path, hidden: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if hidden { 0o300 } else { 0o700 };
    fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
}

#[cfg(unix)]
#[test]
fn backups_that_cannot_be_listed_are_not_overwritten() {
    let folder = Folder::new();
    folder.set_mark("mine");
    let backups = folder.path("backups");
    fs::create_dir(&backups).unwrap();
    fs::write(backups.join("user-1.db"), "an older one").unwrap();
    hide(&backups, true);
    let opened = Databases::open_with(&folder.data(), LATER).err();
    let restored = restore_backup(&folder.data()).err();
    hide(&backups, false);
    let denied = Some(DbError::Io(io::ErrorKind::PermissionDenied));
    assert_eq!((opened, restored), (denied.clone(), denied));
    let text = fs::read_to_string(backups.join("user-1.db")).unwrap();
    assert_eq!(text, "an older one");
    assert_eq!(folder.mark().as_deref(), Some("mine"));
}

#[cfg(unix)]
#[test]
fn an_earlier_damaged_file_that_cannot_be_listed_is_not_overwritten() {
    let folder = Folder::new();
    drop(folder.open());
    fs::write(folder.path("user-1.corrupt"), "an older one").unwrap();
    hide(&folder.data(), true);
    let result = set_aside(&folder.data(), DbFile::User);
    hide(&folder.data(), false);
    assert_eq!(result, Err(DbError::Io(io::ErrorKind::PermissionDenied)));
    let text = fs::read_to_string(folder.path("user-1.corrupt")).unwrap();
    assert_eq!(text, "an older one");
    assert!(folder.path("user.db").exists());
}

#[test]
fn a_restore_without_a_readable_folder_of_backups_changes_nothing() {
    let folder = Folder::new();
    folder.set_mark("mine");
    // A file in the place of the folder cannot be listed on any system. This must not pass for "no backups".
    fs::write(folder.path("backups"), "").unwrap();
    let restored = restore_backup(&folder.data());
    assert!(matches!(restored, Err(DbError::Io(_))), "{restored:?}");
    assert!(!folder.path("user-1.corrupt").exists());
    assert_eq!(folder.mark().as_deref(), Some("mine"));
}

#[test]
fn a_log_that_was_set_aside_alone_is_kept() {
    let folder = Folder::new();
    drop(folder.open());
    fs::write(folder.path("user-1.corrupt-wal"), "an older one").unwrap();
    fs::write(folder.path("user.db-wal"), "").unwrap();
    set_aside(&folder.data(), DbFile::User).unwrap();
    let text = fs::read_to_string(folder.path("user-1.corrupt-wal")).unwrap();
    assert_eq!(text, "an older one");
    assert!(folder.path("user-2.corrupt").exists());
    assert!(folder.path("user-2.corrupt-wal").exists());
}

/// The log of a `user.db` whose mark was changed to "log" and not yet written into the file.
fn log_of(folder: &Folder) -> Vec<u8> {
    let databases = folder.open();
    sqlite::set_meta(&databases.user.connection(), DbFile::User, "mark", "log").unwrap();
    fs::read(folder.path("user.db-wal")).unwrap()
}

#[test]
fn a_restored_file_does_not_get_the_log_of_the_old_one() {
    let folder = Folder::new();
    folder.set_mark("old");
    let log = log_of(&folder);
    fs::copy(folder.path("user.db"), folder.path(RESTORED)).unwrap();
    let restored = Connection::open(folder.path(RESTORED)).unwrap();
    sqlite::set_meta(&restored, DbFile::User, "mark", "backup").unwrap();
    drop(restored);
    fs::remove_file(folder.path("user.db")).unwrap();
    fs::write(folder.path("user.db-wal"), &log).unwrap();
    assert_eq!(folder.mark().as_deref(), Some("backup"));
    // It may hold the last changes of the lost file.
    assert_eq!(fs::read(folder.path("user-1.corrupt-wal")).unwrap(), log);
}

#[test]
fn setting_the_library_aside_keeps_a_restore_that_was_cut_short() {
    let folder = Folder::with_backup("old");
    let backup = folder.path("backups").join("user-1.db");
    sqlite::copy_backup(&backup, &folder.path(RESTORED), CURRENT.user).unwrap();
    set_aside(&folder.data(), DbFile::Library).unwrap();
    assert!(folder.path(RESTORED).exists());
}

#[test]
fn a_restore_that_cannot_move_the_file_leaves_nothing_behind() {
    let folder = Folder::with_backup("old");
    fs::write(folder.path("user-4294967295.corrupt"), "an older one").unwrap();
    let error = restore_backup(&folder.data()).unwrap_err();
    assert_eq!(error, DbError::Io(io::ErrorKind::AlreadyExists));
    assert!(folder.path("user.db").exists());
    assert!(!folder.path(RESTORED).exists());
}

#[test]
fn a_backup_that_cannot_be_read_now_does_not_bring_back_an_older_one() {
    let folder = Folder::with_backup("old");
    fs::create_dir(folder.path("backups").join("user-2.db")).unwrap();
    let error = restore_backup(&folder.data()).err().unwrap();
    assert!(matches!(error, DbError::Sqlite { .. }), "{error:?}");
    assert!(folder.path("user.db").exists());
    assert!(!folder.path("user-1.corrupt").exists());
}

#[test]
fn a_restored_copy_that_is_not_needed_is_deleted() {
    let folder = Folder::new();
    folder.set_mark("mine");
    fs::copy(folder.path("user.db"), folder.path(RESTORED)).unwrap();
    assert_eq!(folder.mark().as_deref(), Some("mine"));
    // Otherwise it would come back when `user.db` is missing one day.
    assert!(!folder.path(RESTORED).exists());
}

#[test]
fn looking_creates_nothing() {
    let folder = Folder::new();
    assert_eq!(
        look_at_user(&folder.data()),
        Ok(UserFile {
            missing: true,
            backups: 0
        })
    );
    assert!(!folder.data().exists());
}

#[test]
fn a_user_file_that_is_gone_or_empty_is_missing() {
    let folder = Folder::with_backup("old");
    assert_eq!(
        look_at_user(&folder.data()),
        Ok(UserFile {
            missing: false,
            backups: 1
        })
    );
    fs::write(folder.path("user.db"), "").unwrap();
    assert_eq!(
        look_at_user(&folder.data()),
        Ok(UserFile {
            missing: true,
            backups: 1
        })
    );
    fs::write(folder.path(RESTORED), "x").unwrap();
    assert_eq!(
        look_at_user(&folder.data()).map(|user| user.missing),
        Ok(true)
    );
    fs::remove_file(folder.path("user.db")).unwrap();
    assert_eq!(
        look_at_user(&folder.data()).map(|user| user.missing),
        Ok(false)
    );
    fs::remove_file(folder.path(RESTORED)).unwrap();
    assert_eq!(
        look_at_user(&folder.data()).map(|user| user.missing),
        Ok(true)
    );
}

#[test]
fn backups_that_cannot_be_listed_are_an_error_and_not_none() {
    let folder = Folder::new();
    fs::create_dir_all(folder.data()).unwrap();
    fs::write(folder.path("backups"), "").unwrap();
    assert!(matches!(look_at_user(&folder.data()), Err(DbError::Io(_))));
}

#[test]
fn a_file_that_cannot_be_looked_at_is_an_error_and_not_missing() {
    let error = look_at_user(Path::new("a\0b"));
    assert_eq!(error, Err(DbError::Io(io::ErrorKind::InvalidInput)));
}

#[test]
fn a_log_beside_a_missing_or_empty_user_file_is_set_aside_and_kept() {
    for emptied in [false, true] {
        let folder = Folder::new();
        folder.set_mark("mine");
        fs::write(folder.path("user.db-wal"), "the last changes").unwrap();
        if emptied {
            fs::write(folder.path("user.db"), "").unwrap();
        } else {
            fs::remove_file(folder.path("user.db")).unwrap();
        }
        drop(folder.open());
        let kept = fs::read_to_string(folder.path("user-1.corrupt-wal"));
        assert_eq!(kept.ok().as_deref(), Some("the last changes"), "{emptied}");
    }
}

#[test]
fn only_a_missing_or_empty_file_is_blank() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    assert!(is_blank(&path("missing")).unwrap());
    fs::write(path("empty"), "").unwrap();
    assert!(is_blank(&path("empty")).unwrap());
    fs::write(path("full"), "a").unwrap();
    assert!(!is_blank(&path("full")).unwrap());
    let error = is_blank(Path::new("a\0b")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn an_empty_log_and_the_log_of_a_user_file_stay() {
    let folder = Folder::new();
    folder.set_mark("mine");
    fs::write(folder.path("user.db-wal"), "not a log of SQLite").unwrap();
    assert_eq!(folder.mark().as_deref(), Some("mine"));
    assert!(!folder.path("user-1.corrupt-wal").exists());
    fs::remove_file(folder.path("user.db")).unwrap();
    fs::write(folder.path("user.db-wal"), "").unwrap();
    drop(folder.open());
    assert!(!folder.path("user-1.corrupt-wal").exists());
}

#[test]
fn set_playing_reports_a_missing_items_table() {
    let folder = Folder::new();
    let databases = folder.open();
    databases
        .library
        .lock()
        .execute_batch(
            "DROP TABLE item_files; DROP TABLE credits; DROP TABLE item_genres; DROP TABLE items;",
        )
        .unwrap();
    assert!(databases.set_playing(Some(ItemId(1))).is_err());
    assert_eq!(databases.library.lock().playing, None);
}

#[test]
fn set_playing_succeeds_during_continuous_writes() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::Duration;

    let folder = Folder::new();
    let databases = Arc::new(folder.open());
    let stop = Arc::new(AtomicBool::new(false));
    let writer_db = Arc::clone(&databases);
    let writer_stop = Arc::clone(&stop);
    let writer = thread::spawn(move || {
        while !writer_stop.load(Ordering::Relaxed) {
            let _ = writer_db.library.lock().execute_batch("SELECT 1;");
        }
    });
    for _ in 0..20 {
        assert_eq!(databases.set_playing(None).unwrap(), None);
        thread::sleep(Duration::from_millis(1));
    }
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
}
