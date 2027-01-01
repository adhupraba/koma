use super::*;
use koma_core::{ScanNow, SourceNow};
use std::rc::Rc;

use koma_core::{Card, CardKind, ItemState, Progress};

use crate::data::{PictureRequest, PictureSize, SourceKind, SourceTile, TitleData, VideoRow};
use crate::titles::{TitleState, description_card};

const DRIVE: SourceId = SourceId(7);
const FILMS: SourceId = SourceId(3);
const HOME: SourceId = SourceId(5);

fn path(path: &str) -> VPath {
    VPath::new(DRIVE, path).unwrap()
}

fn tile(id: SourceId, name: &str, items: u32) -> SourceTile {
    SourceTile {
        id,
        kind: SourceKind::Local,
        name: name.to_owned(),
        items,
    }
}

/// The sources are not in the order of their ids or names.
fn files(visit: u64, sources: &[SourceId], favourites: &[&str]) -> FilesData {
    let tiles = sources.iter().map(|&id| match id {
        DRIVE => tile(id, "Travel drive", 118),
        FILMS => tile(id, "Films", 1),
        _ => tile(id, "Home", 0),
    });
    FilesData {
        visit,
        sources: tiles.collect(),
        favourites: favourites.iter().map(|favourite| path(favourite)).collect(),
    }
}

fn states(revision: u64, sources: &[(SourceId, SourceState, ScanNow, bool)]) -> SourcesNow {
    let sources = sources.iter().map(|&(id, state, scan, hourly)| SourceNow {
        id,
        state,
        scan,
        hourly,
    });
    SourcesNow {
        revision,
        sources: sources.collect(),
    }
}

/// One source in one state, neither scanned nor hourly.
fn state(revision: u64, source: SourceId, state: SourceState) -> SourcesNow {
    states(revision, &[(source, state, ScanNow::No, false)])
}

/// Films with a poster and no wash, not yet watched.
fn titles(titles: &[(i64, &str, Option<u16>)]) -> Vec<TitleData> {
    let cards = titles.iter().map(|&(item, title, year)| TitleData {
        card: Card {
            id: ItemId(item),
            kind: CardKind::Film,
            key: None,
            title: title.to_owned(),
            show_title: None,
            year,
            state: ItemState::default(),
            progress: Progress::Unwatched,
            poster: Some(format!("poster-{item}")),
            backdrop: None,
            blurhash: None,
            wash: None,
            length: None,
            rating_tenths: None,
            genres: Vec::new(),
        },
        placeholder: None,
    });
    cards.collect()
}

fn videos(paths: &[(&str, i64)]) -> Vec<VideoRow> {
    let rows = paths.iter().map(|&(video, item)| VideoRow {
        path: path(video),
        item: ItemId(item),
    });
    rows.collect()
}

fn data(visit: u64, film: &[(i64, &str, Option<u16>)], video: &[(&str, i64)]) -> FolderData {
    FolderData {
        folders: Vec::new(),
        visit,
        titles: titles(film),
        videos: videos(video),
    }
}

fn listing(visit: u64, folders: &[&str]) -> FolderListing {
    FolderListing {
        visit,
        folders: folders.iter().map(|folder| path(folder)).collect(),
    }
}

/// The page of the folder "Noir" of the drive, in visit 4, knowing the source and its state.
fn noir() -> FolderPage {
    let mut page = FolderPage::new(DRIVE, Some(path("Noir")), 4, Duration::ZERO);
    assert!(page.files(&files(1, &[DRIVE], &[])));
    assert!(page.states(&state(1, DRIVE, SourceState::Connected), Duration::ZERO));
    page
}

/// What the page shows when its grid of films has reported that all of them are near the visible part.
fn show(page: &mut FolderPage) -> FolderView {
    page.titles_visible(0, usize::MAX);
    page.show(&Strings::english(), None).0
}

fn shown(page: &mut FilesPage) -> FilesView {
    page.show(&Strings::english(), None).0
}

fn folders(view: &FolderView) -> Vec<&str> {
    view.folders
        .iter()
        .map(|folder| folder.name.as_str())
        .collect()
}

fn title_texts(view: &FolderView) -> Vec<(&str, &str)> {
    let cells = view.title_cells.iter();
    cells
        .map(|cell| (cell.title.as_str(), cell.line.as_str()))
        .collect()
}

/// The places and titles of the cards that the page draws.
fn cells(view: &FolderView) -> Vec<(usize, &str)> {
    let cells = view.title_cells.iter();
    cells
        .map(|cell| (cell.index, cell.title.as_str()))
        .collect()
}

fn video_names(view: &FolderView) -> Vec<&str> {
    view.videos
        .iter()
        .map(|video| video.name.as_str())
        .collect()
}

fn note(view: &FolderView) -> (&str, &str, bool, bool) {
    let note = view.note.as_ref().expect("a note");
    (&note.title, &note.body, note.prohibited, note.actions)
}

fn statuses(view: &FilesView) -> Vec<(&str, bool, bool)> {
    let sources = view.sources.iter();
    sources
        .map(|source| (source.status.as_str(), source.lit, source.away))
        .collect()
}

// It is compared with what show() says.
#[allow(clippy::unnecessary_wraps)]
fn moved(from: &str, to: &str) -> Moved {
    Some((from.to_owned(), to.to_owned()))
}

#[test]
fn either_half_can_come_first() {
    let data = data(
        4,
        &[(7, "Ember", Some(2018)), (3, "Atlas", None)],
        &[("Noir/b.mkv", 5)],
    );
    let listing = listing(4, &["Noir/zoo", "Noir/Art"]);
    let mut first = noir();
    assert!(first.data(data.clone()));
    let half = show(&mut first);
    assert_eq!(folders(&half), Vec::<&str>::new());
    assert_eq!(title_texts(&half), [("Ember", "2018"), ("Atlas", "")]);
    assert!(first.listing(listing.clone()));
    let mut second = noir();
    assert!(second.listing(listing));
    let half = show(&mut second);
    assert_eq!(folders(&half), ["Art", "zoo"]);
    assert!(half.titles_count == 0 && half.videos.is_empty() && half.note.is_none());
    assert!(second.data(data));
    for view in [show(&mut first), show(&mut second)] {
        assert_eq!(folders(&view), ["Art", "zoo"]);
        assert_eq!(title_texts(&view), [("Ember", "2018"), ("Atlas", "")]);
        assert_eq!(video_names(&view), ["b.mkv"]);
        assert!(view.note.is_none());
    }
}

#[test]
fn a_half_of_an_old_visit_is_dropped() {
    let mut page = noir();
    page.visit(6, Duration::ZERO);
    assert!(!page.data(data(4, &[(7, "Ember", None)], &[])));
    assert!(!page.listing(listing(4, &["Noir/zoo"])));
    let view = show(&mut page);
    assert_eq!(note(&view), ("", "Looking…", false, false));
    assert!(view.titles_count == 0 && view.folders.is_empty());
    assert!(page.data(data(6, &[(3, "Atlas", None)], &[])));
    assert!(page.listing(listing(6, &["Noir/Art"])));
    // What a page shows stays while it asks again.
    page.visit(8, Duration::ZERO);
    let view = show(&mut page);
    assert_eq!(folders(&view), ["Art"]);
    assert_eq!(title_texts(&view), [("Atlas", "")]);

    let mut tab = FilesPage::new(4);
    tab.visit(6);
    assert!(!tab.data(files(4, &[DRIVE], &[])));
    assert_eq!(shown(&mut tab).count, "");
    assert!(tab.data(files(6, &[DRIVE], &[])));
    assert_eq!(shown(&mut tab).count, "1 source");

    // The sources come with the visits of the Files page: an older answer is dropped.
    let mut page = noir();
    let mut newer = files(9, &[DRIVE], &["Noir"]);
    newer.sources[0].name = "New name".to_owned();
    assert!(page.files(&newer));
    assert!(!page.files(&files(8, &[DRIVE], &[])));
    let view = show(&mut page);
    assert_eq!(view.crumbs[0].text, "New name");
    assert_eq!(view.favourite, Some(true));
    // The same visit asks again after a change: its answer is taken.
    assert!(page.files(&files(9, &[DRIVE], &[])));
    assert_eq!(show(&mut page).favourite, Some(false));
}

#[test]
fn a_page_without_a_listing_shows_the_library() {
    let mut page = noir();
    // The library gives the files that lie in the folder, and the folders that hold more.
    let known = |folders: &[&str]| FolderData {
        folders: folders.iter().map(|folder| path(folder)).collect(),
        ..data(4, &[(7, "Ember", Some(2018))], &[("Noir/b.mkv", 5)])
    };
    assert!(page.data(known(&["Noir/sub", "Noir/Art"])));
    let view = show(&mut page);
    assert_eq!(folders(&view), ["Art", "sub"]);
    assert_eq!(view.folders[1].path, path("Noir/sub"));
    assert_eq!(title_texts(&view), [("Ember", "2018")]);
    assert_eq!(video_names(&view), ["b.mkv"]);
    assert!(view.note.is_none());
    // The disk's own list takes their place, also one that has no folder.
    assert!(page.listing(listing(4, &["Noir/zoo"])));
    assert_eq!(folders(&show(&mut page)), ["zoo"]);
    assert!(page.listing(listing(4, &[])));
    assert_eq!(folders(&show(&mut page)), [""; 0]);
    assert!(page.data(known(&["Noir/sub"])));
    assert_eq!(folders(&show(&mut page)), [""; 0]);
    // A folder that holds nothing but folders is not said to be empty, however long the disk takes.
    let mut root = FolderPage::new(DRIVE, None, 4, Duration::ZERO);
    assert!(root.data(FolderData {
        folders: vec![path("Shows")],
        ..data(4, &[], &[])
    }));
    root.due(Duration::from_secs(10), &Strings::english());
    let view = show(&mut root);
    assert_eq!(folders(&view), ["Shows"]);
    assert!(view.note.is_none());
}

#[test]
fn a_state_alone_changes_the_tile() {
    let mut page = FilesPage::new(1);
    assert!(page.data(files(1, &[DRIVE, FILMS, HOME], &["Noir"])));
    assert!(page.states(&states(
        2,
        &[
            (DRIVE, SourceState::Connected, ScanNow::No, false),
            (FILMS, SourceState::Connected, ScanNow::No, false),
            (HOME, SourceState::Connected, ScanNow::No, false),
        ],
    )));
    let before = shown(&mut page);
    assert_eq!(
        statuses(&before),
        [
            ("118 videos", true, false),
            ("1 video", true, false),
            ("No videos", true, false)
        ]
    );
    assert!(page.states(&states(
        3,
        &[
            (DRIVE, SourceState::Connected, ScanNow::No, false),
            (FILMS, SourceState::Away, ScanNow::No, false),
            (HOME, SourceState::Connected, ScanNow::No, false),
        ],
    )));
    let (after, move_) = page.show(&Strings::english(), Some("sources/1"));
    assert_eq!(move_, None);
    assert_eq!(
        statuses(&after),
        [
            ("118 videos", true, false),
            ("Not connected", false, true),
            ("No videos", true, false)
        ]
    );
    let names = |view: &FilesView| -> Vec<(SourceId, String)> {
        view.sources
            .iter()
            .map(|source| (source.id, source.name.clone()))
            .collect()
    };
    assert_eq!(names(&after), names(&before));
    assert!(after.favourites == before.favourites);
    assert_eq!(after.count, "3 sources");
}

#[test]
fn every_state_and_scan_has_its_line() {
    use ScanNow::{No, Runs, Stuck};
    use SourceState::{Away, Checking, Connected, Empty};
    let cases = [
        (Checking, No, "Looking…", false, false),
        (Checking, Runs, "Looking…", false, false),
        (Connected, No, "118 videos", true, false),
        (Connected, Runs, "Scanning…", true, false),
        (Connected, Stuck, "118 videos", true, false),
        (Empty, No, "No files found", false, false),
        (Empty, Runs, "No files found", false, false),
        (Away, No, "Not connected", false, true),
        (Away, Stuck, "Not connected", false, true),
    ];
    let mut page = FilesPage::new(1);
    assert!(page.data(files(1, &[DRIVE], &[])));
    for (revision, (state, scan, line, lit, away)) in (1..).zip(cases) {
        assert!(page.states(&states(revision, &[(DRIVE, state, scan, false)])));
        assert_eq!(
            statuses(&shown(&mut page)),
            [(line, lit, away)],
            "{state:?} {scan:?}"
        );
    }
}

#[test]
fn an_older_state_is_dropped() {
    let mut page = FilesPage::new(1);
    assert!(page.data(files(1, &[DRIVE], &[])));
    assert!(page.states(&state(5, DRIVE, SourceState::Away)));
    assert!(!page.states(&state(5, DRIVE, SourceState::Connected)));
    assert!(!page.states(&state(4, DRIVE, SourceState::Connected)));
    assert_eq!(
        statuses(&shown(&mut page)),
        [("Not connected", false, true)]
    );

    let mut page = noir();
    assert!(page.states(&state(5, DRIVE, SourceState::Away), Duration::ZERO));
    assert!(!page.states(&state(5, DRIVE, SourceState::Connected), Duration::ZERO));
    assert_eq!(note(&show(&mut page)).0, "Travel drive isn’t connected");
}

#[test]
fn a_source_not_looked_at_is_not_called_away() {
    let mut page = FilesPage::new(1);
    assert!(page.data(files(1, &[DRIVE, FILMS], &[])));
    assert_eq!(
        statuses(&shown(&mut page)),
        [("Looking…", false, false), ("Looking…", false, false)]
    );
    assert!(page.states(&state(1, DRIVE, SourceState::Checking)));
    assert_eq!(
        statuses(&shown(&mut page)),
        [("Looking…", false, false), ("Looking…", false, false)]
    );
    let mut folder = FolderPage::new(DRIVE, None, 4, Duration::ZERO);
    let view = show(&mut folder);
    assert_eq!(note(&view), ("", "Looking…", false, false));
    // Nothing is offered for a source that may well be there.
    assert!(folder.states(&state(1, DRIVE, SourceState::Checking), Duration::ZERO));
    let view = show(&mut folder);
    assert_eq!(note(&view), ("", "Looking…", false, false));
    assert_eq!(folder.chosen("try-again", Duration::ZERO), None);
}

#[test]
fn an_empty_source_has_its_own_words() {
    let mut page = FilesPage::new(1);
    assert!(page.data(files(1, &[FILMS], &[])));
    assert!(page.states(&state(1, FILMS, SourceState::Empty)));
    assert_eq!(
        statuses(&shown(&mut page)),
        [("No files found", false, false)]
    );

    let mut folder = FolderPage::new(FILMS, None, 4, Duration::ZERO);
    assert!(folder.files(&files(1, &[FILMS], &[])));
    assert!(folder.states(&state(1, FILMS, SourceState::Empty), Duration::ZERO));
    // What the library still knows stays out of sight.
    assert!(folder.data(data(4, &[(7, "Ember", None)], &[("a.mkv", 5)])));
    let view = show(&mut folder);
    assert_eq!(
        note(&view),
        (
            "No files found",
            "Koma finds no files in Films. If it is on a drive, connect the drive and try again. Its titles stay in \
             your library until you remove the source.",
            false,
            true
        )
    );
    assert!(view.titles_count == 0 && view.videos.is_empty() && view.folders.is_empty());
}

#[test]
fn a_folder_with_nothing_says_so() {
    let mut page = noir();
    assert!(page.data(data(4, &[], &[])));
    // The disk may still hold folders.
    assert_eq!(note(&show(&mut page)), ("", "Looking…", false, false));
    assert!(page.listing(listing(4, &[])));
    assert_eq!(
        note(&show(&mut page)),
        (
            "Empty folder",
            "Videos you put in this folder appear here after the next scan.",
            true,
            false
        )
    );
    let mut only_listing = noir();
    assert!(only_listing.listing(listing(4, &[])));
    assert_eq!(
        note(&show(&mut only_listing)),
        ("", "Looking…", false, false)
    );
}

#[test]
fn a_drive_away_says_so_and_offers_two_things() {
    let mut page = noir();
    assert!(page.data(data(4, &[(7, "Ember", None)], &[])));
    assert!(page.states(&state(2, DRIVE, SourceState::Away), Duration::ZERO));
    let view = show(&mut page);
    assert_eq!(
        note(&view),
        (
            "Travel drive isn’t connected",
            "Connect the drive to this computer, then try again. Its films stay in your library while it’s away.",
            false,
            true
        )
    );
    assert!(view.titles_count == 0 && view.title_cells.is_empty());
    assert_eq!(
        page.chosen("try-again", Duration::ZERO),
        Some(FilesIntent::TryAgain(DRIVE))
    );
    assert_eq!(
        page.chosen("remove", Duration::ZERO),
        Some(FilesIntent::RemoveSource(DRIVE))
    );
    assert_eq!(page.source_name(), "Travel drive");
}

#[test]
fn hourly_is_said_only_while_the_source_is_connected() {
    let mut page = noir();
    assert!(!show(&mut page).hourly);
    for (revision, state, hourly) in [
        (2, SourceState::Connected, true),
        (3, SourceState::Away, false),
        (4, SourceState::Empty, false),
        (5, SourceState::Checking, false),
    ] {
        assert!(page.states(
            &states(revision, &[(DRIVE, state, ScanNow::No, true)]),
            Duration::ZERO
        ));
        assert_eq!(show(&mut page).hourly, hourly, "{state:?}");
    }
}

#[test]
fn try_again_says_after_three_seconds_that_nothing_changed() {
    let at = Duration::from_millis;
    let strings = Strings::english();
    let mut page = noir();
    assert!(page.listing(listing(4, &[])));
    assert!(page.states(&state(2, DRIVE, SourceState::Away), Duration::ZERO));
    show(&mut page);
    assert_eq!(page.next_wake(), None);
    assert_eq!(
        page.chosen("try-again", at(500)),
        Some(FilesIntent::TryAgain(DRIVE))
    );
    assert_eq!(page.next_wake(), Some(at(3500)));
    assert_eq!(page.due(at(3499), &strings), None);
    // The look finds the same.
    assert!(page.states(&state(3, DRIVE, SourceState::Away), Duration::ZERO));
    assert_eq!(
        page.due(at(3500), &strings),
        Some("Travel drive is still not connected".to_owned())
    );
    assert_eq!(page.due(at(9000), &strings), None);
    assert_eq!(page.next_wake(), None);

    // It came back: nothing to say.
    assert_eq!(
        page.chosen("try-again", at(4000)),
        Some(FilesIntent::TryAgain(DRIVE))
    );
    assert!(page.states(&state(4, DRIVE, SourceState::Connected), Duration::ZERO));
    assert_eq!(page.due(at(7000), &strings), None);
    assert_eq!(page.next_wake(), None);

    // Empty has its own words. Pressing again looks again, but the wait runs on from the first press.
    assert!(page.states(&state(5, DRIVE, SourceState::Empty), Duration::ZERO));
    show(&mut page);
    assert!(page.listing(listing(4, &[])));
    assert!(page.chosen("try-again", at(8000)).is_some());
    assert_eq!(
        page.chosen("try-again", at(9000)),
        Some(FilesIntent::TryAgain(DRIVE))
    );
    assert_eq!(page.next_wake(), Some(at(11_000)));
    assert_eq!(page.due(at(10_999), &strings), None);
    assert_eq!(
        page.due(at(11_000), &strings),
        Some("Koma still finds no files in Travel drive".to_owned())
    );
}

#[test]
fn only_a_folder_below_a_source_has_the_favourite_button() {
    let mut root = FolderPage::new(DRIVE, None, 4, Duration::ZERO);
    assert!(root.files(&files(1, &[DRIVE], &["Noir"])));
    assert_eq!(show(&mut root).favourite, None);
    assert_eq!(root.chosen("favourite", Duration::ZERO), None);

    let mut page = noir();
    assert_eq!(show(&mut page).favourite, Some(false));
    assert_eq!(
        page.chosen("favourite", Duration::ZERO),
        Some(FilesIntent::Favourite(path("Noir"), true))
    );
    // The button follows the library, not the press.
    assert_eq!(show(&mut page).favourite, Some(false));
    assert!(page.files(&files(2, &[DRIVE], &["Animation", "Noir"])));
    assert_eq!(show(&mut page).favourite, Some(true));
    assert_eq!(
        page.chosen("favourite", Duration::ZERO),
        Some(FilesIntent::Favourite(path("Noir"), false))
    );
}

#[test]
fn a_breadcrumb_leads_back_the_way_it_came() {
    let mut page = FolderPage::new(DRIVE, Some(path("Films/Noir")), 4, Duration::ZERO);
    assert!(page.files(&files(1, &[DRIVE], &[])));
    let view = show(&mut page);
    let crumbs: Vec<(&str, bool, bool)> = view
        .crumbs
        .iter()
        .map(|crumb| (crumb.text.as_str(), crumb.opens, crumb.current))
        .collect();
    assert_eq!(
        crumbs,
        [
            ("Travel drive", true, false),
            ("Films", true, false),
            ("Noir", false, true)
        ]
    );
    assert_eq!(view.name, "Noir");
    assert_eq!(
        page.chosen("crumb-0", Duration::ZERO),
        Some(FilesIntent::OpenSource(DRIVE))
    );
    assert_eq!(
        page.chosen("crumb-1", Duration::ZERO),
        Some(FilesIntent::OpenFolder(path("Films")))
    );
    assert_eq!(page.chosen("crumb-2", Duration::ZERO), None);
    // Slint opens the tab by itself.
    assert_eq!(page.chosen("crumb-files", Duration::ZERO), None);
}

#[test]
fn a_deep_breadcrumb_leaves_the_middle_out() {
    let crumbs = |folder: &str| {
        let mut page = FolderPage::new(DRIVE, Some(path(folder)), 4, Duration::ZERO);
        assert!(page.files(&files(1, &[DRIVE], &[])));
        let view = show(&mut page);
        let crumbs = view.crumbs.iter();
        let crumbs = crumbs.map(|crumb| (crumb.text.clone(), crumb.opens));
        (crumbs.collect::<Vec<_>>(), page)
    };
    // As many folders as are shown: none is left out.
    let (three, _) = crumbs("a/b/c");
    let three: Vec<&str> = three.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(three, ["Travel drive", "a", "b", "c"]);
    let (deep, mut page) = crumbs("a/b/c/d/e");
    let deep: Vec<(&str, bool)> = deep
        .iter()
        .map(|(text, opens)| (text.as_str(), *opens))
        .collect();
    assert_eq!(
        deep,
        [
            ("Travel drive", true),
            ("…", false),
            ("d", true),
            ("e", false)
        ]
    );
    assert_eq!(page.chosen("crumb-1", Duration::ZERO), None);
    // What is left out is not where the page is.
    let view = show(&mut page);
    let current: Vec<bool> = view.crumbs.iter().map(|crumb| crumb.current).collect();
    assert_eq!(current, [false, false, false, true]);
    assert_eq!(
        page.chosen("crumb-2", Duration::ZERO),
        Some(FilesIntent::OpenFolder(path("a/b/c/d")))
    );
}

#[test]
fn what_is_chosen_is_what_is_shown() {
    let mut tab = FilesPage::new(1);
    assert!(tab.data(files(1, &[DRIVE, FILMS], &["Noir/Art"])));
    assert_eq!(tab.chosen("sources/1"), None);
    shown(&mut tab);
    assert_eq!(tab.chosen("add-files"), Some(FilesIntent::AddFiles));
    assert_eq!(
        tab.chosen("sources/1"),
        Some(FilesIntent::OpenSource(FILMS))
    );
    assert_eq!(
        tab.chosen("favourites/0"),
        Some(FilesIntent::OpenFolder(path("Noir/Art")))
    );
    assert_eq!(tab.chosen("sources/2"), None);
    assert_eq!(shown(&mut tab).favourites[0].name, "Art");

    let mut page = noir();
    assert!(page.data(data(4, &[(7, "Ember", None)], &[("Noir/b.mkv", 5)])));
    assert!(page.listing(listing(4, &["Noir/zoo", "Noir/Art"])));
    show(&mut page);
    assert_eq!(
        page.chosen("folders/1", Duration::ZERO),
        Some(FilesIntent::OpenFolder(path("Noir/zoo")))
    );
    // Playing comes with the player.
    assert_eq!(page.chosen("titles/0", Duration::ZERO), None);
    assert_eq!(page.chosen("videos/0", Duration::ZERO), None);
    assert_eq!(page.chosen("try-again", Duration::ZERO), None);
}

#[test]
fn the_count_of_sources_has_words() {
    let mut page = FilesPage::new(1);
    let view = shown(&mut page);
    assert_eq!((view.count.as_str(), view.no_sources), ("", false));
    for (visit, sources, count, none) in [
        (2, &[][..], "No sources", true),
        (3, &[DRIVE][..], "1 source", false),
        (4, &[DRIVE, FILMS][..], "2 sources", false),
    ] {
        page.visit(visit);
        assert!(page.data(files(visit, sources, &[])));
        let view = shown(&mut page);
        assert_eq!((view.count.as_str(), view.no_sources), (count, none));
    }
}

#[test]
fn focus_stays_on_the_entry_when_one_before_it_goes() {
    let strings = Strings::english();
    let mut page = FilesPage::new(1);
    assert!(page.data(files(1, &[DRIVE, FILMS, HOME], &["a", "b"])));
    page.show(&strings, None);
    assert!(page.data(files(1, &[FILMS, HOME], &["a", "b"])));
    let (view, move_) = page.show(&strings, Some("sources/2"));
    assert_eq!(move_, moved("sources/2", "sources/1"));
    assert_eq!(view.sources[1].id, HOME);
    assert!(page.data(files(1, &[FILMS, HOME], &["b"])));
    assert_eq!(
        page.show(&strings, Some("favourites/1")).1,
        moved("favourites/1", "favourites/0")
    );
    // One that comes before it moves it on.
    assert!(page.data(files(1, &[DRIVE, FILMS, HOME], &["b"])));
    assert_eq!(
        page.show(&strings, Some("sources/0")).1,
        moved("sources/0", "sources/1")
    );
    // Nothing that the page knows has the focus.
    assert_eq!(page.show(&strings, Some("tab-files")).1, None);
    assert_eq!(page.show(&strings, None).1, None);

    let mut folder = noir();
    assert!(folder.data(data(
        4,
        &[(7, "Ember", None), (3, "Atlas", None)],
        &[("Noir/b.mkv", 5)]
    )));
    folder.show(&strings, None);
    assert!(folder.data(data(
        4,
        &[(3, "Atlas", None)],
        &[("Noir/a.mkv", 9), ("Noir/b.mkv", 5)]
    )));
    assert_eq!(
        folder.show(&strings, Some("videos/0")).1,
        moved("videos/0", "videos/1")
    );
}

#[test]
fn focus_stays_on_a_title_and_a_folder_when_one_comes_before() {
    let strings = Strings::english();
    let mut page = noir();
    assert!(page.data(data(4, &[(7, "Ember", None)], &[])));
    page.show(&strings, None);
    assert!(page.data(data(4, &[(3, "Atlas", None), (7, "Ember", None)], &[])));
    assert_eq!(
        page.show(&strings, Some("titles/0")).1,
        moved("titles/0", "titles/1")
    );
    assert!(page.listing(listing(4, &["Noir/zoo"])));
    page.show(&strings, Some("titles/1"));
    assert!(page.listing(listing(4, &["Noir/zoo", "Noir/Art"])));
    assert_eq!(
        page.show(&strings, Some("folders/0")).1,
        moved("folders/0", "folders/1")
    );
}

#[test]
fn focus_goes_to_the_neighbour() {
    let strings = Strings::english();
    let mut page = FilesPage::new(1);
    let mut to = |sources: &[SourceId], favourites: &[&str], focused: &str| {
        assert!(page.data(files(1, &[DRIVE, FILMS, HOME], &["a", "b"])));
        page.show(&strings, None);
        assert!(page.data(files(1, sources, favourites)));
        page.show(&strings, Some(focused)).1
    };
    // The next one takes its place and its name: the focus stays where it is.
    assert_eq!(to(&[DRIVE, HOME], &["a", "b"], "sources/1"), None);
    // The next one, which also moves.
    assert_eq!(
        to(&[HOME], &["a", "b"], "sources/1"),
        moved("sources/1", "sources/0")
    );
    // There is none after it in the row: the next row.
    assert_eq!(
        to(&[DRIVE, FILMS], &["a", "b"], "sources/2"),
        moved("sources/2", "favourites/0")
    );
    // Nothing after it: the one before.
    assert_eq!(
        to(&[DRIVE, FILMS, HOME], &["a"], "favourites/1"),
        moved("favourites/1", "favourites/0")
    );
    assert_eq!(
        to(&[DRIVE], &[], "favourites/1"),
        moved("favourites/1", "sources/0")
    );
    // Nothing is left of what was there.
    assert_eq!(to(&[], &[], "sources/1"), moved("sources/1", "add-files"));
}

#[test]
fn names_that_look_like_markup_are_shown_as_they_are() {
    let mut page = FilesPage::new(1);
    let mut answer = files(1, &[DRIVE], &["<i>x & {y}"]);
    answer.sources[0].name = "<b>bold</b>\nsecond $line".to_owned();
    assert!(page.data(answer.clone()));
    let view = shown(&mut page);
    assert_eq!(view.sources[0].name, "<b>bold</b> second $line");
    assert_eq!(view.favourites[0].name, "<i>x & {y}");

    let mut folder = FolderPage::new(DRIVE, Some(path("**x**\t[y](z)")), 4, Duration::ZERO);
    assert!(folder.files(&answer));
    assert!(folder.data(data(
        4,
        &[(7, "<u>t</u>\u{2028}u", None)],
        &[("**x**\t[y](z)/&amp;.mkv", 5)],
    )));
    assert!(folder.listing(listing(4, &["**x**\t[y](z)/{ $name }"])));
    let view = show(&mut folder);
    assert_eq!(view.name, "**x** [y](z)");
    assert_eq!(view.crumbs[0].text, "<b>bold</b> second $line");
    assert_eq!(folders(&view), ["{ $name }"]);
    assert_eq!(title_texts(&view), [("<u>t</u> u", "")]);
    assert_eq!(video_names(&view), ["&amp;.mkv"]);
    // A sentence takes a name as it is too, cut when it is endless.
    assert!(folder.states(&state(1, DRIVE, SourceState::Away), Duration::ZERO));
    assert_eq!(
        note(&show(&mut folder)).0,
        "<b>bold</b> second $line isn’t connected"
    );
    let mut long = files(2, &[DRIVE], &[]);
    long.sources[0].name = "n".repeat(100);
    assert!(folder.files(&long));
    let title = note(&show(&mut folder)).0.to_owned();
    assert_eq!(title, format!("{}… isn’t connected", "n".repeat(79)));
}

#[test]
fn what_is_asked_for_says_no_path() {
    let shown = format!(
        "{:?}",
        [
            FilesIntent::AddFiles,
            FilesIntent::OpenSource(FILMS),
            FilesIntent::OpenFolder(path("secret")),
            FilesIntent::Favourite(path("secret"), true),
            FilesIntent::TryAgain(HOME),
            FilesIntent::RemoveSource(DRIVE),
        ]
    );
    assert_eq!(
        shown,
        "[AddFiles, OpenSource(SourceId(3)), OpenFolder(SourceId(7), ..), Favourite(SourceId(7), true, ..), \
         TryAgain(SourceId(5)), RemoveSource(SourceId(7))]"
    );
}

#[test]
fn a_video_of_another_folder_is_not_listed() {
    let mut page = noir();
    let videos = [("a.mkv", 7), ("Art/c.mkv", 3), ("Noir/b.mkv", 5)];
    page.data(data(4, &[], &videos));
    page.listing(listing(4, &[]));
    let view = show(&mut page);
    let names: Vec<&str> = view
        .videos
        .iter()
        .map(|video| video.name.as_str())
        .collect();
    assert_eq!(names, ["b.mkv"]);
}

#[test]
fn a_library_without_the_source_leaves_its_name() {
    let mut page = noir();
    let name = page.source_name().to_owned();
    assert!(page.files(&files(2, &[FILMS], &[])));
    assert_eq!(page.source_name(), name);
    assert!(!name.is_empty());
}

#[test]
fn one_kind_of_content_is_no_empty_folder() {
    let kinds = [
        (data(4, &[], &[]), listing(4, &["Noir/Art"])),
        (data(4, &[(7, "Ember", None)], &[]), listing(4, &[])),
        (data(4, &[], &[("Noir/b.mkv", 5)]), listing(4, &[])),
    ];
    for (data, listing) in kinds {
        let mut page = noir();
        assert!(page.data(data));
        assert!(page.listing(listing));
        assert!(show(&mut page).note.is_none());
    }
}

const NO_ANSWER: (&str, &str, bool, bool) = (
    "No answer from the disk",
    "Koma could not read this folder. Go back and open it again to try once more.",
    false,
    false,
);

#[test]
fn a_listing_that_never_comes_ends_the_wait() {
    let at = Duration::from_millis;
    let strings = Strings::english();
    let mut page = FolderPage::new(DRIVE, Some(path("Noir")), 4, at(500));
    assert!(page.data(data(4, &[], &[])));
    assert_eq!(page.next_wake(), Some(at(10_500)));
    assert_eq!(page.due(at(10_499), &strings), None);
    assert_eq!(note(&show(&mut page)), ("", "Looking…", false, false));
    assert_eq!(page.next_wake(), Some(at(10_500)));
    // There is no toast: the page itself says it.
    assert_eq!(page.due(at(10_500), &strings), None);
    assert_eq!(note(&show(&mut page)), NO_ANSWER);
    assert_eq!(page.next_wake(), None);
    // Asking again waits anew.
    page.visit(6, at(20_000));
    assert_eq!(note(&show(&mut page)), ("", "Looking…", false, false));
    assert_eq!(page.next_wake(), Some(at(30_000)));
    assert_eq!(page.due(at(30_000), &strings), None);
    assert_eq!(note(&show(&mut page)), NO_ANSWER);
    // A list that is late takes the place of the note.
    assert!(page.listing(listing(6, &[])));
    assert_eq!(note(&show(&mut page)).0, "Empty folder");
    assert!(page.listing(listing(6, &["Noir/Art"])));
    let view = show(&mut page);
    assert!(view.note.is_none());
    assert_eq!(folders(&view), ["Art"]);
}

#[test]
fn a_listing_in_time_leaves_nothing_to_wait_for() {
    let mut page = noir();
    assert_eq!(page.next_wake(), Some(Duration::from_secs(10)));
    assert!(page.listing(listing(4, &[])));
    assert_eq!(page.next_wake(), None);
    let later = Duration::from_mins(1);
    assert_eq!(page.due(later, &Strings::english()), None);
    // Without the library's answer the page still looks.
    assert_eq!(note(&show(&mut page)), ("", "Looking…", false, false));
    // What the library knows is shown, not the note.
    let mut page = noir();
    assert!(page.data(data(4, &[(7, "Ember", None)], &[])));
    assert_eq!(page.due(later, &Strings::english()), None);
    assert!(show(&mut page).note.is_none());
}

#[test]
fn a_drive_that_comes_back_is_waited_for_anew() {
    let at = Duration::from_millis;
    let strings = Strings::english();
    let looking = ("", "Looking…", false, false);
    for gone in [SourceState::Away, SourceState::Empty] {
        let mut page = FolderPage::new(DRIVE, None, 4, at(0));
        assert!(page.files(&files(1, &[DRIVE], &[])));
        assert!(page.data(data(4, &[], &[])));
        assert!(page.states(&state(5, DRIVE, gone), at(0)));
        assert_eq!(page.due(at(10_000), &strings), None);
        show(&mut page);
        assert!(page.chosen("try-again", at(60_000)).is_some());
        // Not newer, so the drive is not back.
        assert!(!page.states(&state(4, DRIVE, SourceState::Connected), at(60_500)));
        assert_eq!(page.next_wake(), Some(at(63_000)));
        assert!(page.states(&state(6, DRIVE, SourceState::Connected), at(61_000)));
        assert_eq!(page.due(at(63_000), &strings), None);
        assert_eq!(note(&show(&mut page)), looking);
        // A scan is no new return.
        let scan = states(7, &[(DRIVE, SourceState::Connected, ScanNow::Runs, false)]);
        assert!(page.states(&scan, at(66_000)));
        assert_eq!(page.next_wake(), Some(at(71_000)));
        assert_eq!(page.due(at(70_999), &strings), None);
        assert_eq!(note(&show(&mut page)), looking);
        assert_eq!(page.due(at(71_000), &strings), None);
        assert_eq!(note(&show(&mut page)), NO_ANSWER);
        assert_eq!(page.due(at(71_001), &strings), None);
        assert_eq!(note(&show(&mut page)), NO_ANSWER);
        assert_eq!(page.next_wake(), None);
    }
    // Gone in another way is still gone; a listing that comes after the return shows the folders.
    let mut page = FolderPage::new(DRIVE, None, 4, at(0));
    assert!(page.states(&state(1, DRIVE, SourceState::Away), at(0)));
    assert!(page.states(&state(2, DRIVE, SourceState::Empty), at(5000)));
    assert_eq!(page.next_wake(), Some(at(10_000)));
    assert!(page.states(&state(3, DRIVE, SourceState::Checking), at(61_000)));
    assert!(page.states(&state(4, DRIVE, SourceState::Connected), at(64_000)));
    assert_eq!(page.next_wake(), Some(at(71_000)));
    assert!(page.listing(listing(4, &["Shows"])));
    assert_eq!(folders(&show(&mut page)), ["Shows"]);
    assert_eq!(page.next_wake(), None);
}

#[test]
fn the_earlier_wait_wakes_first() {
    let at = Duration::from_millis;
    let strings = Strings::english();
    let mut page = noir();
    assert!(page.states(&state(2, DRIVE, SourceState::Away), Duration::ZERO));
    show(&mut page);
    assert!(page.chosen("try-again", at(500)).is_some());
    assert_eq!(page.next_wake(), Some(at(3500)));
    assert!(page.due(at(3500), &strings).is_some());
    assert_eq!(page.next_wake(), Some(at(10_000)));
    assert!(page.chosen("try-again", at(8000)).is_some());
    assert_eq!(page.next_wake(), Some(at(10_000)));
    assert_eq!(page.due(at(10_000), &strings), None);
    assert_eq!(page.next_wake(), Some(at(11_000)));
    assert!(page.due(at(11_000), &strings).is_some());
    assert_eq!(page.next_wake(), None);
}

#[test]
fn a_state_alone_leaves_the_lists_as_they_are() {
    let mut page = noir();
    assert!(page.data(data(4, &[(7, "Ember", None)], &[("Noir/b.mkv", 5)])));
    assert!(page.listing(listing(4, &["Noir/Art"])));
    let before = show(&mut page);
    assert!(page.states(&state(2, DRIVE, SourceState::Connected), Duration::ZERO));
    assert!(page.files(&files(2, &[DRIVE], &["Noir"])));
    let after = show(&mut page);
    assert!(Rc::ptr_eq(&before.folders, &after.folders));
    assert!(before.title_cells == after.title_cells && after.titles_count == 1);
    assert!(Rc::ptr_eq(&before.videos, &after.videos));
    assert!(page.data(data(4, &[(3, "Atlas", None)], &[])));
    assert_eq!(title_texts(&show(&mut page)), [("Atlas", "")]);
    assert!(page.listing(listing(4, &["Noir/zoo"])));
    assert_eq!(folders(&show(&mut page)), ["zoo"]);
}

#[test]
fn folders_and_videos_are_sorted_without_regard_to_capitals() {
    let mut page = noir();
    assert!(page.data(data(
        4,
        &[],
        &[
            ("Noir/b.mkv", 7),
            ("Noir/a.mkv", 3),
            ("Noir/C.mkv", 5),
            ("Noir/A.mkv", 9),
        ],
    )));
    assert!(page.listing(listing(4, &["Noir/y", "Noir/x", "Noir/Z", "Noir/X"])));
    let view = show(&mut page);
    assert_eq!(video_names(&view), ["A.mkv", "a.mkv", "b.mkv", "C.mkv"]);
    assert_eq!(folders(&view), ["X", "x", "y", "Z"]);
}

#[test]
fn the_focus_starts_on_the_first_entry() {
    let mut page = noir();
    assert_eq!(show(&mut page).start, "crumb-files");
    assert!(page.data(data(4, &[], &[("Noir/b.mkv", 5)])));
    assert_eq!(show(&mut page).start, "videos/0");
    assert!(page.data(data(4, &[(7, "Ember", None)], &[("Noir/b.mkv", 5)])));
    assert_eq!(show(&mut page).start, "titles/0");
    assert!(page.listing(listing(4, &["Noir/Art"])));
    assert_eq!(show(&mut page).start, "folders/0");
    assert!(page.states(&state(2, DRIVE, SourceState::Away), Duration::ZERO));
    assert_eq!(show(&mut page).start, "try-again");
}

#[test]
fn lists_that_arrive_take_the_focus_the_page_placed() {
    let strings = Strings::english();
    let to = |page: &mut FolderPage, focused: &str| page.show(&strings, Some(focused)).1;
    let film = [(7, "Ember", None)];

    let mut page = noir();
    assert_eq!(page.show(&strings, None).1, None);
    assert_eq!(to(&mut page, "crumb-files"), None);
    assert!(page.data(data(4, &film, &[])));
    assert_eq!(
        to(&mut page, "crumb-files"),
        moved("crumb-files", "titles/0")
    );
    // On a list, the focus stays with its entry.
    assert!(page.listing(listing(4, &["Noir/Art"])));
    assert_eq!(to(&mut page, "titles/0"), None);
    assert_eq!(to(&mut page, "crumb-files"), None);

    // The user moved it: it stays, also back where the page had put it.
    let mut page = noir();
    page.show(&strings, None);
    assert_eq!(to(&mut page, "favourite"), None);
    assert_eq!(to(&mut page, "crumb-files"), None);
    assert!(page.data(data(4, &film, &[])));
    assert_eq!(to(&mut page, "crumb-files"), None);

    // A button that stands in for the lists hands the focus on when they come back.
    let mut page = noir();
    assert!(page.data(data(4, &film, &[])));
    assert!(page.states(&state(2, DRIVE, SourceState::Away), Duration::ZERO));
    page.show(&strings, None);
    assert_eq!(to(&mut page, "try-again"), None);
    assert!(page.states(&state(3, DRIVE, SourceState::Connected), Duration::ZERO));
    assert_eq!(to(&mut page, "try-again"), moved("try-again", "titles/0"));

    // Before the focus arrives, the page changes its mind freely.
    let mut page = noir();
    page.show(&strings, None);
    assert!(page.states(&state(2, DRIVE, SourceState::Away), Duration::ZERO));
    page.show(&strings, None);
    assert!(page.states(&state(3, DRIVE, SourceState::Connected), Duration::ZERO));
    assert!(page.listing(listing(4, &["Noir/Art"])));
    assert_eq!(page.show(&strings, None).0.start, "folders/0");
    assert_eq!(to(&mut page, "folders/0"), None);
}

#[test]
fn a_folder_draws_the_cards_that_its_grid_shows() {
    let strings = Strings::english();
    let mut films = titles(&[
        (7, "Ember", Some(2018)),
        (3, "Atlas", None),
        (9, "Cove", Some(1999)),
    ]);
    films[1].card.poster = None;
    films[1].placeholder = Some([1, 2, 3]);
    let mut page = noir();
    assert!(page.wanted_titles().is_empty() && page.visible_titles().is_empty());
    assert!(page.data(FolderData {
        titles: films.clone(),
        ..data(4, &[], &[])
    }));
    // The count is that of the whole folder; no card is drawn before the grid says which are near.
    let view = page.show(&strings, None).0;
    assert_eq!((view.titles_count, view.start.as_str()), (3, "titles/0"));
    assert!(view.title_cells.is_empty());
    assert!(page.wanted_titles().is_empty() && page.visible_titles().is_empty());

    page.titles_visible(1, 3);
    let view = page.show(&strings, None).0;
    assert_eq!(cells(&view), [(1, "Atlas"), (2, "Cove")]);
    let [atlas, cove] = view.title_cells.as_slice() else {
        panic!("two cards");
    };
    assert!(atlas.loaded && atlas.line.is_empty() && atlas.picture.is_none());
    assert_eq!(atlas.placeholder, Some([1, 2, 3]));
    assert_eq!(
        (cove.line.as_str(), cove.state),
        ("1999", TitleState::Unwatched)
    );
    assert_eq!(cove.placeholder, None);
    assert_eq!(cove.description, description_card(&films[2].card, &strings));
    let poster = PictureRequest {
        key: "poster-9".to_owned(),
        item: ItemId(9),
        size: PictureSize::Grid,
    };
    assert_eq!(cove.picture.as_ref(), Some(&poster));
    assert_eq!(page.visible_titles(), [ItemId(3), ItemId(9)]);
    assert_eq!(page.wanted_titles(), [poster]);

    // A span past the end or the wrong way round is cut to the folder.
    page.titles_visible(2, 99);
    assert_eq!(cells(&page.show(&strings, None).0), [(2, "Cove")]);
    page.titles_visible(5, 1);
    assert!(page.show(&strings, None).0.title_cells.is_empty());
    assert!(page.visible_titles().is_empty());
}

#[test]
fn a_grid_that_went_away_says_its_span_anew() {
    let strings = Strings::english();
    let mut page = noir();
    assert!(page.data(data(4, &[(7, "Ember", None), (3, "Atlas", None)], &[])));
    page.titles_visible(1, 2);
    assert_eq!(cells(&page.show(&strings, None).0), [(1, "Atlas")]);
    // While the drive is away there is no grid.
    assert!(page.states(&state(2, DRIVE, SourceState::Away), Duration::ZERO));
    let view = page.show(&strings, None).0;
    assert!(view.titles_count == 0 && view.title_cells.is_empty());
    assert!(page.visible_titles().is_empty() && page.wanted_titles().is_empty());
    // The new grid has not reported yet: the cards of the old span would lie in the wrong places.
    assert!(page.states(&state(3, DRIVE, SourceState::Connected), Duration::ZERO));
    let view = page.show(&strings, None).0;
    assert_eq!(view.titles_count, 2);
    assert!(view.title_cells.is_empty());
}
