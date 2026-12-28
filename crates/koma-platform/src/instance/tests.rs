use std::fs::{self, TryLockError};
use std::io;
use std::path::Path;

use super::{InstanceError, InstanceLock, LOCK_FILE_NAME, map_try_lock_error};

#[test]
fn acquires_rejects_second_holder_and_releases_on_drop() {
    let temp = tempfile::tempdir().unwrap();
    let nested = temp.path().join("nested").join("data");
    let first = InstanceLock::acquire(&nested).unwrap();
    assert!(nested.join(LOCK_FILE_NAME).is_file());

    let dbg = format!("{first:?}");
    assert!(dbg.contains("InstanceLock"));
    assert!(!dbg.contains("nested"));
    assert!(!dbg.contains(LOCK_FILE_NAME));

    let err = InstanceLock::acquire(&nested).unwrap_err();
    assert_eq!(err, InstanceError::AlreadyRunning);
    assert_eq!(err.to_string(), "another Koma instance is already running");

    let dup = first.file.try_clone().unwrap();
    drop(first);
    let second = InstanceLock::acquire(&nested).unwrap();
    drop(dup);
    drop(second);
}

#[test]
fn rejects_empty_and_non_directory_paths_and_maps_lock_errors() {
    let err = InstanceLock::acquire(Path::new("")).unwrap_err();
    assert_eq!(err, InstanceError::Io(io::ErrorKind::InvalidInput));
    assert_eq!(err.to_string(), "could not acquire single-instance lock");

    let temp = tempfile::tempdir().unwrap();
    let file_path = temp.path().join("not-a-dir");
    fs::write(&file_path, b"x").unwrap();
    let err = InstanceLock::acquire(&file_path).unwrap_err();
    assert!(matches!(err, InstanceError::Io(_)));
    let dbg = format!("{err:?}");
    assert!(!dbg.contains("not-a-dir"));

    let as_dir_file = temp.path().join("lock-dir");
    fs::create_dir(&as_dir_file).unwrap();
    let blocker = as_dir_file.join(LOCK_FILE_NAME);
    fs::create_dir(&blocker).unwrap();
    let err = InstanceLock::acquire(&as_dir_file).unwrap_err();
    assert!(matches!(err, InstanceError::Io(_)));

    assert_eq!(
        map_try_lock_error(TryLockError::WouldBlock),
        InstanceError::AlreadyRunning
    );
    assert_eq!(
        map_try_lock_error(TryLockError::Error(io::Error::other("io"))),
        InstanceError::Io(io::ErrorKind::Other)
    );
}
