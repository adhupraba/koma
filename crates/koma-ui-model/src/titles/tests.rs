use koma_core::{
    Card, CardKind, ItemId, ItemState, MediaTime, Progress, TitleKind, TitleOrder, TitleQuery,
};

use super::*;
use crate::data::{PictureRequest, PictureSize};
use crate::overlay::{Item, ItemKind};
use crate::strings::Strings;

const SECOND: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * SECOND;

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

fn show(id: i64, title: &str, seasons: u32, episodes: u32, watched: u32) -> Card {
    Card {
        kind: CardKind::Show {
            seasons,
            episodes,
            watched,
        },
        ..film(id, title)
    }
}

fn film_in_progress(position_nanos: i64, length: Option<i64>) -> TitleState {
    let mut card = film(9, "Film in progress");
    card.progress = Progress::InProgress;
    card.state.position = MediaTime::from_nanos(position_nanos);
    card.length = length.map(MediaTime::from_nanos);
    state(&card)
}

fn show_in_progress(seasons: u32, episodes: u32, watched: u32) -> TitleState {
    let mut card = show(9, "Show in progress", seasons, episodes, watched);
    card.progress = Progress::InProgress;
    state(&card)
}

fn film_with_length(nanos: i64) -> Card {
    let mut card = film(2, "Length");
    card.length = Some(MediaTime::from_nanos(nanos));
    card
}

fn count(
    kind: TitleKind,
    number: usize,
    show: ShowFilter,
    genre: Option<&str>,
    strings: &Strings,
) -> String {
    count_label(kind, number, show, genre, strings)
}

#[test]
fn titles_mode_distinguishes_grid_and_list() {
    assert_ne!(TitlesMode::Grid, TitlesMode::List);
    assert_eq!(format!("{:?}", TitlesMode::List), "List");
}

#[test]
fn query_maps_every_order_and_filter() {
    let orders = [
        TitleOrder::Added,
        TitleOrder::Title,
        TitleOrder::Year,
        TitleOrder::Rating,
        TitleOrder::Length,
    ];
    let filters = [
        (ShowFilter::All, None),
        (ShowFilter::Unwatched, Some(Progress::Unwatched)),
        (ShowFilter::InProgress, Some(Progress::InProgress)),
    ];
    for kind in [TitleKind::Film, TitleKind::Show] {
        for order in orders {
            for (show, progress) in filters {
                for genre in [None, Some("Western")] {
                    let query = query(kind, order, show, genre);
                    assert_eq!(
                        query,
                        TitleQuery {
                            kind: Some(kind),
                            progress,
                            genre: genre.map(str::to_owned),
                            favourite: false,
                            order,
                            limit: None,
                        }
                    );
                }
            }
        }
    }
}

#[test]
fn unknown_values_are_blank() {
    let strings = Strings::english();
    let card = film(9, "Secret title");
    assert_eq!(subtitle(&card, &strings), "");
    assert_eq!(length_label(&card, &strings), "");
    assert_eq!(score_label(&card, &strings), "");
    assert_eq!(genres_label(&card), "");
    assert_eq!(description_card(&card, &strings), "Unwatched");
    assert_eq!(description_row(&card, &strings), "Unwatched");
}

#[test]
fn film_subtitle_is_its_year() {
    let strings = Strings::english();
    let mut card = film(4, "Some film");
    assert_eq!(subtitle(&card, &strings), "");
    card.year = Some(1994);
    assert_eq!(subtitle(&card, &strings), "1994");
}

#[test]
fn episodes_and_other_videos_follow_film_rules() {
    let strings = Strings::english();
    for kind in [
        CardKind::Episode {
            show: ItemId(1),
            season: Some(2),
            episode: 3,
        },
        CardKind::Other,
    ] {
        let mut card = film(6, "Not a film");
        card.kind = kind;
        card.year = Some(1994);
        card.length = Some(MediaTime::from_nanos(100 * MINUTE));
        card.progress = Progress::InProgress;
        card.state.position = MediaTime::from_nanos(50 * MINUTE);
        assert_eq!(subtitle(&card, &strings), "1994", "{kind:?}");
        assert_eq!(length_label(&card, &strings), "1h 40m", "{kind:?}");
        assert_eq!(state(&card), TitleState::InProgress(6), "{kind:?}");
    }
}

#[test]
fn show_subtitle_seasons_and_episodes_zero() {
    let strings = Strings::english();
    assert_eq!(subtitle(&show(1, "A", 1, 10, 0), &strings), "1 season");
    assert_eq!(subtitle(&show(2, "B", 2, 10, 0), &strings), "2 seasons");
    assert_eq!(subtitle(&show(3, "C", 0, 1, 0), &strings), "1 episode");
    assert_eq!(subtitle(&show(4, "D", 0, 8, 0), &strings), "8 episodes");
    assert_eq!(subtitle(&show(5, "E", 0, 0, 0), &strings), "0 episodes");
}

#[test]
fn film_bulbs_round_and_clamp_at_boundaries() {
    assert_eq!(
        film_in_progress(0, Some(100 * SECOND)),
        TitleState::InProgress(1)
    );
    assert_eq!(
        film_in_progress(1, Some(100 * SECOND)),
        TitleState::InProgress(1)
    );
    assert_eq!(
        film_in_progress(10 * SECOND, Some(80 * SECOND)),
        TitleState::InProgress(2),
        "1.5 rounds up"
    );
    assert_eq!(
        film_in_progress(50 * SECOND, Some(240 * SECOND)),
        TitleState::InProgress(3),
        "2.5 rounds up"
    );
    assert_eq!(
        film_in_progress(49 * SECOND, Some(240 * SECOND)),
        TitleState::InProgress(2),
        "2.45 rounds down"
    );
    assert_eq!(
        film_in_progress(50 * SECOND, Some(100 * SECOND)),
        TitleState::InProgress(6),
        "half is six"
    );
    assert_eq!(
        film_in_progress(99 * SECOND, Some(100 * SECOND)),
        TitleState::InProgress(12),
        "0.99 nearly full"
    );
    assert_eq!(
        film_in_progress(100 * SECOND, Some(100 * SECOND)),
        TitleState::InProgress(12),
        "exactly full"
    );
    assert_eq!(
        film_in_progress(200 * SECOND, Some(100 * SECOND)),
        TitleState::InProgress(12),
        "clamped at twelve"
    );
    assert_eq!(
        film_in_progress(50 * SECOND, None),
        TitleState::InProgress(1),
        "missing length"
    );
    assert_eq!(
        film_in_progress(50 * SECOND, Some(0)),
        TitleState::InProgress(1),
        "zero length"
    );
    assert_eq!(
        film_in_progress(-1, Some(100 * SECOND)),
        TitleState::InProgress(1),
        "negative position"
    );
    assert_eq!(
        film_in_progress(i64::MAX, Some(2 * SECOND)),
        TitleState::InProgress(12),
        "no overflow"
    );
}

#[test]
fn show_bulbs_round_and_clamp_at_boundaries() {
    assert_eq!(show_in_progress(2, 0, 0), TitleState::InProgress(1));
    assert_eq!(show_in_progress(0, 8, 0), TitleState::InProgress(1));
    assert_eq!(show_in_progress(3, 3, 2), TitleState::InProgress(8));
    assert_eq!(show_in_progress(1, 10, 9), TitleState::InProgress(11));
    assert_eq!(show_in_progress(0, 8, 1), TitleState::InProgress(2));
    assert_eq!(show_in_progress(0, 5, 1), TitleState::InProgress(2));
    assert_eq!(show_in_progress(0, 5, 2), TitleState::InProgress(5));
    assert_eq!(show_in_progress(0, 9, 9), TitleState::InProgress(12));
    assert_eq!(show_in_progress(0, 9, 11), TitleState::InProgress(12));
}

#[test]
fn watched_and_unwatched_have_no_bulbs() {
    let mut card = film(9, "Film");
    card.state.position = MediaTime::from_nanos(50 * SECOND);
    card.length = Some(MediaTime::from_nanos(100 * SECOND));
    card.progress = Progress::Unwatched;
    assert_eq!(state(&card), TitleState::Unwatched);
    card.progress = Progress::Watched;
    assert_eq!(state(&card), TitleState::Watched);

    let mut card = show(10, "Show", 2, 10, 5);
    card.progress = Progress::Unwatched;
    assert_eq!(state(&card), TitleState::Unwatched);
    card.progress = Progress::Watched;
    assert_eq!(state(&card), TitleState::Watched);
}

#[test]
fn durations_round_and_pad() {
    let strings = Strings::english();
    let cases = [
        (45 * MINUTE, "0h 45m"),
        (59 * MINUTE, "0h 59m"),
        (60 * MINUTE, "1h 00m"),
        (59 * MINUTE + 30 * SECOND, "1h 00m"),
        (119 * MINUTE + 30 * SECOND, "2h 00m"),
        (89 * SECOND, "0h 01m"),
        (90 * SECOND, "0h 02m"),
        (0, "0h 00m"),
    ];
    for (nanos, expected) in cases {
        assert_eq!(
            length_label(&film_with_length(nanos), &strings),
            expected,
            "{nanos}"
        );
    }
    assert_eq!(length_label(&film(3, "No length"), &strings), "");
    let mut show_card = show(4, "Show", 2, 10, 0);
    show_card.length = Some(MediaTime::from_nanos(45 * MINUTE));
    assert_eq!(length_label(&show_card, &strings), "2 seasons");
}

#[test]
fn score_percent() {
    let strings = Strings::english();
    for (rating, expected) in [
        (Some(83), "83%"),
        (Some(0), "0%"),
        (Some(100), "100%"),
        (None, ""),
    ] {
        let mut card = film(3, "Score");
        card.rating_tenths = rating;
        assert_eq!(score_label(&card, &strings), expected);
    }
}

#[test]
fn state_labels_and_descriptions_omit_empty_pieces() {
    let strings = Strings::english();
    assert_eq!(state_label(TitleState::Unwatched, &strings), "Unwatched");
    assert_eq!(
        state_label(TitleState::InProgress(5), &strings),
        "In progress"
    );
    assert_eq!(state_label(TitleState::Watched, &strings), "Watched");

    let mut card = film(3, "Descriptions");
    card.genres = vec![
        "Western".to_owned(),
        String::new(),
        "Drama".to_owned(),
        "Comedy".to_owned(),
    ];
    card.year = Some(1994);
    card.length = Some(MediaTime::from_nanos(45 * MINUTE));
    card.rating_tenths = Some(83);
    assert_eq!(genres_label(&card), "Western, Drama, Comedy");
    assert_eq!(description_card(&card, &strings), "1994, Unwatched");
    assert_eq!(
        description_row(&card, &strings),
        "Western, Drama, Comedy, 1994, 0h 45m, 83%, Unwatched"
    );

    let mut blank = film(5, "Blank");
    blank.genres = vec![String::new(), String::new()];
    assert_eq!(genres_label(&blank), "");
    assert_eq!(description_card(&blank, &strings), "Unwatched");
    assert_eq!(description_row(&blank, &strings), "Unwatched");

    let mut show_card = show(7, "Show", 2, 10, 5);
    show_card.progress = Progress::InProgress;
    show_card.year = Some(2020);
    show_card.genres = vec!["Mystery".to_owned(), "Comedy".to_owned()];
    show_card.rating_tenths = Some(91);
    assert_eq!(
        description_card(&show_card, &strings),
        "2 seasons, In progress"
    );
    assert_eq!(
        description_row(&show_card, &strings),
        "Mystery, Comedy, 2020, 2 seasons, 91%, In progress"
    );
}

#[test]
fn count_labels_cover_plurals() {
    let strings = Strings::english();
    assert_eq!(
        count(TitleKind::Film, 1, ShowFilter::All, None, &strings),
        "1 film"
    );
    assert_eq!(
        count(TitleKind::Film, 0, ShowFilter::All, None, &strings),
        "0 films"
    );
    assert_eq!(
        count(TitleKind::Film, 20, ShowFilter::All, None, &strings),
        "20 films"
    );
    assert_eq!(
        count(TitleKind::Show, 1, ShowFilter::All, None, &strings),
        "1 show"
    );
    assert_eq!(
        count(TitleKind::Show, 2, ShowFilter::All, None, &strings),
        "2 shows"
    );
    assert_eq!(
        count(TitleKind::Show, 0, ShowFilter::All, None, &strings),
        "0 shows"
    );
}

#[test]
fn count_labels_have_lowercase_filters_and_join() {
    let strings = Strings::english();
    assert_eq!(
        count_label(
            TitleKind::Film,
            3,
            ShowFilter::All,
            Some("Western"),
            &strings
        ),
        "3 films, western"
    );
    assert_eq!(
        count_label(
            TitleKind::Film,
            0,
            ShowFilter::All,
            Some("Western"),
            &strings
        ),
        "0 films, western"
    );
    assert_eq!(
        count_label(TitleKind::Film, 1, ShowFilter::Unwatched, None, &strings),
        "1 film, unwatched"
    );
    assert_eq!(
        count_label(TitleKind::Show, 2, ShowFilter::InProgress, None, &strings),
        "2 shows, in progress"
    );
    assert_eq!(
        count_label(
            TitleKind::Show,
            1,
            ShowFilter::All,
            Some("Étranger"),
            &strings
        ),
        "1 show, étranger"
    );
    assert_eq!(
        count_label(
            TitleKind::Film,
            20,
            ShowFilter::Unwatched,
            Some("Western"),
            &strings
        ),
        "20 films, western, unwatched"
    );
    assert_eq!(
        count_label(
            TitleKind::Show,
            4,
            ShowFilter::InProgress,
            Some("Noir"),
            &strings
        ),
        "4 shows, noir, in progress"
    );
}

#[test]
fn sort_labels_show_sort_and_filters() {
    let strings = Strings::english();
    for (order, expected) in [
        (TitleOrder::Added, "Recently added"),
        (TitleOrder::Title, "Title"),
        (TitleOrder::Year, "Year"),
        (TitleOrder::Rating, "Rating"),
        (TitleOrder::Length, "Length"),
    ] {
        assert_eq!(sort_label(order, ShowFilter::All, None, &strings), expected);
    }
    assert_eq!(
        sort_label(TitleOrder::Added, ShowFilter::Unwatched, None, &strings),
        "Recently added, Unwatched"
    );
    assert_eq!(
        sort_label(TitleOrder::Title, ShowFilter::InProgress, None, &strings),
        "Title, In progress"
    );
    assert_eq!(
        sort_label(TitleOrder::Year, ShowFilter::All, Some("Western"), &strings),
        "Year, Western"
    );
    assert_eq!(
        sort_label(
            TitleOrder::Added,
            ShowFilter::Unwatched,
            Some("Western"),
            &strings
        ),
        "Recently added, Western, Unwatched"
    );
    assert_eq!(
        sort_label(
            TitleOrder::Length,
            ShowFilter::InProgress,
            Some("Noir"),
            &strings
        ),
        "Length, Noir, In progress"
    );
}

#[test]
fn count_labels_in_pseudo_locale() {
    let strings = Strings::pseudo();
    for kind in [TitleKind::Film, TitleKind::Show] {
        for show in [
            ShowFilter::All,
            ShowFilter::Unwatched,
            ShowFilter::InProgress,
        ] {
            for genre in [None, Some("Western")] {
                let text = count(kind, 2, show, genre, &strings);
                assert!(text.contains('~'), "{text}");
                assert!(!text.starts_with("titles-count"), "{text}");
            }
        }
    }
}

#[test]
fn picture_request_uses_poster_key_and_size() {
    let mut card = film(9, "Picture");
    card.poster = Some("poster-key".to_owned());
    card.backdrop = Some("backdrop-key".to_owned());
    let grid = picture_request(&card, PictureSize::Grid).unwrap();
    assert_eq!(
        grid,
        PictureRequest {
            key: "poster-key".to_owned(),
            item: ItemId(9),
            size: PictureSize::Grid,
        }
    );
    let row = picture_request(&card, PictureSize::Row).unwrap();
    assert_eq!(
        row,
        PictureRequest {
            key: "poster-key".to_owned(),
            item: ItemId(9),
            size: PictureSize::Row,
        }
    );
    assert_ne!(grid, row);

    let no_poster = film(3, "No poster");
    assert_eq!(picture_request(&no_poster, PictureSize::Grid), None);
    assert_eq!(picture_request(&no_poster, PictureSize::Row), None);
}

#[test]
fn menu_items_include_orders_ticks_submenus_and_tokens() {
    let strings = Strings::english();
    let genres = vec![
        "Western".to_owned(),
        "Drama".to_owned(),
        "Mystery".to_owned(),
    ];
    let items = menu_items(
        TitleOrder::Year,
        ShowFilter::Unwatched,
        Some("Mystery"),
        &genres,
        &strings,
    );
    assert_eq!(items.len(), 8);
    let orders = [
        (0, "Recently added", false),
        (1, "Title", false),
        (2, "Year", true),
        (3, "Rating", false),
        (4, "Length", false),
    ];
    for (index, (token, label, tick)) in orders.into_iter().enumerate() {
        let item = &items[index];
        assert_eq!(item.label, label);
        assert_eq!(item.kind, ItemKind::Action(token));
        assert_eq!(item.tick, Some(tick));
        assert!(item.keep_open);
        assert_eq!(item.icon, "");
        assert_eq!(item.hint, "");
        assert!(!item.toggle);
        assert!(!item.danger);
    }
    assert_eq!(items[5], Item::separator());

    let show_item = &items[6];
    assert_eq!(show_item.label, "Show");
    assert_eq!(show_item.icon, "funnel");
    assert!(!show_item.keep_open);
    assert_eq!(show_item.tick, None);
    let ItemKind::Submenu(show_items) = &show_item.kind else {
        panic!("Show opens a submenu");
    };
    let shows = [
        (10, "All", false),
        (11, "Unwatched", true),
        (12, "In progress", false),
    ];
    assert_eq!(show_items.len(), shows.len());
    for (index, (token, label, tick)) in shows.into_iter().enumerate() {
        let item = &show_items[index];
        assert_eq!(item.label, label);
        assert_eq!(item.kind, ItemKind::Action(token));
        assert_eq!(item.tick, Some(tick));
        assert!(!item.keep_open);
        assert_eq!(item.icon, "");
    }

    let genre_item = &items[7];
    assert_eq!(genre_item.label, "Genre");
    assert_eq!(genre_item.icon, "tag");
    assert!(!genre_item.keep_open);
    assert_eq!(genre_item.tick, None);
    let ItemKind::Submenu(genre_items) = &genre_item.kind else {
        panic!("Genre opens a submenu");
    };
    let genres_expected = [
        ("Any genre", 100, false),
        ("Western", 101, false),
        ("Drama", 102, false),
        ("Mystery", 103, true),
    ];
    assert_eq!(genre_items.len(), genres_expected.len());
    for (index, (label, token, tick)) in genres_expected.into_iter().enumerate() {
        let item = &genre_items[index];
        assert_eq!(item.label, label);
        assert_eq!(item.kind, ItemKind::Action(token));
        assert_eq!(item.tick, Some(tick));
        assert!(!item.keep_open);
    }
}

#[test]
fn menu_ticks_follow_current_order_show_and_genre() {
    let strings = Strings::english();
    let genres = vec!["Western".to_owned(), "Drama".to_owned()];
    let orders = [
        TitleOrder::Added,
        TitleOrder::Title,
        TitleOrder::Year,
        TitleOrder::Rating,
        TitleOrder::Length,
    ];
    for (order_index, order) in orders.into_iter().enumerate() {
        let items = menu_items(order, ShowFilter::All, None, &genres, &strings);
        for (index, item) in items.iter().take(5).enumerate() {
            assert_eq!(item.tick, Some(index == order_index), "{order:?}");
        }
        let ItemKind::Submenu(show_items) = &items[6].kind else {
            panic!("Show opens a submenu");
        };
        assert_eq!(show_items[0].tick, Some(true));
        assert_eq!(show_items[1].tick, Some(false));
        assert_eq!(show_items[2].tick, Some(false));
        let ItemKind::Submenu(genre_items) = &items[7].kind else {
            panic!("Genre opens a submenu");
        };
        assert_eq!(genre_items[0].tick, Some(true));
        assert_eq!(genre_items[1].tick, Some(false));
        assert_eq!(genre_items[2].tick, Some(false));
    }
    for (filter_index, show_filter) in [
        ShowFilter::All,
        ShowFilter::Unwatched,
        ShowFilter::InProgress,
    ]
    .into_iter()
    .enumerate()
    {
        let items = menu_items(
            TitleOrder::Added,
            show_filter,
            Some("Drama"),
            &genres,
            &strings,
        );
        let ItemKind::Submenu(show_items) = &items[6].kind else {
            panic!("Show opens a submenu");
        };
        for (index, item) in show_items.iter().enumerate() {
            assert_eq!(item.tick, Some(index == filter_index), "{show_filter:?}");
        }
        let ItemKind::Submenu(genre_items) = &items[7].kind else {
            panic!("Genre opens a submenu");
        };
        assert_eq!(genre_items[0].tick, Some(false));
        assert_eq!(genre_items[1].tick, Some(false));
        assert_eq!(genre_items[2].tick, Some(true));
    }
}

#[test]
fn menu_choice_maps_tokens_and_bounds() {
    let genres = vec!["Western".to_owned(), "Drama".to_owned()];
    for (token, order) in [
        (0, TitleOrder::Added),
        (1, TitleOrder::Title),
        (2, TitleOrder::Year),
        (3, TitleOrder::Rating),
        (4, TitleOrder::Length),
    ] {
        assert_eq!(
            menu_choice(token, &genres),
            Some(TitlesChoice::Order(order))
        );
    }
    for (token, show) in [
        (10, ShowFilter::All),
        (11, ShowFilter::Unwatched),
        (12, ShowFilter::InProgress),
    ] {
        assert_eq!(menu_choice(token, &genres), Some(TitlesChoice::Show(show)));
    }
    assert_eq!(menu_choice(100, &genres), Some(TitlesChoice::Genre(None)));
    assert_eq!(
        menu_choice(101, &genres),
        Some(TitlesChoice::Genre(Some("Western".to_owned())))
    );
    assert_eq!(
        menu_choice(102, &genres),
        Some(TitlesChoice::Genre(Some("Drama".to_owned())))
    );
    for token in [-1, 5, 9, 13, 99, 103, i32::MIN, i32::MAX] {
        assert_eq!(menu_choice(token, &genres), None, "{token}");
    }
    assert_eq!(
        menu_choice(100, &[]),
        Some(TitlesChoice::Genre(None)),
        "any genre exists without genres"
    );
    assert_eq!(menu_choice(101, &[]), None, "first genre is out of bounds");
    let empty = menu_items(
        TitleOrder::Added,
        ShowFilter::All,
        None,
        &[],
        &Strings::english(),
    );
    let ItemKind::Submenu(items) = &empty[7].kind else {
        panic!("Genre opens a submenu");
    };
    assert_eq!(items.len(), 1);
}

#[test]
fn placeholders_redact() {
    let choice = TitlesChoice::Genre(Some("Secret genre".to_owned()));
    assert_eq!(format!("{choice:?}"), "Genre(Some(..))");
    assert_eq!(format!("{:?}", TitlesChoice::Genre(None)), "Genre(None)");
    assert_eq!(
        format!("{:?}", TitlesChoice::Order(TitleOrder::Year)),
        "Order(Year)"
    );
    assert_eq!(
        format!("{:?}", TitlesChoice::Show(ShowFilter::InProgress)),
        "Show(InProgress)"
    );
    assert_eq!(format!("{:?}", TitleState::InProgress(4)), "InProgress(4)");
    assert_eq!(format!("{:?}", TitleState::Watched), "Watched");
    let shown = format!("{:?}", TitleState::InProgress(4));
    assert!(!shown.to_lowercase().contains("secret"), "{shown}");
}
