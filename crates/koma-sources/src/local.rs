//! The local-disk source: safe joining of a `VPath` onto a root directory, and positional reads from the file.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use koma_core::{Interrupt, RandomAccess, SourceError, VPath};

/// Names Windows reserves for devices, compared in upper case with the text after the first `.` removed.
const RESERVED: [&str; 28] = [
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

/// Checks that one path component is a valid Windows file name.
///
/// # Errors
/// `SourceError::InvalidPath` for a colon, one of `< > " | ? *`, a control character (U+0000 to U+001F), a
/// trailing dot or space, or a reserved device name (`CON`, `NUL`, `COM1`, `LPT¹`, ...) with any extension.
pub fn check_windows_component(component: &str) -> Result<(), SourceError> {
    let bad_char = |c: char| c == ':' || "<>\"|?*".contains(c) || c <= '\u{1f}';
    if component.chars().any(bad_char) || component.ends_with(['.', ' ']) {
        return Err(SourceError::InvalidPath);
    }
    let stem = component
        .split_once('.')
        .map_or(component, |(stem, _)| stem)
        .trim_end_matches(' ');
    if RESERVED.iter().any(|name| name.eq_ignore_ascii_case(stem)) {
        return Err(SourceError::InvalidPath);
    }
    Ok(())
}

/// Appends each component of `path` to `root`; when `windows` is set every component is checked first.
pub(crate) fn join(root: &Path, path: &VPath, windows: bool) -> Result<PathBuf, SourceError> {
    let mut joined = root.to_path_buf();
    for component in path.path().split('/') {
        if windows {
            check_windows_component(component)?;
        }
        joined.push(component);
    }
    Ok(joined)
}

/// Runs one read, checking the interrupt flag before each attempt and retrying when the system reports a
/// signal (`ErrorKind::Interrupted`).
///
/// # Errors
/// `SourceError::Interrupted` when the flag is triggered; any other IO error through `SourceError::from`.
pub fn read_retrying(
    interrupt: &Interrupt,
    mut read: impl FnMut() -> io::Result<usize>,
) -> Result<usize, SourceError> {
    retry(interrupt, &mut read)
}

/// The loop of `read_retrying`, compiled once instead of once per closure type.
fn retry(
    interrupt: &Interrupt,
    read: &mut dyn FnMut() -> io::Result<usize>,
) -> Result<usize, SourceError> {
    loop {
        if interrupt.is_triggered() {
            return Err(SourceError::Interrupted);
        }
        match read() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            other => return other.map_err(SourceError::from),
        }
    }
}

/// Reads at an absolute offset. On Windows this moves the handle's cursor, which nothing else uses. One function
/// holds both variants so that mutation testing on any system sees the one that is compiled.
fn read_positional(file: &File, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_at(file, buf, offset)
    }
    #[cfg(windows)]
    {
        std::os::windows::fs::FileExt::seek_read(file, buf, offset)
    }
}

/// Opens files below one root directory.
#[derive(Clone, Debug)]
pub struct LocalSource {
    root: PathBuf,
}

impl LocalSource {
    /// A source whose files all live below `root`.
    pub fn new(root: impl Into<PathBuf>) -> LocalSource {
        LocalSource { root: root.into() }
    }

    /// Opens the regular file at `path` below the root. Choosing the source by `path.source()` is the
    /// caller's job.
    ///
    /// Neither this call nor the returned [`LocalFile`] can interrupt a call (open, read or size) that hangs
    /// inside the operating system (see its docs).
    ///
    /// # Errors
    /// `InvalidPath` for a name Windows refuses (on Windows), `NotFound` when the file is missing or is not
    /// a regular file, otherwise the mapped IO error.
    pub fn open(&self, path: &VPath, interrupt: Interrupt) -> Result<LocalFile, SourceError> {
        self.open_checked(path, interrupt, cfg!(windows))
    }

    /// `open` with the Windows name check chosen by the caller, so every system can test it.
    fn open_checked(
        &self,
        path: &VPath,
        interrupt: Interrupt,
        windows: bool,
    ) -> Result<LocalFile, SourceError> {
        let joined = join(&self.root, path, windows)?;
        let file = open_regular(&joined)?;
        Ok(LocalFile { file, interrupt })
    }
}

/// Opens `path` if it is a regular file; anything else is `NotFound`, including a path below a file (Unix
/// reports `NotADirectory` there, Windows `NotFound`).
fn open_regular(path: &Path) -> io::Result<File> {
    let metadata = std::fs::metadata(path).map_err(below_a_file_is_missing)?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }
    File::open(path)
}

/// Maps `NotADirectory` (a path component is a file) to `NotFound`; any other error is unchanged. A separate
/// function so that every region runs on every OS.
fn below_a_file_is_missing(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::NotADirectory {
        io::ErrorKind::NotFound.into()
    } else {
        error
    }
}

/// An open local file, read by position.
///
/// A call (open, read or size) that hangs inside the operating system, for example on a dead network mount,
/// cannot be interrupted: [`Interrupt`] is checked only between read attempts. ADR-0031's bound therefore does
/// not hold for it, and `koma-player` must not block stop, seek or shutdown on a local open, read or size call.
#[derive(Debug)]
pub struct LocalFile {
    file: File,
    interrupt: Interrupt,
}

impl RandomAccess for LocalFile {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        read_retrying(&self.interrupt, || read_positional(&self.file, offset, buf))
    }

    fn size(&self) -> Option<u64> {
        self.file.metadata().ok().map(|metadata| metadata.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_core::SourceId;

    #[test]
    fn ordinary_windows_names_are_accepted() {
        for name in [
            "movie.mkv",
            ".hidden",
            "CONSOLE.mkv",
            "COM10.mkv",
            "NULL",
            "a.b.c",
            "名前.mp4",
            "a b\u{7f}.mkv",
        ] {
            assert_eq!(check_windows_component(name), Ok(()), "{name}");
        }
    }

    #[test]
    fn unsafe_windows_names_are_rejected() {
        for name in [
            "C:",
            "a.mkv:s",
            "CON",
            "con.txt",
            "Nul.tar.gz",
            "AUX",
            "PRN",
            "COM1",
            "lpt9.mkv",
            "COM\u{b9}",
            "lpt\u{b3}.txt",
            "CON .txt",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "a?b",
            "a*b",
            "a\u{1}b",
            "a\u{1f}b",
            "a\u{0}b",
            "name.",
            "name ",
        ] {
            assert_eq!(
                check_windows_component(name),
                Err(SourceError::InvalidPath),
                "{name:?}"
            );
        }
    }

    fn vpath(path: &str) -> VPath {
        VPath::new(SourceId(1), path).expect("valid test path")
    }

    #[test]
    fn join_appends_components() {
        let expected = Path::new("/media").join("a").join("b.mkv");
        for windows in [false, true] {
            assert_eq!(
                join(Path::new("/media"), &vpath("a/b.mkv"), windows),
                Ok(expected.clone())
            );
        }
    }

    #[test]
    fn join_checks_components_only_for_windows() {
        let root = Path::new("/media");
        assert_eq!(
            join(root, &vpath("Shows/CON/x.mkv"), true),
            Err(SourceError::InvalidPath)
        );
        assert_eq!(
            join(root, &vpath("Title: 2/x.mkv"), true),
            Err(SourceError::InvalidPath)
        );
        assert!(join(root, &vpath("Shows/CON/x.mkv"), false).is_ok());
        assert!(join(root, &vpath("Title: 2/x.mkv"), false).is_ok());
    }

    use std::cell::Cell;
    use std::io::{Error, ErrorKind, Write};

    fn source_with(files: &[(&str, &[u8])]) -> (tempfile::TempDir, LocalSource) {
        let dir = tempfile::tempdir().expect("temp dir");
        for (name, bytes) in files {
            std::fs::write(dir.path().join(name), bytes).expect("write file");
        }
        let source = LocalSource::new(dir.path());
        (dir, source)
    }

    fn hundred() -> Vec<u8> {
        (0..100).collect()
    }

    #[test]
    fn read_retrying_retries_a_signal() {
        let calls = Cell::new(0);
        let result = read_retrying(&Interrupt::new(), || {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Err(Error::from(ErrorKind::Interrupted))
            } else {
                Ok(4)
            }
        });
        assert_eq!(result, Ok(4));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn read_retrying_stops_when_interrupted() {
        let calls = Cell::new(0);
        let interrupt = Interrupt::new();
        let attempt = || {
            calls.set(calls.get() + 1);
            interrupt.trigger();
            Err(Error::from(ErrorKind::Interrupted))
        };
        // Already triggered: no attempt is made.
        interrupt.trigger();
        assert_eq!(
            read_retrying(&interrupt, attempt),
            Err(SourceError::Interrupted)
        );
        assert_eq!(calls.get(), 0);
        // Triggered during an attempt: that attempt is the last.
        interrupt.clear();
        assert_eq!(
            read_retrying(&interrupt, attempt),
            Err(SourceError::Interrupted)
        );
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn read_retrying_maps_errors() {
        // A broken retry rule would loop here, so the closure fails the test after a few calls.
        let calls = Cell::new(0);
        let result = read_retrying(&Interrupt::new(), || {
            calls.set(calls.get() + 1);
            assert!(calls.get() < 4, "retried a real error");
            Err(Error::from(ErrorKind::NotFound))
        });
        assert_eq!(result, Err(SourceError::NotFound));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn reads_a_file_at_any_offset() {
        let (_dir, source) = source_with(&[("a.bin", &hundred())]);
        let mut file = source
            .open(&vpath("a.bin"), Interrupt::new())
            .expect("open");
        let mut buf = [0u8; 4];
        assert_eq!(file.read_at(10, &mut buf), Ok(4));
        assert_eq!(buf, [10, 11, 12, 13]);
        assert_eq!(file.read_at(98, &mut buf), Ok(2));
        assert_eq!(buf[..2], [98, 99]);
        assert_eq!(file.read_at(100, &mut buf), Ok(0));
        assert_eq!(file.size(), Some(100));
    }

    #[test]
    fn size_follows_a_growing_file() {
        let (dir, source) = source_with(&[("a.bin", &hundred())]);
        let file = source
            .open(&vpath("a.bin"), Interrupt::new())
            .expect("open");
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.path().join("a.bin"))
            .expect("reopen")
            .write_all(&[0; 50])
            .expect("append");
        assert_eq!(file.size(), Some(150));
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let (_dir, source) = source_with(&[]);
        let result = source.open(&vpath("none.mkv"), Interrupt::new());
        assert_eq!(result.err(), Some(SourceError::NotFound));
    }

    #[test]
    fn a_path_below_a_file_is_not_found() {
        let (_dir, source) = source_with(&[("a.bin", &hundred())]);
        let result = source.open(&vpath("a.bin/x"), Interrupt::new());
        assert_eq!(result.err(), Some(SourceError::NotFound));
    }

    #[test]
    fn not_a_directory_becomes_not_found() {
        let mapped = below_a_file_is_missing(Error::from(ErrorKind::NotADirectory));
        assert_eq!(mapped.kind(), ErrorKind::NotFound);
        let other = below_a_file_is_missing(Error::from(ErrorKind::PermissionDenied));
        assert_eq!(other.kind(), ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_folder_is_not_found() {
        let (dir, source) = source_with(&[]);
        std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
        let result = source.open(&vpath("sub"), Interrupt::new());
        assert_eq!(result.err(), Some(SourceError::NotFound));
    }

    #[test]
    fn an_interrupted_file_stops_reading() {
        let (_dir, source) = source_with(&[("a.bin", &hundred())]);
        let interrupt = Interrupt::new();
        let mut file = source
            .open(&vpath("a.bin"), interrupt.clone())
            .expect("open");
        let mut buf = [0u8; 4];
        interrupt.trigger();
        assert_eq!(file.read_at(0, &mut buf), Err(SourceError::Interrupted));
        interrupt.clear();
        assert_eq!(file.read_at(0, &mut buf), Ok(4));
    }

    #[test]
    fn windows_names_are_refused_when_checking() {
        // No fixture is created: the name is refused in `join`, before any file access.
        let (_dir, source) = source_with(&[]);
        let refused = source.open_checked(&vpath("CON.mkv"), Interrupt::new(), true);
        assert_eq!(refused.err(), Some(SourceError::InvalidPath));
    }

    #[test]
    fn windows_names_are_refused_only_on_windows() {
        let (_dir, source) = source_with(&[]);
        // An `if` on a constant would leave a region uncovered on each OS, so the result is indexed.
        let expected =
            [SourceError::NotFound, SourceError::InvalidPath][usize::from(cfg!(windows))];
        let result = source.open(&vpath("CON.mkv"), Interrupt::new());
        assert_eq!(result.err(), Some(expected));
    }
}
