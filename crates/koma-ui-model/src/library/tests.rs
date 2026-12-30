use std::time::{Duration, UNIX_EPOCH};

use koma_core::{ScanNow, SourceFolder, SourceId, SourceNow, SourceState, SourcesNow, VPath};

use super::*;
use crate::data::{LibraryData, ScanSummary, SourceKind, SourceTile};
use crate::restore::format_utc_datetime;
use crate::strings::Strings;

fn strings() -> Strings {
    Strings::english()
}

fn tile(id: i64, name: &str) -> SourceTile {
    SourceTile {
        id: SourceId(id),
        kind: SourceKind::Local,
        name: name.to_owned(),
        items: 0,
    }
}

fn folder(source: i64, path: &str, included: bool) -> SourceFolder {
    SourceFolder {
        path: VPath::new(SourceId(source), path).unwrap(),
        included,
        favourite: false,
    }
}

fn data(
    visit: u64,
    sources: Vec<SourceTile>,
    folders: Vec<SourceFolder>,
    review: u32,
) -> LibraryData {
    LibraryData {
        visit,
        films: 12,
        episodes: 34,
        others: 5,
        review,
        updated: Some(UNIX_EPOCH + Duration::from_mins(29_451_432)),
        sources,
        folders,
    }
}

fn states(revision: u64, entries: &[(i64, SourceState, ScanNow)]) -> SourcesNow {
    SourcesNow {
        revision,
        sources: entries
            .iter()
            .map(|&(id, state, scan)| SourceNow {
                id: SourceId(id),
                state,
                scan,
                hourly: false,
            })
            .collect(),
    }
}

fn summary(
    source: i64,
    available: bool,
    added: usize,
    returned: usize,
    missing: usize,
    complete: bool,
) -> ScanSummary {
    ScanSummary {
        source: SourceId(source),
        available,
        added,
        returned,
        missing,
        complete,
    }
}

#[test]
fn the_spinner_ends_when_the_last_scan_ends() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    assert!(page.data(data(
        1,
        vec![tile(1, "Films"), tile(2, "Shows"), tile(3, "Travel drive"),],
        vec![folder(1, "Movies", true)],
        0,
    )));
    // Wrong visit is ignored.
    assert!(!page.data(data(99, vec![], vec![], 0)));
    assert!(page.states(&states(
        1,
        &[
            (1, SourceState::Connected, ScanNow::No),
            (2, SourceState::Connected, ScanNow::No),
            (3, SourceState::Away, ScanNow::No),
        ],
    )));
    // Older/equal revision is ignored.
    assert!(!page.states(&states(1, &[])));

    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(page.scanning());
    // Requesting again while pending keeps existing saw_runs state.
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);

    // Source 1 finishes via ScanDone; source 2 is still pending.
    let toast = page
        .scan_done(&summary(1, true, 2, 1, 1, true), &strings)
        .unwrap();
    assert_eq!(toast, "Scan finished: 3 new files, 1 missing");
    assert!(page.scanning());

    // Source 2 ends via SourceNow.scan (simulating evicted ScanDone).
    assert!(page.states(&states(
        2,
        &[
            (1, SourceState::Connected, ScanNow::No),
            (2, SourceState::Connected, ScanNow::Runs),
            (3, SourceState::Away, ScanNow::No),
        ],
    )));
    assert!(page.scanning());
    assert!(page.states(&states(
        3,
        &[
            (1, SourceState::Connected, ScanNow::No),
            (2, SourceState::Connected, ScanNow::No),
            (3, SourceState::Away, ScanNow::No),
        ],
    )));
    assert!(!page.scanning());
}

#[test]
fn the_spinner_ends_when_a_scan_is_stuck() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    page.data(data(1, vec![tile(1, "Films")], vec![], 0));
    page.states(&states(1, &[(1, SourceState::Connected, ScanNow::No)]));
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(page.scanning());

    // Once any scan is stuck, spinner stops immediately.
    page.states(&states(2, &[(1, SourceState::Connected, ScanNow::Stuck)]));
    assert!(!page.scanning());

    // Asking again while stuck still never shows the spinner.
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(!page.scanning());
}

#[test]
fn a_scan_with_an_error_ends_the_spinner() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    page.data(data(1, vec![tile(1, "Films")], vec![], 0));
    page.states(&states(1, &[(1, SourceState::Connected, ScanNow::No)]));
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(page.scanning());

    let toast = page
        .scan_done(&summary(1, true, 0, 0, 0, false), &strings)
        .unwrap();
    assert_eq!(toast, "Scan finished: could not read everything");
    assert!(!page.scanning());

    // Damage clears pending entries when no ScanDone will follow.
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(page.scanning());
    page.damaged();
    assert!(!page.scanning());
}

#[test]
fn the_spinner_ends_when_the_source_is_removed() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    page.data(data(1, vec![tile(1, "Films")], vec![], 0));
    page.states(&states(1, &[(1, SourceState::Connected, ScanNow::No)]));
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(page.scanning());

    // Removed via LibraryData update (source 2 stays pending, source 1 is dropped).
    page.data(data(1, vec![tile(1, "Films"), tile(2, "Shows")], vec![], 0));
    page.states(&states(
        2,
        &[
            (1, SourceState::Connected, ScanNow::No),
            (2, SourceState::Connected, ScanNow::No),
        ],
    ));
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(page.data(data(1, vec![tile(2, "Shows")], vec![], 0)));
    assert!(page.scanning());
    assert_eq!(
        page.scan_done(&summary(1, true, 0, 0, 0, true), &strings),
        None
    );
    assert!(page.scanning());
    assert!(page.data(data(1, vec![], vec![], 0)));
    assert!(!page.scanning());

    // Source already running when Scan is clicked clears via SourceNow.scan even without ScanDone.
    page.data(data(1, vec![tile(4, "Docs")], vec![], 0));
    page.states(&states(3, &[(4, SourceState::Connected, ScanNow::Runs)]));
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    assert!(page.scanning());
    // While saw_runs is still false, ScanNow::No keeps the source pending (and show reflects it).
    page.states(&states(4, &[(4, SourceState::Connected, ScanNow::No)]));
    assert!(!page.scanning());
    page.data(data(1, vec![tile(2, "Shows")], vec![], 0));
    page.states(&states(5, &[(2, SourceState::Connected, ScanNow::No)]));
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    page.states(&states(6, &[(2, SourceState::Connected, ScanNow::No)]));
    assert!(page.scanning());
    assert!(page.show(&strings, None).0.scanning);
    page.states(&states(7, &[(2, SourceState::Away, ScanNow::No)]));
    assert!(!page.scanning());

    page.states(&states(8, &[(2, SourceState::Connected, ScanNow::No)]));
    assert_eq!(page.scan_requested(&strings), ScanAction::Run);
    page.states(&states(9, &[]));
    assert!(!page.scanning());
}

#[test]
fn a_scan_of_a_missing_drive_is_not_nothing_new() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    // No data or no connected source reports immediately.
    assert_eq!(
        page.scan_requested(&strings),
        ScanAction::NoConnected("No source is connected".to_owned())
    );
    page.data(data(
        1,
        vec![tile(1, "Travel drive"), tile(2, "USB")],
        vec![],
        0,
    ));
    page.states(&states(
        1,
        &[
            (1, SourceState::Away, ScanNow::No),
            (2, SourceState::Empty, ScanNow::No),
        ],
    ));
    assert_eq!(
        page.scan_requested(&strings),
        ScanAction::NoConnected("No source is connected".to_owned())
    );
    assert!(!page.scanning());

    // Unavailable while Away -> "does not answer".
    assert_eq!(
        page.scan_done(&summary(1, false, 0, 0, 0, true), &strings)
            .as_deref(),
        Some("Travel drive does not answer")
    );
    // Unavailable while still Connected -> "cannot be read right now".
    page.states(&states(2, &[(1, SourceState::Connected, ScanNow::No)]));
    assert_eq!(
        page.scan_done(&summary(1, false, 0, 0, 0, true), &strings)
            .as_deref(),
        Some("Travel drive cannot be read right now")
    );
    // Complete toast variants.
    assert_eq!(
        page.scan_done(&summary(1, true, 0, 0, 0, true), &strings)
            .as_deref(),
        Some("Scan finished: nothing new")
    );
    assert_eq!(
        page.scan_done(&summary(1, true, 1, 0, 0, true), &strings)
            .as_deref(),
        Some("Scan finished: 1 new file")
    );
    assert_eq!(
        page.scan_done(&summary(1, true, 0, 0, 2, true), &strings)
            .as_deref(),
        Some("Scan finished: 2 missing")
    );
    assert_eq!(
        page.scan_done(&summary(1, true, 1, 0, 1, true), &strings)
            .as_deref(),
        Some("Scan finished: 1 new file, 1 missing")
    );
    // Without data at all, scan_done returns None.
    let mut empty = LibraryPage::new(1);
    assert_eq!(
        empty.scan_done(&summary(1, true, 0, 0, 0, true), &strings),
        None
    );
}

#[test]
fn a_left_out_folder_without_files_can_be_taken_in() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    page.data(data(
        1,
        vec![tile(1, "Films"), tile(2, "Empty source")],
        vec![folder(1, "zeta", true), folder(1, "Alpha", false)],
        0,
    ));
    let (view, moved) = page.show(&strings, None);
    assert_eq!(moved, None);
    // Sources without folders are omitted; folders sort case-insensitively.
    assert_eq!(view.groups.len(), 1);
    assert_eq!(view.groups[0].folders[0].name, "Alpha");
    assert!(!view.groups[0].folders[0].included);
    assert_eq!(view.groups[0].folders[1].name, "zeta");
    assert!(view.groups[0].folders[1].included);

    let node = view.groups[0].folders[0].node.clone();
    assert_eq!(
        page.chosen(&node),
        Some(LibraryIntent::IncludeFolder {
            folder: VPath::new(SourceId(1), "Alpha").unwrap(),
            included: true,
        })
    );
    // Optimistically flipped so a failed save that re-sends old data resets the checkbox.
    let (after_toggle, _) = page.show(&strings, Some(&node));
    assert!(after_toggle.groups[0].folders[0].included);
    page.data(data(
        1,
        vec![tile(1, "Films")],
        vec![folder(1, "Alpha", false)],
        0,
    ));
    let (after_revert, _) = page.show(&strings, Some(&node));
    assert!(!after_revert.groups[0].folders[0].included);

    // Button nodes and unknown nodes.
    assert_eq!(page.chosen(SCAN_NODE), Some(LibraryIntent::ScanAll));
    assert_eq!(
        page.chosen(REFRESH_NODE),
        Some(LibraryIntent::RefreshMetadata)
    );
    assert_eq!(page.chosen("library-folder:99:nope"), None);
}

#[test]
fn the_review_row_is_gone_at_zero() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    let mut empty = data(1, vec![], vec![], 0);
    empty.updated = None;
    page.data(empty);
    let (view, _) = page.show(&strings, None);
    assert!(!view.show_review);
    assert!(view.review.is_empty());
    assert!(view.updated.is_empty());
    assert_eq!(view.films, "12");
    assert_eq!(view.episodes, "34");
    assert_eq!(view.others, "5");

    page.data(data(1, vec![], vec![], 1));
    let (one, _) = page.show(&strings, None);
    assert!(one.show_review);
    assert_eq!(one.review, "1 title needs review");
    assert!(one.updated.starts_with("Last updated "));
    assert!(one.updated.ends_with(" UTC"));

    page.data(data(1, vec![], vec![], 4));
    let (four, _) = page.show(&strings, None);
    assert_eq!(four.review, "4 titles need review");
}

#[test]
fn focus_follows_when_folders_change_and_visit_updates() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    page.visit(2);
    assert!(!page.data(data(1, vec![tile(1, "Films")], vec![], 0)));
    assert!(page.data(data(
        2,
        vec![tile(1, "Films")],
        vec![folder(1, "A", true), folder(1, "B", true)],
        0,
    )));
    let (view, _) = page.show(&strings, None);
    let node_a = view.groups[0].folders[0].node.clone();
    let node_b = view.groups[0].folders[1].node.clone();
    // Same entry keeps focus (no move).
    let (_, moved) = page.show(&strings, Some(&node_a));
    assert_eq!(moved, None);
    // Remove A -> focus moves to B.
    page.data(data(
        2,
        vec![tile(1, "Films")],
        vec![folder(1, "B", true)],
        0,
    ));
    let (_, moved) = page.show(&strings, Some(&node_a));
    assert_eq!(moved, Some((node_a, node_b.clone())));
    // Remove B -> focus falls back to SCAN_NODE.
    page.data(data(2, vec![tile(1, "Films")], vec![], 0));
    // Choosing a stale node removed by data before the next show gives None.
    assert_eq!(page.chosen(&node_b), None);
    let (_, moved) = page.show(&strings, Some(&node_b));
    assert_eq!(moved, Some((node_b, SCAN_NODE.to_owned())));
    // Unknown focused node gives None; show and chosen before data work safely.
    let (_, moved) = page.show(&strings, Some("other"));
    assert_eq!(moved, None);
    let mut empty = LibraryPage::new(1);
    let (empty_view, empty_moved) = empty.show(&strings, None);
    assert!(empty_view.groups.is_empty());
    assert_eq!(empty_moved, None);
    assert_eq!(empty.chosen("library-folder:1:A"), None);
}

#[test]
fn debug_redacts_names_and_paths_and_formats_datetime() {
    let strings = strings();
    let mut page = LibraryPage::new(1);
    page.data(data(
        1,
        vec![tile(1, "SecretDrive")],
        vec![folder(1, "SecretFolder", true)],
        1,
    ));
    let (view, _) = page.show(&strings, None);
    let intent = page.chosen(&view.groups[0].folders[0].node).unwrap();
    let pairs = [
        (format!("{page:?}"), "LibraryPage"),
        (format!("{view:?}"), "LibraryView"),
        (format!("{:?}", view.groups[0]), "LibrarySourceGroup"),
        (
            format!("{:?}", view.groups[0].folders[0]),
            "LibraryFolderRow",
        ),
        (format!("{intent:?}"), "IncludeFolder"),
        (format!("{:?}", LibraryIntent::ScanAll), "ScanAll"),
        (
            format!("{:?}", LibraryIntent::RefreshMetadata),
            "RefreshMetadata",
        ),
    ];
    for (text, marker) in pairs {
        assert!(text.contains(marker), "{text} missing {marker}");
        assert!(!text.contains("SecretDrive"), "{text}");
        assert!(!text.contains("SecretFolder"), "{text}");
    }
    assert_eq!(
        format_utc_datetime(UNIX_EPOCH + Duration::from_mins(61)),
        "1970-01-01 01:01 UTC"
    );
    assert_eq!(
        format_utc_datetime(UNIX_EPOCH - Duration::from_secs(10)),
        "1970-01-01 00:00 UTC"
    );
}
