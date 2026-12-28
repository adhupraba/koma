use std::cell::Cell;
use std::fs;

use super::*;

fn read(folder: &Path, name: &str) -> Option<String> {
    fs::read_to_string(folder.join(name)).ok()
}

fn count(folder: &Path) -> usize {
    fs::read_dir(folder).unwrap().count()
}

fn write(files: &mut LogFiles, lines: &[&str]) {
    for line in lines {
        assert_eq!(files.write(line.as_bytes()).unwrap(), line.len());
        files.flush().unwrap();
    }
}

#[test]
fn five_files_of_ten_mebibytes_are_kept() {
    assert_eq!((LOG_FILES, LOG_FILE_BYTES), (5, 10_485_760));
}

#[test]
fn a_full_file_moves_back_and_the_oldest_goes() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("new").join("logs");
    let mut files = LogFiles::open(&folder, 10, 3).unwrap();
    write(&mut files, &["aaaa\n", "bbbb\n"]);
    assert_eq!(
        read(&folder, "koma.log").as_deref(),
        Some("aaaa\nbbbb\n"),
        "exactly the limit fits"
    );
    write(&mut files, &["cccc\n"]);
    assert_eq!(read(&folder, "koma.1.log").as_deref(), Some("aaaa\nbbbb\n"));
    assert_eq!(read(&folder, "koma.log").as_deref(), Some("cccc\n"));
    write(&mut files, &["dddd\n", "eeee\n", "ffff\n", "gggg\n"]);
    assert_eq!(read(&folder, "koma.2.log").as_deref(), Some("cccc\ndddd\n"));
    assert_eq!(read(&folder, "koma.1.log").as_deref(), Some("eeee\nffff\n"));
    assert_eq!(read(&folder, "koma.log").as_deref(), Some("gggg\n"));
    assert_eq!(count(&folder), 3);
}

#[test]
fn the_next_start_goes_on_in_the_same_file() {
    let dir = tempfile::tempdir().unwrap();
    write(&mut LogFiles::open(dir.path(), 10, 3).unwrap(), &["aaaa\n"]);
    let mut files = LogFiles::open(dir.path(), 10, 3).unwrap();
    write(&mut files, &["bbbb\n", "cccc\n"]);
    assert_eq!(
        read(dir.path(), "koma.1.log").as_deref(),
        Some("aaaa\nbbbb\n")
    );
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("cccc\n"));
}

#[test]
fn a_line_longer_than_a_file_stands_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = LogFiles::open(dir.path(), 4, 3).unwrap();
    write(&mut files, &["a long line\n", "b\n"]);
    assert_eq!(
        read(dir.path(), "koma.1.log").as_deref(),
        Some("a long line\n")
    );
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("b\n"));
    assert_eq!(count(dir.path()), 2, "an empty file is not moved");
}

#[test]
fn a_file_that_cannot_be_moved_does_not_grow() {
    let dir = tempfile::tempdir().unwrap();
    let in_the_way = dir.path().join("koma.old.log");
    fs::create_dir(&in_the_way).unwrap();
    fs::write(in_the_way.join("x"), "").unwrap();
    let mut files = LogFiles::open(dir.path(), 5, 2).unwrap();
    write(&mut files, &["aaaa\n"]);
    assert!(files.write(b"bbbb\n").is_err());
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("aaaa\n"));
    fs::remove_dir_all(&in_the_way).unwrap();
    write(&mut files, &["cccc\n"]);
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("cccc\n"));
}

#[test]
fn a_rotation_that_fails_anywhere_changes_nothing() {
    let names = ["koma.log", "koma.1.log", "koma.2.log", "koma.3.log"];
    // Four files are four moves: the oldest aside, then three up by one.
    for failing in 1..=4 {
        let dir = tempfile::tempdir().unwrap();
        for name in names {
            fs::write(dir.path().join(name), name).unwrap();
        }
        let calls = Cell::new(0);
        let rename = |from: &Path, to: &Path| {
            calls.set(calls.get() + 1);
            if calls.get() == failing {
                Err(io::ErrorKind::PermissionDenied.into())
            } else {
                fs::rename(from, to)
            }
        };
        let error = rotate(dir.path(), 4, &rename).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        for name in names {
            assert_eq!(
                read(dir.path(), name).as_deref(),
                Some(name),
                "step {failing}"
            );
        }
        assert_eq!(count(dir.path()), 4);
        rotate(dir.path(), 4, &|from, to| fs::rename(from, to)).unwrap();
        let moved = names.map(|name| read(dir.path(), name));
        assert_eq!(
            moved,
            [
                None,
                Some("koma.log".into()),
                Some("koma.1.log".into()),
                Some("koma.2.log".into())
            ]
        );
    }
}

#[test]
fn a_missing_file_is_only_created() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = LogFiles::open(dir.path(), 5, 3).unwrap();
    write(&mut files, &["aaaa\n", "bbbb\n"]);
    // As after a rotation that moved the files and then could not create `koma.log`.
    rotate(dir.path(), 3, &|from, to| fs::rename(from, to)).unwrap();
    rotate(dir.path(), 3, &|_, _| unreachable!()).unwrap();
    write(&mut files, &["cccc\n"]);
    assert_eq!(read(dir.path(), "koma.2.log").as_deref(), Some("aaaa\n"));
    assert_eq!(read(dir.path(), "koma.1.log").as_deref(), Some("bbbb\n"));
    assert_eq!(read(dir.path(), "koma.log").as_deref(), Some("cccc\n"));
}

#[cfg(unix)]
#[test]
fn the_folder_of_the_logs_is_only_for_its_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("logs");
    LogFiles::open(&folder, 10, 3).unwrap();
    let mode = fs::metadata(folder).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_folder_that_cannot_be_made_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("logs"), "").unwrap();
    assert!(LogFiles::open(&dir.path().join("logs"), 10, 3).is_err());
}
