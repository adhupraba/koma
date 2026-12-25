use std::io;
use std::path::Path;

use super::{RevealError, map_metadata_error, reveal_in_file_manager};

#[test]
fn validates_path_before_calling_platform() {
    assert_eq!(
        reveal_in_file_manager(Path::new("relative/file.mkv")),
        Err(RevealError::InvalidPath)
    );

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let with_nul = Path::new(OsStr::from_bytes(b"/tmp/bad\0name.mkv"));
        assert_eq!(
            reveal_in_file_manager(with_nul),
            Err(RevealError::InvalidPath)
        );
    }

    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;
        let with_nul = OsString::from_wide(&[
            u16::from(b'C'),
            u16::from(b':'),
            u16::from(b'\\'),
            0,
            u16::from(b'a'),
        ]);
        assert_eq!(
            reveal_in_file_manager(Path::new(&with_nul)),
            Err(RevealError::InvalidPath)
        );
    }

    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.mkv");
    assert_eq!(reveal_in_file_manager(&missing), Err(RevealError::NotFound));
}

#[test]
fn maps_metadata_errors_and_messages_safely() {
    assert_eq!(
        map_metadata_error(io::ErrorKind::NotFound),
        RevealError::NotFound
    );
    assert_eq!(
        map_metadata_error(io::ErrorKind::PermissionDenied),
        RevealError::Unavailable
    );

    for (err, expected) in [
        (
            RevealError::InvalidPath,
            "path to reveal must be absolute and valid",
        ),
        (RevealError::NotFound, "path to reveal does not exist"),
        (
            RevealError::Unsupported,
            "revealing files in the file manager is not supported on this platform yet",
        ),
        (
            RevealError::Unavailable,
            "file manager reveal service is unavailable",
        ),
    ] {
        assert_eq!(err.to_string(), expected);
    }
}

#[cfg(not(target_os = "linux"))]
#[test]
fn reveal_returns_unsupported_on_windows_and_macos() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.mkv");
    std::fs::write(&file, b"ok").unwrap();
    assert_eq!(reveal_in_file_manager(&file), Err(RevealError::Unsupported));
}
