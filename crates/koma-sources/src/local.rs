//! The local-disk source: safe joining of a `VPath` onto a root directory, and positional reads from the file.

use std::fs::{self, DirEntry, File, FileType, Metadata};
use std::io;
use std::path::{Path, PathBuf};

pub use koma_core::{Entry, EntryKind, RootLook};
use koma_core::{FileStat, Interrupt, MediaSource, RandomAccess, SourceError, VPath};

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

impl MediaSource for LocalSource {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        LocalSource::list_with_stat(self, dir)
    }

    fn open(
        &self,
        path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        LocalSource::open(self, path, interrupt).map(|file| Box::new(file) as Box<dyn RandomAccess>)
    }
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

    /// Lists the entries in `dir` below the root, or in the source root when `dir` is `None`, sorted by
    /// byte-wise name order. Entries whose names are not valid UTF-8 are skipped.
    ///
    /// A `VPath` cannot name the source root, so `None` lists the root and `Some(dir)` lists a directory
    /// below it. Joining and the Windows component check are the same as for [`LocalSource::open`].
    ///
    /// Links in the directory are not followed, so one that leads to a dead network mount cannot hang the listing,
    /// and on the usual file systems no entry costs a system call of its own. An entry whose type cannot be read
    /// does not fail the listing: it is [`EntryKind::Other`].
    ///
    /// Like [`LocalSource::open`], this call cannot interrupt an operating-system call that hangs, for example
    /// when `dir` itself lies on a dead network mount.
    ///
    /// # Errors
    /// `InvalidPath` for a component Windows refuses (on Windows), `NotFound` when the directory is missing
    /// or is not a directory (including a path below a file), otherwise the mapped IO error. A directory that
    /// can only be read in part is an error, so an entry missing from a listing is really gone. Error messages
    /// carry no paths or other user data.
    pub fn list(&self, dir: Option<&VPath>) -> Result<Vec<Entry>, SourceError> {
        let found = self.found(dir, cfg!(windows))?;
        Ok(found.into_iter().map(|found| found.entry).collect())
    }

    /// Lists like [`LocalSource::list`], but follows links, and adds the size and modification time of every
    /// [`EntryKind::File`].
    ///
    /// They are `None` for the other kinds, and for a file whose metadata cannot be read, for example because it
    /// was removed meanwhile. For a link they are those of the file it leads to.
    ///
    /// On Unix this costs a system call per entry. On Windows only links cost one, because the values come with the
    /// names, but they can be out of date there: a file with several hard links that is changed through one of them
    /// keeps its old values under the others, and in rare cases other files have values that are not current.
    ///
    /// A link that leads to a dead network mount can hang this call.
    ///
    /// # Errors
    /// The same as for [`LocalSource::list`].
    pub fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        let found = self.found(dir, cfg!(windows))?;
        Ok(found.into_iter().map(Found::with_stat).collect())
    }

    /// Looks at the root: whether it can be listed, and its first entry only.
    ///
    /// Like [`LocalSource::list`], this call cannot interrupt an operating-system call that hangs.
    ///
    /// # Errors
    /// `NotFound` when the root is missing or is not a folder, otherwise the mapped IO error.
    pub fn look_at_root(&self) -> Result<RootLook, SourceError> {
        let metadata = fs::metadata(&self.root).map_err(below_a_file_is_missing)?;
        if !metadata.is_dir() {
            return Err(SourceError::NotFound);
        }
        #[cfg(unix)]
        let device = Some(std::os::unix::fs::MetadataExt::dev(&metadata));
        #[cfg(not(unix))]
        let device = None;
        fs::read_dir(&self.root)
            .and_then(|entries| is_empty(&mut entries.map(|entry| entry.map(|_| ()))))
            .map(|empty| RootLook { empty, device })
            .map_err(SourceError::from)
    }

    /// The sorted entries of a directory, with the Windows component check chosen by the caller, so every system
    /// can test it.
    fn found(&self, dir: Option<&VPath>, windows: bool) -> Result<Vec<Found>, SourceError> {
        let joined = match dir {
            Some(dir) => join(&self.root, dir, windows)?,
            None => self.root.clone(),
        };
        let metadata = fs::metadata(&joined).map_err(below_a_file_is_missing)?;
        if !metadata.is_dir() {
            return Err(SourceError::NotFound);
        }
        fs::read_dir(joined)
            .and_then(Iterator::collect)
            .map(sorted)
            .map_err(SourceError::from)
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

/// A directory entry while it is being listed.
#[derive(Debug)]
struct Found {
    entry: Entry,
    item: DirEntry,
}

impl Found {
    /// Looks at one directory entry; `None` when its name is not valid UTF-8.
    fn new(item: DirEntry) -> Option<Found> {
        item.file_name().into_string().ok().map(|name| {
            let kind = kind_of(item.file_type().ok());
            Found {
                entry: Entry { name, kind },
                item,
            }
        })
    }

    /// The entry with links followed, and the size and time of a file.
    fn with_stat(self) -> (Entry, Option<FileStat>) {
        let Found { mut entry, item } = self;
        let metadata = if entry.kind == EntryKind::Link {
            let target = fs::metadata(item.path());
            entry.kind = match kind_of(target.as_ref().ok().map(Metadata::file_type)) {
                EntryKind::Folder => EntryKind::LinkedFolder,
                kind => kind,
            };
            target
        } else {
            item.metadata()
        };
        let stat = if entry.kind == EntryKind::File {
            metadata.and_then(|metadata| stat_of(&metadata)).ok()
        } else {
            None
        };
        (entry, stat)
    }
}

/// Whether there is no entry. Takes the first one only, so a look costs the same however full a folder is.
fn is_empty(entries: &mut dyn Iterator<Item = io::Result<()>>) -> io::Result<bool> {
    Ok(entries.next().transpose()?.is_none())
}

fn stat_of(metadata: &Metadata) -> io::Result<FileStat> {
    let size = metadata.len();
    metadata
        .modified()
        .map(|modified| FileStat { size, modified })
}

/// Looks at each entry and sorts them by byte-wise name order, without those whose names are not valid UTF-8.
fn sorted(items: Vec<DirEntry>) -> Vec<Found> {
    let mut found: Vec<Found> = items.into_iter().filter_map(Found::new).collect();
    found.sort_by(|left, right| left.entry.name.cmp(&right.entry.name));
    found
}

/// The kind for a file type, or for one that cannot be read.
fn kind_of(file_type: Option<FileType>) -> EntryKind {
    file_type.map_or(EntryKind::Other, |file_type| {
        kind_from(
            file_type.is_file(),
            file_type.is_dir(),
            file_type.is_symlink(),
        )
    })
}

/// The kind for the answers of a `FileType`. A function of its own because on Windows one of the three is always
/// true, so no real entry can show there what happens to a socket.
fn kind_from(is_file: bool, is_dir: bool, is_symlink: bool) -> EntryKind {
    match (is_file, is_dir, is_symlink) {
        (true, _, _) => EntryKind::File,
        (_, true, _) => EntryKind::Folder,
        (_, _, true) => EntryKind::Link,
        _ => EntryKind::Other,
    }
}

/// Opens `path` if it is a regular file; anything else is `NotFound`, including a path below a file (Unix
/// reports `NotADirectory` there, Windows `NotFound`).
fn open_regular(path: &Path) -> io::Result<File> {
    let metadata = fs::metadata(path).map_err(below_a_file_is_missing)?;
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
    use std::time::SystemTime;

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
    #[cfg(any(target_os = "linux", windows))]
    use std::ffi::OsString;
    use std::io::{Error, ErrorKind, Write};
    use std::time::Duration;

    fn source_with(files: &[(&str, &[u8])]) -> (tempfile::TempDir, LocalSource) {
        let dir = tempfile::tempdir().expect("temp dir");
        for (name, bytes) in files {
            std::fs::write(dir.path().join(name), bytes).expect("write file");
        }
        let source = LocalSource::new(dir.path());
        (dir, source)
    }

    fn touch(root: &Path, relative: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        std::fs::write(path, []).expect("write file");
    }

    fn entry(name: &str, kind: EntryKind) -> Entry {
        Entry {
            name: name.to_owned(),
            kind,
        }
    }

    #[test]
    fn lists_the_source_root_and_a_subdirectory_sorted() {
        let dir = tempfile::tempdir().expect("temp dir");
        // Creation order is neither sorted nor its reverse, so filesystem order cannot pass by luck.
        for path in [
            "a.mkv",
            "Subs/fr.srt",
            "b.srt",
            "Subs/English.srt",
            "Subs/de.srt",
        ] {
            touch(dir.path(), path);
        }
        let source = LocalSource::new(dir.path());
        assert_eq!(
            source.list(None),
            Ok(vec![
                entry("Subs", EntryKind::Folder),
                entry("a.mkv", EntryKind::File),
                entry("b.srt", EntryKind::File),
            ])
        );
        assert_eq!(
            source.list(Some(&vpath("Subs"))),
            Ok(vec![
                entry("English.srt", EntryKind::File),
                entry("de.srt", EntryKind::File),
                entry("fr.srt", EntryKind::File),
            ])
        );
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn listing_skips_a_name_that_is_not_unicode() {
        #[cfg(unix)]
        let bad_name = {
            use std::os::unix::ffi::OsStringExt;
            OsString::from_vec(b"bad\xff.srt".to_vec())
        };
        #[cfg(windows)]
        let bad_name = {
            use std::os::windows::ffi::OsStringExt;
            OsString::from_wide(&[0x62, 0xd800])
        };
        let (dir, source) = source_with(&[("good.srt", b"")]);
        std::fs::write(dir.path().join(bad_name), []).expect("write bad");
        assert_eq!(
            source.list(None),
            Ok(vec![entry("good.srt", EntryKind::File)])
        );
    }

    #[test]
    fn listing_missing_directory_or_file_is_not_found() {
        let (dir, source) = source_with(&[("a.bin", &hundred())]);
        assert_eq!(
            source.list(Some(&vpath("none"))).err(),
            Some(SourceError::NotFound)
        );
        assert_eq!(
            source.list(Some(&vpath("a.bin"))).err(),
            Some(SourceError::NotFound)
        );
        assert_eq!(
            source.list(Some(&vpath("a.bin/x"))).err(),
            Some(SourceError::NotFound)
        );
        let file_root = LocalSource::new(dir.path().join("a.bin"));
        assert_eq!(file_root.list(None).err(), Some(SourceError::NotFound));
    }

    #[test]
    fn listing_checks_windows_component_names_before_io() {
        let source = LocalSource::new(Path::new("missing-root"));
        let result = source.found(Some(&vpath("CON")), true);
        assert_eq!(result.err(), Some(SourceError::InvalidPath));
    }

    #[test]
    fn list_errors_carry_no_paths() {
        let (dir, source) = source_with(&[("a.bin", &hundred())]);
        let root = dir.path().display().to_string();
        let errors = [
            source.list(Some(&vpath("missing.srt"))).err(),
            source.list(Some(&vpath("a.bin"))).err(),
            source.found(Some(&vpath("CON")), true).err(),
        ];
        for error in errors {
            let message = error.expect("listing fails").to_string();
            assert!(!message.contains(&root), "{message}");
            assert!(!message.contains("missing.srt"), "{message}");
            assert!(!message.contains("a.bin"), "{message}");
        }
    }

    /// Links `link` to the folder `target`: on Windows with a junction, because a symbolic link needs a privilege
    /// there.
    fn link_folder(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).expect("symlink");
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .args([link, target])
                .output()
                .expect("run mklink");
            assert!(made.status.success(), "{made:?}");
        }
    }

    fn set_modified(path: &Path, time: SystemTime) {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .and_then(|file| file.set_modified(time))
            .expect("set the modification time");
    }

    /// A time that every file system stores exactly.
    fn some_time() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000)
    }

    #[test]
    fn list_does_not_follow_links() {
        let dir = tempfile::tempdir().expect("temp dir");
        touch(dir.path(), "real/en.srt");
        let gone = dir.path().join("gone");
        std::fs::create_dir(&gone).expect("mkdir");
        link_folder(&gone, &dir.path().join("dead"));
        std::fs::remove_dir(&gone).expect("remove");
        link_folder(&dir.path().join("real"), &dir.path().join("link"));
        let source = LocalSource::new(dir.path());
        assert_eq!(
            source.list(None),
            Ok(vec![
                entry("dead", EntryKind::Link),
                entry("link", EntryKind::Link),
                entry("real", EntryKind::Folder),
            ])
        );
        assert_eq!(
            source.list(Some(&vpath("link"))),
            Ok(vec![entry("en.srt", EntryKind::File)])
        );
    }

    #[test]
    fn list_with_stat_tells_what_links_lead_to() {
        let (dir, source) = source_with(&[("a.mkv", b"abc")]);
        let gone = dir.path().join("gone");
        std::fs::create_dir(&gone).expect("mkdir");
        link_folder(&gone, &dir.path().join("dead"));
        std::fs::remove_dir(&gone).expect("remove");
        link_folder(dir.path(), &dir.path().join("parent"));
        set_modified(&dir.path().join("a.mkv"), some_time());
        let stat = FileStat {
            size: 3,
            modified: some_time(),
        };
        assert_eq!(
            source.list_with_stat(None),
            Ok(vec![
                (entry("a.mkv", EntryKind::File), Some(stat)),
                (entry("dead", EntryKind::Other), None),
                (entry("parent", EntryKind::LinkedFolder), None),
            ])
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_itself_stays_in_the_listing() {
        let (dir, source) = source_with(&[]);
        let link = dir.path().join("loop");
        std::os::unix::fs::symlink(&link, &link).expect("symlink");
        assert_eq!(
            source.list_with_stat(None),
            Ok(vec![(entry("loop", EntryKind::Other), None)])
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_forbidden_target_stays_in_the_listing() {
        use std::os::unix::fs::PermissionsExt;
        let (target, _) = source_with(&[("film.mkv", b"abc")]);
        let (dir, source) = source_with(&[]);
        std::os::unix::fs::symlink(target.path().join("film.mkv"), dir.path().join("link.mkv"))
            .expect("symlink");
        let allow = |mode| {
            std::fs::set_permissions(target.path(), std::fs::Permissions::from_mode(mode))
                .expect("set permissions");
        };
        allow(0o000);
        let listed = source.list_with_stat(None);
        // Allowed again before the check, so that the folder can be removed.
        allow(0o700);
        assert_eq!(
            listed,
            Ok(vec![(entry("link.mkv", EntryKind::Other), None)])
        );
    }

    #[test]
    fn list_with_stat_gives_size_and_time_of_files_only() {
        let (dir, source) = source_with(&[("b.mkv", &hundred()), ("a.mkv", b"")]);
        touch(dir.path(), "Subs/en.srt");
        let later = some_time() + Duration::from_secs(1);
        set_modified(&dir.path().join("a.mkv"), some_time());
        set_modified(&dir.path().join("b.mkv"), later);
        let stat = |size, modified| Some(FileStat { size, modified });
        assert_eq!(
            source.list_with_stat(None),
            Ok(vec![
                (entry("Subs", EntryKind::Folder), None),
                (entry("a.mkv", EntryKind::File), stat(0, some_time())),
                (entry("b.mkv", EntryKind::File), stat(100, later)),
            ])
        );
        assert_eq!(
            source.list_with_stat(Some(&vpath("none"))),
            Err(SourceError::NotFound)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_has_the_size_and_time_of_its_target() {
        let (target, _) = source_with(&[("film.mkv", &hundred())]);
        let film = target.path().join("film.mkv");
        set_modified(&film, some_time());
        let (dir, source) = source_with(&[]);
        std::os::unix::fs::symlink(&film, dir.path().join("link.mkv")).expect("symlink");
        let stat = FileStat {
            size: 100,
            modified: some_time(),
        };
        assert_eq!(
            source.list_with_stat(None),
            Ok(vec![(entry("link.mkv", EntryKind::File), Some(stat))])
        );
    }

    #[test]
    fn every_answer_of_a_file_type_has_a_kind() {
        assert_eq!(kind_from(true, false, false), EntryKind::File);
        assert_eq!(kind_from(false, true, false), EntryKind::Folder);
        assert_eq!(kind_from(false, false, true), EntryKind::Link);
        assert_eq!(kind_from(false, false, false), EntryKind::Other);
    }

    #[cfg(unix)]
    #[test]
    fn a_socket_is_neither_file_nor_folder() {
        let (dir, source) = source_with(&[]);
        let _socket =
            std::os::unix::net::UnixListener::bind(dir.path().join("s")).expect("bind socket");
        assert_eq!(source.list(None), Ok(vec![entry("s", EntryKind::Other)]));
    }

    /// Unix only: Windows delivers size and time with the name, so nothing can fail in between.
    #[cfg(unix)]
    #[test]
    fn a_file_that_goes_while_listing_has_no_stat() {
        let (dir, source) = source_with(&[("a.mkv", b"abc")]);
        let found = source.found(None, false).expect("listing");
        std::fs::remove_file(dir.path().join("a.mkv")).expect("remove");
        let entries: Vec<_> = found.into_iter().map(Found::with_stat).collect();
        assert_eq!(entries, [(entry("a.mkv", EntryKind::File), None)]);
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

    // As `look_at_root` gives it.
    #[allow(clippy::unnecessary_wraps)]
    fn looked(empty: bool, folder: &Path) -> Result<RootLook, SourceError> {
        #[cfg(unix)]
        let device = Some(std::os::unix::fs::MetadataExt::dev(
            &std::fs::metadata(folder).expect("metadata"),
        ));
        #[cfg(not(unix))]
        let device = {
            let _ = folder;
            None
        };
        Ok(RootLook { empty, device })
    }

    #[test]
    fn a_look_tells_an_empty_root_from_one_with_entries() {
        let (dir, source) = source_with(&[]);
        assert_eq!(source.look_at_root(), looked(true, dir.path()));
        // Anything counts, also what the scanner ignores.
        std::fs::create_dir(dir.path().join(".hidden")).expect("mkdir");
        assert_eq!(source.look_at_root(), looked(false, dir.path()));
    }

    #[test]
    fn a_look_at_a_missing_root_is_an_error() {
        let (dir, _) = source_with(&[]);
        let source = LocalSource::new(dir.path().join("gone"));
        assert_eq!(source.look_at_root(), Err(SourceError::NotFound));
    }

    #[test]
    fn a_root_that_is_a_file_is_an_error() {
        let (dir, _) = source_with(&[("a.mkv", b"abc")]);
        let source = LocalSource::new(dir.path().join("a.mkv"));
        assert_eq!(source.look_at_root(), Err(SourceError::NotFound));
    }

    #[cfg(unix)]
    #[test]
    fn a_look_at_an_unreadable_root_is_an_error() {
        use std::os::unix::fs::PermissionsExt;

        let (dir, source) = source_with(&[]);
        let allow = |mode| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode))
                .expect("set permissions");
        };
        allow(0o000);
        let result = source.look_at_root();
        allow(0o700);
        assert_eq!(result, Err(SourceError::PermissionDenied));
    }

    #[test]
    fn a_look_reads_no_whole_folder() {
        let mut reads = 0;
        let mut entries = std::iter::from_fn(|| {
            reads += 1;
            assert_eq!(reads, 1, "read on after the first entry");
            Some(Ok(()))
        });
        assert_eq!(is_empty(&mut entries).ok(), Some(false));
        assert_eq!(is_empty(&mut std::iter::empty()).ok(), Some(true));
        // A folder that cannot be read is not an empty one.
        let mut failing = std::iter::once(Err(Error::from(ErrorKind::PermissionDenied)));
        assert_eq!(
            is_empty(&mut failing).map_err(|error| error.kind()),
            Err(ErrorKind::PermissionDenied)
        );
    }

    #[test]
    fn local_source_works_through_media_source_trait() {
        let (_dir, source) = source_with(&[("clip.mkv", &hundred())]);
        let media: &dyn MediaSource = &source;
        let entries = media.list_with_stat(None).expect("list");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0.name, "clip.mkv");
        assert_eq!(entries[0].0.kind, EntryKind::File);
        assert_eq!(entries[0].1.expect("stat").size, 100);
        let mut reader = media
            .open(&vpath("clip.mkv"), Interrupt::new())
            .expect("open");
        let mut buf = [0u8; 4];
        assert_eq!(reader.read_at(0, &mut buf), Ok(4));
        assert_eq!(buf, [0, 1, 2, 3]);
    }
}
