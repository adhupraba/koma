use std::path::Path;
use std::sync::Arc;

use koma_core::fakes::MemorySource;
use koma_core::{Interrupt, MediaTime, Playable, Segment, Source, SourceError, SourceId, VPath};

use super::*;
use crate::source_root::tests::FakeRoot;

fn source(id: i64, root: &str) -> Source {
    Source {
        id: SourceId(id),
        name: "Films".to_owned(),
        root: root.to_owned(),
    }
}

fn path(id: i64, path: &str) -> VPath {
    VPath::new(SourceId(id), path).unwrap()
}

#[test]
fn path_in_sources_compares_components() {
    let sources = [
        source(1, "/v/Films"),
        source(2, "/v/Films/old"),
        source(3, "/w"),
    ];
    let find = |file: &str| path_in_sources(Path::new(file), &sources);
    assert_eq!(find("/v/Films/a/b.mkv"), Some(path(1, "a/b.mkv")));
    assert_eq!(find("/v/Films/old/c.mkv"), Some(path(2, "c.mkv")));
    assert_eq!(find("/v/Films 2/a.mkv"), None);
    assert_eq!(find("/v/a.mkv"), None);
    // The root itself is no file in it.
    assert_eq!(find("/w"), None);
    // The longest root wins whatever the order.
    let turned = [source(2, "/v/Films/old"), source(1, "/v/Films")];
    let found = path_in_sources(Path::new("/v/Films/old/c.mkv"), &turned);
    assert_eq!(found, Some(path(2, "c.mkv")));
}

#[cfg(unix)]
#[test]
fn a_name_that_is_not_unicode_is_in_no_source() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let file = Path::new("/v").join(OsStr::from_bytes(b"a\xff.mkv"));
    assert_eq!(path_in_sources(&file, &[source(1, "/v")]), None);
}

#[test]
fn the_opener_knows_only_the_open_film() {
    let root = Arc::new(FakeRoot::default());
    root.set(MemorySource::new().with_file("a.mkv", b"abc".to_vec()));
    let sources = Arc::new(FilmSources::default());
    let opener = sources.opener();
    let read = |file: &VPath| {
        opener(file, Interrupt::new()).map(|mut stream| {
            let mut bytes = [0; 8];
            let count = stream.read_at(0, &mut bytes).unwrap();
            bytes[..count].to_vec()
        })
    };
    assert_eq!(read(&path(1, "a.mkv")), Err(SourceError::NotFound));

    sources.set(vec![(SourceId(1), root.clone())]);
    assert_eq!(read(&path(1, "a.mkv")), Ok(b"abc".to_vec()));
    assert_eq!(read(&path(2, "a.mkv")), Err(SourceError::NotFound));

    sources.set(vec![(SourceId(2), root)]);
    assert_eq!(read(&path(1, "a.mkv")), Err(SourceError::NotFound));
    assert_eq!(read(&path(2, "a.mkv")), Ok(b"abc".to_vec()));
}

#[test]
fn a_source_error_says_what_went_wrong() {
    let map = OpenError::from;
    assert_eq!(map(SourceError::NotFound), OpenError::Missing);
    assert_eq!(map(SourceError::Interrupted), OpenError::Interrupted);
    assert_eq!(map(SourceError::PermissionDenied), OpenError::Unreadable);
    assert_eq!(map(SourceError::Unavailable), OpenError::Unreadable);
}

#[test]
fn answers_are_told_apart_by_their_number() {
    let film = |number| OpenedFilm {
        number,
        playable: Playable::new(
            vec![Segment {
                location: path(1, "Secret (1999).mkv"),
                start: MediaTime::ZERO,
                end: MediaTime::from_nanos(1),
            }],
            Vec::new(),
            Vec::new(),
        )
        .unwrap(),
        sources: Vec::new(),
        card: None,
        file_name: "Secret (1999).mkv".to_owned(),
        source_name: "Private".to_owned(),
        item: None,
        key: None,
        last_file: None,
        position: MediaTime::ZERO,
        length: None,
        film_size: (0, 0),
        sample_aspect: (0, 1),
    };
    assert_eq!(film(1), film(1));
    assert_ne!(film(1), film(2));
    let debug = format!("{:?}", film(7));
    assert!(debug.contains("number: 7"), "{debug}");
    assert!(
        !debug.contains("Secret") && !debug.contains("Private"),
        "{debug}"
    );
}
