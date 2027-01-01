//! The [`TitlesPage`] state machine and the text, progress and menu helpers for the Films and Shows pages
//! (UI spec §2.2). What is shown of a title comes from its [`Card`] and the Fluent texts; nothing here names a Slint
//! type or reads a clock.
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::rc::Rc;

pub use koma_core::TitleKind;
use koma_core::{Card, CardKind, ItemId, Progress, TitleOrder, TitleQuery};

use crate::data::{
    PictureRequest, PictureSize, TitleData, TitlesCardsData, TitlesGenresData, TitlesListData,
};
use crate::files::Moved;
use crate::names::on_one_line;
use crate::overlay::Item;
use crate::strings::Strings;

/// The token of the Show submenu's "All" item.
const SHOW_ALL: i32 = 10;
/// The token of the Show submenu's "Unwatched" item.
const SHOW_UNWATCHED: i32 = 11;
/// The token of the Show submenu's "In progress" item.
const SHOW_IN_PROGRESS: i32 = 12;
/// The token of the Genre submenu's "Any genre" item.
const GENRE_ANY: i32 = 100;
/// The token of the Genre submenu's first genre.
const GENRE_FIRST: i32 = 101;

/// The node of the sort button.
const SORT_NODE: &str = "sort";
/// The node of the grid view button.
const GRID_VIEW_NODE: &str = "grid-view";
/// The node of the list view button.
const LIST_VIEW_NODE: &str = "list-view";
/// The node of the Clear filters link.
const CLEAR_FILTERS_NODE: &str = "clear-filters";
/// The node of the Add files button.
const ADD_FILES_NODE: &str = "add-files";

/// The most cards a titles page keeps in its cache.
pub const CARD_CACHE: usize = 512;

/// How the Films or Shows page shows its titles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlesMode {
    /// A wrapping grid of poster cards.
    Grid,
    /// A list of rows.
    List,
}

/// The Show filter of the sort menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShowFilter {
    /// Every title.
    #[default]
    All,
    /// Titles that have not been started.
    Unwatched,
    /// Titles that are in progress.
    InProgress,
}

/// How far the user is with a title, as a card or row shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleState {
    /// Never started.
    Unwatched,
    /// In progress, with the number of lit progress bulbs, from 1 to 12.
    InProgress(u8),
    /// Marked as watched.
    Watched,
}

/// A choice from the sort menu.
#[derive(Clone, PartialEq, Eq)]
pub enum TitlesChoice {
    /// An order of the list.
    Order(TitleOrder),
    /// A Show filter.
    Show(ShowFilter),
    /// A genre name, or `None` for any genre.
    Genre(Option<String>),
}

impl fmt::Debug for TitlesChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Order(order) => f.debug_tuple("Order").field(order).finish(),
            Self::Show(show) => f.debug_tuple("Show").field(show).finish(),
            Self::Genre(None) => f.write_str("Genre(None)"),
            Self::Genre(Some(_)) => f.write_str("Genre(Some(..))"),
        }
    }
}

/// The query of the library for the chosen kind, order and filters.
#[must_use]
pub fn query(
    kind: TitleKind,
    order: TitleOrder,
    show: ShowFilter,
    genre: Option<&str>,
) -> TitleQuery {
    let progress = match show {
        ShowFilter::All => None,
        ShowFilter::Unwatched => Some(Progress::Unwatched),
        ShowFilter::InProgress => Some(Progress::InProgress),
    };
    TitleQuery {
        kind: Some(kind),
        progress,
        genre: genre.map(str::to_owned),
        favourite: false,
        order,
        limit: None,
    }
}

/// How far the user is with a film or show, with the bulbs its card or row lights (D5).
#[must_use]
pub fn state(card: &Card) -> TitleState {
    match card.progress {
        Progress::Unwatched => TitleState::Unwatched,
        Progress::Watched => TitleState::Watched,
        Progress::InProgress => {
            let lit = match card.kind {
                CardKind::Show {
                    episodes, watched, ..
                } => bulbs(i128::from(watched) * 12, i128::from(episodes)),
                CardKind::Film | CardKind::Episode { .. } | CardKind::Other => bulbs(
                    i128::from(card.state.position.as_nanos()) * 12,
                    card.length
                        .map_or(0, |length| i128::from(length.as_nanos())),
                ),
            };
            TitleState::InProgress(lit)
        }
    }
}

/// `clamp(round(scaled / denominator), 1..=12)`, with halves away from zero; 1 without a ratio.
// The result is clamped to 1..=12, so the narrowing cast loses nothing.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn bulbs(scaled: i128, denominator: i128) -> u8 {
    if scaled <= 0 || denominator <= 0 {
        return 1;
    }
    let rounded = (2 * scaled + denominator) / (2 * denominator);
    rounded.clamp(1, 12) as u8
}

/// The line under a poster card's title: a film's year, or a show's seasons or episodes (D4).
#[must_use]
pub fn subtitle(card: &Card, strings: &Strings) -> String {
    match card.kind {
        CardKind::Show {
            seasons, episodes, ..
        } => {
            if seasons > 0 {
                strings.format("title-seasons", &[("count", seasons.into())])
            } else {
                strings.format("title-episodes", &[("count", episodes.into())])
            }
        }
        CardKind::Film | CardKind::Episode { .. } | CardKind::Other => {
            card.year.map_or_else(String::new, |year| year.to_string())
        }
    }
}

/// The length column of a list row: a film's running time as `Xh YYm`, or a show's subtitle (D8).
#[must_use]
pub fn length_label(card: &Card, strings: &Strings) -> String {
    if matches!(card.kind, CardKind::Show { .. }) {
        return subtitle(card, strings);
    }
    let Some(length) = card.length else {
        return String::new();
    };
    let minutes = (i128::from(length.as_nanos()) + 30_000_000_000) / 60_000_000_000;
    strings.format(
        "duration-hours-minutes",
        &[
            ("hours", (minutes / 60).to_string().into()),
            ("minutes", format!("{:02}", minutes % 60).into()),
        ],
    )
}

/// The score column of a list row, `NN%`, or empty without a rating (D8).
#[must_use]
pub fn score_label(card: &Card, strings: &Strings) -> String {
    card.rating_tenths.map_or_else(String::new, |rating| {
        strings.format("title-rating", &[("rating", i64::from(rating).into())])
    })
}

/// A card's genres joined with `", "`, without empty names (D8).
#[must_use]
pub fn genres_label(card: &Card) -> String {
    joined(card.genres.iter().map(String::as_str))
}

/// Joins non-empty pieces with `", "`.
fn joined<'a>(pieces: impl IntoIterator<Item = &'a str>) -> String {
    let pieces: Vec<&str> = pieces
        .into_iter()
        .filter(|piece| !piece.is_empty())
        .collect();
    pieces.join(", ")
}

/// The count line of the header, with active filters in lowercase (UI spec §2.2, D7).
#[must_use]
pub fn count_label(
    kind: TitleKind,
    count: usize,
    show: ShowFilter,
    genre: Option<&str>,
    strings: &Strings,
) -> String {
    let show_label = match show {
        ShowFilter::All => None,
        ShowFilter::Unwatched => Some(strings.text("count-unwatched")),
        ShowFilter::InProgress => Some(strings.text("count-in-progress")),
    };
    let genre_label = genre.map(str::to_lowercase);
    let filters = match (genre_label, show_label) {
        (None, None) => None,
        (Some(genre), None) => Some(genre),
        (None, Some(show)) => Some(show),
        (Some(first), Some(second)) => Some(strings.format(
            "titles-filters-join",
            &[("first", first.into()), ("second", second.into())],
        )),
    };
    let (base, filtered) = match kind {
        TitleKind::Film => ("titles-count-films", "titles-count-films-filtered"),
        TitleKind::Show => ("titles-count-shows", "titles-count-shows-filtered"),
    };
    match filters {
        None => strings.format(base, &[("count", count.into())]),
        Some(filters) => strings.format(
            filtered,
            &[("count", count.into()), ("filters", filters.into())],
        ),
    }
}

/// The sort button's text: the current order followed by active filters (D7).
#[must_use]
pub fn sort_label(
    order: TitleOrder,
    show: ShowFilter,
    genre: Option<&str>,
    strings: &Strings,
) -> String {
    let order_key = match order {
        TitleOrder::Added => "sort-added",
        TitleOrder::Title => "sort-title",
        TitleOrder::Year => "sort-year",
        TitleOrder::Rating => "sort-rating",
        TitleOrder::Length => "sort-length",
    };
    let show_label = match show {
        ShowFilter::All => None,
        ShowFilter::Unwatched => Some(strings.text("filter-unwatched")),
        ShowFilter::InProgress => Some(strings.text("filter-in-progress")),
    };
    let mut parts = vec![strings.text(order_key)];
    if let Some(genre) = genre {
        parts.push(genre.to_owned());
    }
    parts.extend(show_label);
    parts.join(", ")
}

/// The written state of a title: "Unwatched", "In progress" or "Watched".
#[must_use]
pub fn state_label(state: TitleState, strings: &Strings) -> String {
    let key = match state {
        TitleState::Unwatched => "state-unwatched",
        TitleState::InProgress(_) => "state-in-progress",
        TitleState::Watched => "state-watched",
    };
    strings.text(key)
}

/// What a screen reader says for a poster card: its subtitle line and its state (D8).
#[must_use]
pub fn description_card(card: &Card, strings: &Strings) -> String {
    let line = subtitle(card, strings);
    let state = state_label(state(card), strings);
    let pieces = [line, state];
    joined(pieces.iter().map(String::as_str))
}

/// What a screen reader says for a list row: its non-empty visible fields (D8).
#[must_use]
pub fn description_row(card: &Card, strings: &Strings) -> String {
    let genres = genres_label(card);
    let year = card.year.map_or_else(String::new, |year| year.to_string());
    let length = length_label(card, strings);
    let score = score_label(card, strings);
    let state = state_label(state(card), strings);
    let pieces = [genres, year, length, score, state];
    joined(pieces.iter().map(String::as_str))
}

/// The artwork request for a card's poster at `size`, or `None` without a poster.
#[must_use]
pub fn picture_request(card: &Card, size: PictureSize) -> Option<PictureRequest> {
    card.poster.as_ref().map(|key| PictureRequest {
        key: key.clone(),
        item: card.id,
        size,
    })
}

/// The items of the sort menu: orders, Show and Genre (D7).
#[must_use]
pub fn menu_items(
    order: TitleOrder,
    show: ShowFilter,
    genre: Option<&str>,
    genres: &[String],
    strings: &Strings,
) -> Vec<Item> {
    let mut items = vec![
        action(&strings.text("sort-added"), 0, order == TitleOrder::Added),
        action(&strings.text("sort-title"), 1, order == TitleOrder::Title),
        action(&strings.text("sort-year"), 2, order == TitleOrder::Year),
        action(&strings.text("sort-rating"), 3, order == TitleOrder::Rating),
        action(&strings.text("sort-length"), 4, order == TitleOrder::Length),
    ];
    for item in &mut items {
        item.keep_open = true;
    }
    items.push(Item::separator());

    let show_items = vec![
        action(
            &strings.text("filter-all"),
            SHOW_ALL,
            show == ShowFilter::All,
        ),
        action(
            &strings.text("filter-unwatched"),
            SHOW_UNWATCHED,
            show == ShowFilter::Unwatched,
        ),
        action(
            &strings.text("filter-in-progress"),
            SHOW_IN_PROGRESS,
            show == ShowFilter::InProgress,
        ),
    ];
    let mut show_menu = Item::opening(&strings.text("sort-show"), show_items);
    "funnel".clone_into(&mut show_menu.icon);
    items.push(show_menu);

    let mut genre_items = vec![action(
        &strings.text("filter-any-genre"),
        GENRE_ANY,
        genre.is_none(),
    )];
    for (token, name) in (GENRE_FIRST..).zip(genres) {
        let item = action(name, token, genre == Some(name.as_str()));
        genre_items.push(item);
    }
    let mut genre_menu = Item::opening(&strings.text("sort-genre"), genre_items);
    "tag".clone_into(&mut genre_menu.icon);
    items.push(genre_menu);
    items
}

/// A menu choice with its tick, closing the menu unless the caller sets `keep_open`.
fn action(label: &str, token: i32, tick: bool) -> Item {
    let mut item = Item::action(label, token);
    item.tick = Some(tick);
    item
}

/// What the token of a chosen menu item means, or `None` when it names no item.
#[must_use]
pub fn menu_choice(token: i32, genres: &[String]) -> Option<TitlesChoice> {
    match token {
        0 => Some(TitlesChoice::Order(TitleOrder::Added)),
        1 => Some(TitlesChoice::Order(TitleOrder::Title)),
        2 => Some(TitlesChoice::Order(TitleOrder::Year)),
        3 => Some(TitlesChoice::Order(TitleOrder::Rating)),
        4 => Some(TitlesChoice::Order(TitleOrder::Length)),
        SHOW_ALL => Some(TitlesChoice::Show(ShowFilter::All)),
        SHOW_UNWATCHED => Some(TitlesChoice::Show(ShowFilter::Unwatched)),
        SHOW_IN_PROGRESS => Some(TitlesChoice::Show(ShowFilter::InProgress)),
        GENRE_ANY => Some(TitlesChoice::Genre(None)),
        GENRE_FIRST.. => {
            // Tokens in this arm are at least `GENRE_FIRST`, so the cast loses nothing.
            #[allow(clippy::cast_sign_loss)]
            let index = (token - GENRE_FIRST) as usize;
            genres
                .get(index)
                .cloned()
                .map(|name| TitlesChoice::Genre(Some(name)))
        }
        _ => None,
    }
}

/// What the user asks for on a Films or Shows page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitlesIntent {
    /// Show the titles in this view.
    SetView(TitlesMode),
    /// Clear the Show and Genre filters.
    ClearFilters,
    /// Open this title.
    Activate(ItemId),
    /// Open the Add files sheet.
    AddFiles,
}

/// A request for the ids of the titles that match a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListRequest {
    /// The visit of the page that asks.
    pub visit: u64,
    /// The serial of the request.
    pub request: u64,
    /// Which kind of title the ids are.
    pub kind: TitleKind,
    /// The query to answer.
    pub query: TitleQuery,
}

/// A request for the genres of a kind of title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GenresRequest {
    /// The visit of the page that asks.
    pub visit: u64,
    /// The serial of the request.
    pub request: u64,
    /// Which kind of title the genres belong to.
    pub kind: TitleKind,
}

/// A request for the cards of a span of titles.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardsRequest {
    /// The serial of the request.
    pub request: u64,
    /// Which kind of title the cards are.
    pub kind: TitleKind,
    /// The ids of the cards that are missing or stale, in span order.
    pub ids: Vec<ItemId>,
}

/// What changed when the visible span of a titles page moved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VisibleChange {
    /// The cards to request, or `None` when nothing is missing or stale, or a request is in flight.
    pub cards: Option<CardsRequest>,
    /// The ids in the clamped span, in order.
    pub items: Vec<ItemId>,
    /// Whether the span or its cells changed.
    pub changed: bool,
}

/// One visible row of a Films or Shows page.
#[derive(Clone, PartialEq, Eq)]
pub struct TitleCell {
    /// The index of the title in the full list.
    pub index: usize,
    /// Whether its card has been loaded.
    pub loaded: bool,
    /// Its title.
    pub title: String,
    /// The line under its title: a year or a show's seasons or episodes.
    pub line: String,
    /// Its genres joined with `", "`.
    pub genres: String,
    /// Its year, empty when unknown.
    pub year: String,
    /// Its length, or a show's subtitle.
    pub length: String,
    /// Its score as `NN%`, empty when unknown.
    pub score: String,
    /// How far the user is with it.
    pub state: TitleState,
    /// The picture to request for it, or `None` without a poster or before its card loads.
    pub picture: Option<PictureRequest>,
    /// The dark placeholder colour behind its artwork.
    pub placeholder: Option<[u8; 3]>,
    /// What a screen reader says for the card or row.
    pub description: String,
}

impl fmt::Debug for TitleCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitleCell")
            .field("index", &self.index)
            .field("loaded", &self.loaded)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// What a titles page says in place of its list.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Note {
    /// The heading; empty for none.
    pub title: String,
    /// The text below it.
    pub body: String,
    /// Whether the Clear filters link is offered.
    pub clear_filters: bool,
    /// Whether the Add files button is offered.
    pub add_files: bool,
}

impl fmt::Debug for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Note")
            .field("clear_filters", &self.clear_filters)
            .field("add_files", &self.add_files)
            .finish_non_exhaustive()
    }
}

/// What a Films or Shows page shows.
#[derive(Clone, PartialEq, Eq)]
pub struct TitlesView {
    /// The count line, empty before the first list arrives.
    pub count: String,
    /// The sort button's text, including the active filters.
    pub sort_label: String,
    /// Whether the titles are shown in a grid.
    pub grid: bool,
    /// How many titles the last list has.
    pub total: usize,
    /// The cells of the visible span, in order.
    pub cells: Rc<Vec<TitleCell>>,
    /// What is said in place of a list, if anything.
    pub note: Option<Note>,
}

impl fmt::Debug for TitlesView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitlesView")
            .field("grid", &self.grid)
            .field("total", &self.total)
            .field("cells", &self.cells.len())
            .field("has_note", &self.note.is_some())
            .finish_non_exhaustive()
    }
}

/// The titles of the last accepted list and the filters that asked for them.
struct Listed {
    ids: Rc<Vec<ItemId>>,
    show: ShowFilter,
    genre: Option<String>,
}

/// A list request that is in flight and the query that asked for it.
struct ListSent {
    request: u64,
    query: TitleQuery,
    show: ShowFilter,
}

/// The state of one Films or Shows page: its query, request serials, list, genres, cards, visible span and focus
/// entries.
pub struct TitlesPage {
    kind: TitleKind,
    visit: u64,
    mode: TitlesMode,
    order: TitleOrder,
    show: ShowFilter,
    genre: Option<String>,
    listed: Option<Listed>,
    genres: Vec<String>,
    list_serial: u64,
    list_due: bool,
    list_in_flight: Option<ListSent>,
    genres_serial: u64,
    genres_due: bool,
    genres_in_flight: Option<u64>,
    cards: HashMap<ItemId, TitleData>,
    cards_stale: HashSet<ItemId>,
    cards_order: VecDeque<ItemId>,
    cards_serial: u64,
    cards_in_flight: Option<u64>,
    cards_requested: Vec<ItemId>,
    /// Titles an accepted cards answer left out, which have left the library. They are not asked for again until a new
    /// list, visit or refresh.
    cards_gone: HashSet<ItemId>,
    span: (usize, usize),
    visible_ids: Vec<ItemId>,
    shown: Vec<String>,
    shown_ids: Option<Rc<Vec<ItemId>>>,
}

impl fmt::Debug for TitlesPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TitlesPage")
            .field("kind", &self.kind)
            .field("visit", &self.visit)
            .field("mode", &self.mode)
            .field("order", &self.order)
            .field("show", &self.show)
            .field("has_genre", &self.genre.is_some())
            .field("ids", &self.listed.as_ref().map(|listed| listed.ids.len()))
            .field("genres", &self.genres.len())
            .field("cards", &self.cards.len())
            .field("span", &self.span)
            .finish_non_exhaustive()
    }
}

impl TitlesPage {
    /// The page of `kind` in visit `visit`, asking for its list and genres.
    #[must_use]
    pub fn new(kind: TitleKind, visit: u64) -> Self {
        let mut page = Self {
            kind,
            visit,
            mode: TitlesMode::Grid,
            order: TitleOrder::default(),
            show: ShowFilter::default(),
            genre: None,
            listed: None,
            genres: Vec::new(),
            list_serial: 0,
            list_due: false,
            list_in_flight: None,
            genres_serial: 0,
            genres_due: false,
            genres_in_flight: None,
            cards: HashMap::new(),
            cards_stale: HashSet::new(),
            cards_order: VecDeque::new(),
            cards_serial: 0,
            cards_in_flight: None,
            cards_requested: Vec::new(),
            cards_gone: HashSet::new(),
            span: (0, 0),
            visible_ids: Vec::new(),
            shown: Vec::new(),
            shown_ids: None,
        };
        page.need_list();
        page.need_genres();
        page
    }

    /// Which kind of title the page shows.
    #[must_use]
    pub fn kind(&self) -> TitleKind {
        self.kind
    }

    /// The visit the page is on.
    #[must_use]
    pub fn visit_number(&self) -> u64 {
        self.visit
    }

    /// Starts a new visit: all request serials move on and the list and genres are asked for again. The old grid, note
    /// and cards stay for display until the answers arrive, and the cached cards are read again.
    pub fn visit(&mut self, visit: u64) {
        self.visit = visit;
        self.need_list();
        self.need_genres();
        self.stale_cards();
    }

    /// Asks for the list, genres and cached cards again in the same visit, keeping the old grid for display until the
    /// answers arrive.
    pub fn refresh(&mut self) {
        self.need_list();
        self.need_genres();
        self.stale_cards();
    }

    fn stale_cards(&mut self) {
        self.cards_gone.clear();
        self.cards_stale.extend(self.cards.keys().copied());
        self.cards_serial += 1;
        self.cards_in_flight = None;
        self.cards_requested.clear();
    }

    fn need_list(&mut self) {
        self.list_serial += 1;
        self.list_due = true;
        self.list_in_flight = None;
    }

    fn need_genres(&mut self) {
        self.genres_serial += 1;
        self.genres_due = true;
        self.genres_in_flight = None;
    }

    /// The next list request the page needs, or `None` while one is in flight.
    pub fn needs_list(&mut self) -> Option<ListRequest> {
        if !self.list_due {
            return None;
        }
        self.list_due = false;
        let query = query(self.kind, self.order, self.show, self.genre.as_deref());
        self.list_in_flight = Some(ListSent {
            request: self.list_serial,
            query: query.clone(),
            show: self.show,
        });
        Some(ListRequest {
            visit: self.visit,
            request: self.list_serial,
            kind: self.kind,
            query,
        })
    }

    /// The next genres request the page needs, or `None` while one is in flight.
    pub fn needs_genres(&mut self) -> Option<GenresRequest> {
        if !self.genres_due {
            return None;
        }
        self.genres_due = false;
        self.genres_in_flight = Some(self.genres_serial);
        Some(GenresRequest {
            visit: self.visit,
            request: self.genres_serial,
            kind: self.kind,
        })
    }

    /// The next cards request the page needs for its visible span, or `None` when nothing is missing or stale, or a
    /// request is in flight.
    pub fn needs_cards(&mut self) -> Option<CardsRequest> {
        let missing = self.missing_cards();
        if missing.is_empty() {
            self.cards_in_flight = None;
            self.cards_requested.clear();
            return None;
        }
        if self.cards_in_flight.is_some() && self.cards_requested == missing {
            return None;
        }
        self.cards_serial += 1;
        self.cards_in_flight = Some(self.cards_serial);
        self.cards_requested.clone_from(&missing);
        Some(CardsRequest {
            request: self.cards_serial,
            kind: self.kind,
            ids: missing,
        })
    }

    fn missing_cards(&self) -> Vec<ItemId> {
        let Some(listed) = &self.listed else {
            return Vec::new();
        };
        let (start, end) = clamp_span(listed.ids.len(), self.span.0, self.span.1);
        listed.ids[start..end]
            .iter()
            .copied()
            .filter(|id| self.cards_stale.contains(id) || !self.cards.contains_key(id))
            .filter(|id| !self.cards_gone.contains(id))
            .collect()
    }

    /// A list answer. One for another visit, serial or kind is dropped.
    pub fn list(&mut self, data: TitlesListData) -> bool {
        if data.kind != self.kind || data.visit != self.visit {
            return false;
        }
        let sent = match self.list_in_flight.take() {
            Some(sent) if sent.request == data.request => sent,
            other => {
                self.list_in_flight = other;
                return false;
            }
        };
        self.prune_cards(&data.ids);
        self.cards_gone.clear();
        self.listed = Some(Listed {
            ids: Rc::new(data.ids),
            show: sent.show,
            genre: sent.query.genre,
        });
        true
    }

    fn prune_cards(&mut self, ids: &[ItemId]) {
        let keep: HashSet<ItemId> = ids.iter().copied().collect();
        self.cards.retain(|id, _| keep.contains(id));
        self.cards_order.retain(|id| keep.contains(id));
        self.cards_stale.retain(|id| keep.contains(id));
    }

    /// A genres answer. One for another visit, serial or kind is dropped. If the chosen genre is no longer there, it
    /// is cleared and a new list is needed.
    pub fn genres(&mut self, data: TitlesGenresData) -> bool {
        if data.kind != self.kind
            || data.visit != self.visit
            || self.genres_in_flight != Some(data.request)
        {
            return false;
        }
        self.genres_in_flight = None;
        let mut names = data.names;
        names.sort();
        let missing = self
            .genre
            .as_ref()
            .is_some_and(|genre| !names.contains(genre));
        self.genres = names;
        if missing {
            self.genre = None;
            self.need_list();
        }
        true
    }

    /// A cards answer. One for another serial or kind is dropped. The cards are merged into the bounded LRU cache,
    /// never dropping a title in the current span, and replace any stale copies.
    pub fn cards(&mut self, data: TitlesCardsData) -> bool {
        if data.kind != self.kind || self.cards_in_flight != Some(data.request) {
            return false;
        }
        self.cards_in_flight = None;
        // What was asked for and does not come back is gone; `insert_card` takes out what did.
        self.cards_gone.extend(self.cards_requested.drain(..));
        let protect = self.visible_items();
        for card in data.cards {
            self.insert_card(card, &protect);
        }
        true
    }

    fn insert_card(&mut self, data: TitleData, protect: &[ItemId]) {
        let id = data.card.id;
        self.cards.insert(id, data);
        self.cards_stale.remove(&id);
        self.cards_gone.remove(&id);
        self.touch_card(id);
        while self.cards.len() > CARD_CACHE {
            let Some(position) = self.cards_order.iter().position(|id| !protect.contains(id))
            else {
                break;
            };
            let evicted = self.cards_order[position];
            let _ = self.cards_order.remove(position);
            self.cards.remove(&evicted);
            self.cards_stale.remove(&evicted);
        }
    }

    fn touch_card(&mut self, id: ItemId) {
        self.cards_order.retain(|&each| each != id);
        self.cards_order.push_back(id);
    }

    /// The visible span moved to `first..end`. It is clamped to the ids the page has, and the missing cards of the new
    /// span are requested.
    pub fn visible(&mut self, first: usize, end: usize) -> VisibleChange {
        let len = self.listed.as_ref().map_or(0, |listed| listed.ids.len());
        let (start, end) = clamp_span(len, first, end);
        let items = match &self.listed {
            Some(listed) => listed.ids[start..end].to_vec(),
            None => Vec::new(),
        };
        let changed = (start, end) != self.span || items != self.visible_ids;
        self.span = (start, end);
        self.visible_ids.clone_from(&items);
        for id in &items {
            if self.cards.contains_key(id) {
                self.touch_card(*id);
            }
        }
        let cards = self.needs_cards();
        VisibleChange {
            cards,
            items,
            changed,
        }
    }

    /// What the element with this node name asks for, if anything.
    #[must_use]
    pub fn chosen(&self, node: &str) -> Option<TitlesIntent> {
        match node {
            "grid-view" => Some(TitlesIntent::SetView(TitlesMode::Grid)),
            "list-view" => Some(TitlesIntent::SetView(TitlesMode::List)),
            "clear-filters" => Some(TitlesIntent::ClearFilters),
            "add-files" => Some(TitlesIntent::AddFiles),
            _ => {
                let index = title_index(node)?;
                let id = self.listed.as_ref()?.ids.get(index)?;
                Some(TitlesIntent::Activate(*id))
            }
        }
    }

    /// Shows the titles as a grid or a list, and returns whether that is another view than before. A new view starts
    /// with no title near the visible part: its elements are new and report their own span.
    pub fn set_view(&mut self, mode: TitlesMode) -> bool {
        if mode == self.mode {
            return false;
        }
        self.mode = mode;
        self.span = (0, 0);
        self.visible_ids.clear();
        true
    }

    /// Clears the Show and Genre filters without changing the order, and needs a new list.
    pub fn clear_filters(&mut self) {
        self.show = ShowFilter::All;
        self.genre = None;
        self.need_list();
    }

    /// Applies a sort menu choice. A genre that is not in the current genres is ignored. Returns whether the query
    /// changed.
    pub fn apply(&mut self, choice: TitlesChoice) -> bool {
        let changed = match choice {
            TitlesChoice::Order(order) => {
                if order == self.order {
                    false
                } else {
                    self.order = order;
                    true
                }
            }
            TitlesChoice::Show(show) => {
                if show == self.show {
                    false
                } else {
                    self.show = show;
                    true
                }
            }
            TitlesChoice::Genre(None) => {
                if self.genre.is_none() {
                    false
                } else {
                    self.genre = None;
                    true
                }
            }
            TitlesChoice::Genre(Some(genre)) => {
                if !self.genres.contains(&genre) || self.genre.as_deref() == Some(genre.as_str()) {
                    false
                } else {
                    self.genre = Some(genre);
                    true
                }
            }
        };
        if changed {
            self.need_list();
        }
        changed
    }

    /// The items of the sort menu with the current ticks.
    #[must_use]
    pub fn menu_items(&self, strings: &Strings) -> Vec<Item> {
        menu_items(
            self.order,
            self.show,
            self.genre.as_deref(),
            &self.genres,
            strings,
        )
    }

    /// What a menu token chooses, with the current genres.
    #[must_use]
    pub fn menu_choice(&self, token: i32) -> Option<TitlesChoice> {
        menu_choice(token, &self.genres)
    }

    /// What the page shows, and where the focus goes from `focused`.
    pub fn show(&mut self, strings: &Strings, focused: Option<&str>) -> (TitlesView, Moved) {
        let grid = self.mode == TitlesMode::Grid;
        let sort = sort_label(self.order, self.show, self.genre.as_deref(), strings);
        let count = self.count_text(strings);
        let total = self.listed.as_ref().map_or(0, |listed| listed.ids.len());
        let note = self.note(strings);
        let (start, _) = self.clamped_span();
        let span_ids = self.visible_items();
        let mut cells = Vec::with_capacity(span_ids.len());
        for (offset, id) in span_ids.into_iter().enumerate() {
            let index = start + offset;
            if self.cards.contains_key(&id) {
                self.touch_card(id);
            }
            if let Some(data) = self.cards.get(&id) {
                cells.push(loaded_cell(index, data, grid, strings));
            } else {
                cells.push(unloaded_cell(index));
            }
        }
        let mut entries = vec![
            SORT_NODE.to_owned(),
            GRID_VIEW_NODE.to_owned(),
            LIST_VIEW_NODE.to_owned(),
        ];
        if note.as_ref().is_some_and(|note| note.clear_filters) {
            entries.push(CLEAR_FILTERS_NODE.to_owned());
        }
        if note.as_ref().is_some_and(|note| note.add_files) {
            entries.push(ADD_FILES_NODE.to_owned());
        }
        let new_ids = self
            .listed
            .as_ref()
            .map_or(&[][..], |listed| listed.ids.as_slice());
        let moved = match focused {
            Some(name) if name.starts_with("titles/") => {
                let old_ids = self.shown_ids.as_deref().map_or(&[][..], Vec::as_slice);
                titles_moved(old_ids, new_ids, name)
            }
            _ => moved_from(&self.shown, &entries, focused),
        };
        self.shown = entries;
        self.shown_ids = self.listed.as_ref().map(|listed| Rc::clone(&listed.ids));
        let view = TitlesView {
            count,
            sort_label: sort,
            grid,
            total,
            cells: Rc::new(cells),
            note,
        };
        (view, moved)
    }

    fn clamped_span(&self) -> (usize, usize) {
        let len = self.listed.as_ref().map_or(0, |listed| listed.ids.len());
        clamp_span(len, self.span.0, self.span.1)
    }

    fn count_text(&self, strings: &Strings) -> String {
        match &self.listed {
            Some(listed) => count_label(
                self.kind,
                listed.ids.len(),
                listed.show,
                listed.genre.as_deref(),
                strings,
            ),
            None => String::new(),
        }
    }

    fn note(&self, strings: &Strings) -> Option<Note> {
        let Some(listed) = &self.listed else {
            return Some(Note {
                title: String::new(),
                body: strings.text("titles-looking"),
                clear_filters: false,
                add_files: false,
            });
        };
        if !listed.ids.is_empty() {
            return None;
        }
        if listed.show == ShowFilter::All && listed.genre.is_none() {
            let title_key = match self.kind {
                TitleKind::Film => "titles-empty-films",
                TitleKind::Show => "titles-empty-shows",
            };
            Some(Note {
                title: strings.text(title_key),
                body: strings.text("files-empty"),
                clear_filters: false,
                add_files: true,
            })
        } else {
            let body_key = match self.kind {
                TitleKind::Film => "titles-no-match-films",
                TitleKind::Show => "titles-no-match-shows",
            };
            Some(Note {
                title: strings.text("titles-no-matches"),
                body: strings.text(body_key),
                clear_filters: true,
                add_files: false,
            })
        }
    }

    /// The picture requests of the loaded cells in the visible span, in span order, one per row.
    #[must_use]
    pub fn wanted(&self) -> Vec<PictureRequest> {
        let size = picture_size(self.mode == TitlesMode::Grid);
        let mut wanted = Vec::new();
        for id in self.visible_items() {
            let Some(data) = self.cards.get(&id) else {
                continue;
            };
            if let Some(request) = picture_request(&data.card, size) {
                wanted.push(request);
            }
        }
        wanted
    }

    /// The ids in the clamped visible span, in order.
    #[must_use]
    pub fn visible_items(&self) -> Vec<ItemId> {
        let Some(listed) = &self.listed else {
            return Vec::new();
        };
        let (start, end) = clamp_span(listed.ids.len(), self.span.0, self.span.1);
        listed.ids[start..end].to_vec()
    }
}

pub(crate) fn clamp_span(len: usize, first: usize, end: usize) -> (usize, usize) {
    let start = first.min(len);
    let end = end.clamp(start, len);
    (start, end)
}

fn picture_size(grid: bool) -> PictureSize {
    if grid {
        PictureSize::Grid
    } else {
        PictureSize::Row
    }
}

pub(crate) fn loaded_cell(
    index: usize,
    data: &TitleData,
    grid: bool,
    strings: &Strings,
) -> TitleCell {
    let card = &data.card;
    TitleCell {
        index,
        loaded: true,
        title: on_one_line(&card.title),
        line: subtitle(card, strings),
        genres: genres_label(card),
        year: card.year.map_or_else(String::new, |year| year.to_string()),
        length: length_label(card, strings),
        score: score_label(card, strings),
        state: state(card),
        picture: picture_request(card, picture_size(grid)),
        placeholder: data.placeholder,
        description: if grid {
            description_card(card, strings)
        } else {
            description_row(card, strings)
        },
    }
}

fn unloaded_cell(index: usize) -> TitleCell {
    TitleCell {
        index,
        loaded: false,
        title: String::new(),
        line: String::new(),
        genres: String::new(),
        year: String::new(),
        length: String::new(),
        score: String::new(),
        state: TitleState::Unwatched,
        picture: None,
        placeholder: None,
        description: String::new(),
    }
}

/// The index of a list item's node name, such as `"titles/12"`.
fn title_index(node: &str) -> Option<usize> {
    let text = node.strip_prefix("titles/")?;
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Where the focus goes from one title of a list to the same title after the list changed: to where it is now, else to
/// the next title that is still there, else to the one before, else to the sort button. `old` is the list that was
/// displayed last and `new` the one about to be displayed.
fn titles_moved(old: &[ItemId], new: &[ItemId], focused: &str) -> Moved {
    let at = title_index(focused)?;
    let item = *old.get(at)?;
    if new.get(at) == Some(&item) {
        return None;
    }
    if let Some(index) = new.iter().position(|id| *id == item) {
        return Some((focused.to_owned(), format!("titles/{index}")));
    }
    let places: HashMap<ItemId, usize> = new
        .iter()
        .enumerate()
        .map(|(index, id)| (*id, index))
        .collect();
    // The focused title is gone, so it is not found among those from its place on.
    let after = old[at..].iter().find_map(|id| places.get(id).copied());
    let before = old[..at]
        .iter()
        .rev()
        .find_map(|id| places.get(id).copied());
    let target = match after.or(before) {
        Some(index) => format!("titles/{index}"),
        None => SORT_NODE.to_owned(),
    };
    (target != focused).then(|| (focused.to_owned(), target))
}

fn moved_from(old: &[String], new: &[String], focused: Option<&str>) -> Moved {
    let focused = focused?;
    let at = old.iter().position(|node| node == focused)?;
    let target =
        if focused == CLEAR_FILTERS_NODE && !new.iter().any(|node| node == CLEAR_FILTERS_NODE) {
            Some(SORT_NODE)
        } else {
            let in_new = |node: &&String| new.iter().any(|candidate| candidate == *node);
            old[at..]
                .iter()
                .find(in_new)
                .or_else(|| old[..at].iter().rev().find(in_new))
                .map(String::as_str)
        }?;
    (target != focused).then(|| (focused.to_owned(), target.to_owned()))
}

#[cfg(test)]
mod tests;
