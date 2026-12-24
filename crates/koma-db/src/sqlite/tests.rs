use std::fs;
use std::time::Duration;

use tempfile::TempDir;

use super::*;
use crate::schema::CURRENT;

const V1: &str = CURRENT.user[0];
const V2: &str = "CREATE TABLE films (title TEXT); INSERT INTO films VALUES ('Glass Harbour');";

fn folder() -> TempDir {
    tempfile::tempdir().unwrap()
}

fn number(connection: &Connection, sql: &str) -> i64 {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn text(connection: &Connection, sql: &str) -> String {
    connection.query_row(sql, [], |row| row.get(0)).unwrap()
}

fn user(folder: &TempDir, migrations: &[&str]) -> Result<Connection, DbError> {
    open(folder.path(), DbFile::User, migrations).map(|(connection, _)| connection)
}

fn copies(folder: &TempDir) -> Vec<u32> {
    let list = backups(folder.path()).list().unwrap();
    list.iter().map(|(number, _)| *number).collect()
}

#[test]
fn the_bundled_sqlite_has_full_text_search() {
    let connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5(title, tokenize = 'unicode61 remove_diacritics 2');
            INSERT INTO t VALUES ('Amélie');",
        )
        .unwrap();
    assert_eq!(number(&connection, "SELECT count(*) FROM t('amel*')"), 1);
}

#[test]
fn a_new_file_gets_its_mark_version_and_settings() {
    let folder = folder();
    let files = [
        (DbFile::Library, 0x4B6F_6D4C, 1, 0),
        (DbFile::User, 0x4B6F_6D55, 2, 1),
    ];
    for (file, id, synchronous, fullfsync) in files {
        let (connection, before) = open(folder.path(), file, &[V1, V2]).unwrap();
        assert_eq!(before, 0);
        assert_eq!(number(&connection, "PRAGMA application_id"), id);
        assert_eq!(number(&connection, "PRAGMA user_version"), 2);
        assert_eq!(number(&connection, "PRAGMA synchronous"), synchronous);
        assert_eq!(number(&connection, "PRAGMA fullfsync"), fullfsync);
        assert_eq!(number(&connection, "PRAGMA foreign_keys"), 1);
        assert_eq!(text(&connection, "PRAGMA journal_mode"), "wal");
        assert_eq!(
            text(&connection, "SELECT title FROM films"),
            "Glass Harbour"
        );
        let koma = meta(&connection, file, "koma").unwrap();
        assert_eq!(koma.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        assert!(folder.path().join(file.name()).exists());
    }
    assert_eq!(copies(&folder), []);
}

#[test]
fn a_file_is_migrated_once_and_keeps_its_data() {
    let folder = folder();
    let first = meta(&user(&folder, &[V1]).unwrap(), DbFile::User, "id").unwrap();
    assert_eq!(first.as_ref().unwrap().len(), 32);
    for _ in 0..2 {
        let connection = user(&folder, &[V1, V2]).unwrap();
        assert_eq!(meta(&connection, DbFile::User, "id").unwrap(), first);
        assert_eq!(number(&connection, "SELECT count(*) FROM films"), 1);
        assert_eq!(copies(&folder), [1]);
    }
    let backup =
        open_read_only(&backups(folder.path()).list().unwrap()[0].1, DbFile::User).unwrap();
    assert_eq!(version(&backup, DbFile::User, &[V1]), Ok(1));
    assert_eq!(meta(&backup, DbFile::User, "id").unwrap(), first);
}

#[test]
fn a_migration_that_another_process_has_done_is_left_out() {
    let folder = folder();
    let mut connection = user(&folder, &[V1, V2]).unwrap();
    migrate(&mut connection, DbFile::User, &[V1, V2]).unwrap();
    assert_eq!(number(&connection, "SELECT count(*) FROM films"), 1);
}

#[test]
fn a_failed_migration_changes_nothing() {
    let folder = folder();
    user(&folder, &[V1]).unwrap();
    let broken = "CREATE TABLE half (a TEXT); INSERT INTO missing VALUES (1);";
    let error = user(&folder, &[V1, broken]).err().unwrap();
    assert_eq!(
        error,
        DbError::Sqlite {
            file: DbFile::User,
            code: 1
        }
    );
    let connection = user(&folder, &[V1]).unwrap();
    assert_eq!(number(&connection, "PRAGMA user_version"), 1);
    let half = "SELECT count(*) FROM sqlite_schema WHERE name = 'half'";
    assert_eq!(number(&connection, half), 0);
}

#[test]
fn migrations_that_fail_delete_no_backup() {
    let folder = folder();
    let step = "INSERT INTO meta VALUES (hex(randomblob(8)), '');";
    let broken = "INSERT INTO missing VALUES (1);";
    for migrations in [
        &[V1][..],
        &[V1, step],
        &[V1, step, step],
        &[V1, step, step, step],
    ] {
        user(&folder, migrations).unwrap();
    }
    assert_eq!(copies(&folder), [1, 2, 3]);
    for newest in 4..=6 {
        user(&folder, &[V1, step, step, step, broken])
            .err()
            .unwrap();
        assert_eq!(copies(&folder), (1..=newest).collect::<Vec<_>>());
    }
    user(&folder, &[V1, step, step, step, step]).unwrap();
    assert_eq!(copies(&folder), [5, 6, 7]);
}

#[test]
fn the_backup_is_made_with_the_settings_of_the_file() {
    let folder = folder();
    drop(user(&folder, &[V1]).unwrap());
    let (connection, version) = connect(folder.path(), DbFile::User, &[V1, V2]).unwrap();
    assert_eq!(
        (version, number(&connection, "PRAGMA user_version")),
        (1, 1)
    );
    assert_eq!(number(&connection, "PRAGMA synchronous"), 2);
    assert_eq!(number(&connection, "PRAGMA fullfsync"), 1);
    assert_eq!(copies(&folder), []);
}

#[test]
fn a_backup_that_a_crash_cut_short_is_deleted_after_the_next() {
    let folder = folder();
    drop(user(&folder, &[V1]).unwrap());
    let backups = folder.path().join("backups");
    fs::create_dir(&backups).unwrap();
    fs::write(backups.join("user-7.tmp"), "half").unwrap();
    drop(user(&folder, &[V1, V2]).unwrap());
    assert_eq!(copies(&folder), [8]);
    assert_eq!(fs::read_dir(&backups).unwrap().count(), 1);
}

#[test]
fn a_locked_file_is_neither_migrated_nor_called_damaged() {
    let folder = folder();
    let path = folder.path().join("a.db");
    let holder = Connection::open(&path).unwrap();
    holder
        .execute_batch("CREATE TABLE t (a); BEGIN EXCLUSIVE;")
        .unwrap();
    let mut connection = Connection::open(&path).unwrap();
    connection.busy_timeout(Duration::ZERO).unwrap();
    let busy = DbError::Sqlite {
        file: DbFile::User,
        code: 5,
    };
    assert_eq!(check(&connection, DbFile::User), Err(busy.clone()));
    let error = migrate(&mut connection, DbFile::User, &[V1]).unwrap_err();
    assert_eq!(DbFile::User.sqlite::<()>(Err(error)), Err(busy));
}

#[test]
fn the_library_is_not_backed_up() {
    let folder = folder();
    open(folder.path(), DbFile::Library, &[V1]).unwrap();
    open(folder.path(), DbFile::Library, &[V1, V2]).unwrap();
    assert!(!backups(folder.path()).folder.exists());
}

#[test]
fn the_last_three_backups_stay() {
    let folder = folder();
    let step = "INSERT INTO meta VALUES (hex(randomblob(8)), '');";
    let migrations = [V1, step, step, step, step, step];
    for count in 1..=migrations.len() {
        user(&folder, &migrations[..count]).unwrap();
    }
    assert_eq!(copies(&folder), [3, 4, 5]);
}

#[test]
fn no_migration_without_a_backup() {
    let folder = folder();
    user(&folder, &[V1]).unwrap();
    fs::write(folder.path().join("backups"), "").unwrap();
    let error = user(&folder, &[V1, V2]).err().unwrap();
    assert!(matches!(error, DbError::Io(_)), "{error:?}");
    let connection = user(&folder, &[V1]).unwrap();
    assert_eq!(number(&connection, "PRAGMA user_version"), 1);
}

#[test]
fn a_backup_that_fails_leaves_no_file() {
    let folder = folder();
    let connection = user(&folder, &[V1, V2]).unwrap();
    connection
        .execute_batch("PRAGMA user_version = 1; PRAGMA wal_checkpoint(TRUNCATE);")
        .unwrap();
    drop(connection);
    // The last page holds the table `films`.
    let older = folder.path().join("backups").join("user-1.db");
    fs::create_dir(folder.path().join("backups")).unwrap();
    fs::write(&older, "an older one").unwrap();
    let path = folder.path().join("user.db");
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 4096;
    bytes[last..].fill(0xFF);
    fs::write(&path, bytes).unwrap();
    let error = user(&folder, &[V1, V2]).err().unwrap();
    assert_eq!(error, DbError::Damaged(DbFile::User));
    assert_eq!(fs::read_to_string(&older).unwrap(), "an older one");
    assert_eq!(
        fs::read_dir(folder.path().join("backups")).unwrap().count(),
        1
    );
}

#[test]
fn a_newer_file_is_refused_and_left_alone() {
    let folder = folder();
    let connection = user(&folder, &[V1, V2]).unwrap();
    set_meta(&connection, DbFile::User, "koma", "9.8.7").unwrap();
    drop(connection);
    let before = fs::read(folder.path().join("user.db")).unwrap();
    let newer = |koma: &str| DbError::Newer {
        file: DbFile::User,
        schema: 2,
        koma: koma.to_owned(),
    };
    let error = user(&folder, &[V1]).err().unwrap();
    assert_eq!(error, newer("9.8.7"));
    assert_eq!(
        error.to_string(),
        "user.db was written by a newer Koma (version 9.8.7, schema 2)"
    );
    assert_eq!(fs::read(folder.path().join("user.db")).unwrap(), before);
    let connection = Connection::open(folder.path().join("user.db")).unwrap();
    connection.execute_batch("DROP TABLE meta;").unwrap();
    drop(connection);
    assert_eq!(user(&folder, &[V1]).err().unwrap(), newer("unknown"));
}

#[test]
fn a_file_of_something_else_is_refused() {
    let marks = [
        "PRAGMA application_id = 7;",
        "PRAGMA user_version = 1;",
        "CREATE TABLE theirs (a);",
        // Koma's other file.
        "PRAGMA application_id = 0x4B6F6D4C;",
    ];
    for sql in marks {
        let folder = folder();
        let connection = Connection::open(folder.path().join("user.db")).unwrap();
        connection.execute_batch(sql).unwrap();
        drop(connection);
        let error = user(&folder, &[V1]).err().unwrap();
        assert_eq!(error, DbError::Foreign(DbFile::User), "{sql}");
        assert_eq!(error.to_string(), "user.db is a database of something else");
    }
}

#[test]
fn a_file_that_is_no_database_is_damaged() {
    let folder = folder();
    fs::write(folder.path().join("user.db"), "no database".repeat(100)).unwrap();
    let error = user(&folder, &[V1]).err().unwrap();
    assert_eq!(error, DbError::Damaged(DbFile::User));
    assert_eq!(error.to_string(), "user.db is damaged");
}

#[test]
fn a_folder_in_the_place_of_the_file_is_an_error() {
    let folder = folder();
    fs::create_dir(folder.path().join("user.db")).unwrap();
    let error = user(&folder, &[V1]).err().unwrap();
    // Windows adds a detail to the code.
    assert!(
        matches!(error, DbError::Sqlite { code, .. } if code & 0xFF == 14),
        "{error:?}"
    );
}

#[test]
fn only_a_whole_backup_is_copied() {
    let folder = folder();
    let path = |name: &str| folder.path().join(name);
    let target = path("target");
    drop(user(&folder, &[V1, V2]).unwrap());
    copy_backup(&path("user.db"), &target, &[V1]).unwrap_err();
    assert!(!target.exists());

    fs::write(path("empty"), "").unwrap();
    let damaged = Err(DbError::Damaged(DbFile::User));
    assert_eq!(copy_backup(&path("empty"), &target, &[V1, V2]), damaged);

    let missing = copy_backup(&path("missing"), &target, &[V1, V2]).unwrap_err();
    assert!(matches!(missing, DbError::Sqlite { code: 14, .. }));
    assert!(!path("missing").exists());

    fs::write(&target, "an old try").unwrap();
    copy_backup(&path("user.db"), &target, &[V1, V2]).unwrap();
    let id = |path: &Path| {
        let connection = open_read_only(path, DbFile::User).unwrap();
        meta(&connection, DbFile::User, "id").unwrap().unwrap()
    };
    assert_ne!(id(&target), id(&path("user.db")));
    assert_eq!(id(&target).len(), 32);

    fs::remove_file(&target).unwrap();
    fs::create_dir(&target).unwrap();
    let error = copy_backup(&path("user.db"), &target, &[V1, V2]).unwrap_err();
    assert!(matches!(error, DbError::Io(_)), "{error:?}");
}

#[test]
fn a_migration_that_finds_damage_keeps_its_backup() {
    let folder = folder();
    let connection = user(&folder, &[V1]).unwrap();
    set_meta(&connection, DbFile::User, "mark", "mine").unwrap();
    connection
        .execute_batch(
            "CREATE TABLE gone (a); INSERT INTO gone VALUES (zeroblob(50000)); DROP TABLE gone;
            PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
    drop(connection);
    // Break the list of free pages. A copy does not need it, but a new table takes its page from there.
    let path = folder.path().join("user.db");
    let mut bytes = fs::read(&path).unwrap();
    let list = u32::from_be_bytes(bytes[32..36].try_into().unwrap()) as usize;
    assert!(list > 1);
    bytes[(list - 1) * 4096..list * 4096].fill(0xFF);
    fs::write(&path, bytes).unwrap();

    let error = user(&folder, &[V1, V2]).err().unwrap();
    assert_eq!(error, DbError::Damaged(DbFile::User));
    assert_eq!(copies(&folder), [1]);
    let backup = &backups(folder.path()).list().unwrap()[0].1;
    let backup = open_read_only(backup, DbFile::User).unwrap();
    assert_eq!(check(&backup, DbFile::User), Ok(()));
    let mark = meta(&backup, DbFile::User, "mark").unwrap();
    assert_eq!(mark.as_deref(), Some("mine"));
}
