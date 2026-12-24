//! Finds the subtitle files that lie next to a film.
#![forbid(unsafe_code)]

use koma_core::{Interrupt, RandomAccess, SourceId, VPath};
use koma_player::Sidecar;
use koma_sources::{Entry, EntryKind, LocalSource};
use koma_subs::ParseError;
use koma_subs::microdvd::parse_with_frame_rate;
use koma_subs::sidecar::{SidecarTrack, match_sidecars};
use koma_subs::text::decode;

/// How much of a `.sub` file is read to tell `MicroDVD` from `VobSub`.
const HEAD_BYTES: usize = 4096;

/// The subtitle files next to `film`, which lies in the root of `source`, and in its `Subs` folder. A folder that cannot
/// be listed gives none.
///
/// Only links that are named like a sidecar or `Subs` are followed, so any other link to a dead network mount cannot
/// hang this. A sidecar link is offered only when it leads to a file that can be opened. The film's stem must match
/// exactly, case included.
pub fn discover(source: &LocalSource, film: &VPath) -> Vec<Sidecar> {
    let Ok(root) = source.list(None) else {
        return Vec::new();
    };
    let id = film.source();
    let subs = root
        .iter()
        .filter(|entry| entry.name.eq_ignore_ascii_case("Subs"))
        .find_map(|entry| {
            // Listed whatever its kind: a link may lead to a folder, and a kind may be unknown.
            let folder = VPath::new(id, &entry.name).ok();
            let entries = folder.and_then(|folder| source.list(Some(&folder)).ok());
            entries.map(|entries| (entry.name.as_str(), entries))
        });
    let subs_entries = subs.as_ref().map_or(&[][..], |(_, entries)| entries);
    let subs_files = subs
        .as_ref()
        .map(|(name, entries)| (*name, file_names(entries)));
    match_sidecars(
        film.path(),
        &file_names(&root),
        subs_files
            .as_ref()
            .map(|(name, files)| (*name, files.as_slice())),
        &|name| is_microdvd_file(source, id, name),
    )
    .into_iter()
    .filter_map(|track| player_sidecar(id, track))
    .filter(|sidecar| {
        !is_link(&root, subs_entries, sidecar.path.path())
            || source.open(&sidecar.path, Interrupt::new()).is_ok()
    })
    .collect()
}

/// Whether `path`, which names an entry of the root or of the `Subs` folder, is a link.
fn is_link(root: &[Entry], subs: &[Entry], path: &str) -> bool {
    let (entries, name) = path
        .rsplit_once('/')
        .map_or((root, path), |(_, name)| (subs, name));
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

/// The player's view of a matched file, or `None` when its name cannot be a path.
fn player_sidecar(id: SourceId, track: SidecarTrack) -> Option<Sidecar> {
    VPath::new(id, track.name).ok().map(|path| Sidecar {
        path,
        language: track.language,
        title: None,
        forced: track.forced,
        hearing_impaired: track.hearing_impaired,
    })
}

fn is_microdvd_file(source: &LocalSource, id: SourceId, name: &str) -> bool {
    VPath::new(id, name)
        .ok()
        .and_then(|path| source.open(&path, Interrupt::new()).ok())
        .and_then(|mut file| read_head(&mut file))
        .is_some_and(|head| is_microdvd(&head))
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

    use koma_core::{RandomAccess, SourceError, SourceId, VPath};
    use koma_player::Sidecar;
    use koma_sources::LocalSource;

    use super::*;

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

    fn found(root: &Path) -> Vec<Sidecar> {
        let film = VPath::new(SOURCE, "film.mkv").unwrap();
        discover(&LocalSource::new(root), &film)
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
        let source = LocalSource::new(dir.path());
        assert!(is_microdvd_file(&source, SOURCE, "film.sub"));
        assert!(!is_microdvd_file(&source, SOURCE, "missing.sub"));
        assert!(!is_microdvd_file(&source, SOURCE, "a\\b.sub"));
        fs::create_dir(dir.path().join("folder.sub")).unwrap();
        assert!(!is_microdvd_file(&source, SOURCE, "folder.sub"));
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
    fn discover_leaves_out_links_to_folders() {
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

    #[test]
    fn is_link_looks_in_the_folder_of_the_path() {
        let entry = |name: &str, kind| Entry {
            name: name.to_owned(),
            kind,
        };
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
    fn discover_follows_a_linked_subs_folder() {
        let target = folder(&[("English.srt", b"")]);
        let dir = folder(&[]);
        link_folder(target.path(), &dir.path().join("Subs"));
        assert_eq!(found(dir.path()), [sidecar("Subs/English.srt", Some("en"))]);
    }
}
