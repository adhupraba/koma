//! The Films page of the gallery: every state of the `TitlesScreen` with made-up titles and pictures.

use super::bind::Bridge;
use super::{Strings, ui};
use koma_core::{
    Card, CardKind, ItemId, ItemState, MediaTime, Progress, TitleKind, TitleOrder, TitleQuery,
};
use koma_ui::data::{PictureRequest, TitleData, TitlesCardsData, TitlesGenresData, TitlesListData};
use koma_ui::focus::{Rect, Scope};
use koma_ui::nav::Tab;
use koma_ui::shell::Anchor;
use koma_ui::titles::{
    CardsRequest, ShowFilter, TitlesChoice, TitlesIntent, TitlesMode, TitlesPage,
};
use slint::{ComponentHandle, Global, Image, Model};
use std::cell::RefCell;
use std::io::Write as _;
use std::rc::Rc;

const COUNT: i64 = 10_000;
const MINUTE: i64 = 60_000_000_000;
const GENRES: [&str; 3] = ["Drama", "Western", "Animated"];

fn log(message: &str) {
    let _ = writeln!(std::io::stderr(), "titles callback: {message}");
}

fn whole(number: i32) -> usize {
    usize::try_from(number).unwrap_or(0)
}

fn current(bridge: &Bridge) -> Scope {
    bridge
        .update(|shell, _| shell.pages().map(koma_ui::pages::Pages::current))
        .unwrap_or(Scope(0))
}

/// The strings the gallery shows now: the pseudo-locale while its switch is on.
fn active_strings(window: &ui::AppWindow) -> Strings {
    if ui::Gallery::get(window).get_pseudo() {
        Strings::pseudo()
    } else {
        Strings::english()
    }
}

fn placeholder(id: i64) -> Option<[u8; 3]> {
    let red = (id * 17 + 40) % 100;
    let green = (id * 29 + 30) % 80;
    let blue = (id * 43 + 50) % 90;
    [
        u8::try_from(red).ok()?,
        u8::try_from(green).ok()?,
        u8::try_from(blue).ok()?,
    ]
    .into()
}

fn film_card(id: i64) -> Card {
    let (progress, position) = match id.rem_euclid(3) {
        0 => (Progress::Unwatched, 0),
        1 => (Progress::InProgress, (20 + id.rem_euclid(60)) * MINUTE),
        _ => (Progress::Watched, 0),
    };
    let wash = [
        u8::try_from((id * 37 + 30) % 200).unwrap_or(0),
        u8::try_from((id * 53 + 60) % 180).unwrap_or(0),
        u8::try_from((id * 71 + 90) % 160).unwrap_or(0),
    ];
    Card {
        id: ItemId(id),
        kind: CardKind::Film,
        key: None,
        title: format!("Film {id}"),
        show_title: None,
        year: Some(u16::try_from(1970 + id.rem_euclid(50)).unwrap_or(1970)),
        state: ItemState {
            position: MediaTime::from_nanos(position),
            watched: progress == Progress::Watched,
            favourite: false,
        },
        progress,
        poster: Some(format!("gallery-poster-{id}")),
        backdrop: None,
        blurhash: None,
        wash: Some(wash),
        length: Some(MediaTime::from_nanos((90 + id.rem_euclid(60)) * MINUTE)),
        rating_tenths: Some(u8::try_from((id * 7).rem_euclid(101)).unwrap_or(0)),
        genres: vec![if id.rem_euclid(2) == 0 {
            "Drama".to_owned()
        } else {
            "Western".to_owned()
        }],
    }
}

fn data(id: ItemId) -> TitleData {
    TitleData {
        placeholder: placeholder(id.0),
        card: film_card(id.0),
    }
}

fn ids_for(query: &TitleQuery) -> Vec<ItemId> {
    let mut ids: Vec<i64> = match query.order {
        TitleOrder::Added => (1..=COUNT).collect(),
        TitleOrder::Title | TitleOrder::Year | TitleOrder::Rating | TitleOrder::Length => {
            (1..=COUNT).rev().collect()
        }
    };
    if let Some(progress) = query.progress {
        ids.retain(|id| match progress {
            Progress::Unwatched => id.rem_euclid(3) == 0,
            Progress::InProgress => id.rem_euclid(3) == 1,
            Progress::Watched => id.rem_euclid(3) == 2,
        });
    }
    if let Some(genre) = &query.genre {
        ids.retain(|id| match genre.as_str() {
            "Drama" => id.rem_euclid(2) == 0,
            "Western" => id.rem_euclid(2) == 1,
            _ => false,
        });
    }
    ids.into_iter().map(ItemId).collect()
}

fn answer_genres(page: &mut TitlesPage) {
    if let Some(request) = page.needs_genres() {
        let names = GENRES.iter().map(|name| (*name).to_owned()).collect();
        page.genres(TitlesGenresData {
            visit: request.visit,
            request: request.request,
            kind: request.kind,
            names,
        });
    }
}

fn answer_list(page: &mut TitlesPage, ids: Option<Vec<ItemId>>) {
    if let Some(request) = page.needs_list() {
        let ids = ids.unwrap_or_else(|| ids_for(&request.query));
        page.list(TitlesListData {
            visit: request.visit,
            request: request.request,
            kind: request.kind,
            ids,
        });
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Grid,
    List,
    Loading,
    Empty,
    NoMatches,
}

struct State {
    page: TitlesPage,
    visit: u64,
    mode: Mode,
    scope: Scope,
    menu: Option<Scope>,
    /// The last span that the screen reported.
    span: Option<(usize, usize)>,
}

impl State {
    /// Gives the page the last reported span and answers the cards that its list asks for.
    fn answer_cards(&mut self) {
        let Some((first, end)) = self.span else {
            return;
        };
        let change = self.page.visible(first, end);
        if let Some(request) = change.cards {
            self.put_cards(&request);
        }
    }

    fn put_cards(&mut self, request: &CardsRequest) {
        let cards = request.ids.iter().map(|id| data(*id)).collect();
        self.page.cards(TitlesCardsData {
            request: request.request,
            kind: request.kind,
            cards,
        });
    }
}

fn page_for(visit: u64, mode: Mode) -> TitlesPage {
    let mut page = TitlesPage::new(TitleKind::Film, visit);
    answer_genres(&mut page);
    if mode == Mode::List {
        page.set_view(TitlesMode::List);
    }
    match mode {
        Mode::Loading => {}
        Mode::Empty => answer_list(&mut page, Some(Vec::new())),
        Mode::NoMatches => {
            page.apply(TitlesChoice::Show(ShowFilter::InProgress));
            page.apply(TitlesChoice::Genre(Some("Animated".to_owned())));
            answer_list(&mut page, None);
        }
        Mode::Grid | Mode::List => answer_list(&mut page, None),
    }
    page
}

fn state() -> State {
    State {
        page: page_for(1, Mode::Grid),
        visit: 1,
        mode: Mode::Grid,
        scope: Scope(0),
        menu: None,
        span: None,
    }
}

/// The Films page of the gallery and what its callbacks do.
#[derive(Clone)]
pub struct Demo {
    bridge: Bridge,
    window: slint::Weak<ui::AppWindow>,
    state: Rc<RefCell<State>>,
}

impl Demo {
    fn strings(&self) -> Strings {
        self.window
            .upgrade()
            .map_or_else(Strings::english, |window| active_strings(&window))
    }

    fn show(&self, scope: Scope) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let strings = active_strings(&window);
        let pictures = window.as_weak();
        let image = move |request: &PictureRequest| -> Option<Image> {
            let window = pictures.upgrade()?;
            let pictures = ui::Gallery::get(&window).get_pictures();
            let count = pictures.row_count();
            let count = i64::try_from(count).ok()?;
            if count == 0 {
                return None;
            }
            let index = usize::try_from(request.item.0.rem_euclid(count)).ok()?;
            pictures.row_data(index)
        };
        let mut state = self.state.borrow_mut();
        state.scope = scope;
        self.bridge
            .show_titles(scope, TitleKind::Film, &mut state.page, &strings, image);
    }

    /// Shows the page again with the strings that are active now, as after the pseudo-locale switch changes.
    pub fn refresh(&self) {
        let scope = self.state.borrow().scope;
        self.show(scope);
    }

    fn reset(&self, mode: Mode) {
        {
            let mut state = self.state.borrow_mut();
            state.visit += 1;
            state.mode = mode;
            state.menu = None;
            state.page = page_for(state.visit, mode);
            state.answer_cards();
        }
        let scope = current(&self.bridge);
        self.show(scope);
    }

    fn open_variant(&self, name: &str) {
        let mode = match name {
            "titles-grid" => Mode::Grid,
            "titles-list" => Mode::List,
            "titles-loading" => Mode::Loading,
            "titles-empty" => Mode::Empty,
            "titles-no-matches" => Mode::NoMatches,
            _ => return,
        };
        self.bridge
            .update(|shell, now| shell.open_tab(Tab::Films, now));
        self.reset(mode);
    }

    fn visible(&self, scope: Scope, kind: ui::TitleKindUi, first: i32, end: i32) {
        log(&format!("visible {first}..{end}"));
        if kind != ui::TitleKindUi::Films {
            return;
        }
        let mut state = self.state.borrow_mut();
        state.scope = scope;
        state.span = Some((whole(first), whole(end)));
        state.answer_cards();
        let mode = state.mode;
        drop(state);
        if mode != Mode::Loading {
            self.show(scope);
        }
    }

    fn chosen(&self, scope: Scope, kind: ui::TitleKindUi, node: &str) {
        log(&format!("chosen {node}"));
        if kind != ui::TitleKindUi::Films {
            return;
        }
        let intent = {
            let mut state = self.state.borrow_mut();
            state.scope = scope;
            state.page.chosen(node)
        };
        match intent {
            Some(TitlesIntent::SetView(mode)) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.page.set_view(mode);
                }
                self.show(scope);
            }
            Some(TitlesIntent::ClearFilters) => {
                {
                    let mut state = self.state.borrow_mut();
                    state.page.clear_filters();
                    answer_list(&mut state.page, None);
                    state.answer_cards();
                }
                self.show(scope);
            }
            Some(TitlesIntent::AddFiles) => {
                self.bridge
                    .update(|shell, now| shell.open_sheet("Add files", now));
            }
            Some(TitlesIntent::Activate(_)) => {
                self.bridge.update(|shell, now| {
                    shell.show_toast("The detail page comes later", None, now);
                });
            }
            None => {}
        }
    }

    fn open_sort(&self, scope: Scope, kind: ui::TitleKindUi, place: &ui::Place) {
        log(&format!("open-sort {}.{}", place.x, place.y));
        if kind != ui::TitleKindUi::Films {
            return;
        }
        let strings = self.strings();
        let items = self.state.borrow().page.menu_items(&strings);
        let anchor = Anchor {
            rect: Rect {
                x: place.x,
                y: place.y,
                width: place.width,
                height: place.height,
            },
            at_right: false,
        };
        let menu = self
            .bridge
            .update(|shell, now| shell.open_menu(items, anchor, now));
        let mut state = self.state.borrow_mut();
        state.menu = Some(menu);
        state.scope = scope;
    }

    /// Applies a choice of the sort menu; `true` when the menu is the titles menu.
    pub fn choose(&self, menu: Scope, token: i32) -> bool {
        let (choice, order) = {
            let state = self.state.borrow();
            if state.menu != Some(menu) {
                return false;
            }
            let choice = state.page.menu_choice(token);
            let order = matches!(choice, Some(TitlesChoice::Order(_)));
            (choice, order)
        };
        log(&format!("choose {token}"));
        let Some(choice) = choice else {
            return true;
        };
        let strings = self.strings();
        let (scope, items) = {
            let mut state = self.state.borrow_mut();
            state.page.apply(choice);
            answer_list(&mut state.page, None);
            state.answer_cards();
            let scope = state.scope;
            if !order {
                state.menu = None;
            }
            let items = state.page.menu_items(&strings);
            (scope, items)
        };
        if order {
            self.bridge
                .update(|shell, _| shell.refresh_menu(menu, items));
        }
        self.show(scope);
        true
    }

    fn pictures_ready(&self) {
        let scope = current(&self.bridge);
        self.show(scope);
    }
}

/// Fills the Films page and answers what is chosen there.
pub fn connect(window: &ui::AppWindow, bridge: &Bridge) -> Demo {
    let demo = Demo {
        bridge: bridge.clone(),
        window: window.as_weak(),
        state: Rc::new(RefCell::new(state())),
    };
    let bridge = ui::TitlesBridge::get(window);
    let opened = demo.clone();
    bridge.on_open_sort(move |scope, kind, place| {
        opened.open_sort(Scope(scope), kind, &place);
    });
    let chosen = demo.clone();
    bridge.on_chosen(move |scope, kind, node| {
        chosen.chosen(Scope(scope), kind, &node);
    });
    let visible = demo.clone();
    bridge.on_visible(move |scope, kind, first, end| {
        visible.visible(Scope(scope), kind, first, end);
    });
    let gallery = ui::Gallery::get(window);
    let variants = demo.clone();
    gallery.on_open_titles(move |name| {
        variants.open_variant(&name);
    });
    let ready = demo.clone();
    gallery.on_pictures_ready(move || {
        ready.pictures_ready();
    });
    demo.show(Scope(0));
    demo
}
