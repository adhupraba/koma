//! The Films and Shows pages, their cards, rows, sort menu and pictures.

use super::*;
use i_slint_core::item_tree::ItemRc;
use i_slint_core::window::WindowInner;
use std::ops::ControlFlow;

use crate::data::{
    PictureRequest, PictureSize, TitleData, TitlesCardsData, TitlesGenresData, TitlesListData,
};
use crate::titles::{
    CardsRequest, ShowFilter, TitleKind, TitlesChoice, TitlesIntent, TitlesMode, TitlesPage,
    count_label, description_card, description_row, sort_label,
};
use koma_core::{Card, CardKind, ItemId, ItemState, MediaTime, Progress, TitleOrder};

const MINUTE: i64 = 60_000_000_000;

fn film(id: i64, title: &str) -> Card {
    Card {
        id: ItemId(id),
        kind: CardKind::Film,
        key: None,
        title: title.to_owned(),
        show_title: None,
        year: None,
        state: ItemState::default(),
        progress: Progress::Unwatched,
        poster: None,
        backdrop: None,
        blurhash: None,
        wash: None,
        length: None,
        rating_tenths: None,
        genres: Vec::new(),
    }
}

fn show(id: i64, title: &str, seasons: u32, episodes: u32) -> Card {
    Card {
        kind: CardKind::Show {
            seasons,
            episodes,
            watched: 0,
        },
        ..film(id, title)
    }
}

fn rich_film(id: i64, title: &str, poster: Option<&str>) -> Card {
    let mut card = film(id, title);
    card.year = Some(u16::try_from(1980 + (id * 7).rem_euclid(30)).unwrap_or(1980));
    card.length = Some(MediaTime::from_nanos(
        (65 + (id * 11).rem_euclid(90)) * MINUTE,
    ));
    card.rating_tenths = Some(u8::try_from(40 + (id * 13).rem_euclid(60)).unwrap_or(40));
    card.genres = match id.rem_euclid(4) {
        0 => vec!["Drama".to_owned()],
        1 => vec!["Western".to_owned(), "Comedy".to_owned()],
        2 => vec!["Animated".to_owned()],
        _ => vec!["Thriller".to_owned(), "Drama".to_owned()],
    };
    card.poster = poster.map(str::to_owned);
    card.wash = Some([12, 34, 56]);
    card
}

fn expected_card_description(id: i64) -> String {
    description_card(&rich_film(id, "", None), &Strings::english())
}

fn expected_row_description(id: i64) -> String {
    description_row(&rich_film(id, "", None), &Strings::english())
}

fn data(card: Card, placeholder: Option<[u8; 3]>) -> TitleData {
    TitleData { card, placeholder }
}

fn ids(range: std::ops::RangeInclusive<i64>) -> Vec<ItemId> {
    range.map(ItemId).collect()
}

fn picture(width: u32, height: u32) -> slint::Image {
    slint::Image::from_rgba8(SharedPixelBuffer::new(width, height))
}

type VisibleLog = Rc<RefCell<Vec<(i32, ui::TitleKindUi, i32, i32)>>>;
type ChosenLog = Rc<RefCell<Vec<(i32, ui::TitleKindUi, String)>>>;
type OpenedLog = Rc<RefCell<Vec<(i32, ui::TitleKindUi, [f32; 4])>>>;

/// A Films or Shows page of the fixture window with its callbacks recorded.
struct TitlesStage {
    stage: Stage,
    kind: TitleKind,
    scope: Scope,
    page: Rc<RefCell<TitlesPage>>,
    visible: VisibleLog,
    chosen: ChosenLog,
    opened: OpenedLog,
    cards: Rc<RefCell<Option<CardsRequest>>>,
}

impl TitlesStage {
    fn new(kind: TitleKind) -> Self {
        let stage = Stage::new();
        stage.window.set_titles_screen(true);
        stage.settle();
        let tab = match kind {
            TitleKind::Film => Tab::Films,
            TitleKind::Show => Tab::Shows,
        };
        stage.bridge.update(|shell, now| shell.open_tab(tab, now));
        stage.settle();
        let scope = stage
            .bridge
            .update(|shell, _| shell.pages().unwrap().current());
        let visible = Rc::new(RefCell::new(Vec::new()));
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let opened = Rc::new(RefCell::new(Vec::new()));
        let cards = Rc::new(RefCell::new(None));
        let page = Rc::new(RefCell::new(TitlesPage::new(kind, 1)));
        let bridge = ui::TitlesBridge::get(&stage.window);
        let log = visible.clone();
        let pages = page.clone();
        let pending = cards.clone();
        bridge.on_visible(move |scope, kind, first, end| {
            log.borrow_mut().push((scope, kind, first, end));
            let change = pages.borrow_mut().visible(whole(first), whole(end));
            if let Some(request) = change.cards {
                *pending.borrow_mut() = Some(request);
            }
        });
        let log = chosen.clone();
        bridge.on_chosen(move |scope, kind, node| {
            log.borrow_mut().push((scope, kind, node.into()));
        });
        let log = opened.clone();
        bridge.on_open_sort(move |scope, kind, place| {
            log.borrow_mut()
                .push((scope, kind, [place.x, place.y, place.width, place.height]));
        });
        Self {
            stage,
            kind,
            scope,
            page,
            visible,
            chosen,
            opened,
            cards,
        }
    }

    fn show(&self) {
        self.show_with(|_| None);
    }

    /// Switches the view as the app does: a render, the new elements report their span, and another render.
    fn view_as(&self, mode: TitlesMode) {
        self.page.borrow_mut().set_view(mode);
        self.show();
        self.show();
    }

    fn show_with(&self, image: impl Fn(&PictureRequest) -> Option<slint::Image>) {
        self.show_without_settling(image);
        self.stage.settle();
    }

    fn show_without_settling(&self, image: impl Fn(&PictureRequest) -> Option<slint::Image>) {
        let mut page = self.page.borrow_mut();
        self.stage
            .bridge
            .show_titles(self.scope, self.kind, &mut page, &Strings::english(), image);
    }

    fn show_in(&self, strings: &Strings) {
        {
            let mut page = self.page.borrow_mut();
            self.stage
                .bridge
                .show_titles(self.scope, self.kind, &mut page, strings, no_picture);
        }
        self.stage.settle();
    }

    fn list(&self, ids: &[ItemId]) {
        let request = self.page.borrow_mut().needs_list().expect("a list request");
        let answer = TitlesListData {
            visit: request.visit,
            request: request.request,
            kind: request.kind,
            ids: ids.to_vec(),
        };
        assert!(self.page.borrow_mut().list(answer));
    }

    fn genres(&self, names: &[&str]) {
        let request = self
            .page
            .borrow_mut()
            .needs_genres()
            .expect("a genres request");
        let answer = TitlesGenresData {
            visit: request.visit,
            request: request.request,
            kind: request.kind,
            names: names.iter().map(|name| (*name).to_owned()).collect(),
        };
        assert!(self.page.borrow_mut().genres(answer));
    }

    fn pending_cards(&self) -> Option<CardsRequest> {
        self.cards.borrow_mut().take()
    }

    fn put_cards(&self, request: &CardsRequest, cards: Vec<TitleData>) {
        let answer = TitlesCardsData {
            request: request.request,
            kind: request.kind,
            cards,
        };
        assert!(self.page.borrow_mut().cards(answer));
    }

    fn state(&self) -> ui::TitlesState {
        let bridge = ui::TitlesBridge::get(&self.stage.window);
        match self.kind {
            TitleKind::Film => bridge.get_films(),
            TitleKind::Show => bridge.get_shows(),
        }
    }

    fn rows(&self) -> Vec<ui::TitleCardCell> {
        let state = self.state();
        (0..state.cells.row_count())
            .filter_map(|index| state.cells.row_data(index))
            .collect()
    }

    fn chosen(&self) -> Vec<(i32, ui::TitleKindUi, String)> {
        self.chosen.borrow_mut().clone()
    }

    fn take_chosen(&self) -> Vec<(i32, ui::TitleKindUi, String)> {
        std::mem::take(&mut *self.chosen.borrow_mut())
    }

    fn visible(&self) -> Vec<(i32, ui::TitleKindUi, i32, i32)> {
        self.visible.borrow_mut().clone()
    }

    fn take_visible(&self) -> Vec<(i32, ui::TitleKindUi, i32, i32)> {
        std::mem::take(&mut *self.visible.borrow_mut())
    }

    fn opened(&self) -> Vec<(i32, ui::TitleKindUi, [f32; 4])> {
        self.opened.borrow_mut().clone()
    }

    fn built(&self) -> std::ops::Range<usize> {
        self.stage
            .bridge
            .0
            .shell
            .borrow()
            .with_elements(self.scope, "titles")
    }
}

/// A page with one list and its visible cards, ready to show.
fn ready(kind: TitleKind, list: &[ItemId]) -> TitlesStage {
    let stage = TitlesStage::new(kind);
    stage.genres(&["Western", "Drama"]);
    stage.list(list);
    stage.show();
    let request = stage.pending_cards().expect("the span asks for cards");
    let cards = request
        .ids
        .iter()
        .map(|id| {
            let card = if kind == TitleKind::Film {
                rich_film(
                    id.0,
                    &format!("Film {}", id.0),
                    Some(&format!("poster-{}", id.0)),
                )
            } else {
                let mut card = show(id.0, &format!("Show {}", id.0), 2, 8);
                card.poster = Some(format!("poster-{}", id.0));
                card
            };
            data(card, Some([1, 2, 3]))
        })
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    stage
}

#[test]
fn a_fresh_films_page_looks_for_its_first_list_only() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.show();
    let view = stage.state();
    assert_eq!(view.count, "");
    assert_eq!(view.sort_label, "Recently added");
    assert!(view.grid);
    assert_eq!(view.total, 0);
    assert!(view.note);
    assert_eq!(view.note_title, "");
    assert_eq!(view.note_body, "Looking…");
    assert!(!view.note_clear_filters && !view.note_add_files);
    assert!(stage.stage.exists("Looking…"));
    assert!(view.cells.row_count() == 0);
    assert!(stage.stage.exists("FILMS"));
    assert!(!stage.stage.exists("SHOWS"));
}

#[test]
fn a_fresh_shows_page_looks_for_its_first_list_only() {
    let stage = TitlesStage::new(TitleKind::Show);
    stage.show();
    let view = stage.state();
    assert_eq!(view.count, "");
    assert_eq!(view.sort_label, "Recently added");
    assert!(view.grid);
    assert_eq!(view.total, 0);
    assert!(view.note);
    assert_eq!(view.note_body, "Looking…");
    assert!(stage.stage.exists("SHOWS"));
    assert!(!stage.stage.exists("FILMS"));
}

#[test]
fn the_grid_shows_only_the_visible_span_of_ten_thousand_titles() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&["Western"]);
    let list: Vec<ItemId> = (0..10_000).map(|index| ItemId(10_000 - index)).collect();
    stage.list(&list);
    stage.show();
    // The span reports itself once the grid exists.
    assert_eq!(stage.visible().len(), 1);
    let request = stage.pending_cards().expect("cards for the visible span");
    let visible_span = *stage.visible().last().unwrap();
    let (scope, kind, first, end) = visible_span;
    assert_eq!(scope, stage.scope.0);
    assert_eq!(kind, ui::TitleKindUi::Films);
    assert_eq!(usize::try_from(first).unwrap(), 0);
    assert!(usize::try_from(end).unwrap() > 0);
    let span_len = usize::try_from(end - first).unwrap();
    assert_eq!(request.ids, stage.page.borrow().visible_items());
    assert_eq!(
        request.ids,
        list[usize::try_from(first).unwrap()..usize::try_from(end).unwrap()]
    );
    assert_eq!(stage.built().start, 0);
    assert_eq!(stage.built().end, span_len);
    let cards: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| data(rich_film(id.0, &format!("Film {}", id.0), None), None))
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    let rows = stage.rows();
    assert_eq!(rows.len(), span_len);
    assert_eq!(stage.state().total, 10_000);
    assert_eq!(stage.state().count, "10000 films");
    // The cells model and the rows agree in order and title.
    for (offset, row) in rows.iter().enumerate() {
        let id = list[offset].0;
        assert_eq!(row.title, format!("Film {id}"));
        assert_eq!(row.description, expected_card_description(id));
    }
    assert_ne!(rows[0].description, rows[1].description);
    let first = stage.stage.find(&rows[0].title);
    let second = stage.stage.find(&rows[1].title);
    assert_ne!(
        first.accessible_description(),
        second.accessible_description()
    );
    assert_eq!(
        first.accessible_description().as_deref(),
        Some(rows[0].description.as_str())
    );
    // Only span cards exist as elements; no card off the span was requested or built.
    assert!(stage.stage.exists("Film 10000"));
    assert!(!stage.stage.exists("Film 1"));
    // Scroll down: the span moves and asks only for the new visible cards.
    stage.stage.wheel(480.0, 400.0, -2000.0);
    let moved = *stage.visible().last().unwrap();
    assert!(moved.2 > 0);
    assert!(moved.3 <= 10_000);
    let request = stage.pending_cards().expect("cards for the new span");
    assert_eq!(
        stage.page.borrow().visible_items(),
        list[usize::try_from(moved.2).unwrap()..usize::try_from(moved.3).unwrap()]
    );
    assert_eq!(
        request.ids,
        list[span_len..usize::try_from(moved.3).unwrap()],
        "only the cards outside the first span are missing"
    );
    let next: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| data(rich_film(id.0, &format!("Film {}", id.0), None), None))
        .collect();
    stage.put_cards(&request, next);
    stage.show();
    let rows = stage.rows();
    assert!(rows.len() < 200);
    let middle = rows[rows.len() / 2].title.clone();
    assert!(stage.stage.exists(&middle), "span {moved:?}");
    // Scroll to the far end: the span is clamped.
    stage.stage.wheel(480.0, 400.0, -1e7);
    let end = *stage.visible().last().unwrap();
    assert!(usize::try_from(end.3).unwrap() <= 10_000);
    assert!(usize::try_from(end.2).unwrap() < 10_000);
    // And back to the start.
    stage.stage.wheel(480.0, 400.0, 1e7);
    let back = *stage.visible().last().unwrap();
    assert_eq!(back.2, 0);
    assert!(stage.built().len() < 200);
}

#[test]
fn the_grid_has_four_columns_at_nine_sixty_and_seven_wider() {
    let stage = ready(TitleKind::Film, &ids(1..=40));
    // 4 columns at 960.
    let at = |index: i64| {
        stage
            .stage
            .find(&format!("Film {index}"))
            .absolute_position()
    };
    let size = stage.stage.find("Film 1").size();
    assert!(near(size.width, 168.0));
    assert!(near(size.height, 315.0));
    assert!(near(at(1).x, 48.0));
    assert!(near(at(2).x, 48.0 + 192.0));
    assert!(near(at(5).x, 48.0));
    assert!(near(at(5).y - at(1).y, 332.0));
    // A wider window has seven columns at 1416.
    stage.stage.window.set_wider(456.0);
    stage.stage.settle();
    stage.stage.wheel(480.0, 400.0, 1e7);
    stage.stage.settle();
    let at = |index: i64| {
        stage
            .stage
            .find(&format!("Film {index}"))
            .absolute_position()
    };
    assert!(near(at(7).x, 48.0 + 6.0 * 192.0));
    assert!(near(at(8).x, 48.0));
    assert!(near(at(8).y - at(1).y, 332.0));
}

#[test]
fn a_list_has_ninety_two_pixel_rows_with_aligned_columns() {
    let stage = ready(TitleKind::Film, &ids(1..=12));
    stage.view_as(TitlesMode::List);
    let row = stage.stage.find("Film 2");
    assert_eq!(row.accessible_role(), Some(AccessibleRole::ListItem));
    assert!(near(row.size().height, 92.0));
    assert_eq!(
        row.accessible_description().as_deref(),
        Some("Animated, 1994, 1h 27m, 66%, Unwatched")
    );
    assert_eq!(
        expected_row_description(2),
        "Animated, 1994, 1h 27m, 66%, Unwatched"
    );
    let first_row = stage.stage.find("Film 1");
    assert_ne!(
        first_row.accessible_description(),
        row.accessible_description()
    );
    let cells = stage.rows();
    assert_ne!(cells[0].year, cells[1].year);
    assert_ne!(cells[0].length, cells[1].length);
    assert_ne!(cells[0].score, cells[1].score);
    assert_ne!(cells[0].genres, cells[1].genres);
    assert_ne!(cells[0].description, cells[1].description);
    // The artwork is 48 by 72 and both rows align their columns.
    let art = |index: &str| {
        let row = stage.stage.find(index);
        row.query_descendants()
            .match_id("Artwork::picture")
            .find_first()
            .expect("the row's poster")
    };
    let first = art("Film 1");
    let second = art("Film 2");
    assert!(near(first.size().width, 48.0) && near(first.size().height, 72.0));
    assert!(near(
        first.absolute_position().x,
        second.absolute_position().x
    ));
    // The row contains its texts, with different values for the two films.
    let labels = row.query_descendants().match_type_name("Label").find_all();
    assert_eq!(
        labels.len(),
        6,
        "title, genres, year, length, score and status"
    );
    let expected = [
        cells[1].title.to_string(),
        cells[1].genres.to_string(),
        cells[1].year.to_string(),
        cells[1].length.to_string(),
        cells[1].score.to_string(),
        "Unwatched".to_owned(),
    ];
    for (label, expected) in labels.iter().zip(&expected) {
        assert_eq!(label.accessible_label().as_deref(), Some(expected.as_str()));
    }
    let first_labels = first_row
        .query_descendants()
        .match_type_name("Label")
        .find_all();
    assert_eq!(first_labels.len(), labels.len());
    for (first, second) in first_labels.iter().zip(&labels).take(5) {
        assert_ne!(first.accessible_label(), second.accessible_label());
    }
}

#[test]
fn header_has_title_count_sort_and_view_buttons() {
    let stage = ready(TitleKind::Film, &ids(1..=12));
    assert!(stage.stage.exists("FILMS"));
    let view = stage.state();
    assert_eq!(view.count, "12 films");
    assert_eq!(view.sort_label, "Recently added");
    let sort = stage.stage.find("Recently added");
    assert_eq!(sort.accessible_role(), Some(AccessibleRole::Combobox));
    assert_eq!(
        sort.accessible_description().as_deref(),
        Some("Sort and filter")
    );
    let grid = stage.stage.find("Grid view");
    let list = stage.stage.find("List view");
    assert_eq!(grid.accessible_role(), Some(AccessibleRole::Button));
    assert_eq!(grid.accessible_checkable(), Some(true));
    assert_eq!(grid.accessible_checked(), Some(true));
    assert_eq!(list.accessible_checked(), Some(false));
    // Tooltips of both round buttons.
    let (x, y) = Stage::middle(&grid);
    stage.stage.move_pointer(x, y);
    stage.stage.pass(600);
    stage.stage.settle();
    let texts: Vec<_> = ui::OverlayBridge::get(&stage.stage.window)
        .get_tooltips()
        .iter()
        .map(|tooltip| tooltip.text.clone())
        .collect();
    assert_eq!(texts, ["Grid view"]);
    stage.stage.move_pointer(500.0, 580.0);
    stage.stage.pass(600);
    stage.stage.settle();
    let (x, y) = Stage::middle(&list);
    stage.stage.move_pointer(x, y);
    stage.stage.pass(600);
    stage.stage.settle();
    let texts: Vec<_> = ui::OverlayBridge::get(&stage.stage.window)
        .get_tooltips()
        .iter()
        .map(|tooltip| tooltip.text.clone())
        .collect();
    assert_eq!(texts, ["List view"]);
    stage.stage.move_pointer(500.0, 580.0);
    stage.stage.pass(600);
    stage.stage.settle();
    // Clicking the buttons reports their nodes, and toggles the view.
    stage.stage.click("List view");
    assert_eq!(
        stage.chosen(),
        [(
            stage.scope.0,
            ui::TitleKindUi::Films,
            "list-view".to_owned()
        )]
    );
    stage.view_as(TitlesMode::List);
    assert!(!stage.state().grid);
    let list = stage.stage.find("List view");
    assert_eq!(list.accessible_checked(), Some(true));
    stage.stage.click("Grid view");
    assert_eq!(stage.chosen().last().unwrap().2, "grid-view".to_owned());
    // Sorting opens the menu at the button's place.
    stage.view_as(TitlesMode::Grid);
    let sort = stage.stage.find("Recently added");
    let (place, size) = (sort.absolute_position(), sort.size());
    stage.stage.click("Recently added");
    let opened = stage.opened();
    assert_eq!(opened.len(), 1);
    let (scope, kind, anchor) = opened[0];
    assert_eq!(scope, stage.scope.0);
    assert_eq!(kind, ui::TitleKindUi::Films);
    assert!(
        near(anchor[0], place.x)
            && near(anchor[1], place.y)
            && near(anchor[2], size.width)
            && near(anchor[3], size.height)
    );
}

#[test]
fn loading_empty_and_no_matches_are_distinct() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&["Western"]);
    stage.show();
    assert!(stage.stage.exists("Looking…"));
    assert!(!stage.stage.exists("No films yet"));
    // Empty library.
    stage.list(&[]);
    stage.show();
    assert!(!stage.stage.exists("Looking…"));
    assert!(stage.stage.exists("No films yet"));
    assert!(stage
        .stage
        .exists("Add a folder. Koma finds the films and shows in it and brings their artwork and details here."));
    assert!(stage.stage.exists("Add files"));
    assert_eq!(stage.state().count, "0 films");
    assert!(stage.stage.exists("Grid view"));
    let add = stage.stage.find("Add files");
    assert_eq!(add.accessible_role(), Some(AccessibleRole::Button));
    assert_eq!(add.accessible_label().as_deref(), Some("Add files"));
    stage.stage.click("Add files");
    assert_eq!(stage.chosen().last().unwrap().2, "add-files".to_owned());
    // Filtered empty: clear filters keeps the old note until the new list arrives, then moves focus to sort.
    stage
        .page
        .borrow_mut()
        .apply(crate::titles::TitlesChoice::Show(ShowFilter::Unwatched));
    let request = stage
        .page
        .borrow_mut()
        .needs_list()
        .expect("list after filter");
    let answer = TitlesListData {
        visit: request.visit,
        request: request.request,
        kind: request.kind,
        ids: Vec::new(),
    };
    assert!(stage.page.borrow_mut().list(answer));
    stage.show();
    assert!(stage.stage.exists("No matches"));
    assert!(stage.stage.exists("No films match these filters."));
    let clear = stage.stage.find("Clear filters");
    assert_eq!(clear.accessible_role(), Some(AccessibleRole::Button));
    assert_eq!(clear.accessible_label().as_deref(), Some("Clear filters"));
    assert!(!stage.stage.exists("No films yet"));
    stage.stage.click("Clear filters");
    assert_eq!(stage.chosen().last().unwrap().2, "clear-filters".to_owned());
    stage.page.borrow_mut().clear_filters();
    stage.show();
    // Before the answer arrives the old note stays.
    assert!(stage.stage.exists("No matches"));
    let request = stage
        .page
        .borrow_mut()
        .needs_list()
        .expect("list after clear");
    let answer = TitlesListData {
        visit: request.visit,
        request: request.request,
        kind: request.kind,
        ids: vec![ItemId(5)],
    };
    assert!(stage.page.borrow_mut().list(answer));
    stage.show();
    assert!(!stage.stage.exists("No matches"));
    assert_eq!(stage.stage.focused(), "sort");
}

#[test]
fn shows_have_their_own_empty_and_no_match_words() {
    let shows = TitlesStage::new(TitleKind::Show);
    shows.genres(&["Mystery"]);
    shows.show();
    shows.list(&[]);
    shows.show();
    assert!(shows.stage.exists("No shows yet"));
    shows
        .page
        .borrow_mut()
        .apply(crate::titles::TitlesChoice::Genre(Some(
            "Mystery".to_owned(),
        )));
    let request = shows.page.borrow_mut().needs_list().expect("filtered list");
    let answer = TitlesListData {
        visit: request.visit,
        request: request.request,
        kind: request.kind,
        ids: Vec::new(),
    };
    assert!(shows.page.borrow_mut().list(answer));
    shows.show();
    assert!(shows.stage.exists("No matches"));
    assert!(shows.stage.exists("No shows match these filters."));
}

fn menu_row(stage: &Stage, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(&stage.window, label)
        .find(|element| element.accessible_role() == Some(AccessibleRole::Button))
        .unwrap_or_else(|| panic!("no menu row {label}"))
}

/// A handler opens the menu at the sort button's place with the page's items.
fn open_sort(stage: &TitlesStage) -> Scope {
    let bridge = stage.stage.bridge.clone();
    let pages = stage.page.clone();
    ui::TitlesBridge::get(&stage.stage.window).on_open_sort(move |_, _, place| {
        let items = pages.borrow().menu_items(&Strings::english());
        let anchor = Anchor {
            rect: Rect {
                x: place.x,
                y: place.y,
                width: place.width,
                height: place.height,
            },
            at_right: true,
        };
        bridge.update(|shell, now| shell.open_menu(items, anchor, now));
    });
    stage.stage.click("Recently added");
    stage.stage.settle();
    stage
        .stage
        .bridge
        .update(|shell, _| shell.overlays().current_menu().unwrap().layer.scope)
}

#[test]
fn sort_menu_ticks_stay_open_on_an_order() {
    let stage = ready(TitleKind::Film, &ids(1..=12));
    let strings = Strings::english();
    let menu = open_sort(&stage);
    assert_eq!(stage.stage.focus(), (menu.0, "0/0".to_owned()));
    assert_eq!(
        menu_row(&stage.stage, "Recently added").accessible_checked(),
        Some(true)
    );
    assert_eq!(
        menu_row(&stage.stage, "Title").accessible_checked(),
        Some(false)
    );
    // Choosing Title keeps the menu open, moves the tick and keeps the focus there.
    stage.stage.press(SlintKey::DownArrow);
    assert_eq!(stage.stage.focus(), (menu.0, "0/1".to_owned()));
    stage.stage.press(SlintKey::Return);
    let events = stage.stage.events();
    assert_eq!(events, [Event::Chosen { menu, token: 1 }]);
    let choice = stage.page.borrow().menu_choice(1).unwrap();
    assert!(stage.page.borrow_mut().apply(choice));
    let items = stage.page.borrow().menu_items(&strings);
    stage
        .stage
        .bridge
        .update(|shell, _| shell.refresh_menu(menu, items));
    stage.stage.settle();
    assert_eq!(stage.stage.focus(), (menu.0, "0/1".to_owned()));
    assert_eq!(
        menu_row(&stage.stage, "Title").accessible_checked(),
        Some(true)
    );
    assert_eq!(
        menu_row(&stage.stage, "Recently added").accessible_checked(),
        Some(false)
    );
}

#[test]
fn sort_submenu_ticks_and_a_filter_close_the_menu() {
    let stage = ready(TitleKind::Film, &ids(1..=12));
    let items = stage.page.borrow().menu_items(&Strings::english());
    assert_eq!(items[0].label, "Recently added");
    assert_eq!(items[0].tick, Some(true));
    assert!(items[..5].iter().all(|item| item.keep_open));
    assert_eq!(items[6].icon, "funnel");
    assert_eq!(items[7].icon, "tag");
    let menu = open_sort(&stage);
    // The Show submenu has its icons and ticks; choosing a filter closes the menu.
    for _ in 0..5 {
        stage.stage.press(SlintKey::DownArrow);
    }
    assert_eq!(stage.stage.focus(), (menu.0, "0/6".to_owned()));
    stage.stage.press(SlintKey::RightArrow);
    assert_eq!(stage.stage.focused(), "1/0");
    assert_eq!(
        menu_row(&stage.stage, "All").accessible_checked(),
        Some(true)
    );
    stage.stage.press(SlintKey::DownArrow);
    assert_eq!(
        menu_row(&stage.stage, "Unwatched").accessible_checked(),
        Some(false)
    );
    stage.stage.press(SlintKey::Return);
    let events = stage.stage.events();
    let Event::Chosen {
        menu: chosen_menu,
        token,
    } = events[0]
    else {
        panic!("a choice of the submenu");
    };
    assert_eq!(chosen_menu, menu);
    assert_eq!(token, 11);
    let choice = stage.page.borrow().menu_choice(token).unwrap();
    assert!(stage.page.borrow_mut().apply(choice));
    let request = stage
        .page
        .borrow_mut()
        .needs_list()
        .expect("the filter needs a list");
    let answer = TitlesListData {
        visit: request.visit,
        request: request.request,
        kind: request.kind,
        ids: Vec::new(),
    };
    assert!(stage.page.borrow_mut().list(answer));
    stage.show();
    stage.stage.pass(300);
    stage.stage.settle();
    assert!(!stage.stage.exists("All"));
    assert_eq!(stage.state().sort_label, "Recently added, Unwatched");
    assert_eq!(stage.stage.focused(), "sort");
}

#[test]
fn genre_submenu_ticks_and_chooses_a_genre() {
    let stage = ready(TitleKind::Film, &ids(1..=12));
    let menu = open_sort(&stage);
    for _ in 0..6 {
        stage.stage.press(SlintKey::DownArrow);
    }
    assert_eq!(stage.stage.focus(), (menu.0, "0/7".to_owned()));
    stage.stage.press(SlintKey::RightArrow);
    assert_eq!(stage.stage.focused(), "1/0");
    assert_eq!(
        menu_row(&stage.stage, "Any genre").accessible_checked(),
        Some(true)
    );
    assert_eq!(
        menu_row(&stage.stage, "Drama").accessible_checked(),
        Some(false)
    );
    stage.stage.press(SlintKey::DownArrow);
    assert_eq!(stage.stage.focused(), "1/1");
    assert_eq!(
        menu_row(&stage.stage, "Drama").accessible_checked(),
        Some(false)
    );
    stage.stage.press(SlintKey::Return);
    let events = stage.stage.events();
    let Event::Chosen {
        menu: chosen_menu,
        token,
    } = events[0]
    else {
        panic!("a choice of the genre submenu");
    };
    assert_eq!(chosen_menu, menu);
    assert_eq!(token, 101);
    let choice = stage.page.borrow().menu_choice(token).unwrap();
    assert_eq!(choice, TitlesChoice::Genre(Some("Drama".to_owned())));
    assert!(stage.page.borrow_mut().apply(choice));
    let items = stage.page.borrow().menu_items(&Strings::english());
    let crate::overlay::ItemKind::Submenu(genres) = &items[7].kind else {
        panic!("a genre submenu");
    };
    assert_eq!(genres[0].label, "Any genre");
    assert_eq!(genres[0].tick, Some(false));
    assert_eq!(genres[1].label, "Drama");
    assert_eq!(genres[1].tick, Some(true));
    let request = stage
        .page
        .borrow_mut()
        .needs_list()
        .expect("the genre filter needs a list");
    let answer = TitlesListData {
        visit: request.visit,
        request: request.request,
        kind: request.kind,
        ids: vec![ItemId(2), ItemId(4)],
    };
    assert!(stage.page.borrow_mut().list(answer));
    stage.show();
    stage.stage.pass(300);
    stage.stage.settle();
    assert!(!stage.stage.exists("Any genre"));
    assert!(!stage.stage.exists("Drama"));
    assert_eq!(stage.state().sort_label, "Recently added, Drama");
    assert_eq!(stage.stage.focused(), "sort");
}

/// A films page with six cards of alternating placeholder colours.
fn six_placeholder_cards() -> TitlesStage {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&["Western"]);
    stage.list(&ids(1..=6));
    stage.show();
    let request = stage.pending_cards().expect("cards");
    let cards: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| {
            let mut card = rich_film(
                id.0,
                &format!("Film {}", id.0),
                Some(&format!("key-{}", id.0)),
            );
            card.wash = if id.0 % 2 == 0 {
                Some([10, 20, 30])
            } else {
                None
            };
            let placeholder = if id.0 % 2 == 0 {
                Some([10, 20, 30])
            } else {
                None
            };
            data(card, placeholder)
        })
        .collect();
    stage.put_cards(&request, cards);
    stage
}

#[test]
fn pictures_settle_into_matching_rows() {
    let stage = six_placeholder_cards();
    let called = Rc::new(RefCell::new(0));
    let count = called.clone();
    stage.show_with(move |_| {
        *count.borrow_mut() += 1;
        None
    });
    let rows = stage.rows();
    assert_eq!(rows.len(), 6);
    let velvet = ui::Palette::get(&stage.stage.window).get_velvet();
    for (index, row) in rows.iter().enumerate() {
        let id = 1 + i64::try_from(index).unwrap();
        let expected = if id % 2 == 0 {
            slint::Color::from_rgb_u8(10, 20, 30)
        } else {
            velvet
        };
        assert_eq!(row.placeholder, expected);
        assert_eq!(row.source, slint::Image::default());
    }
    assert_eq!(*called.borrow(), 6, "one resolver call per picture request");
    // A picture for one request updates only that row, keeping every other field.
    let (cells, requests) = {
        let model = stage.stage.bridge.0.titles.borrow();
        (model.films.cells.clone(), model.films.requests.clone())
    };
    assert_eq!(requests.len(), 6);
    let first_request = requests[0].clone().expect("a request");
    let picture_one = picture(8, 12);
    let before = cells.row_data(0).unwrap();
    let card = stage.stage.find("Film 1");
    stage
        .stage
        .bridge
        .apply_pictures(&[(first_request.clone(), picture_one.clone())]);
    assert!(card.is_valid(), "a picture keeps the card's element");
    assert_eq!(card.accessible_label().as_deref(), Some("Film 1"));
    let after = cells.row_data(0).unwrap();
    assert_eq!(after.source, picture_one);
    assert_eq!(after.title, before.title);
    assert_eq!(after.line, before.line);
    assert_eq!(after.placeholder, before.placeholder);
    assert_eq!(cells.row_data(1).unwrap().source, slint::Image::default());
    // Duplicate entries use the first picture, and unknown ones change nothing.
    let other = picture(16, 24);
    let known = cells.row_data(1).unwrap();
    let second_request = requests[1].clone().expect("a request");
    stage.stage.bridge.apply_pictures(&[
        (second_request.clone(), other.clone()),
        (second_request.clone(), picture(1, 1)),
        (
            PictureRequest {
                key: "unknown".to_owned(),
                item: ItemId(999),
                size: PictureSize::Grid,
            },
            picture(2, 2),
        ),
    ]);
    assert_eq!(cells.row_data(1).unwrap().source, other);
    assert_eq!(cells.row_data(1).unwrap().title, known.title);
    assert_eq!(cells.row_data(2).unwrap().source, slint::Image::default());
    // An empty list of pictures leaves everything.
    stage.stage.bridge.apply_pictures(&[]);
    assert_eq!(cells.row_data(0).unwrap().source, picture_one);
    // The row was not rebuilt; the element stays.
    stage.show();
    assert!(card.is_valid());
    // Re-showing with a picture resolver puts the loaded picture back.
    let request_for_two = second_request.clone();
    let loaded = other.clone();
    stage.show_with(move |request| (request == &request_for_two).then(|| loaded.clone()));
    assert_eq!(stage.rows()[1].source, other);
    assert!(card.is_valid());
}

#[test]
fn a_fresh_window_shows_the_default_titles_pages_before_rust_sets_them() {
    let stage = Stage::new();
    stage.window.set_titles_screen(true);
    stage.settle();
    for (tab, kind, title) in [
        (Tab::Films, TitleKind::Film, "FILMS"),
        (Tab::Shows, TitleKind::Show, "SHOWS"),
    ] {
        stage.bridge.update(|shell, now| shell.open_tab(tab, now));
        stage.settle();
        let bridge = ui::TitlesBridge::get(&stage.window);
        let view = match kind {
            TitleKind::Film => bridge.get_films(),
            TitleKind::Show => bridge.get_shows(),
        };
        assert_eq!(view.count, "");
        assert_eq!(view.sort_label, "Recently added");
        assert!(view.grid);
        assert_eq!(view.total, 0);
        assert!(view.note);
        assert_eq!(view.note_title, "");
        assert_eq!(view.note_body, "Looking…");
        assert_eq!(view.cells.row_count(), 0);
        assert!(stage.exists(title));
        assert!(stage.exists("Looking…"));
        let sort = stage.find("Recently added");
        assert_eq!(sort.accessible_role(), Some(AccessibleRole::Combobox));
        assert_eq!(sort.accessible_label().as_deref(), Some("Recently added"));
        assert_eq!(
            sort.accessible_description().as_deref(),
            Some("Sort and filter")
        );
        let grid = stage.find("Grid view");
        assert_eq!(grid.accessible_role(), Some(AccessibleRole::Button));
        assert_eq!(grid.accessible_label().as_deref(), Some("Grid view"));
        assert_eq!(grid.accessible_checkable(), Some(true));
        assert_eq!(grid.accessible_checked(), Some(true));
        let list = stage.find("List view");
        assert_eq!(list.accessible_role(), Some(AccessibleRole::Button));
        assert_eq!(list.accessible_label().as_deref(), Some("List view"));
        assert_eq!(list.accessible_checkable(), Some(true));
        assert_eq!(list.accessible_checked(), Some(false));
    }
}

#[test]
fn showing_strings_again_keeps_custom_titles_state() {
    let stage = ready(TitleKind::Show, &ids(1..=3));
    let shows_before = stage.state();
    load_film_tab(&stage);
    let bridge = ui::TitlesBridge::get(&stage.stage.window);
    let films_before = bridge.get_films();
    assert_eq!(shows_before.count, "3 shows");
    assert_eq!(films_before.count, "1 film");
    show_strings(&stage.stage.window, &Strings::pseudo());
    stage.stage.settle();
    let bridge = ui::TitlesBridge::get(&stage.stage.window);
    for (before, after) in [
        (shows_before, bridge.get_shows()),
        (films_before, bridge.get_films()),
    ] {
        assert_eq!(after.count, before.count);
        assert_eq!(after.sort_label, before.sort_label);
        assert_eq!(after.total, before.total);
        assert_eq!(after.note, before.note);
        assert_eq!(after.note_body, before.note_body);
        assert_eq!(after.cells.row_count(), before.cells.row_count());
    }
    assert!(stage.stage.exists("3 shows"));
    assert!(stage.stage.exists("Recently added"));
}

#[test]
fn the_initial_span_waits_for_layout_and_scrolls_exactly() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    let list: Vec<ItemId> = (0..10_000).map(|index| ItemId(10_000 - index)).collect();
    stage.list(&list);
    stage.show_without_settling(no_picture);
    assert!(
        stage.take_visible().is_empty(),
        "no span before the layout turn"
    );
    stage.stage.settle();
    assert_eq!(
        stage.take_visible(),
        [(stage.scope.0, ui::TitleKindUi::Films, 0, 16)]
    );
    let request = stage.pending_cards().expect("cards for the laid-out span");
    assert_eq!(request.ids, stage.page.borrow().visible_items());
    assert_eq!(request.ids, list[..16]);
    stage.stage.settle();
    assert!(
        stage.take_visible().is_empty(),
        "the initial span is reported once"
    );
    let cards: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| data(rich_film(id.0, &format!("Film {}", id.0), None), None))
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    assert!(stage.take_visible().is_empty());
    stage.stage.wheel(480.0, 400.0, -2000.0);
    let scrolled = stage.take_visible();
    assert_eq!(scrolled.len(), 1, "one callback as the span moves");
    let moved = scrolled[0];
    assert_eq!(moved.0, stage.scope.0);
    assert_eq!(moved.1, ui::TitleKindUi::Films);
    assert!(moved.2 > 0);
    let first = usize::try_from(moved.2).unwrap();
    let end = usize::try_from(moved.3).unwrap();
    assert_eq!(stage.page.borrow().visible_items(), list[first..end]);
    let request = stage.pending_cards().expect("cards for the scrolled span");
    assert_eq!(request.ids, list[16..end]);
}

#[test]
fn switching_from_grid_to_rows_reports_the_row_span() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    let list: Vec<ItemId> = (0..10_000).map(|index| ItemId(10_000 - index)).collect();
    stage.list(&list);
    stage.show();
    assert_eq!(
        stage.take_visible(),
        [(stage.scope.0, ui::TitleKindUi::Films, 0, 16)]
    );
    stage.view_as(TitlesMode::List);
    let reported = stage.take_visible();
    assert_eq!(reported.len(), 1, "the rows report one new span");
    let (scope, kind, first, end) = reported[0];
    assert_eq!((scope, kind), (stage.scope.0, ui::TitleKindUi::Films));
    assert_eq!(first, 0);
    assert_eq!(end, 7);
    assert_eq!(stage.page.borrow().visible_items(), list[..7]);
    assert_eq!(stage.built().end, 7);
    stage.stage.settle();
    assert!(stage.take_visible().is_empty());
    stage.stage.wheel(480.0, 400.0, -5000.0);
    let moved = *stage.take_visible().last().expect("rows after scrolling");
    assert!(moved.2 > 0);
    let first = usize::try_from(moved.2).unwrap();
    let end = usize::try_from(moved.3).unwrap();
    assert_eq!(stage.page.borrow().visible_items(), list[first..end]);
}

#[test]
fn resizing_the_window_reports_the_wider_grid_span() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    let list: Vec<ItemId> = (0..10_000).map(|index| ItemId(10_000 - index)).collect();
    stage.list(&list);
    stage.show();
    assert_eq!(
        stage.take_visible(),
        [(stage.scope.0, ui::TitleKindUi::Films, 0, 16)]
    );
    stage.stage.window.set_wider(456.0);
    stage.stage.settle();
    assert_eq!(
        stage.take_visible(),
        [(stage.scope.0, ui::TitleKindUi::Films, 0, 28)]
    );
    assert_eq!(stage.built().end, 28);
    assert_eq!(stage.page.borrow().visible_items(), list[..28]);
    stage.stage.settle();
    assert!(stage.take_visible().is_empty());
    stage.stage.wheel(480.0, 400.0, -2000.0);
    let moved = *stage
        .take_visible()
        .last()
        .expect("span after resizing and scrolling");
    assert!(moved.2 > 0);
    let first = usize::try_from(moved.2).unwrap();
    let end = usize::try_from(moved.3).unwrap();
    assert_eq!(stage.page.borrow().visible_items(), list[first..end]);
}

#[test]
fn changing_the_count_rearms_span_reporting() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    let list: Vec<ItemId> = (0..10_000).map(|index| ItemId(10_000 - index)).collect();
    stage.list(&list);
    stage.show();
    assert_eq!(
        stage.take_visible(),
        [(stage.scope.0, ui::TitleKindUi::Films, 0, 16)]
    );
    let few = list[..3].to_vec();
    stage.page.borrow_mut().clear_filters();
    stage.list(&few);
    stage.show();
    assert_eq!(
        stage.take_visible(),
        [(stage.scope.0, ui::TitleKindUi::Films, 0, 3)]
    );
    assert_eq!(stage.page.borrow().visible_items(), few);
    assert_eq!(stage.built(), 0..3);
    stage.stage.settle();
    assert!(stage.take_visible().is_empty());
    stage.page.borrow_mut().clear_filters();
    stage.list(&list);
    stage.show();
    assert_eq!(
        stage.take_visible(),
        [(stage.scope.0, ui::TitleKindUi::Films, 0, 16)]
    );
    assert_eq!(stage.built(), 0..16);
    assert!(stage.take_visible().is_empty());
    stage.stage.wheel(480.0, 400.0, -2000.0);
    let moved = *stage
        .take_visible()
        .last()
        .expect("span after growing again");
    assert!(moved.2 > 0);
}

#[test]
fn long_header_texts_elide_and_keep_the_controls_inside_the_window() {
    let stage = ready(TitleKind::Film, &ids(1..=12));
    let pseudo = Strings::pseudo();
    let count = count_label(
        TitleKind::Film,
        10_000,
        ShowFilter::InProgress,
        Some("Animated"),
        &pseudo,
    );
    let sort = sort_label(
        TitleOrder::Length,
        ShowFilter::InProgress,
        Some("Animated"),
        &pseudo,
    );
    let mut view = stage.state();
    view.count = count.as_str().into();
    view.sort_label = sort.as_str().into();
    ui::TitlesBridge::get(&stage.stage.window).set_films(view);
    stage.stage.settle();
    stage.stage.window.set_wider(1040.0);
    stage.stage.settle();
    let wide_count = stage.stage.find(&count).size().width;
    let wide_sort = stage.stage.find(&sort).size().width;
    stage.stage.window.set_wider(0.0);
    stage.stage.settle();
    let count_el = stage.stage.find(&count);
    let sort_el = stage.stage.find(&sort);
    let grid = stage.stage.find("Grid view");
    let list = stage.stage.find("List view");
    assert!(count_el.size().width < wide_count - 0.5);
    assert!(sort_el.size().width < wide_sort - 0.5);
    assert!(count_el.absolute_position().x >= 48.0 - 0.5);
    assert!(
        count_el.absolute_position().x + count_el.size().width
            <= sort_el.absolute_position().x + 0.5
    );
    for control in [&sort_el, &grid, &list] {
        let place = control.absolute_position();
        let size = control.size();
        assert!(place.x >= 48.0 - 0.5, "{place:?} {size:?}");
        assert!(
            place.x + size.width <= 960.0 - 48.0 + 0.5,
            "{place:?} {size:?}"
        );
    }
    assert!(
        sort_el.absolute_position().x + sort_el.size().width <= grid.absolute_position().x + 0.5
    );
    assert!(grid.absolute_position().x + grid.size().width <= list.absolute_position().x + 0.5);
}

fn pseudo_cards(request: &CardsRequest, title: &str) -> Vec<TitleData> {
    request
        .ids
        .iter()
        .map(|id| {
            let mut card = show(id.0, title, 2, 8);
            card.genres = vec!["Western".to_owned(), "Drama".to_owned()];
            card.year = Some(u16::try_from(1990 + id.0).unwrap_or(1990));
            card.rating_tenths = Some(u8::try_from(40 + id.0 * 7).unwrap_or(40));
            match id.0 {
                1 => card.progress = Progress::Watched,
                2 => {
                    card.progress = Progress::InProgress;
                    if let CardKind::Show { watched, .. } = &mut card.kind {
                        *watched = 2;
                    }
                }
                _ => {}
            }
            data(card, None)
        })
        .collect()
}

#[test]
fn pseudo_locale_note_cards_and_rows_fit_at_nine_sixty() {
    let stage = TitlesStage::new(TitleKind::Film);
    let pseudo = Strings::pseudo();
    show_strings(&stage.stage.window, &pseudo);
    stage.genres(&[]);
    stage.show_in(&pseudo);
    let view = stage.state();
    let looking = pseudo.text("titles-looking");
    assert_eq!(view.note_body, looking);
    assert!(looking.contains('~'));
    let body = stage.stage.find(&looking);
    let place = body.absolute_position();
    let size = body.size();
    assert!(place.x >= 48.0 - 0.5);
    assert!(place.x + size.width <= 960.0 - 48.0 + 0.5);
    let header = pseudo.text("tab-films").to_uppercase();
    assert!(stage.stage.exists(&header));

    stage.list(&ids(1..=4));
    stage.show_in(&pseudo);
    let request = stage.pending_cards().expect("cards for the pseudo list");
    let long_title = "Álóng fílm títlé wíth áccénts ánd mórè wórds thán á cárds wídth";
    let cards = pseudo_cards(&request, long_title);
    stage.put_cards(&request, cards);
    stage.show_in(&pseudo);

    let view = stage.state();
    assert!(view.count.contains('~'));
    assert!(view.sort_label.contains('~'));
    let cells = stage.rows();
    assert!(cells[0].line.contains('~'));
    assert!(cells[0].description.contains('~'));
    let card = stage.stage.find(long_title);
    assert_eq!(
        card.accessible_description().as_deref(),
        Some(cells[0].description.as_str())
    );
    let card_place = card.absolute_position();
    let labels = card.query_descendants().match_type_name("Label").find_all();
    assert_eq!(labels.len(), 2);
    assert_eq!(labels[0].accessible_label().as_deref(), Some(long_title));
    assert_eq!(
        labels[1].accessible_label().as_deref(),
        Some(cells[0].line.as_str())
    );
    for label in &labels {
        let place = label.absolute_position();
        assert!(
            place.x >= card_place.x - 0.5
                && place.x + label.size().width <= card_place.x + card.size().width + 0.5
        );
    }

    stage.view_as(TitlesMode::List);
    stage.show_in(&pseudo);
    let cells = stage.rows();
    assert!(cells[0].length.contains('~'));
    assert!(cells[0].description.contains('~'));
    let row = stage.stage.find(long_title);
    assert_eq!(row.accessible_role(), Some(AccessibleRole::ListItem));
    assert_eq!(
        row.accessible_description().as_deref(),
        Some(cells[0].description.as_str())
    );
    let row_place = row.absolute_position();
    let row_size = row.size();
    assert!(row_place.x >= 48.0 - 0.5);
    assert!(row_place.x + row_size.width <= 960.0 - 48.0 + 0.5);
    let labels = row.query_descendants().match_type_name("Label").find_all();
    assert_eq!(labels.len(), 6);
    let expected = [
        long_title.to_owned(),
        cells[0].genres.to_string(),
        cells[0].year.to_string(),
        cells[0].length.to_string(),
        cells[0].score.to_string(),
        pseudo.text("state-watched"),
    ];
    for (label, expected) in labels.iter().zip(&expected) {
        assert_eq!(label.accessible_label().as_deref(), Some(expected.as_str()));
        let place = label.absolute_position();
        assert!(
            place.x >= row_place.x - 0.5
                && place.x + label.size().width <= row_place.x + row_size.width + 0.5
        );
    }
}

#[test]
fn an_out_of_range_cell_shows_a_loading_fallback_card_and_row() {
    let stage = ready(TitleKind::Film, &ids(1..=4));
    let probe = ui::TitlesFallbackProbe::new().expect("the fallback probe");
    assert_eq!(probe.get_fallback_state(), ui::TitleStateUi::Loading);
    assert_eq!(
        probe.get_fallback_placeholder(),
        ui::Palette::get(&probe).get_velvet()
    );
    drop(probe);
    let mut view = stage.state();
    let first = view.cells.row_data(0).expect("a cell");
    view.cells = slint::ModelRc::from(Rc::new(slint::VecModel::from(vec![first])));
    view.total = 64;
    ui::TitlesBridge::get(&stage.stage.window).set_films(view);
    stage.stage.settle();
    let cards: Vec<ElementHandle> =
        ElementHandle::find_by_element_type_name(&stage.stage.window, "PosterCard").collect();
    assert!(cards.len() > 1, "{}", cards.len());
    let card_count = cards.len();
    let fallbacks: Vec<ElementHandle> = cards
        .into_iter()
        .filter(|card| card.accessible_label().as_deref() == Some(""))
        .collect();
    assert_eq!(fallbacks.len(), card_count - 1);
    for card in &fallbacks {
        assert_eq!(card.accessible_role(), Some(AccessibleRole::Button));
        assert_eq!(card.accessible_description().as_deref(), Some(""));
    }
    let mut view = stage.state();
    view.grid = false;
    ui::TitlesBridge::get(&stage.stage.window).set_films(view);
    stage.stage.settle();
    let rows: Vec<ElementHandle> =
        ElementHandle::find_by_element_type_name(&stage.stage.window, "TitleListRow").collect();
    assert!(rows.len() > 1, "{}", rows.len());
    let row_count = rows.len();
    let fallback_rows: Vec<ElementHandle> = rows
        .into_iter()
        .filter(|row| row.accessible_label().as_deref() == Some(""))
        .collect();
    assert_eq!(fallback_rows.len(), row_count - 1);
    for row in &fallback_rows {
        assert_eq!(row.accessible_role(), Some(AccessibleRole::ListItem));
        assert_eq!(row.accessible_description().as_deref(), Some(""));
        let status = row
            .query_descendants()
            .match_id("TitleListRow::status")
            .find_first()
            .expect("the status column");
        assert!(
            status
                .query_descendants()
                .match_type_name("Label")
                .find_all()
                .is_empty(),
            "a loading row has no status label"
        );
    }
}

/// Answers the cards that the visible span asked for.
fn answer_pending_cards(stage: &TitlesStage) {
    let Some(request) = stage.pending_cards() else {
        return;
    };
    let cards: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| data(rich_film(id.0, &format!("Film {}", id.0), None), None))
        .collect();
    stage.put_cards(&request, cards);
}

/// A forty-film page scrolled down, with cards answered and shown.
fn scrolled_films_stage() -> TitlesStage {
    let stage = ready(TitleKind::Film, &ids(1..=40));
    stage.stage.wheel(480.0, 400.0, -1660.0);
    answer_pending_cards(&stage);
    stage.show();
    stage
}

#[test]
fn clicking_or_pressing_enter_on_grid_cards_chosen_their_global_index() {
    let stage = scrolled_films_stage();
    let list = ids(1..=40);
    let visible = *stage.visible().last().expect("the scrolled span");
    let first = usize::try_from(visible.2).unwrap();
    assert!(first > 0, "{visible:?}");
    let rows = stage.rows();
    let offset = (0..rows.len())
        .find(|offset| {
            let label = &rows[*offset].title;
            stage.stage.exists(label) && {
                let card = stage.stage.find(label);
                let place = card.absolute_position();
                let size = card.size();
                let (x, y) = (place.x + size.width / 2.0, place.y + size.height / 2.0);
                (0.0..960.0).contains(&x) && (68.0..600.0).contains(&y)
            }
        })
        .expect("a visible card");
    let global = first + offset;
    let id = list[global];
    assert_eq!(rows[offset].title, format!("Film {}", id.0));
    let label = rows[offset].title.clone();
    stage.stage.click(&label);
    let expected = (
        stage.scope.0,
        ui::TitleKindUi::Films,
        format!("titles/{global}"),
    );
    assert_eq!(
        stage.take_chosen().as_slice(),
        std::slice::from_ref(&expected)
    );
    assert_eq!(
        stage.page.borrow().chosen(&expected.2),
        Some(TitlesIntent::Activate(id))
    );
    stage.stage.press(SlintKey::Return);
    assert_eq!(stage.take_chosen(), [expected]);
    assert_eq!(
        stage
            .stage
            .bridge
            .0
            .shell
            .borrow()
            .pages()
            .unwrap()
            .current(),
        stage.scope
    );
}

#[test]
fn clicking_or_pressing_enter_on_list_rows_chosen_their_global_index() {
    let stage = scrolled_films_stage();
    let list = ids(1..=40);
    stage.view_as(TitlesMode::List);
    answer_pending_cards(&stage);
    stage.show();
    let page_ids = stage.page.borrow().visible_items();
    let rows = stage.rows();
    assert_eq!(rows.len(), page_ids.len());
    let offset = (0..rows.len())
        .find(|offset| {
            let label = &rows[*offset].title;
            stage.stage.exists(label) && {
                let row = stage.stage.find(label);
                let place = row.absolute_position();
                let size = row.size();
                let y = place.y + size.height / 2.0;
                (68.0..600.0).contains(&y)
            }
        })
        .expect("a visible row");
    let id = page_ids[offset];
    let global = list.iter().position(|each| *each == id).expect("a list id");
    assert!(global > 0);
    let label = rows[offset].title.clone();
    assert_eq!(label, format!("Film {}", id.0));
    stage.stage.click(&label);
    let expected = (
        stage.scope.0,
        ui::TitleKindUi::Films,
        format!("titles/{global}"),
    );
    assert_eq!(
        stage.take_chosen().as_slice(),
        std::slice::from_ref(&expected)
    );
    assert_eq!(
        stage.page.borrow().chosen(&expected.2),
        Some(TitlesIntent::Activate(id))
    );
    stage.stage.press(SlintKey::Return);
    assert_eq!(stage.take_chosen(), [expected]);
}

#[test]
fn the_grid_takes_the_focus_on_sort_and_moves_by_tab_and_arrows() {
    let stage = ready(TitleKind::Film, &ids(1..=40));
    assert_eq!(stage.stage.focus().0, stage.scope.0);
    assert_eq!(stage.stage.focused(), "sort");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "grid-view");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "list-view");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "titles/0");
    assert!(stage.stage.ring());
    let card = stage.stage.find("Film 1");
    let place = card.absolute_position();
    let art = card
        .query_descendants()
        .match_id("PosterCard::art")
        .find_first()
        .expect("the artwork");
    let ring = ring_near(&stage.stage, place.x, art.absolute_position().y, 252.0);
    assert!(near(ring.size().width, 168.0));
    stage.stage.press(SlintKey::RightArrow);
    assert_eq!(stage.stage.focused(), "titles/1");
    stage.stage.press(SlintKey::DownArrow);
    assert_eq!(stage.stage.focused(), "titles/5");
    stage.stage.press(SlintKey::LeftArrow);
    assert_eq!(stage.stage.focused(), "titles/4");
    stage.stage.press(SlintKey::UpArrow);
    assert_eq!(stage.stage.focused(), "titles/0");
    stage.stage.press(SlintKey::Backtab);
    assert_eq!(stage.stage.focused(), "list-view");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "titles/0");
}

#[test]
fn the_list_takes_the_focus_on_sort_and_moves_by_tab_and_arrows() {
    let stage = ready(TitleKind::Film, &ids(1..=40));
    stage.view_as(TitlesMode::List);
    assert_eq!(stage.stage.focus().0, stage.scope.0);
    assert_eq!(stage.stage.focused(), "sort");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "grid-view");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "list-view");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "titles/0");
    assert!(stage.stage.ring());
    let row = stage.stage.find("Film 1");
    let row_place = row.absolute_position();
    let row_size = row.size();
    let ring = ring_near(&stage.stage, row_place.x, row_place.y, 92.0);
    assert!(near(ring.size().width, row_size.width));
    stage.stage.press(SlintKey::DownArrow);
    assert_eq!(stage.stage.focused(), "titles/1");
    stage.stage.press(SlintKey::UpArrow);
    assert_eq!(stage.stage.focused(), "titles/0");
    stage.stage.press(SlintKey::Backtab);
    assert_eq!(stage.stage.focused(), "list-view");
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "titles/0");
}

#[test]
fn a_refreshed_grid_keeps_the_focus_on_its_title() {
    let stage = ready(TitleKind::Film, &ids(1..=8));
    for _ in 0..3 {
        stage.stage.press(SlintKey::Tab);
    }
    assert_eq!(stage.stage.focused(), "titles/0");
    stage.stage.press(SlintKey::RightArrow);
    assert_eq!(stage.stage.focused(), "titles/1");
    let before = stage.stage.bridge.0.shell.borrow().focus_state().park;
    stage.page.borrow_mut().refresh();
    stage.list(&[ItemId(2)]);
    stage.show();
    assert_eq!(stage.state().total, 1);
    assert_eq!(stage.stage.focused(), "titles/0");
    assert_eq!(
        stage.stage.bridge.0.shell.borrow().focus_state().park,
        before
    );
    // The element itself has the keyboard, not only the shell's record of it.
    stage.stage.press(SlintKey::Return);
    assert_eq!(stage.take_chosen().last().unwrap().2, "titles/0");
}

#[test]
fn a_refreshed_list_keeps_the_focus_on_its_title() {
    let stage = ready(TitleKind::Film, &ids(1..=4));
    stage.view_as(TitlesMode::List);
    for _ in 0..3 {
        stage.stage.press(SlintKey::Tab);
    }
    assert_eq!(stage.stage.focused(), "titles/0");
    stage.stage.press(SlintKey::DownArrow);
    assert_eq!(stage.stage.focused(), "titles/1");
    let before = stage.stage.bridge.0.shell.borrow().focus_state().park;
    stage.page.borrow_mut().refresh();
    stage.list(&[ItemId(2)]);
    stage.show();
    assert_eq!(stage.state().total, 1);
    assert_eq!(stage.stage.focused(), "titles/0");
    assert_eq!(
        stage.stage.bridge.0.shell.borrow().focus_state().park,
        before
    );
    // The element itself has the keyboard, not only the shell's record of it.
    stage.stage.press(SlintKey::Return);
    assert_eq!(stage.take_chosen().last().unwrap().2, "titles/0");
}

/// Titles added before the focused one push it to a number that had no element when the list arrived.
fn title_moves_past_the_built_cells(mode: TitlesMode) {
    let stage = ready(TitleKind::Film, &ids(1..=4));
    stage.view_as(mode);
    for _ in 0..3 {
        stage.stage.press(SlintKey::Tab);
    }
    assert_eq!(stage.stage.focused(), "titles/0");
    stage.page.borrow_mut().refresh();
    let added: Vec<ItemId> = ids(5..=9).into_iter().chain(ids(1..=4)).collect();
    stage.list(&added);
    stage.show();
    assert_eq!(stage.stage.focused(), "titles/5");
    stage.stage.press(SlintKey::Return);
    assert_eq!(stage.take_chosen().last().unwrap().2, "titles/5");
}

#[test]
fn a_grid_title_that_moves_past_the_built_cells_keeps_the_keyboard() {
    title_moves_past_the_built_cells(TitlesMode::Grid);
}

#[test]
fn a_list_title_that_moves_past_the_built_cells_keeps_the_keyboard() {
    title_moves_past_the_built_cells(TitlesMode::List);
}

#[test]
fn a_refresh_that_removes_every_title_gives_the_keyboard_to_sort() {
    let stage = ready(TitleKind::Film, &ids(1..=4));
    for _ in 0..3 {
        stage.stage.press(SlintKey::Tab);
    }
    assert_eq!(stage.stage.focused(), "titles/0");
    stage.page.borrow_mut().refresh();
    stage.list(&[]);
    stage.show();
    assert_eq!(stage.stage.focused(), "sort");
    stage.stage.press(SlintKey::Return);
    assert_eq!(stage.opened().len(), 1);
}

/// Four films whose first, second and fourth share a poster key, rendered in a grid.
fn shared_key_stage() -> TitlesStage {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    stage.list(&ids(10..=13));
    stage.show();
    let request = stage.pending_cards().expect("cards");
    let cards: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| {
            let poster = if id.0 == 12 { "other" } else { "shared" };
            let card = rich_film(id.0, &format!("Film {}", id.0), Some(poster));
            let placeholder = [u8::try_from(id.0).unwrap(), 2, 3];
            data(card, Some(placeholder))
        })
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    stage
}

/// The picture requests of the stage's grid, in row order.
fn row_requests(stage: &TitlesStage) -> Vec<PictureRequest> {
    let model = stage.stage.bridge.0.titles.borrow();
    model
        .films
        .requests
        .iter()
        .map(|request| request.clone().expect("a request"))
        .collect()
}

#[test]
fn pictures_match_shared_keys_and_sizes_keeping_grid_elements() {
    let stage = shared_key_stage();
    let list = ids(10..=13);
    let elements: Vec<ElementHandle> = list
        .iter()
        .map(|id| stage.stage.find(&format!("Film {}", id.0)))
        .collect();
    let requests = row_requests(&stage);
    let shared: Vec<_> = requests
        .iter()
        .enumerate()
        .filter_map(|(index, request)| (request.key == "shared").then_some(index))
        .collect();
    assert_eq!(shared, [0, 1, 3]);
    let mut row_size = requests[0].clone();
    row_size.size = PictureSize::Row;
    let row_only = picture(2, 3);
    stage.stage.bridge.apply_pictures(&[(row_size, row_only)]);
    assert!(
        stage
            .rows()
            .iter()
            .all(|row| row.source == slint::Image::default()),
        "another size does not match"
    );
    let shared_image = picture(8, 12);
    let duplicate = picture(16, 24);
    let unknown = PictureRequest {
        key: "unknown".to_owned(),
        item: ItemId(999),
        size: PictureSize::Grid,
    };
    stage.stage.bridge.apply_pictures(&[
        (requests[0].clone(), shared_image.clone()),
        (requests[1].clone(), duplicate.clone()),
        (unknown, picture(3, 4)),
    ]);
    let rows = stage.rows();
    for index in &shared {
        assert_eq!(rows[*index].source, shared_image, "shared row {index}");
        assert_eq!(rows[*index].placeholder, {
            let id = 10 + i64::try_from(*index).unwrap();
            slint::Color::from_rgb_u8(u8::try_from(id).unwrap(), 2, 3)
        });
    }
    assert_eq!(rows[2].source, slint::Image::default(), "another key");
    for element in &elements {
        assert!(
            element.is_valid(),
            "a row element stays after apply_pictures"
        );
    }
    let other = picture(9, 14);
    let other_duplicate = picture(11, 15);
    stage.stage.bridge.apply_pictures(&[
        (requests[2].clone(), other.clone()),
        (requests[2].clone(), other_duplicate),
    ]);
    let rows = stage.rows();
    assert_eq!(rows[2].source, other, "the first duplicate picture wins");
    for index in &shared {
        assert_eq!(rows[*index].source, shared_image);
    }
    for element in &elements {
        assert!(element.is_valid());
    }
}

#[test]
fn list_rows_match_shared_pictures_by_row_size() {
    let stage = shared_key_stage();
    stage.view_as(TitlesMode::List);
    let list_row = stage.stage.find("Film 12");
    let requests = row_requests(&stage);
    assert!(
        requests
            .iter()
            .all(|request| request.size == PictureSize::Row)
    );
    let row_image = picture(5, 7);
    stage
        .stage
        .bridge
        .apply_pictures(&[(requests[2].clone(), row_image.clone())]);
    assert!(list_row.is_valid(), "a list row element stays");
    assert_eq!(stage.rows()[2].source, row_image);
    let mut grid_request = requests[2].clone();
    grid_request.size = PictureSize::Grid;
    stage
        .stage
        .bridge
        .apply_pictures(&[(grid_request, picture(1, 1))]);
    assert_eq!(stage.rows()[2].source, row_image, "grid size is ignored");
}

#[test]
fn clearing_pictures_resets_the_tab_and_drops_a_folder() {
    let stage = six_placeholder_cards();
    stage.show();
    stage
        .stage
        .bridge
        .clear_pictures(stage.scope, Some(TitleKind::Film));
    let view = stage.state();
    assert_eq!(view.total, 0);
    assert_eq!(view.cells.row_count(), 0);
    assert!(view.note);
    assert_eq!(view.note_body, "Looking…");
    assert_eq!(view.count, "");
    assert_eq!(view.sort_label, "Recently added");
    let model = stage.stage.bridge.0.titles.borrow();
    assert!(model.films.cells.row_count() == 0);
    assert!(model.films.requests.is_empty());
    assert_eq!(stage.kind, TitleKind::Film);
    drop(model);
    // clear_pictures for a folder drops its model if present; without one it does nothing.
    let folder_scope = Scope(77);
    stage
        .stage
        .bridge
        .0
        .folders
        .borrow_mut()
        .insert(folder_scope.0, crate::bind::files::Folder::default());
    stage.stage.bridge.clear_pictures(folder_scope, None);
    assert!(
        !stage
            .stage
            .bridge
            .0
            .folders
            .borrow()
            .contains_key(&folder_scope.0)
    );
    stage.stage.bridge.clear_pictures(Scope(78), None);
}

#[test]
fn cards_show_their_states_and_described_bulbs() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    stage.list(&ids(1..=4));
    stage.show();
    let request = stage.pending_cards().expect("cards");
    let cards: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| {
            let mut card = rich_film(id.0, &format!("Film {}", id.0), Some("poster"));
            match id.0 {
                1 => {}
                2 => {
                    card.progress = Progress::InProgress;
                    card.state.position = MediaTime::from_nanos(44 * MINUTE);
                }
                3 => card.progress = Progress::Watched,
                _ => {
                    card.progress = Progress::InProgress;
                    card.state.position = MediaTime::from_nanos(999 * MINUTE);
                }
            }
            data(card, None)
        })
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    let rows = stage.rows();
    assert_eq!(rows[0].state, ui::TitleStateUi::Unwatched);
    assert_eq!(rows[0].lit, 0);
    assert_eq!(rows[1].state, ui::TitleStateUi::InProgress);
    assert_eq!(rows[1].lit, 6);
    assert_eq!(rows[2].state, ui::TitleStateUi::Watched);
    assert_eq!(rows[2].lit, 0);
    assert_eq!(rows[3].state, ui::TitleStateUi::InProgress);
    assert_eq!(rows[3].lit, 12);
    let card = stage.stage.find("Film 1");
    assert_eq!(card.accessible_role(), Some(AccessibleRole::Button));
    assert_eq!(card.accessible_label().as_deref(), Some("Film 1"));
    assert_eq!(
        card.accessible_description().as_deref(),
        Some("1987, Unwatched")
    );
    assert_eq!(expected_card_description(1), "1987, Unwatched");
    // The bullets inside the cards add no progress indicator.
    let indicators = ElementQuery::from_root(&stage.stage.window)
        .match_accessible_role(AccessibleRole::ProgressIndicator)
        .find_all();
    assert!(indicators.is_empty(), "{}", indicators.len());
    assert!(stage.state().cells.row_count() == 4);
    // The list rows describe their bulbs too and add no progress indicator.
    stage.view_as(TitlesMode::List);
    let rows = stage.rows();
    assert_eq!(rows[1].state, ui::TitleStateUi::InProgress);
    let indicators = ElementQuery::from_root(&stage.stage.window)
        .match_accessible_role(AccessibleRole::ProgressIndicator)
        .find_all();
    assert!(indicators.is_empty(), "{}", indicators.len());
}

/// How many bulbs exist, hidden ones too, which the element queries of the testing backend pass over.
fn created_bulbs(stage: &TitlesStage) -> usize {
    let window = WindowInner::from_pub(stage.stage.window.window()).component();
    let mut bulbs = 0;
    ItemRc::new_root(window).visit_descendants(|item| {
        for element in 0..item.element_count().expect("debug info") {
            let names = item.element_type_names_and_ids(element).unwrap_or_default();
            bulbs += usize::from(names.iter().any(|(_, id)| id == "Bulb::light"));
        }
        ControlFlow::<()>::Continue(())
    });
    bulbs
}

#[test]
fn only_cards_in_progress_create_bulbs() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    stage.list(&ids(1..=3));
    stage.show();
    let request = stage.pending_cards().expect("cards");
    let cards: Vec<TitleData> = request
        .ids
        .iter()
        .map(|id| {
            let mut card = rich_film(id.0, &format!("Film {}", id.0), Some("poster"));
            match id.0 {
                1 => {}
                2 => {
                    card.progress = Progress::InProgress;
                    card.state.position = MediaTime::from_nanos(44 * MINUTE);
                }
                _ => card.progress = Progress::Watched,
            }
            data(card, None)
        })
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    assert_eq!(
        created_bulbs(&stage),
        12,
        "one row, for the card in progress"
    );
    let lit: Vec<bool> = stage
        .stage
        .find("Film 2")
        .query_descendants()
        .match_id("Bulb::light")
        .find_all()
        .iter()
        .map(|bulb| bulb.computed_opacity() > 0.5)
        .collect();
    assert_eq!(lit.len(), 12);
    assert!(lit[..6].iter().all(|lit| *lit), "{lit:?}");
    assert!(!lit[6..].iter().any(|lit| *lit), "{lit:?}");
}

#[test]
fn titles_layout_is_virtualised_and_picture_requests_are_for_the_span_only() {
    let stage = ready(TitleKind::Show, &[ItemId(40), ItemId(10), ItemId(30)]);
    let view = stage.state();
    assert_eq!(view.total, 3);
    assert_eq!(view.count, "3 shows");
    let rows = stage.rows();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].title, "Show 40");
    assert_eq!(rows[1].title, "Show 10");
    assert_eq!(rows[2].title, "Show 30");
    assert_eq!(rows[0].line, "2 seasons");
    let page = stage.page.borrow();
    assert_eq!(page.visible_items(), [ItemId(40), ItemId(10), ItemId(30)]);
    let wanted = page.wanted();
    assert_eq!(wanted.len(), 3);
    assert!(
        wanted
            .iter()
            .all(|request| request.size == PictureSize::Grid)
    );
}

#[test]
fn unloaded_cells_are_loading_cards() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.genres(&[]);
    stage.list(&[ItemId(4)]);
    stage.show();
    // The span reported itself during the settle; show again before the cards arrive.
    stage.show();
    let request = stage.pending_cards().expect("cards for the span");
    assert_eq!(request.ids, [ItemId(4)]);
    let view = stage.state();
    assert_eq!(view.total, 1);
    let row = view.cells.row_data(0).expect("a loading row");
    assert_eq!(row.state, ui::TitleStateUi::Loading);
    assert_eq!(row.lit, 0);
    assert_eq!(row.title, "");
    assert_eq!(row.line, "");
    assert_eq!(row.genres, "");
    assert_eq!(row.year, "");
    assert_eq!(row.length, "");
    assert_eq!(row.score, "");
    assert_eq!(row.description, "");
    assert_eq!(row.source, slint::Image::default());
    assert_eq!(
        row.placeholder,
        ui::Palette::get(&stage.stage.window).get_velvet()
    );
    // The list row shows no status while waiting for its card.
    stage.view_as(TitlesMode::List);
    let row = stage.state().cells.row_data(0).expect("a loading row");
    assert_eq!(row.state, ui::TitleStateUi::Loading);
    assert_eq!(
        ElementHandle::find_by_element_type_name(&stage.stage.window, "TitleListRow").count(),
        1
    );
}

fn no_picture(_: &PictureRequest) -> Option<slint::Image> {
    None
}

#[test]
fn a_bridge_without_its_window_shows_and_clears_titles() {
    let stage = Stage::new();
    let bridge = stage.bridge.clone();
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 7);
    // The same resolver with the window and without it covers both sides of the upgrade.
    bridge.show_titles(Scope(2), TitleKind::Film, &mut page, &strings, no_picture);
    stage.window.hide().unwrap();
    drop(stage);
    bridge.show_titles(Scope(2), TitleKind::Film, &mut page, &strings, no_picture);
    bridge.clear_titles(TitleKind::Film);
    bridge.clear_titles(TitleKind::Show);
}

fn show_cards(stage: &TitlesStage) {
    let request = stage.pending_cards().expect("show cards");
    let cards = request
        .ids
        .iter()
        .map(|id| {
            let mut card = show(id.0, &format!("Show {}", id.0), 2, 8);
            if id.0 == 2 {
                card.poster = Some("poster-2".to_owned());
                card.wash = Some([4, 5, 6]);
                data(card, Some([4, 5, 6]))
            } else {
                data(card, None)
            }
        })
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
}

fn load_film_tab(stage: &TitlesStage) -> TitlesPage {
    let mut films_page = TitlesPage::new(TitleKind::Film, 2);
    let list = films_page.needs_list().unwrap();
    assert!(films_page.list(TitlesListData {
        visit: list.visit,
        request: list.request,
        kind: list.kind,
        ids: vec![ItemId(9)],
    }));
    let change = films_page.visible(0, 1);
    let cards = change.cards.expect("the film's cards");
    assert!(films_page.cards(TitlesCardsData {
        request: cards.request,
        kind: cards.kind,
        cards: vec![data(
            rich_film(9, "Film 9", Some("poster-9")),
            Some([7, 8, 9]),
        )],
    }));
    stage.stage.bridge.show_titles(
        stage.scope,
        TitleKind::Film,
        &mut films_page,
        &Strings::english(),
        |_| None,
    );
    films_page
}

#[test]
fn pictures_update_both_tabs_and_missing_rows_are_safe() {
    let stage = TitlesStage::new(TitleKind::Show);
    stage.genres(&[]);
    stage.list(&[ItemId(1), ItemId(2)]);
    stage.show();
    show_cards(&stage);
    let rows = stage.rows();
    assert_eq!(rows[0].source, slint::Image::default());
    assert_eq!(
        rows[0].placeholder,
        ui::Palette::get(&stage.stage.window).get_velvet()
    );
    assert_eq!(rows[1].source, slint::Image::default());
    assert_eq!(rows[1].placeholder, slint::Color::from_rgb_u8(4, 5, 6));
    let _films_page = load_film_tab(&stage);
    let (film_request, show_request) = {
        let model = stage.stage.bridge.0.titles.borrow();
        (
            model.films.requests[0].clone().expect("a film request"),
            model.shows.requests[1].clone().expect("a show request"),
        )
    };
    let film_image = picture(3, 4);
    let show_image = picture(5, 6);
    stage.stage.bridge.apply_pictures(&[
        (film_request, film_image.clone()),
        (show_request, show_image.clone()),
    ]);
    let bridge = ui::TitlesBridge::get(&stage.stage.window);
    assert_eq!(
        bridge.get_shows().cells.row_data(1).unwrap().source,
        show_image
    );
    assert_eq!(
        bridge.get_films().cells.row_data(0).unwrap().source,
        film_image
    );
    // A request without a row is ignored.
    let extra = PictureRequest {
        key: "extra".to_owned(),
        item: ItemId(99),
        size: PictureSize::Grid,
    };
    {
        let mut model = stage.stage.bridge.0.titles.borrow_mut();
        model.shows.requests.push(Some(extra.clone()));
    }
    stage.stage.bridge.apply_pictures(&[(extra, picture(1, 1))]);
    // Clearing Shows leaves Films; clearing Films resets it to looking.
    stage.stage.bridge.clear_titles(TitleKind::Show);
    let bridge = ui::TitlesBridge::get(&stage.stage.window);
    assert_eq!(bridge.get_shows().total, 0);
    assert_eq!(bridge.get_shows().cells.row_count(), 0);
    assert_eq!(bridge.get_shows().note_body, "Looking…");
    assert_eq!(bridge.get_films().total, 1);
    assert_eq!(
        bridge.get_films().cells.row_data(0).unwrap().source,
        film_image
    );
    stage.stage.bridge.clear_titles(TitleKind::Film);
    let bridge = ui::TitlesBridge::get(&stage.stage.window);
    assert_eq!(bridge.get_films().total, 0);
    assert_eq!(bridge.get_films().note_body, "Looking…");
}

#[test]
fn a_long_list_creates_only_the_visible_rows() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.page.borrow_mut().set_view(TitlesMode::List);
    stage.genres(&[]);
    let list: Vec<ItemId> = (0..10_000).map(|index| ItemId(20_000 - index)).collect();
    stage.list(&list);
    stage.show();
    let request = stage.pending_cards().expect("cards for the visible rows");
    assert!(
        !request.ids.is_empty() && request.ids.len() < 40,
        "{}",
        request.ids.len()
    );
    let span = *stage.visible().last().unwrap();
    assert_eq!(usize::try_from(span.2).unwrap(), 0);
    assert!(usize::try_from(span.3).unwrap() < 40);
    assert_eq!(request.ids, stage.page.borrow().visible_items());
    assert_eq!(
        request.ids,
        list[usize::try_from(span.2).unwrap()..usize::try_from(span.3).unwrap()]
    );
    let cards = request
        .ids
        .iter()
        .map(|id| data(rich_film(id.0, &format!("Film {}", id.0), None), None))
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    let rows = stage.rows();
    assert_eq!(rows.len(), request.ids.len());
    for (offset, id) in request.ids.iter().enumerate() {
        assert_eq!(rows[offset].title, format!("Film {}", id.0));
    }
    assert!(stage.stage.exists(&format!("Film {}", list[0].0)));
    stage.stage.wheel(480.0, 400.0, -5000.0);
    let moved = *stage.visible().last().unwrap();
    assert!(moved.2 > 0);
    let request = stage.pending_cards().expect("cards for the new rows");
    assert!(request.ids.len() < 40);
    assert_eq!(request.ids, stage.page.borrow().visible_items());
    assert_eq!(
        request.ids,
        list[usize::try_from(moved.2).unwrap()..usize::try_from(moved.3).unwrap()]
    );
    // Scrolling to the end clamps.
    stage.stage.wheel(480.0, 400.0, -1e7);
    let end = *stage.visible().last().unwrap();
    assert!(usize::try_from(end.3).unwrap() <= 10_000);
    assert!(stage.built().end <= 10_000);
}

fn row_labels(stage: &Stage, title: &str) -> Vec<ElementHandle> {
    stage
        .find(title)
        .query_descendants()
        .match_type_name("Label")
        .find_all()
}

#[test]
fn list_rows_align_columns_and_show_episodes_when_there_are_no_seasons() {
    let stage = TitlesStage::new(TitleKind::Film);
    stage.page.borrow_mut().set_view(TitlesMode::List);
    stage.genres(&[]);
    stage.list(&[ItemId(2), ItemId(7)]);
    stage.show();
    let request = stage.pending_cards().expect("cards");
    let cards = request
        .ids
        .iter()
        .map(|id| {
            if id.0 == 2 {
                let mut card = film(
                    2,
                    "A very long film title that must elide without moving the columns",
                );
                card.poster = None;
                data(card, None)
            } else {
                let card = show(7, "Short", 0, 3);
                data(card, Some([9, 8, 7]))
            }
        })
        .collect();
    stage.put_cards(&request, cards);
    stage.show();
    let rows = stage.rows();
    assert_eq!(
        rows[0].title,
        "A very long film title that must elide without moving the columns"
    );
    assert_eq!(rows[0].line, "");
    assert_eq!(rows[0].year, "");
    assert_eq!(rows[0].length, "");
    assert_eq!(rows[0].score, "");
    assert_eq!(rows[0].genres, "");
    assert_eq!(rows[0].description, "Unwatched");
    assert_eq!(rows[1].title, "Short");
    assert_eq!(rows[1].line, "3 episodes");
    assert_eq!(rows[1].length, "3 episodes");
    assert_eq!(rows[1].description, "3 episodes, Unwatched");
    let first_row = stage.stage.find(&rows[0].title);
    let second_row = stage.stage.find("Short");
    assert!(near(first_row.size().width, 864.0));
    assert_eq!(first_row.accessible_role(), Some(AccessibleRole::ListItem));
    assert_eq!(
        first_row.accessible_label().as_deref(),
        Some(rows[0].title.as_str())
    );
    let first = row_labels(&stage.stage, &rows[0].title);
    let second = row_labels(&stage.stage, "Short");
    assert_eq!(first.len(), 6);
    assert_eq!(second.len(), 6);
    assert!(near(first[2].size().width, 120.0));
    assert!(near(first[3].size().width, 120.0));
    assert!(near(first[4].size().width, 72.0));
    for index in [2, 3, 4, 5] {
        assert!(
            near(
                first[index].absolute_position().x,
                second[index].absolute_position().x
            ),
            "column {index}: {} {}",
            first[index].absolute_position().x,
            second[index].absolute_position().x
        );
    }
    // The status column is 150 wide and keeps its right edge on both rows.
    let status = |row: &ElementHandle| {
        row.query_descendants()
            .match_id("TitleListRow::status")
            .find_first()
            .expect("the status column")
    };
    let first_status = status(&first_row);
    let second_status = status(&second_row);
    assert!(near(first_status.size().width, 150.0));
    assert!(near(second_status.size().width, 150.0));
    assert!(near(
        first_status.absolute_position().x,
        second_status.absolute_position().x
    ));
    assert!(near(
        first_status.absolute_position().x + first_status.size().width,
        first_row.absolute_position().x + first_row.size().width - 12.0
    ));
    assert!(near(
        second_status.absolute_position().x + second_status.size().width,
        second_row.absolute_position().x + second_row.size().width - 12.0
    ));
}

fn ring_near(stage: &Stage, x: f32, y: f32, height: f32) -> ElementHandle {
    let ring = ElementHandle::find_by_element_id(&stage.window, "Control::ring").find(|ring| {
        let place = ring.absolute_position();
        near(place.x, x) && near(place.y, y) && near(ring.size().height, height)
    });
    ring.unwrap_or_else(|| panic!("no ring at {x}, {y} with height {height}"))
}

#[test]
fn grid_layout_and_focus_ring_cover_the_artwork_only() {
    let stage = ready(TitleKind::Film, &ids(1..=8));
    let card = stage.stage.find("Film 1");
    let (place, size) = (card.absolute_position(), card.size());
    assert!(near(size.width, 168.0) && near(size.height, 315.0));
    let art = card
        .query_descendants()
        .match_id("PosterCard::art")
        .find_first()
        .expect("the artwork");
    assert!(near(art.absolute_position().x, place.x));
    assert!(near(art.absolute_position().y, place.y));
    assert!(near(art.size().width, 168.0) && near(art.size().height, 252.0));
    let labels = card.query_descendants().match_type_name("Label").find_all();
    assert_eq!(labels.len(), 2);
    assert!(near(labels[0].absolute_position().y - place.y, 262.0));
    assert!(near(
        labels[1].absolute_position().y - labels[0].absolute_position().y,
        labels[0].size().height + 3.0
    ));
    // The focus ring goes around the artwork, not the texts below it.
    stage.stage.click("Film 1");
    stage.stage.press("x");
    assert!(stage.stage.ring());
    let ring = ring_near(&stage.stage, place.x, art.absolute_position().y, 252.0);
    assert!(near(ring.size().width, 168.0));
    // The list row rings all of it.
    stage.view_as(TitlesMode::List);
    let row = stage.stage.find("Film 1");
    let (row_place, row_size) = (row.absolute_position(), row.size());
    assert!(near(row_size.width, 864.0) && near(row_size.height, 92.0));
    stage.stage.click("Film 1");
    stage.stage.press("x");
    let ring = ring_near(&stage.stage, row_place.x, row_place.y, 92.0);
    assert!(near(ring.size().width, row_size.width));
}

#[test]
fn reduced_motion_turns_off_lift_and_artwork_fade() {
    let stage = ready(TitleKind::Film, &ids(1..=8));
    let card = stage.stage.find("Film 1");
    let art = card
        .query_descendants()
        .match_id("PosterCard::art")
        .find_first()
        .expect("the artwork");
    let picture_element = card
        .query_descendants()
        .match_id("Artwork::picture")
        .find_first()
        .expect("the picture");
    let top = art.absolute_position().y;
    stage.stage.bridge.set_reduced_motion(true);
    stage.stage.settle();
    // The lift is instant.
    let (x, y) = Stage::middle(&card);
    stage.stage.move_pointer(x, y);
    stage.stage.pass(1);
    assert!(near(art.absolute_position().y, top - 3.0));
    stage.stage.move_pointer(20.0, 580.0);
    stage.stage.pass(1);
    assert!(near(art.absolute_position().y, top));
    // The artwork fades in at once.
    let request = {
        let model = stage.stage.bridge.0.titles.borrow();
        model.films.requests[0].clone().expect("a picture request")
    };
    let image = picture(12, 18);
    stage.stage.bridge.apply_pictures(&[(request, image)]);
    stage.stage.settle();
    assert!(near(picture_element.computed_opacity(), 1.0));
}

#[test]
fn lift_and_artwork_fade_animate_without_reduced_motion() {
    let stage = ready(TitleKind::Film, &ids(1..=8));
    let card = stage.stage.find("Film 1");
    let art = card
        .query_descendants()
        .match_id("PosterCard::art")
        .find_first()
        .expect("the artwork");
    let top = art.absolute_position().y;
    let (x, y) = Stage::middle(&card);
    stage.stage.move_pointer(x, y);
    stage.stage.pass(1);
    let raised = art.absolute_position().y;
    assert!(raised < top && raised > top - 3.0, "{raised} {top}");
    stage.stage.pass(200);
    assert!(near(art.absolute_position().y, top - 3.0));
    let picture_element = card
        .query_descendants()
        .match_id("Artwork::picture")
        .find_first()
        .expect("the picture");
    let request = {
        let model = stage.stage.bridge.0.titles.borrow();
        model.films.requests[0].clone().expect("a picture request")
    };
    // Reading the opacity first evaluates the placeholder state (0), as drawing does.
    assert!(near(picture_element.computed_opacity(), 0.0));
    stage
        .stage
        .bridge
        .apply_pictures(&[(request, picture(14, 20))]);
    stage.stage.pass(1);
    stage.stage.pass(80);
    let opacity = picture_element.computed_opacity();
    assert!(opacity > 0.0 && opacity < 1.0, "{opacity}");
    stage.stage.pass(400);
    assert!(near(picture_element.computed_opacity(), 1.0));
}

#[test]
fn tab_leaves_the_grid_and_shift_tab_enters_at_its_last_item() {
    let stage = ready(TitleKind::Film, &ids(1..=4));
    for _ in 0..3 {
        stage.stage.press(SlintKey::Tab);
    }
    assert_eq!(stage.stage.focused(), "titles/0");
    for _ in 0..3 {
        stage.stage.press(SlintKey::RightArrow);
    }
    assert_eq!(stage.stage.focused(), "titles/3");
    // Tab leaves the last item for the top bar.
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "home");
    // Shift+Tab comes back to the last item, not the one it left.
    stage.stage.press(SlintKey::Backtab);
    assert_eq!(stage.stage.focused(), "titles/3");
}

#[test]
fn tab_leaves_the_list_and_shift_tab_enters_at_its_last_item() {
    let stage = ready(TitleKind::Film, &ids(1..=4));
    stage.view_as(TitlesMode::List);
    for _ in 0..3 {
        stage.stage.press(SlintKey::Tab);
    }
    assert_eq!(stage.stage.focused(), "titles/0");
    for _ in 0..3 {
        stage.stage.press(SlintKey::DownArrow);
    }
    assert_eq!(stage.stage.focused(), "titles/3");
    // Tab leaves the last item for the top bar.
    stage.stage.press(SlintKey::Tab);
    assert_eq!(stage.stage.focused(), "home");
    // Shift+Tab comes back to the last item, not the one it left.
    stage.stage.press(SlintKey::Backtab);
    assert_eq!(stage.stage.focused(), "titles/3");
}
