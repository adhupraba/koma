//! The Files and folder pages in the window.

use super::*;
use crate::data::{
    FilesData, FolderData, FolderListing, SourceKind, SourceTile, TitleData, VideoRow,
};
use crate::files::{FilesPage, FolderPage};
use koma_core::{
    Card, CardKind, ItemId, ItemState, Progress, ScanNow, SourceId, SourceNow, SourceState,
    SourcesNow, VPath,
};
use std::time::Duration;

const DRIVE: SourceId = SourceId(7);
const FILMS: SourceId = SourceId(3);

/// What was chosen on the pages: the scope and the element.
type Chosen = Rc<RefCell<Vec<(i32, String)>>>;

fn path(path: &str) -> VPath {
    VPath::new(DRIVE, path).unwrap()
}

fn sources(sources: &[(SourceId, &str)], favourites: &[&str]) -> FilesData {
    let tiles = sources.iter().map(|&(id, name)| SourceTile {
        id,
        kind: SourceKind::Local,
        name: name.to_owned(),
        items: 118,
    });
    FilesData {
        visit: 1,
        sources: tiles.collect(),
        favourites: favourites.iter().map(|favourite| path(favourite)).collect(),
    }
}

fn state(revision: u64, state: SourceState, hourly: bool) -> SourcesNow {
    SourcesNow {
        revision,
        sources: vec![SourceNow {
            id: DRIVE,
            state,
            scan: ScanNow::No,
            hourly,
        }],
    }
}

fn content(titles: &[&str], videos: usize) -> FolderData {
    let titles = (1..).zip(titles).map(|(item, title)| TitleData {
        card: Card {
            id: ItemId(item),
            kind: CardKind::Film,
            key: None,
            title: (*title).to_owned(),
            show_title: None,
            year: Some(2018),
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
    let videos = (0..videos).map(|index| VideoRow {
        path: path(&format!("Noir/clip {index:05}.mkv")),
        item: ItemId(100),
    });
    FolderData {
        visit: 1,
        folders: Vec::new(),
        titles: titles.collect(),
        videos: videos.collect(),
    }
}

fn folders(folders: &[&str]) -> FolderListing {
    FolderListing {
        visit: 1,
        folders: folders.iter().map(|folder| path(folder)).collect(),
    }
}

impl Stage {
    /// A window on the Files tab, and what is chosen there.
    fn files() -> (Self, Scope, Chosen) {
        let stage = Self::new();
        let chosen = Chosen::default();
        let log = chosen.clone();
        ui::FilesBridge::get(&stage.window)
            .on_chosen(move |scope, node| log.borrow_mut().push((scope, node.into())));
        stage
            .bridge
            .update(|shell, now| shell.open_tab(Tab::Files, now));
        stage.settle();
        let scope = stage.current();
        (stage, scope, chosen)
    }

    fn current(&self) -> Scope {
        let shell = self.bridge.0.shell.borrow();
        shell.pages().unwrap().current()
    }

    fn show_files(&self, scope: Scope, page: &mut FilesPage) {
        self.bridge.show_files(scope, page, &Strings::english());
        self.settle();
    }

    /// Opens the page of a folder above the Files page and shows it.
    fn folder(&self, page: &mut FolderPage) -> Scope {
        self.bridge
            .update(|shell, now| shell.open_page(Route::Folder("7/Noir".into()), now));
        // At once, so that the page has something to give the focus to.
        let scope = self.current();
        self.show_folder(scope, page);
        self.pass(400);
        self.settle();
        // The page has slid in: more of it may be near the visible part now.
        self.answer_spans(scope, page);
        scope
    }

    fn show_folder(&self, scope: Scope, page: &mut FolderPage) {
        self.draw_folder(scope, page);
        self.answer_spans(scope, page);
    }

    fn draw_folder(&self, scope: Scope, page: &mut FolderPage) {
        self.bridge
            .show_folder(scope, page, &Strings::english(), |_| None);
        self.settle();
    }

    /// Does what the owner does when the grid of films says which of them are near the visible part.
    fn answer_spans(&self, scope: Scope, page: &mut FolderPage) {
        let reports = self.spans.take();
        let last = reports.iter().rev().find(|(from, ..)| *from == scope.0);
        if let Some(&(_, first, end)) = last {
            let place = |place: i32| usize::try_from(place).unwrap();
            page.titles_visible(place(first), place(end));
            self.draw_folder(scope, page);
        }
    }

    /// The poster cards that the window holds for a folder page.
    fn title_cells(&self, scope: Scope) -> Vec<ui::TitleCardCell> {
        let model = ui::FilesBridge::get(&self.window).invoke_folder(scope.0);
        model.row_data(0).unwrap().title_cells.iter().collect()
    }

    /// The items of a list that have an element, in the window or not.
    fn built(&self, scope: Scope, list: &str) -> std::ops::Range<usize> {
        self.bridge.0.shell.borrow().with_elements(scope, list)
    }
}

/// The page of the folder "Noir" of a connected drive.
fn noir(data: FolderData, listing: &[&str]) -> FolderPage {
    let mut page = FolderPage::new(DRIVE, Some(path("Noir")), 1, Duration::ZERO);
    page.files(&sources(&[(DRIVE, "Travel drive")], &[]));
    page.states(&state(1, SourceState::Connected, false), Duration::ZERO);
    page.data(data);
    page.listing(folders(listing));
    page
}

#[test]
fn the_files_page_shows_tiles_that_are_chosen_by_key_and_pointer() {
    let (stage, scope, chosen) = Stage::files();
    let mut page = FilesPage::new(1);
    page.data(sources(
        &[(DRIVE, "Travel drive"), (FILMS, "Films")],
        &["Noir/Art"],
    ));
    page.states(&state(1, SourceState::Connected, false));
    stage.show_files(scope, &mut page);
    assert_eq!(
        stage.find("Travel drive").accessible_description().unwrap(),
        "118 videos"
    );
    assert_eq!(
        stage.find("Films").accessible_description().unwrap(),
        "Looking…"
    );
    assert!(stage.exists("2 sources") && stage.exists("Sources"));
    assert!(stage.exists("Favourite folders") && stage.exists("Art"));
    assert_eq!(stage.focused(), "add-files");
    stage.press(SlintKey::Return);
    stage.press(SlintKey::Tab);
    assert_eq!(stage.focused(), "sources/0");
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "sources/1");
    assert!(stage.ring());
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "favourites/0");
    stage.press(SlintKey::Return);
    stage.click("Travel drive");
    let chosen = chosen.take();
    let names: Vec<&str> = chosen.iter().map(|(_, node)| node.as_str()).collect();
    assert_eq!(names, ["add-files", "favourites/0", "sources/0"]);
    assert!(chosen.iter().all(|(from, _)| *from == scope.0));
}

#[test]
fn a_new_state_changes_the_tile_and_moves_nothing() {
    let (stage, scope, _) = Stage::files();
    let mut page = FilesPage::new(1);
    page.data(sources(&[(DRIVE, "Travel drive"), (FILMS, "Films")], &[]));
    page.states(&state(1, SourceState::Connected, false));
    stage.show_files(scope, &mut page);
    let tile = stage.find("Travel drive");
    let place = tile.absolute_position();
    page.states(&state(2, SourceState::Away, false));
    stage.show_files(scope, &mut page);
    assert!(tile.is_valid(), "it is not created anew");
    assert_eq!(tile.accessible_description().unwrap(), "Not connected");
    assert_eq!(tile.absolute_position(), place);
}

#[test]
fn the_focus_moves_with_its_tile() {
    let (stage, scope, chosen) = Stage::files();
    let mut page = FilesPage::new(1);
    let both = [(DRIVE, "Travel drive"), (FILMS, "Films")];
    page.data(sources(&both, &[]));
    stage.show_files(scope, &mut page);
    stage.press(SlintKey::Tab);
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "sources/1");
    page.data(sources(&both[1..], &[]));
    stage.show_files(scope, &mut page);
    assert_eq!(stage.focused(), "sources/0");
    stage.press(SlintKey::Return);
    assert_eq!(chosen.take(), [(scope.0, "sources/0".to_owned())]);
    // Also while a folder page covers the Files page: coming back finds the same source.
    let mut folder = FolderPage::new(DRIVE, None, 1, Duration::ZERO);
    stage.folder(&mut folder);
    page.data(sources(&both, &[]));
    stage.show_files(scope, &mut page);
    stage.press(SlintKey::Escape);
    stage.pass(400);
    stage.settle();
    assert_eq!(stage.focused(), "sources/1");
}

#[test]
fn a_library_without_a_source_says_what_adding_one_does() {
    let (stage, scope, _) = Stage::files();
    let mut page = FilesPage::new(1);
    stage.show_files(scope, &mut page);
    assert!(stage.exists("Add files"));
    assert!(!stage.exists("No sources"));
    page.data(sources(&[], &[]));
    stage.show_files(scope, &mut page);
    assert!(stage.exists("No sources"));
    assert!(stage.exists("Add a folder. Koma finds the films and shows in it and brings their artwork and details here."));
    assert!(!stage.exists("Sources"));
}

#[test]
fn a_folder_page_lists_folders_titles_and_videos() {
    let (stage, _, chosen) = Stage::files();
    let mut page = noir(content(&["Ember"], 1), &["Noir/Art"]);
    let scope = stage.folder(&mut page);
    // The window is 600 high: what lies below it has no element that the tests find.
    for shown in ["NOIR", "Folders", "Films and shows"] {
        assert!(stage.exists(shown), "{shown}");
    }
    assert_eq!(
        stage.find("Art").accessible_description().unwrap(),
        "Folder"
    );
    assert_eq!(
        stage.find("Ember").accessible_description().unwrap(),
        "2018, Unwatched"
    );
    assert!(!stage.exists("Koma checks this folder every hour."));
    // The page opens on its first entry. From the favourite button down through all of it.
    assert_eq!(stage.focused(), "folders/0");
    for _ in 0..3 {
        stage.press(SlintKey::Backtab);
    }
    let mut seen = vec![stage.focused()];
    for _ in 0..5 {
        stage.press(SlintKey::Tab);
        seen.push(stage.focused());
    }
    assert_eq!(
        seen,
        [
            "favourite",
            "crumb-files",
            "crumb-0",
            "folders/0",
            "titles/0",
            "videos/0"
        ]
    );
    // The page has scrolled to the last one.
    stage.pass(500);
    stage.settle();
    assert!(stage.exists("Other videos"));
    assert_eq!(
        stage
            .find("clip 00000.mkv")
            .accessible_description()
            .unwrap(),
        "No clear title in the name"
    );
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focused(), "titles/0");
    // A card is chosen, although nothing comes of it until there is a detail page.
    stage.press(SlintKey::Return);
    stage.press(SlintKey::UpArrow);
    assert_eq!(stage.focused(), "folders/0");
    stage.pass(500);
    stage.settle();
    stage.click("Art");
    assert_eq!(
        chosen.take(),
        [
            (scope.0, "titles/0".to_owned()),
            (scope.0, "folders/0".to_owned())
        ]
    );
}

#[test]
fn a_page_of_which_nothing_is_known_yet_has_the_focus_and_keeps_it() {
    let (stage, _, _) = Stage::files();
    let mut page = FolderPage::new(DRIVE, Some(path("Noir")), 1, Duration::ZERO);
    let scope = stage.folder(&mut page);
    assert!(stage.exists("Looking…"));
    assert_eq!(stage.focused(), "crumb-files");
    // The user moved it away and back: it is theirs now.
    stage.press(SlintKey::Tab);
    stage.show_folder(scope, &mut page);
    stage.press(SlintKey::Backtab);
    assert_eq!(stage.focused(), "crumb-files");
    page.data(content(&["Ember"], 0));
    stage.show_folder(scope, &mut page);
    assert_eq!(stage.focused(), "crumb-files");
    assert!(!stage.exists("Looking…"));
}

#[test]
fn lists_that_arrive_take_the_focus_from_where_the_page_put_it() {
    let (stage, _, chosen) = Stage::files();
    let mut page = FolderPage::new(DRIVE, Some(path("Noir")), 1, Duration::ZERO);
    let scope = stage.folder(&mut page);
    assert_eq!(stage.focused(), "crumb-files");
    page.data(content(&["Ember"], 1));
    stage.show_folder(scope, &mut page);
    assert_eq!(stage.focused(), "titles/0");
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "videos/0");
    assert!(chosen.take().is_empty());
}

#[test]
fn a_page_that_opens_on_a_drive_that_is_away_starts_on_try_again() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&["Ember"], 0), &["Noir/Art"]);
    page.states(&state(2, SourceState::Away, false), Duration::ZERO);
    let scope = stage.folder(&mut page);
    assert_eq!(stage.focused(), "try-again");
    page.states(&state(3, SourceState::Connected, false), Duration::ZERO);
    stage.show_folder(scope, &mut page);
    assert_eq!(stage.focused(), "folders/0");
}

#[test]
fn coming_back_to_a_page_finds_the_focus_where_it_was() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&["Ember"], 1), &["Noir/Art"]);
    let scope = stage.folder(&mut page);
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "titles/0");
    stage
        .bridge
        .update(|shell, now| shell.open_page(Route::Folder("7/".into()), now));
    let mut above = FolderPage::new(DRIVE, None, 1, Duration::ZERO);
    stage.show_folder(stage.current(), &mut above);
    stage.pass(400);
    stage.settle();
    assert_eq!(stage.focused(), "crumb-files");
    stage.press(SlintKey::Escape);
    // A new state while the page is coming back asks for its first entry, which must not win.
    stage.show_folder(scope, &mut page);
    stage.pass(400);
    stage.settle();
    assert_eq!(stage.focused(), "titles/0");
}

#[test]
fn a_state_alone_leaves_the_rows_of_the_window() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&["Ember"], 1), &["Noir/Art"]);
    let scope = stage.folder(&mut page);
    let window = ui::FilesBridge::get(&stage.window);
    let rows = || window.invoke_folder(scope.0).row_data(0).unwrap();
    let before = rows();
    page.states(&state(2, SourceState::Connected, true), Duration::ZERO);
    stage.show_folder(scope, &mut page);
    assert!(rows().hourly);
    assert!(rows().videos == before.videos && rows().title_cells == before.title_cells);
    assert_eq!(rows().titles_count, 1);
}

#[test]
fn a_list_is_made_into_rows_once() {
    let made = std::cell::Cell::new(0);
    let row = |number: &i32| {
        made.set(made.get() + 1);
        *number
    };
    let list = Rc::new(vec![7, 3]);
    let mut from = None;
    let first = super::super::files::rows(list.clone(), &mut from, &ModelRc::default(), row);
    let second = super::super::files::rows(list, &mut from, &first, row);
    assert_eq!(made.get(), 2);
    assert!(second == first);
    let third = super::super::files::rows(Rc::new(vec![5]), &mut from, &second, row);
    assert_eq!(made.get(), 3);
    assert_eq!(third.iter().collect::<Vec<_>>(), [5]);
}

#[test]
fn the_note_of_a_folder_is_placed_as_the_mock_up_has_it() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&[], 0), &[]);
    page.states(&state(2, SourceState::Away, false), Duration::ZERO);
    stage.folder(&mut page);
    let top = |label: &str| stage.find(label).absolute_position().y;
    let title = top("Travel drive isn’t connected");
    let body = top(
        "Connect the drive to this computer, then try again. Its films stay in your library while it’s away.",
    );
    let buttons = top("Try again");
    assert!((body - title - 44.0).abs() < 0.5, "{}", body - title);
    assert!((buttons - body - 72.0).abs() < 0.5, "{}", buttons - body);
}

#[test]
fn the_breadcrumb_and_the_star_work() {
    let (stage, _, chosen) = Stage::files();
    let mut page = noir(content(&["Ember"], 0), &[]);
    let scope = stage.folder(&mut page);
    let crumb = stage.find("Travel drive");
    stage.click("Travel drive");
    stage.click("Add to favourites");
    assert_eq!(
        chosen.take(),
        [
            (scope.0, "crumb-0".to_owned()),
            (scope.0, "favourite".to_owned())
        ]
    );
    page.files(&sources(&[(DRIVE, "Travel drive")], &["Noir"]));
    stage.show_folder(scope, &mut page);
    assert!(stage.exists("Remove from favourites"));
    page.states(&state(2, SourceState::Connected, true), Duration::ZERO);
    stage.show_folder(scope, &mut page);
    assert!(stage.exists("Koma checks this folder every hour."));
    // A click that is under way would be lost if the entry were built anew.
    assert!(crumb.is_valid());
    // "Files" goes to the tab's first page without asking anyone.
    stage.click("Files");
    stage.pass(400);
    stage.settle();
    assert!(chosen.take().is_empty());
    assert!(stage.current() != scope);
    let shell = stage.bridge.0.shell.borrow();
    assert!(shell.pages().unwrap().at_first_page());
    assert_eq!(shell.pages().unwrap().tab(), Tab::Files);
}

#[test]
fn a_drive_that_is_away_offers_two_buttons() {
    let (stage, _, chosen) = Stage::files();
    let mut page = noir(content(&["Ember"], 1), &["Noir/Art"]);
    let scope = stage.folder(&mut page);
    page.states(&state(2, SourceState::Away, false), Duration::ZERO);
    stage.show_folder(scope, &mut page);
    assert!(stage.exists("Travel drive isn’t connected"));
    assert!(!stage.exists("Ember") && !stage.exists("Art"));
    stage.click("Try again");
    stage.click("Remove source");
    assert_eq!(
        chosen.take(),
        [
            (scope.0, "try-again".to_owned()),
            (scope.0, "remove".to_owned())
        ]
    );
    page.states(&state(3, SourceState::Connected, false), Duration::ZERO);
    stage.show_folder(scope, &mut page);
    assert!(!stage.exists("Try again"));
    assert!(stage.exists("Ember"));
    // The lists went while the focus was on a folder: it went to the entry before, and stays there.
    assert_eq!(stage.focused(), "crumb-0");
}

#[test]
fn an_empty_folder_shows_its_glyph_and_words() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&[], 0), &[]);
    stage.folder(&mut page);
    assert_eq!(stage.focused(), "crumb-files");
    assert!(stage.exists("Empty folder"));
    assert!(stage.exists("Videos you put in this folder appear here after the next scan."));
    assert!(!stage.exists("Try again") && !stage.exists("Folders"));
}

#[test]
fn a_folder_with_ten_thousand_videos_makes_few_rows() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&[], 10_000), &[]);
    let scope = stage.folder(&mut page);
    let first = stage.built(scope, "videos");
    assert_eq!(first.start, 0);
    assert!((5..20).contains(&first.end), "{first:?}");
    assert!(stage.exists("clip 00000.mkv"));
    // Scrolled far down, other rows have taken their place. The page has slid in by then: without frames, its way
    // starts when its place is asked for first, which a wheel is.
    stage.wheel(480.0, 400.0, 0.0);
    stage.wheel(480.0, 400.0, -6400.0);
    let then = stage.built(scope, "videos");
    assert!(then.start > 80 && then.len() < 20, "{then:?}");
    assert!(stage.exists("clip 00100.mkv"));
    assert!(!stage.exists("clip 00000.mkv"));
}

#[test]
fn ten_thousand_folders_make_few_tiles() {
    let (stage, _, _) = Stage::files();
    let names: Vec<String> = (0..10_000)
        .map(|index| format!("Noir/{index:05}"))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut page = noir(content(&[], 0), &names);
    let scope = stage.folder(&mut page);
    let tiles = stage.built(scope, "folders");
    assert_eq!(tiles.start, 0);
    assert!((8..40).contains(&tiles.end), "{tiles:?}");
}

#[test]
fn names_reach_the_elements_as_they_are() {
    let (stage, scope, _) = Stage::files();
    let mut page = FilesPage::new(1);
    page.data(sources(&[(DRIVE, "<b>bold</b>")], &["**x** [y](z)"]));
    stage.show_files(scope, &mut page);
    assert!(stage.exists("<b>bold</b>"));
    assert!(stage.exists("**x** [y](z)"));
}

// An answer can arrive while the app is closing.
#[test]
fn a_page_can_be_shown_after_the_window_is_gone() {
    let (stage, scope, _) = Stage::files();
    let bridge = stage.bridge.clone();
    stage.window.hide().unwrap();
    drop(stage);
    let strings = Strings::english();
    bridge.show_files(scope, &mut FilesPage::new(1), &strings);
    let mut folder = noir(content(&["Ember"], 0), &[]);
    bridge.show_folder(scope, &mut folder, &strings, |_| None);
}

#[test]
fn the_state_of_a_page_that_is_gone_is_dropped() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&["Ember"], 0), &[]);
    let scope = stage.folder(&mut page);
    let bridge = ui::FilesBridge::get(&stage.window);
    assert_eq!(bridge.invoke_folder(scope.0).row_count(), 1);
    // Shown again, the page keeps its row.
    stage.show_folder(scope, &mut page);
    assert_eq!(bridge.invoke_folder(scope.0).row_count(), 1);
    stage.press(SlintKey::Escape);
    stage.pass(400);
    stage.settle();
    assert_eq!(bridge.invoke_folder(scope.0).row_count(), 0);
}

/// A picture that is told apart from others by its width.
fn picture(width: u32) -> slint::Image {
    slint::Image::from_rgba8(SharedPixelBuffer::new(width, 1))
}

#[test]
fn the_films_of_a_folder_are_poster_cards_in_a_grid() {
    let (stage, _, chosen) = Stage::files();
    let mut page = noir(content(&["Ember", "Atlas", "Cove"], 1), &[]);
    let scope = stage.folder(&mut page);
    let card = stage.find("Ember");
    assert_eq!(card.accessible_role(), Some(AccessibleRole::Button));
    assert_eq!(card.accessible_description().unwrap(), "2018, Unwatched");
    assert_eq!((card.size().width, card.size().height), (168.0, 315.0));
    let (first, second) = (
        card.absolute_position(),
        stage.find("Atlas").absolute_position(),
    );
    assert_eq!((second.x - first.x, second.y - first.y), (192.0, 0.0));
    assert_eq!(stage.focused(), "titles/0");
    stage.press(SlintKey::RightArrow);
    assert_eq!(stage.focused(), "titles/1");
    stage.press(SlintKey::Return);
    stage.click("Cove");
    assert_eq!(
        chosen.take(),
        [
            (scope.0, "titles/1".to_owned()),
            (scope.0, "titles/2".to_owned())
        ]
    );
    stage.press(SlintKey::DownArrow);
    assert_eq!(stage.focused(), "videos/0");
}

#[test]
fn the_grid_of_a_folder_says_its_span_without_a_scroll() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&["Ember"], 0), &[]);
    stage
        .bridge
        .update(|shell, now| shell.open_page(Route::Folder("7/Noir".into()), now));
    let scope = stage.current();
    stage.draw_folder(scope, &mut page);
    stage.pass(400);
    stage.settle();
    let reports = stage.spans.take();
    assert_eq!(reports.last(), Some(&(scope.0, 0, 1)), "{reports:?}");
}

#[test]
fn a_folder_with_ten_thousand_films_makes_few_cards() {
    let (stage, _, _) = Stage::files();
    let names: Vec<String> = (0..10_000)
        .map(|index| format!("Film {index:05}"))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut page = noir(content(&names, 0), &[]);
    let scope = stage.folder(&mut page);
    let first = stage.built(scope, "titles");
    assert_eq!(first.start, 0);
    assert!((4..40).contains(&first.end), "{first:?}");
    assert_eq!(stage.title_cells(scope).len(), first.end);
    assert!(stage.exists("Film 00000"));
    stage.wheel(480.0, 400.0, 0.0);
    stage.wheel(480.0, 400.0, -6400.0);
    stage.answer_spans(scope, &mut page);
    let then = stage.built(scope, "titles");
    assert!(then.start > 40 && then.len() < 40, "{then:?}");
    let cells = stage.title_cells(scope);
    assert_eq!(cells.len(), then.len());
    assert_eq!(cells[0].title, format!("Film {:05}", then.start).as_str());
}

#[test]
fn pictures_reach_the_cards_of_a_folder_and_go_with_it() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&["Ember", "Atlas"], 0), &[]);
    let scope = stage.folder(&mut page);
    let widths = || -> Vec<u32> {
        let cells = stage.title_cells(scope);
        cells.iter().map(|cell| cell.source.size().width).collect()
    };
    assert_eq!(widths(), [0, 0]);
    // A picture that is loaded already is in the card at once.
    stage
        .bridge
        .show_folder(scope, &mut page, &Strings::english(), |request| {
            (request.item == ItemId(2)).then(|| picture(3))
        });
    assert_eq!(widths(), [0, 3]);
    // One that arrives later goes to the card that asked for it.
    let wanted = page.wanted_titles();
    stage
        .bridge
        .apply_pictures(&[(wanted[0].clone(), picture(5))]);
    assert_eq!(widths(), [5, 3]);
    // The window keeps nothing of the page. The page here is still shown, and its elements hold the old model; a page
    // that has gone has no elements any more.
    stage.bridge.clear_pictures(scope, None);
    assert!(!stage.bridge.0.folders.borrow().contains_key(&scope.0));
}

#[test]
fn a_grid_that_comes_back_or_grows_has_its_cards_again() {
    let (stage, _, _) = Stage::files();
    let mut page = noir(content(&["Ember"], 0), &[]);
    let scope = stage.folder(&mut page);
    let titles = || -> Vec<String> {
        let cells = stage.title_cells(scope);
        cells.iter().map(|cell| cell.title.to_string()).collect()
    };
    assert_eq!(titles(), ["Ember"]);
    // The grid that is there already says that it has more to show now.
    page.data(content(&["Ember", "Atlas", "Cove"], 0));
    stage.show_folder(scope, &mut page);
    stage.answer_spans(scope, &mut page);
    assert_eq!(titles(), ["Ember", "Atlas", "Cove"]);
    // While the drive is away there is no grid.
    page.states(&state(2, SourceState::Away, false), Duration::ZERO);
    stage.show_folder(scope, &mut page);
    assert!(!stage.exists("Ember"));
    // The new grid says its span without a scroll.
    page.states(&state(3, SourceState::Connected, false), Duration::ZERO);
    stage.show_folder(scope, &mut page);
    stage.pass(400);
    stage.settle();
    stage.answer_spans(scope, &mut page);
    assert_eq!(titles(), ["Ember", "Atlas", "Cove"]);
    assert!(stage.exists("Ember"));
}
