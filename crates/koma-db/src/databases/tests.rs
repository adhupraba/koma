use std::path::PathBuf;

use tempfile::TempDir;

use super::*;

/// One more version of both files, as a later Koma would bring.
const LATER: Schemas = Schemas {
    library: &[CURRENT.library[0], FILMS],
    user: &[CURRENT.user[0], FILMS],
};
const FILMS: &str = "CREATE TABLE films (title TEXT);";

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
        sqlite::meta(&self.open().user, DbFile::User, "mark").unwrap()
    }

    fn set_mark(&self, value: &str) {
        sqlite::set_meta(&self.open().user, DbFile::User, "mark", value).unwrap();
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

    fn with_backup(mark: &str) -> Folder {
        let folder = Folder::new();
        folder.set_mark(mark);
        drop(Databases::open_with(&folder.data(), LATER).ok().unwrap());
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
    assert_eq!(damaged_files(&folder.data()), Ok(vec![]));
}

#[test]
fn the_databases_can_go_to_another_thread() {
    fn check<T: Send>() {}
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
    fs::create_dir(folder.path(RESTORED)).unwrap();
    let error = Databases::open(&folder.data()).err().unwrap();
    assert!(matches!(error, DbError::Io(_)), "{error:?}");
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
        schema: 2,
        koma: env!("CARGO_PKG_VERSION").to_owned(),
    };
    assert_eq!(error, Some(newer));
    assert!(folder.path("library.db").exists());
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
    sqlite::set_meta(&databases.library, DbFile::Library, "mark", "old").unwrap();
    drop(databases);
    fs::remove_file(folder.path("user.db")).unwrap();
    let databases = folder.open();
    assert_eq!(databases.library_state(), LibraryState::OtherUser);
    let mark = sqlite::meta(&databases.library, DbFile::Library, "mark");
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
    assert_eq!(damaged_files(&folder.data()), Ok(vec![DbFile::User]));
    folder.overwrite("library.db");
    let both = vec![DbFile::Library, DbFile::User];
    assert_eq!(damaged_files(&folder.data()), Ok(both));
    fs::remove_file(folder.path("library.db")).unwrap();
    let missing = DbError::Sqlite {
        file: DbFile::Library,
        code: 14,
    };
    assert_eq!(damaged_files(&folder.data()), Err(missing));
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
    fs::write(folder.path("user.db-wal"), "").unwrap();
    fs::create_dir_all(folder.path("user-1.corrupt-wal").join("full")).unwrap();
    let error = set_aside(&folder.data(), DbFile::User).unwrap_err();
    assert!(matches!(error, DbError::Io(_)), "{error:?}");
    assert!(folder.path("user.db").exists());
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

    restore_backup(&folder.data()).unwrap();
    assert!(folder.path("user-1.corrupt").exists());
    assert!(!folder.path(RESTORED).exists());
    fs::remove_file(folder.path("library.db")).unwrap();
    assert_eq!(folder.state(), LibraryState::Created);
    assert_eq!(folder.mark().as_deref(), Some("old"));

    restore_with(&folder.data(), LATER.user).unwrap();
    let databases = Databases::open_with(&folder.data(), LATER).ok().unwrap();
    assert_eq!(databases.library_state(), LibraryState::OtherUser);
    let mark = sqlite::meta(&databases.user, DbFile::User, "mark").unwrap();
    assert_eq!(mark.as_deref(), Some("later"));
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
    fs::remove_file(folder.path("library.db")).unwrap();
    assert_eq!(folder.mark().as_deref(), Some("old"));
    assert!(!folder.path(RESTORED).exists());
}

#[test]
fn starting_empty_forgets_a_restore_that_was_cut_short() {
    let folder = Folder::with_backup("old");
    let backup = folder.path("backups").join("user-1.db");
    sqlite::copy_backup(&backup, &folder.path(RESTORED), CURRENT.user).unwrap();
    set_aside(&folder.data(), DbFile::User).unwrap();
    fs::remove_file(folder.path("library.db")).unwrap();
    assert_eq!(folder.mark(), None);
}

#[test]
fn a_restore_that_cannot_move_the_file_is_an_error() {
    let folder = Folder::with_backup("old");
    fs::write(folder.path("user.db-wal"), "").unwrap();
    fs::create_dir_all(folder.path("user-1.corrupt-wal").join("full")).unwrap();
    let error = restore_backup(&folder.data()).unwrap_err();
    assert!(matches!(error, DbError::Io(_)), "{error:?}");
    assert!(folder.path("user.db").exists());
}
