//! Finds the subtitle files that lie next to a film, in any folder of a source.
#![forbid(unsafe_code)]

use koma_core::{Entry, EntryKind, Interrupt, RandomAccess, SourceId, VPath};
use koma_player::Sidecar;
use koma_subs::ParseError;
use koma_subs::microdvd::parse_with_frame_rate;
use koma_subs::sidecar::{SidecarTrack, match_sidecars};
use koma_subs::text::decode;

use crate::source_root::SourceRoot;

/// How much of a `.sub` file is read to tell `MicroDVD` from `VobSub`.
const HEAD_BYTES: usize = 4096;

/// The subtitle files in the folder of `film` and in its `Subs` folder. A folder that cannot be listed gives none.
///
/// Only links that are named like a sidecar or `Subs` are followed, so any other link to a dead network mount cannot
/// hang this. A sidecar link is offered only when it leads to a file that can be opened. The film's stem must match
/// exactly, case included. A triggered `interrupt` ends the search between two calls to the source, and gives none.
#[must_use]
pub fn discover(root: &dyn SourceRoot, film: &VPath, interrupt: &Interrupt) -> Vec<Sidecar> {
    let (folder, name) = film
        .path()
        .rsplit_once('/')
        .map_or((None, film.path()), |(folder, name)| (Some(folder), name));
    let finder = FilmFolder {
        root,
        source: film.source(),
        folder,
        interrupt,
    };
    let Some(entries) = finder.list(None) else {
        return Vec::new();
    };
    let subs = entries
        .iter()
        .filter(|entry| entry.name.eq_ignore_ascii_case("Subs"))
        .find_map(|entry| {
            // Listed whatever its kind: a link may lead to a folder, and a kind may be unknown.
            let inside = finder.list(Some(&entry.name));
            inside.map(|inside| (entry.name.as_str(), inside))
        });
    let subs_entries = subs.as_ref().map_or(&[][..], |(_, inside)| inside);
    let subs_files = subs
        .as_ref()
        .map(|(name, inside)| (*name, file_names(inside)));
    let found: Vec<Sidecar> = match_sidecars(
        name,
        &file_names(&entries),
        subs_files
            .as_ref()
            .map(|(name, files)| (*name, files.as_slice())),
        &|name| finder.is_microdvd_file(name),
    )
    .into_iter()
    .filter_map(|track| {
        let link = is_link(&entries, subs_entries, &track.name);
        let sidecar = finder.sidecar(track)?;
        (!link || finder.open(&sidecar.path).is_some()).then_some(sidecar)
    })
    .collect();
    // A search that was cut short is no answer.
    if interrupt.is_triggered() {
        Vec::new()
    } else {
        found
    }
}

/// The folder of the film. Names are relative to it: `<entry>` or `<folder below>/<entry>`.
struct FilmFolder<'a> {
    root: &'a dyn SourceRoot,
    source: SourceId,
    /// `None` for the root of the source.
    folder: Option<&'a str>,
    interrupt: &'a Interrupt,
}

impl FilmFolder<'_> {
    /// The path of `name` in the source, or `None` when it cannot be one.
    fn path(&self, name: &str) -> Option<VPath> {
        let path = self
            .folder
            .map_or_else(|| name.to_owned(), |folder| format!("{folder}/{name}"));
        VPath::new(self.source, path).ok()
    }

    /// The entries of the folder, or of the one `below` it.
    fn list(&self, below: Option<&str>) -> Option<Vec<Entry>> {
        // Both are parts of paths that are good, so neither gives `None` for a folder that there is.
        let path = below.map_or_else(
            || {
                self.folder
                    .and_then(|folder| VPath::new(self.source, folder).ok())
            },
            |below| self.path(below),
        );
        if self.interrupt.is_triggered() {
            return None;
        }
        self.root.list(path.as_ref()).ok()
    }

    fn open(&self, path: &VPath) -> Option<Box<dyn RandomAccess>> {
        self.root.media().open(path, self.interrupt.clone()).ok()
    }

    /// The player's view of a matched file, or `None` when its name cannot be a path.
    fn sidecar(&self, track: SidecarTrack) -> Option<Sidecar> {
        self.path(&track.name).map(|path| Sidecar {
            path,
            language: track.language,
            title: None,
            forced: track.forced,
            hearing_impaired: track.hearing_impaired,
        })
    }

    fn is_microdvd_file(&self, name: &str) -> bool {
        self.path(name)
            .and_then(|path| self.open(&path))
            .and_then(|mut file| read_head(&mut *file))
            .is_some_and(|head| is_microdvd(&head))
    }
}

/// Whether `name`, an entry of the film's folder or of its `Subs` folder, is a link.
fn is_link(folder: &[Entry], subs: &[Entry], name: &str) -> bool {
    let (entries, name) = name
        .rsplit_once('/')
        .map_or((folder, name), |(_, name)| (subs, name));
    entries
        .iter()
        .any(|entry| entry.kind == EntryKind::Link && entry.name == name)
}

/// The names of the files and of the links, which may lead to files.
fn file_names(entries: &[Entry]) -> Vec<&str> {
    entries
        .iter()
        .filter(|entry| matches!(entry.kind, EntryKind::File | EntryKind::Link))
        .map(|entry| entry.name.as_str())
        .collect()
}

/// The first [`HEAD_BYTES`] of a file, or all of a shorter one.
fn read_head(file: &mut dyn RandomAccess) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut part = [0; HEAD_BYTES];
    loop {
        let room = HEAD_BYTES - head.len();
        let read = file.read_at(head.len() as u64, &mut part[..room]).ok()?;
        if read == 0 {
            return Some(head);
        }
        head.extend_from_slice(&part[..read]);
    }
}

/// Whether the head of a `.sub` file reads as `MicroDVD`. Blank text and `VobSub` data do not.
fn is_microdvd(head: &[u8]) -> bool {
    decode(head).is_ok_and(|text| {
        // The rate only has to be valid: a cue with a bad time is still `MicroDVD`.
        !text.trim().is_empty()
            && !matches!(
                parse_with_frame_rate(&text, 25.0),
                Err(ParseError::Malformed { .. })
            )
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use koma_core::{EntryKind, Interrupt, RandomAccess, SourceError, SourceId, VPath};
    use koma_player::Sidecar;

    use super::*;
    use crate::source_root::LocalRoot;
    use crate::source_root::tests::FakeRoot;
    use koma_core::fakes::MemorySource;

    const SOURCE: SourceId = SourceId(7);
    const CUE: &[u8] = b"{5}{20}Hello\n";
    const VOBSUB: &[u8] = &[0x00, 0x00, 0x01, 0xBA, 0x44];

    fn folder(files: &[(&str, &[u8])]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        dir
    }

    fn found_for(root: &Path, film: &str) -> Vec<Sidecar> {
        let film = VPath::new(SOURCE, film).unwrap();
        discover(&LocalRoot::at(root), &film, &Interrupt::new())
    }

    fn found(root: &Path) -> Vec<Sidecar> {
        found_for(root, "film.mkv")
    }

    fn sidecar(path: &str, language: Option<&str>) -> Sidecar {
        Sidecar {
            path: VPath::new(SOURCE, path).unwrap(),
            language: language.map(str::to_owned),
            title: None,
            forced: false,
            hearing_impaired: false,
        }
    }

    #[test]
    fn is_microdvd_refuses_blank_and_malformed_text() {
        for head in [
            "{5}{20}Hello",
            "{1}{1}25.000",
            "\r\n  \r\n{5}{20}Hello",
            "\u{feff}{5}{20}Hello",
            "{5}{}Hello",
            "Hello\n{5}{20}Hello",
        ] {
            assert!(is_microdvd(head.as_bytes()), "{head:?}");
        }
        for head in [&b""[..], b"\n \n", b"Hello", VOBSUB] {
            assert!(!is_microdvd(head), "{head:?}");
        }
    }

    #[test]
    fn is_microdvd_reads_utf16_and_a_cut_head() {
        let utf16: Vec<u8> = "\u{feff}{5}{20}Hello\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(is_microdvd(&utf16));
        // The head ends between the two bytes of an `é`.
        let text = format!("{{5}}{{20}}{}", "é".repeat(3000));
        let head = &text.as_bytes()[..HEAD_BYTES];
        assert!(std::str::from_utf8(head).is_err());
        assert!(is_microdvd(head));
    }

    /// Gives at most three bytes per read.
    struct Trickle(Vec<u8>);

    impl RandomAccess for Trickle {
        fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
            let rest = self
                .0
                .get(usize::try_from(offset).unwrap()..)
                .unwrap_or(&[]);
            let count = rest.len().min(buf.len()).min(3);
            buf[..count].copy_from_slice(&rest[..count]);
            Ok(count)
        }

        fn size(&self) -> Option<u64> {
            None
        }
    }

    struct Broken;

    impl RandomAccess for Broken {
        fn read_at(&mut self, _offset: u64, _buf: &mut [u8]) -> Result<usize, SourceError> {
            Err(SourceError::Unavailable)
        }

        fn size(&self) -> Option<u64> {
            None
        }
    }

    #[test]
    fn read_head_reads_at_most_4096_bytes() {
        let bytes: Vec<u8> = (0..=250).cycle().take(5000).collect();
        assert_eq!(
            read_head(&mut Trickle(bytes.clone())).as_deref(),
            Some(&bytes[..4096])
        );
        assert_eq!(
            read_head(&mut Trickle(bytes[..10].to_vec())).as_deref(),
            Some(&bytes[..10])
        );
        assert_eq!(read_head(&mut Broken), None);
        assert_eq!(Trickle(Vec::new()).size(), None);
        assert_eq!(Broken.size(), None);
    }

    #[test]
    fn a_sub_file_that_cannot_be_opened_is_not_microdvd() {
        let dir = folder(&[("film.sub", CUE)]);
        let root = LocalRoot::at(dir.path());
        let interrupt = Interrupt::new();
        let finder = FilmFolder {
            root: &root,
            source: SOURCE,
            folder: None,
            interrupt: &interrupt,
        };
        assert!(finder.is_microdvd_file("film.sub"));
        assert!(!finder.is_microdvd_file("missing.sub"));
        assert!(!finder.is_microdvd_file("a\\b.sub"));
        fs::create_dir(dir.path().join("folder.sub")).unwrap();
        assert!(!finder.is_microdvd_file("folder.sub"));
    }

    #[test]
    fn discover_lists_matching_files() {
        let dir = folder(&[
            ("film.mkv", b""),
            ("film.en.srt", b""),
            ("film.sub", CUE),
            ("film.de.sub", VOBSUB),
            ("other.srt", b""),
            ("other.mkv", b""),
            ("subs/English.srt", b""),
        ]);
        assert_eq!(
            found(dir.path()),
            [
                sidecar("film.en.srt", Some("en")),
                sidecar("subs/English.srt", Some("en")),
                sidecar("film.sub", None),
            ]
        );
    }

    #[test]
    fn discover_keeps_the_flags() {
        let dir = folder(&[("film.en.forced.srt", b""), ("film.en.sdh.srt", b"")]);
        let hearing_impaired = Sidecar {
            hearing_impaired: true,
            ..sidecar("film.en.sdh.srt", Some("en"))
        };
        let forced = Sidecar {
            forced: true,
            ..sidecar("film.en.forced.srt", Some("en"))
        };
        assert_eq!(found(dir.path()), [hearing_impaired, forced]);
    }

    #[test]
    fn discover_survives_odd_folders() {
        let dir = folder(&[("Subs", b""), ("film.srt", b"")]);
        fs::create_dir(dir.path().join("film.en.srt")).unwrap();
        fs::create_dir(dir.path().join("film.sub")).unwrap();
        assert_eq!(found(dir.path()), [sidecar("film.srt", None)]);
        assert_eq!(found(&dir.path().join("missing")), []);
    }

    /// Only a system that tells names apart by case can hold both.
    #[cfg(target_os = "linux")]
    #[test]
    fn discover_skips_a_subs_file_for_a_later_subs_folder() {
        let dir = folder(&[("Subs", b""), ("subs/English.srt", b"")]);
        assert_eq!(found(dir.path()), [sidecar("subs/English.srt", Some("en"))]);
    }

    #[cfg(unix)]
    #[test]
    fn discover_leaves_out_a_name_that_is_no_path() {
        let dir = folder(&[("film.a\\b.srt", b""), ("film.a\\b.sub", CUE)]);
        assert_eq!(found(dir.path()), []);
    }

    /// Listed by a fake, because no file system of Windows holds such a name.
    #[test]
    fn discover_leaves_out_a_listed_name_that_is_no_path() {
        let root = FakeRoot::default();
        let listed = [
            entry("film.a\\b.srt", EntryKind::File),
            entry("film.a\\b.sub", EntryKind::File),
            entry("film.srt", EntryKind::File),
            // A link that leads to nothing is not offered.
            entry("film.de.srt", EntryKind::Link),
        ]
        .map(|entry| (entry, None));
        root.set(MemorySource::new().with_dir(None, listed.into()));
        let film = VPath::new(SOURCE, "film.mkv").unwrap();
        let found = discover(&root, &film, &Interrupt::new());
        assert_eq!(found, [sidecar("film.srt", None)]);
    }

    #[test]
    fn discover_leaves_out_folders_inside_subs() {
        let dir = folder(&[("Subs/English.srt", b"")]);
        fs::create_dir(dir.path().join("Subs").join("French.srt")).unwrap();
        assert_eq!(found(dir.path()), [sidecar("Subs/English.srt", Some("en"))]);
    }

    #[cfg(unix)]
    #[test]
    fn discover_offers_a_link_only_when_it_leads_to_a_file() {
        use std::os::unix::fs::symlink;
        let target = folder(&[("some.srt", b"")]);
        let dir = folder(&[]);
        for (to, link) in [
            ("some.srt", "film.en.srt"),
            ("missing.srt", "film.de.srt"),
            (".", "film.fr.srt"),
        ] {
            symlink(target.path().join(to), dir.path().join(link)).unwrap();
        }
        assert_eq!(found(dir.path()), [sidecar("film.en.srt", Some("en"))]);
    }

    /// Links `link` to the folder `target`: on Windows with a junction, because a symbolic link needs a privilege
    /// there.
    fn link_folder(target: &Path, link: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
        #[cfg(windows)]
        {
            let made = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .args([link, target])
                .output()
                .unwrap();
            assert!(made.status.success(), "{made:?}");
        }
    }

    #[test]
    fn links_to_folders_are_left_out() {
        let target = folder(&[]);
        let dir = folder(&[("film.srt", b""), ("Subs/English.srt", b"")]);
        for link in [["", "film.fr.srt"], ["Subs", "French.srt"]] {
            link_folder(target.path(), &dir.path().join(link[0]).join(link[1]));
        }
        assert_eq!(
            found(dir.path()),
            [
                sidecar("Subs/English.srt", Some("en")),
                sidecar("film.srt", None),
            ]
        );
    }

    /// Only links have to open to be offered; a file that cannot be read now fails when it is loaded.
    #[test]
    fn discover_offers_a_file_that_cannot_be_opened() {
        let dir = folder(&[("film.srt", b"")]);
        let path = dir.path().join("film.srt");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        }
        // Without sharing, every other open is refused while this one lasts.
        #[cfg(windows)]
        let _locked = {
            use std::os::windows::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap()
        };
        assert!(fs::File::open(&path).is_err());
        assert_eq!(found(dir.path()), [sidecar("film.srt", None)]);
    }

    fn entry(name: &str, kind: EntryKind) -> Entry {
        Entry {
            name: name.to_owned(),
            kind,
        }
    }

    #[test]
    fn is_link_looks_in_the_folder_of_the_path() {
        let root = [
            entry("a.srt", EntryKind::Link),
            entry("b.srt", EntryKind::File),
        ];
        let subs = [
            entry("a.srt", EntryKind::File),
            entry("b.srt", EntryKind::Link),
        ];
        assert!(is_link(&root, &subs, "a.srt"));
        assert!(!is_link(&root, &subs, "b.srt"));
        assert!(!is_link(&root, &subs, "Subs/a.srt"));
        assert!(is_link(&root, &subs, "Subs/b.srt"));
    }

    #[test]
    fn a_linked_subs_folder_is_followed() {
        let target = folder(&[("English.srt", b"")]);
        let dir = folder(&[]);
        link_folder(target.path(), &dir.path().join("Subs"));
        assert_eq!(found(dir.path()), [sidecar("Subs/English.srt", Some("en"))]);
    }

    #[test]
    fn discover_works_in_a_subfolder() {
        let dir = folder(&[
            ("a/b/Film.mkv", b""),
            ("a/b/Film.en.srt", b""),
            ("a/b/Film.sub", CUE),
            ("a/b/Subs/German.srt", b""),
        ]);
        assert_eq!(
            found_for(dir.path(), "a/b/Film.mkv"),
            [
                sidecar("a/b/Subs/German.srt", Some("de")),
                sidecar("a/b/Film.en.srt", Some("en")),
                sidecar("a/b/Film.sub", None),
            ]
        );
    }

    #[test]
    fn discover_ignores_the_parent_folder() {
        let dir = folder(&[
            ("a/b/Film.mkv", b""),
            ("a/Film.en.srt", b""),
            ("a/Subs/German.srt", b""),
            ("Film.fr.srt", b""),
        ]);
        assert_eq!(found_for(dir.path(), "a/b/Film.mkv"), []);
    }

    #[cfg(unix)]
    #[test]
    fn discover_offers_a_link_in_a_subfolder() {
        use std::os::unix::fs::symlink;
        let target = folder(&[("some.srt", b"")]);
        let dir = folder(&[("a/film.mkv", b"")]);
        let link = dir.path().join("a/film.en.srt");
        symlink(target.path().join("some.srt"), link).unwrap();
        assert_eq!(
            found_for(dir.path(), "a/film.mkv"),
            [sidecar("a/film.en.srt", Some("en"))]
        );
    }

    #[test]
    fn discover_stops_when_interrupted() {
        let root = FakeRoot::default();
        let film = VPath::new(SOURCE, "film.mkv").unwrap();
        let interrupt = Interrupt::new();
        interrupt.trigger();
        assert_eq!(discover(&root, &film, &interrupt), []);
        assert_eq!(root.took(), [""; 0]);

        // Between the folder of the film and `Subs`.
        root.set(
            MemorySource::new()
                .with_dir(
                    None,
                    vec![
                        entry("film.srt", EntryKind::File),
                        entry("Subs", EntryKind::Folder),
                    ]
                    .into_iter()
                    .map(|entry| (entry, None))
                    .collect(),
                )
                .with_dir(Some("Subs"), Vec::new()),
        );
        interrupt.clear();
        let later = interrupt.clone();
        root.on_listing(move |_| later.trigger());
        assert_eq!(discover(&root, &film, &interrupt), []);
        assert_eq!(root.took(), ["list"]);
    }
}
