use std::collections::BTreeMap;
use std::time::{Duration, UNIX_EPOCH};

use koma_core::{BesideFile, EntryKind, FileId, FileStat, LibraryFile, SourceId, VPath};

use super::*;

const SRC: SourceId = SourceId(7);

fn at(secs: i64) -> FileStat {
    let modified = if secs >= 0 {
        UNIX_EPOCH + Duration::from_secs(secs.cast_unsigned())
    } else {
        UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs())
    };
    FileStat {
        size: 128,
        modified,
    }
}

fn path(rel: &str) -> VPath {
    VPath::new(SRC, rel).unwrap()
}

fn video(id: i64, rel: &str, gone: bool) -> LibraryFile {
    LibraryFile {
        id: FileId(id),
        path: path(rel),
        stat: at(10),
        gone,
        fingerprinted: true,
    }
}

fn beside(rel: &str, stat: FileStat) -> BesideFile {
    BesideFile {
        path: path(rel),
        stat,
    }
}

fn found_map(items: &[(&str, FileStat)]) -> BTreeMap<String, (VPath, FileStat)> {
    items
        .iter()
        .map(|&(rel, stat)| (rel.to_owned(), (path(rel), stat)))
        .collect()
}

type DirSpec<'a> = (Option<&'a str>, &'a [(&'a str, EntryKind)]);

fn dir_map(entries: &[DirSpec<'_>]) -> BTreeMap<Option<String>, DirListing> {
    entries
        .iter()
        .map(|&(dir, list)| {
            let listing = list
                .iter()
                .map(|&(name, kind)| (name.to_owned(), kind))
                .collect();
            (dir.map(str::to_owned), listing)
        })
        .collect()
}

fn ids(changes: &[BesideChange]) -> Vec<(String, &'static str, Vec<i64>)> {
    changes
        .iter()
        .map(|change| {
            let (rel, op) = match &change.op {
                BesideOp::Save(file) => (file.path.path().to_owned(), "save"),
                BesideOp::Forget(p) => (p.path().to_owned(), "forget"),
            };
            (rel, op, change.videos.iter().map(|id| id.0).collect())
        })
        .collect()
}

#[test]
fn unchanged_beside_files_produce_no_changes() {
    let known = beside("Films/Glass (1994)/poster.jpg", at(10));
    let found = found_map(&[("Films/Glass (1994)/poster.jpg", at(10))]);
    let videos = [video(19, "Films/Glass (1994)/Glass (1994).mkv", false)];
    let changes = plan(None, &[&known], &found, &BTreeMap::new(), false, &videos);
    assert!(changes.is_empty());
}

#[test]
fn film_parts_and_versions_group_under_one_owner_and_climb_disc_folders() {
    let videos = [
        video(31, "Films/Glass (2001)/CD1/a.mkv", false),
        video(17, "Films/Glass (2001)/CD2/b.mkv", false),
        // Extra is ignored when computing owners and concerned videos.
        video(99, "Films/Glass (2001)/Extras/trailer.mkv", false),
        // Gone video is ignored.
        video(88, "Films/Glass (2001)/old.mkv", true),
    ];
    let found = found_map(&[
        ("Films/Glass (2001)/movie.nfo", at(20)),
        ("Films/Glass (2001)/b-poster.jpg", at(20)),
        ("Films/Glass (2001)/CD1/a-poster.jpg", at(20)),
    ]);
    let changes = plan(None, &[], &found, &BTreeMap::new(), false, &videos);
    assert_eq!(
        ids(&changes),
        [
            (
                "Films/Glass (2001)/CD1/a-poster.jpg".to_owned(),
                "save",
                vec![]
            ),
            (
                "Films/Glass (2001)/b-poster.jpg".to_owned(),
                "save",
                vec![17]
            ),
            (
                "Films/Glass (2001)/movie.nfo".to_owned(),
                "save",
                vec![17, 31]
            ),
        ]
    );
}

#[test]
fn movie_nfo_with_matching_video_name_still_queues_that_video_in_shared_folder() {
    let videos = [
        video(41, "Shared/Movie (2001).mkv", false),
        video(22, "Shared/Tide (2002).mkv", false),
    ];
    let found = found_map(&[
        ("Shared/movie.nfo", at(20)),
        ("Shared/poster.jpg", at(20)),
        ("Shared/Movie-fanart.png", at(20)),
    ]);
    let changes = plan(None, &[], &found, &BTreeMap::new(), false, &videos);
    assert_eq!(
        ids(&changes),
        [
            ("Shared/Movie-fanart.png".to_owned(), "save", vec![]),
            ("Shared/movie.nfo".to_owned(), "save", vec![]),
            ("Shared/poster.jpg".to_owned(), "save", vec![]),
        ]
    );
    let videos_exact = [
        video(41, "Shared/movie.mkv", false),
        video(22, "Shared/Tide (2002).mkv", false),
    ];
    let found_exact = found_map(&[("Shared/movie.nfo", at(20))]);
    let changes = plan(
        None,
        &[],
        &found_exact,
        &BTreeMap::new(),
        false,
        &videos_exact,
    );
    assert_eq!(
        ids(&changes),
        [("Shared/movie.nfo".to_owned(), "save", vec![41])]
    );
}

#[test]
fn tvshow_nfo_ignores_films_but_not_second_show_and_handles_season_with_title() {
    let mixed = [
        video(12, "Mixed/Bloom/Season 1/Bloom S01E01.mkv", false),
        video(25, "Mixed/Bloom/Bloom S02/Bloom S02E01.mkv", false),
        video(33, "Mixed/Harbour (2010).mkv", false),
    ];
    let found = found_map(&[
        ("Mixed/tvshow.nfo", at(10)),
        ("Mixed/poster.jpg", at(10)),
        ("Mixed/Bloom/tvshow.nfo", at(10)),
        ("Mixed/Bloom/poster.jpg", at(10)),
    ]);
    let changes = plan(None, &[], &found, &BTreeMap::new(), false, &mixed);
    assert_eq!(
        ids(&changes),
        [
            ("Mixed/Bloom/poster.jpg".to_owned(), "save", vec![12, 25]),
            ("Mixed/Bloom/tvshow.nfo".to_owned(), "save", vec![12, 25]),
            // Folder-level poster is blocked by Harbour, while tvshow.nfo only checks other shows
            // (and Bloom's own climbed folder is Mixed/Bloom, not Mixed).
            ("Mixed/poster.jpg".to_owned(), "save", vec![]),
            ("Mixed/tvshow.nfo".to_owned(), "save", vec![]),
        ]
    );

    // A show whose episode sits directly in `Mixed/Bloom S01E01.mkv` and a film `Mixed/Harbour (2010).mkv`:
    // `tvshow.nfo` checks `by_shows = true` (not shared -> queues episode), `poster.jpg` checks `by_shows = false` (shared -> nothing).
    let mixed_direct = [
        video(12, "Mixed/Bloom S01E01.mkv", false),
        video(33, "Mixed/Harbour (2010).mkv", false),
    ];
    let found_direct = found_map(&[("Mixed/tvshow.nfo", at(10)), ("Mixed/poster.jpg", at(10))]);
    let changes = plan(
        None,
        &[],
        &found_direct,
        &BTreeMap::new(),
        false,
        &mixed_direct,
    );
    assert_eq!(
        ids(&changes),
        [
            ("Mixed/poster.jpg".to_owned(), "save", vec![]),
            ("Mixed/tvshow.nfo".to_owned(), "save", vec![12]),
        ]
    );

    // Adding a second show makes `tvshow.nfo` shared too.
    let two_shows = [
        video(12, "Shows/Bloom S01E01.mkv", false),
        video(27, "Shows/Tide S01E01.mkv", false),
    ];
    let found_two = found_map(&[("Shows/tvshow.nfo", at(10))]);
    let changes = plan(None, &[], &found_two, &BTreeMap::new(), false, &two_shows);
    assert_eq!(
        ids(&changes),
        [("Shows/tvshow.nfo".to_owned(), "save", vec![])]
    );

    // Root-level season folder queues for root `tvshow.nfo` and `poster.jpg`.
    let root_show = [video(14, "Season 1/Bloom S01E01.mkv", false)];
    let found_root = found_map(&[("tvshow.nfo", at(10)), ("poster.jpg", at(10))]);
    let changes = plan(None, &[], &found_root, &BTreeMap::new(), false, &root_show);
    assert_eq!(
        ids(&changes),
        [
            ("poster.jpg".to_owned(), "save", vec![14]),
            ("tvshow.nfo".to_owned(), "save", vec![14]),
        ]
    );
}

#[test]
fn other_video_matches_by_stem_and_does_not_receive_folder_poster() {
    let videos = [video(51, "Clips/demo.mp4", false)];
    let found = found_map(&[
        ("Clips/demo.nfo", at(10)),
        ("Clips/demo-thumb.jpg", at(10)),
        ("Clips/poster.jpg", at(10)),
    ]);
    let changes = plan(None, &[], &found, &BTreeMap::new(), false, &videos);
    assert_eq!(
        ids(&changes),
        [
            ("Clips/demo-thumb.jpg".to_owned(), "save", vec![51]),
            ("Clips/demo.nfo".to_owned(), "save", vec![51]),
            ("Clips/poster.jpg".to_owned(), "save", vec![]),
        ]
    );
}

#[test]
fn too_many_skips_forgetting_and_unlisted_or_unavailable_preserves() {
    let known = beside("Films/Alpha/poster.jpg", at(10));
    let listed = dir_map(&[
        (None, &[("Films", EntryKind::Folder)]),
        (Some("Films"), &[("Alpha", EntryKind::Folder)]),
        (Some("Films/Alpha"), &[]),
    ]);
    let videos = [video(5, "Films/Alpha/Alpha (2000).mkv", false)];
    // Too many entries stops forgetting even when the folder listing is empty.
    let changes = plan(None, &[&known], &BTreeMap::new(), &listed, true, &videos);
    assert!(changes.is_empty());

    // Normal scan forgets the missing poster and queues Alpha.
    let changes = plan(None, &[&known], &BTreeMap::new(), &listed, false, &videos);
    assert_eq!(
        ids(&changes),
        [("Films/Alpha/poster.jpg".to_owned(), "forget", vec![5])]
    );

    // An EntryKind::File still listed without stat (or Other/Link) is unavailable, not missing.
    let unstat = dir_map(&[
        (None, &[("Films", EntryKind::Folder)]),
        (Some("Films"), &[("Alpha", EntryKind::Folder)]),
        (Some("Films/Alpha"), &[("poster.jpg", EntryKind::File)]),
    ]);
    assert!(plan(None, &[&known], &BTreeMap::new(), &unstat, false, &videos).is_empty());

    // Unknown file type (not NFO or recognised artwork) produces no concerned videos if somehow stored.
    let odd = beside("Films/Alpha/notes.txt", at(10));
    let changes = plan(None, &[&odd], &BTreeMap::new(), &listed, false, &videos);
    assert_eq!(
        ids(&changes),
        [("Films/Alpha/notes.txt".to_owned(), "forget", vec![])]
    );

    // `known` unchanged entry with another `found` entry skips saving the unchanged one.
    let unchanged = beside("Films/Alpha/movie.nfo", at(10));
    let found = found_map(&[
        ("Films/Alpha/movie.nfo", at(10)),
        ("Films/Alpha/fanart.jpg", at(20)),
    ]);
    let changes = plan(None, &[&unchanged], &found, &listed, false, &videos);
    assert_eq!(
        ids(&changes),
        [("Films/Alpha/fanart.jpg".to_owned(), "save", vec![5])]
    );
}

#[test]
fn two_films_with_same_title_and_year_are_not_shared_and_different_year_is_shared() {
    let same = [
        video(10, "Glass/Cut A.mkv", false),
        video(20, "Glass/Cut B.mkv", false),
    ];
    let found = found_map(&[("Glass/poster.jpg", at(10))]);
    // Both parse as Title="Cut A" vs "Cut B" -> distinct -> shared.
    let changes = plan(None, &[], &found, &BTreeMap::new(), false, &same);
    assert_eq!(
        ids(&changes),
        [("Glass/poster.jpg".to_owned(), "save", vec![])]
    );

    let same_film = [
        video(10, "Glass/Glass (2001) 1080p.mkv", false),
        video(20, "Glass/Glass (2001) 2160p.mkv", false),
    ];
    let changes = plan(None, &[], &found, &BTreeMap::new(), false, &same_film);
    assert_eq!(
        ids(&changes),
        [("Glass/poster.jpg".to_owned(), "save", vec![10, 20])]
    );

    let different_year = [
        video(10, "Glass/Glass (2001).mkv", false),
        video(20, "Glass/Glass (2002).mkv", false),
    ];
    let changes = plan(None, &[], &found, &BTreeMap::new(), false, &different_year);
    assert_eq!(
        ids(&changes),
        [("Glass/poster.jpg".to_owned(), "save", vec![])]
    );
}
