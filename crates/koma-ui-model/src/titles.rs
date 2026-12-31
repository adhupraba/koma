//! Text, progress and menu helpers for the Films and Shows pages (UI spec §2.2). What is shown of a title comes
//! from its [`Card`] and the Fluent texts; nothing here names a Slint type or reads a clock.
#![forbid(unsafe_code)]

use std::fmt;

use koma_core::{Card, CardKind, Progress, TitleKind, TitleOrder, TitleQuery};

use crate::data::{PictureRequest, PictureSize};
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
    _order: TitleOrder,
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

#[cfg(test)]
mod tests;
