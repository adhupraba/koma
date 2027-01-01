use koma_core::{
    Card, CardKind, ItemId, ItemState, MediaTime, Progress, TitleKind, TitleOrder, TitleQuery,
};

use super::*;
use crate::data::{
    PictureRequest, PictureSize, TitleData, TitlesCardsData, TitlesGenresData, TitlesListData,
};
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

fn title_data(card: Card, placeholder: Option<[u8; 3]>) -> TitleData {
    TitleData { card, placeholder }
}

fn list_data(visit: u64, request: u64, kind: TitleKind, ids: &[i64]) -> TitlesListData {
    TitlesListData {
        visit,
        request,
        kind,
        ids: ids.iter().copied().map(ItemId).collect(),
    }
}

fn genres_data(visit: u64, request: u64, kind: TitleKind, names: &[&str]) -> TitlesGenresData {
    TitlesGenresData {
        visit,
        request,
        kind,
        names: names.iter().map(|name| (*name).to_owned()).collect(),
    }
}

fn cards_data(request: u64, kind: TitleKind, cards: Vec<TitleData>) -> TitlesCardsData {
    TitlesCardsData {
        request,
        kind,
        cards,
    }
}

fn rich_film(id: i64, title: &str, poster: Option<&str>) -> Card {
    let mut card = film(id, title);
    card.year = Some(1994);
    card.length = Some(MediaTime::from_nanos(45 * MINUTE));
    card.rating_tenths = Some(83);
    card.genres = vec!["Western".to_owned(), "Drama".to_owned()];
    card.poster = poster.map(str::to_owned);
    card.wash = Some([12, 34, 56]);
    card
}

#[test]
fn a_title_with_a_line_break_is_drawn_on_one_line() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[7]));
    let request = page.visible(0, 1).cards.expect("cards are due");
    let card = film(7, "a\nb");
    assert!(page.cards(cards_data(
        request.request,
        request.kind,
        vec![title_data(card, None)]
    )));
    let view = page.show(&Strings::english(), None).0;
    assert_eq!(view.cells[0].title, "a b");
}

fn take_list(page: &mut TitlesPage, ids: &[i64]) -> bool {
    let request = page.needs_list().expect("a list is due");
    page.list(list_data(request.visit, request.request, request.kind, ids))
}

fn take_genres(page: &mut TitlesPage, names: &[&str]) -> bool {
    let request = page.needs_genres().expect("genres are due");
    page.genres(genres_data(
        request.visit,
        request.request,
        request.kind,
        names,
    ))
}

#[test]
fn fresh_page_is_loading_and_asks_list_and_genres_once() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 7);
    assert_eq!(page.kind(), TitleKind::Film);
    assert_eq!(page.visit_number(), 7);
    let list = page.needs_list().expect("list request");
    assert_eq!(list.visit, 7);
    assert_eq!(list.request, 1);
    assert_eq!(list.kind, TitleKind::Film);
    assert_eq!(
        list.query,
        query(TitleKind::Film, TitleOrder::Added, ShowFilter::All, None)
    );
    assert_eq!(page.needs_list(), None);
    let genres = page.needs_genres().expect("genres request");
    assert_eq!(genres.visit, 7);
    assert_eq!(genres.request, 1);
    assert_eq!(genres.kind, TitleKind::Film);
    assert_eq!(page.needs_genres(), None);
    assert_eq!(page.needs_cards(), None);
    assert!(page.wanted().is_empty());
    assert!(page.visible_items().is_empty());
    let (view, moved) = page.show(&strings, None);
    assert_eq!(moved, None);
    assert_eq!(view.count, "");
    assert_eq!(view.sort_label, "Recently added");
    assert!(view.grid);
    assert_eq!(view.total, 0);
    assert!(view.cells.is_empty());
    assert_eq!(
        view.note,
        Some(Note {
            title: String::new(),
            body: "Looking…".to_owned(),
            clear_filters: false,
            add_files: false,
        })
    );
    assert_eq!(
        format!("{view:?}"),
        "TitlesView { grid: true, total: 0, cells: 0, has_note: true, .. }"
    );
    assert_eq!(
        format!("{page:?}"),
        "TitlesPage { kind: Film, visit: 7, mode: Grid, order: Added, show: All, has_genre: false, ids: None, genres: 0, cards: 0, span: (0, 0), .. }"
    );
}

#[test]
fn list_and_genres_answers_must_match_visit_and_serial() {
    let mut page = TitlesPage::new(TitleKind::Show, 3);
    assert!(!page.list(list_data(3, 1, TitleKind::Show, &[9])));
    assert!(!page.genres(genres_data(3, 1, TitleKind::Show, &["Drama"])));
    let list = page.needs_list().expect("list request");
    assert!(!page.list(list_data(4, list.request, TitleKind::Show, &[9])));
    assert!(!page.list(list_data(3, list.request + 1, TitleKind::Show, &[9])));
    assert!(page.list(list_data(3, list.request, TitleKind::Show, &[9])));
    assert!(!page.list(list_data(3, list.request, TitleKind::Show, &[8])));
    let genres = page.needs_genres().expect("genres request");
    assert!(!page.genres(genres_data(4, genres.request, TitleKind::Show, &["Drama"])));
    assert!(!page.genres(genres_data(
        3,
        genres.request + 1,
        TitleKind::Show,
        &["Drama"]
    )));
    assert!(page.genres(genres_data(3, genres.request, TitleKind::Show, &["Drama"])));
    assert!(!page.genres(genres_data(
        3,
        genres.request,
        TitleKind::Show,
        &["Western"]
    )));
    assert!(!page.cards(cards_data(1, TitleKind::Show, Vec::new())));
}

#[test]
fn visit_refresh_and_new_needs_drop_stale_answers() {
    let mut page = TitlesPage::new(TitleKind::Film, 2);
    let old_list = page.needs_list().expect("list request");
    let old_genres = page.needs_genres().expect("genres request");
    page.visit(5);
    assert_eq!(page.visit_number(), 5);
    assert!(!page.list(list_data(2, old_list.request, TitleKind::Film, &[10])));
    assert!(!page.genres(genres_data(
        2,
        old_genres.request,
        TitleKind::Film,
        &["Drama"]
    )));
    let list = page.needs_list().expect("new list request");
    let genres = page.needs_genres().expect("new genres request");
    assert_eq!(list.visit, 5);
    assert!(list.request > old_list.request);
    assert_eq!(genres.visit, 5);
    assert!(genres.request > old_genres.request);
    assert!(page.list(list_data(5, list.request, TitleKind::Film, &[10, 20])));
    assert!(page.genres(genres_data(
        5,
        genres.request,
        TitleKind::Film,
        &["Western", "Drama"]
    )));
    assert_eq!(page.needs_list(), None);

    page.refresh();
    let pending_list = page.needs_list().expect("refreshed list");
    let pending_genres = page.needs_genres().expect("refreshed genres");
    page.refresh();
    let newer_list = page.needs_list().expect("second refreshed list");
    let newer_genres = page.needs_genres().expect("second refreshed genres");
    assert!(newer_list.request > pending_list.request);
    assert!(newer_genres.request > pending_genres.request);
    assert!(!page.list(list_data(5, pending_list.request, TitleKind::Film, &[10])));
    assert!(!page.genres(genres_data(
        5,
        pending_genres.request,
        TitleKind::Film,
        &["Drama"]
    )));
    assert!(page.list(list_data(5, newer_list.request, TitleKind::Film, &[10, 20])));
    assert!(page.genres(genres_data(
        5,
        newer_genres.request,
        TitleKind::Film,
        &["Western", "Drama"]
    )));

    let old_cards = page.visible(0, 2).cards.expect("card request");
    page.visit(6);
    assert!(!page.cards(cards_data(old_cards.request, TitleKind::Film, Vec::new())));
    let list = page.needs_list().expect("list after visit");
    let genres = page.needs_genres().expect("genres after visit");
    assert!(page.list(list_data(6, list.request, TitleKind::Film, &[10, 20])));
    assert!(page.genres(genres_data(
        6,
        genres.request,
        TitleKind::Film,
        &["Western", "Drama"]
    )));
    let new_cards = page.needs_cards().expect("cards after visit");
    assert_eq!(new_cards.request, old_cards.request + 2);
    assert!(!page.cards(cards_data(
        new_cards.request + 1,
        TitleKind::Film,
        Vec::new()
    )));
    assert!(page.cards(cards_data(new_cards.request, TitleKind::Film, Vec::new())));
    assert!(!page.cards(cards_data(new_cards.request, TitleKind::Film, Vec::new())));
}

#[test]
fn visit_keeps_old_grid_and_prunes_cards_until_new_list() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10]));
    let card30 = title_data(rich_film(30, "Zed", Some("key-a")), Some([1, 2, 3]));
    let card10 = title_data(rich_film(10, "Alpha", Some("key-b")), Some([4, 5, 6]));
    let change = page.visible(0, 2);
    let request = change.cards.expect("card request");
    assert_eq!(request.ids, vec![ItemId(30), ItemId(10)]);
    assert!(page.cards(cards_data(
        request.request,
        TitleKind::Film,
        vec![card10, card30]
    )));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.total, 2);
    assert_eq!(view.count, "2 films");
    assert_eq!(view.cells[0].title, "Zed");
    assert_eq!(view.cells[1].title, "Alpha");

    page.visit(9);
    assert_eq!(page.visit_number(), 9);
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.total, 2);
    assert_eq!(view.count, "2 films");
    assert_eq!(view.cells[0].title, "Zed");
    assert_eq!(view.cells[1].title, "Alpha");
    assert!(view.cells[0].loaded);
    assert!(view.cells[1].loaded);
    assert!(view.note.is_none());
    assert!(!page.list(list_data(1, 1, TitleKind::Film, &[30, 10])));
    assert!(!page.genres(genres_data(1, 1, TitleKind::Film, &["Drama"])));

    let list = page.needs_list().expect("list after visit");
    let genres = page.needs_genres().expect("genres after visit");
    assert!(page.list(list_data(9, list.request, TitleKind::Film, &[30, 40])));
    assert!(page.genres(genres_data(9, genres.request, TitleKind::Film, &["Drama"])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.total, 2);
    assert_eq!(view.cells[0].title, "Zed");
    assert!(view.cells[0].loaded);
    assert!(!view.cells[1].loaded);
    assert!(format!("{page:?}").contains("cards: 1"));
    let change = page.visible(0, 2);
    assert!(change.changed);
    assert_eq!(change.items, vec![ItemId(30), ItemId(40)]);
    let request = change.cards.expect("stale and missing card request");
    assert_eq!(request.ids, vec![ItemId(30), ItemId(40)]);
    let card30 = title_data(rich_film(30, "Zed renewed", Some("key-c")), None);
    let card40 = title_data(rich_film(40, "Beta", None), None);
    assert!(page.cards(cards_data(
        request.request,
        TitleKind::Film,
        vec![card40, card30]
    )));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.cells[0].title, "Zed renewed");
    assert_eq!(view.cells[1].title, "Beta");
    assert_eq!(
        view.cells[0].picture,
        Some(PictureRequest {
            key: "key-c".to_owned(),
            item: ItemId(30),
            size: PictureSize::Grid,
        })
    );
    assert!(format!("{page:?}").contains("cards: 2"));
}

#[test]
fn sort_filter_and_genre_changes_keep_the_old_grid() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10]));
    assert!(take_genres(&mut page, &["Western", "Drama"]));
    let cards = vec![
        title_data(rich_film(30, "Zed", None), None),
        title_data(rich_film(10, "Alpha", None), None),
    ];
    let request = page.visible(0, 2).cards.expect("cards");
    assert!(page.cards(cards_data(request.request, TitleKind::Film, cards)));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "2 films");
    assert_eq!(view.sort_label, "Recently added");
    assert_eq!(view.cells[0].title, "Zed");

    assert!(page.apply(TitlesChoice::Order(TitleOrder::Title)));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "2 films");
    assert_eq!(view.sort_label, "Title");
    assert_eq!(view.cells[0].title, "Zed");
    let request = page.needs_list().expect("ordered list request");
    assert_eq!(request.query.order, TitleOrder::Title);
    assert!(page.list(list_data(1, request.request, TitleKind::Film, &[10, 30])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.cells[0].title, "Alpha");
    assert_eq!(view.cells[1].title, "Zed");

    assert!(page.apply(TitlesChoice::Show(ShowFilter::Unwatched)));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "2 films");
    assert_eq!(view.sort_label, "Title, Unwatched");
    assert_eq!(view.cells[0].title, "Alpha");
    let request = page.needs_list().expect("filtered list request");
    assert_eq!(request.query.progress, Some(Progress::Unwatched));
    assert!(page.list(list_data(1, request.request, TitleKind::Film, &[])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "0 films, unwatched");
    assert_eq!(view.total, 0);
    assert_eq!(
        view.note,
        Some(Note {
            title: "No matches".to_owned(),
            body: "No films match these filters.".to_owned(),
            clear_filters: true,
            add_files: false,
        })
    );

    assert!(!page.apply(TitlesChoice::Show(ShowFilter::Unwatched)));
    assert!(!page.apply(TitlesChoice::Order(TitleOrder::Title)));
    assert!(page.needs_list().is_none());
    assert!(!page.apply(TitlesChoice::Genre(Some("Noir".to_owned()))));
    assert!(page.needs_list().is_none());
    assert!(page.apply(TitlesChoice::Genre(Some("Drama".to_owned()))));
    assert!(!page.apply(TitlesChoice::Genre(Some("Drama".to_owned()))));
    let request = page.needs_list().expect("genre list request");
    assert_eq!(request.query.genre.as_deref(), Some("Drama"));
    assert!(page.list(list_data(1, request.request, TitleKind::Film, &[])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.sort_label, "Title, Drama, Unwatched");
    assert_eq!(view.count, "0 films, drama, unwatched");
    assert!(page.apply(TitlesChoice::Genre(None)));
    assert!(!page.apply(TitlesChoice::Genre(None)));
    let request = page.needs_list().expect("genre cleared list request");
    assert_eq!(request.query.genre, None);
}

#[test]
fn genres_sort_and_clear_a_missing_choice() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Show, 4);
    assert!(take_genres(&mut page, &["Western", "Drama"]));
    let items = page.menu_items(&strings);
    assert_eq!(items[0].label, "Recently added");
    assert_eq!(items[0].tick, Some(true));
    let ItemKind::Submenu(genre_items) = &items[7].kind else {
        panic!("Genre opens a submenu");
    };
    assert_eq!(genre_items[1].label, "Drama");
    assert_eq!(genre_items[2].label, "Western");
    assert_eq!(genre_items[1].tick, Some(false));
    assert_eq!(
        page.menu_choice(101),
        Some(TitlesChoice::Genre(Some("Drama".to_owned())))
    );
    assert_eq!(
        page.menu_choice(102),
        Some(TitlesChoice::Genre(Some("Western".to_owned())))
    );
    assert_eq!(page.menu_choice(103), None);
    assert_eq!(page.menu_choice(-1), None);
    assert!(take_list(&mut page, &[7]));
    assert!(page.apply(TitlesChoice::Genre(Some("Western".to_owned()))));
    let request = page.needs_list().expect("genre list request");
    assert_eq!(request.query.genre.as_deref(), Some("Western"));
    assert!(page.list(list_data(4, request.request, TitleKind::Show, &[7])));

    page.refresh();
    let list = page.needs_list().expect("refreshed list");
    let genres = page.needs_genres().expect("refreshed genres");
    assert!(page.list(list_data(4, list.request, TitleKind::Show, &[7])));
    assert!(page.genres(genres_data(
        4,
        genres.request,
        TitleKind::Show,
        &["Western", "Comedy"]
    )));
    assert!(page.needs_list().is_none());
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.sort_label, "Recently added, Western");

    page.refresh();
    let list = page.needs_list().expect("refreshed list");
    let genres = page.needs_genres().expect("refreshed genres");
    assert!(page.list(list_data(4, list.request, TitleKind::Show, &[7])));
    assert!(page.genres(genres_data(
        4,
        genres.request,
        TitleKind::Show,
        &["Drama", "Comedy"]
    )));
    let next = page.needs_list().expect("list after genre disappeared");
    assert_eq!(next.query.genre, None);
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.sort_label, "Recently added");
    assert_eq!(view.count, "1 show, western");
    assert!(page.list(list_data(4, next.request, TitleKind::Show, &[])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "0 shows");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No shows yet".to_owned(),
            body: "Add a folder. Koma finds the films and shows in it and brings their artwork and details here."
                .to_owned(),
            clear_filters: false,
            add_files: true,
        })
    );
}

#[test]
fn clear_filters_keeps_order_and_focus_moves_to_sort() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 2);
    assert!(take_genres(&mut page, &["Western"]));
    assert!(page.apply(TitlesChoice::Order(TitleOrder::Title)));
    assert!(page.apply(TitlesChoice::Show(ShowFilter::InProgress)));
    assert!(page.apply(TitlesChoice::Genre(Some("Western".to_owned()))));
    let request = page.needs_list().expect("filtered list request");
    assert_eq!(request.query.order, TitleOrder::Title);
    assert_eq!(request.query.progress, Some(Progress::InProgress));
    assert_eq!(request.query.genre.as_deref(), Some("Western"));
    assert!(page.list(list_data(2, request.request, TitleKind::Film, &[])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "0 films, western, in progress");
    assert_eq!(view.sort_label, "Title, Western, In progress");
    assert_eq!(
        view.note.as_ref().map(|note| note.body.as_str()),
        Some("No films match these filters.")
    );
    let (_, moved) = page.show(&strings, Some("clear-filters"));
    assert_eq!(moved, None);
    let (_, moved) = page.show(&strings, Some("tab-films"));
    assert_eq!(moved, None);
    let (_, moved) = page.show(&strings, Some("sort"));
    assert_eq!(moved, None);

    page.clear_filters();
    let (view, moved) = page.show(&strings, Some("clear-filters"));
    assert_eq!(view.sort_label, "Title");
    assert_eq!(view.count, "0 films, western, in progress");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No matches".to_owned(),
            body: "No films match these filters.".to_owned(),
            clear_filters: true,
            add_files: false,
        })
    );
    assert_eq!(moved, None);
    let request = page.needs_list().expect("cleared list request");
    assert_eq!(request.query.order, TitleOrder::Title);
    assert_eq!(request.query.progress, None);
    assert_eq!(request.query.genre, None);
    assert!(page.list(list_data(2, request.request, TitleKind::Film, &[])));
    let (view, moved) = page.show(&strings, Some("clear-filters"));
    assert_eq!(moved, Some(("clear-filters".to_owned(), "sort".to_owned())));
    assert_eq!(view.count, "0 films");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No films yet".to_owned(),
            body: "Add a folder. Koma finds the films and shows in it and brings their artwork and details here."
                .to_owned(),
            clear_filters: false,
            add_files: true,
        })
    );
    let (_, moved) = page.show(&strings, Some("add-files"));
    assert_eq!(moved, None);
    let (_, moved) = page.show(&strings, Some("titles/0"));
    assert_eq!(moved, None);

    page.refresh();
    let request = page.needs_list().expect("refreshed list");
    assert!(page.list(list_data(2, request.request, TitleKind::Film, &[10])));
    let (view, moved) = page.show(&strings, Some("add-files"));
    assert_eq!(
        moved,
        Some(("add-files".to_owned(), "list-view".to_owned()))
    );
    assert_eq!(view.count, "1 film");
    assert!(view.note.is_none());
}

#[test]
fn filtered_empty_notes_cover_both_kinds_and_filters() {
    let strings = Strings::english();
    let mut shows = TitlesPage::new(TitleKind::Show, 1);
    assert!(take_genres(&mut shows, &["Mystery"]));
    assert!(shows.apply(TitlesChoice::Genre(Some("Mystery".to_owned()))));
    assert!(take_list(&mut shows, &[]));
    let (view, _) = shows.show(&strings, None);
    assert_eq!(view.count, "0 shows, mystery");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No matches".to_owned(),
            body: "No shows match these filters.".to_owned(),
            clear_filters: true,
            add_files: false,
        })
    );

    let mut films = TitlesPage::new(TitleKind::Film, 1);
    assert!(films.apply(TitlesChoice::Show(ShowFilter::Unwatched)));
    assert!(take_list(&mut films, &[]));
    let (view, _) = films.show(&strings, None);
    assert_eq!(view.count, "0 films, unwatched");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No matches".to_owned(),
            body: "No films match these filters.".to_owned(),
            clear_filters: true,
            add_files: false,
        })
    );
}

#[test]
fn empty_library_note_stays_through_visit_until_new_list() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Show, 3);
    assert!(take_list(&mut page, &[]));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "0 shows");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No shows yet".to_owned(),
            body: "Add a folder. Koma finds the films and shows in it and brings their artwork and details here."
                .to_owned(),
            clear_filters: false,
            add_files: true,
        })
    );
    page.visit(4);
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "0 shows");
    assert!(view.note.is_some());
    assert!(view.note.as_ref().is_some_and(|note| note.add_files));
    let request = page.needs_list().expect("list after visit");
    assert!(page.list(list_data(4, request.request, TitleKind::Show, &[4])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "1 show");
    assert!(view.note.is_none());
}

#[test]
fn visible_clamps_requests_missing_only_and_supersedes() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    let before = page.visible(2, 4);
    assert_eq!(
        before,
        VisibleChange {
            cards: None,
            items: Vec::new(),
            changed: false,
        }
    );
    assert!(page.visible_items().is_empty());
    assert!(page.needs_cards().is_none());
    assert!(take_list(&mut page, &[30, 10, 20]));
    let first = page.visible(0, 99);
    assert!(first.changed);
    assert_eq!(first.items, vec![ItemId(30), ItemId(10), ItemId(20)]);
    let request = first.cards.expect("first card request");
    assert_eq!(
        request,
        CardsRequest {
            request: 1,
            kind: TitleKind::Film,
            ids: vec![ItemId(30), ItemId(10), ItemId(20)],
        }
    );
    let repeated = page.visible(0, 99);
    assert!(!repeated.changed);
    assert_eq!(repeated.cards, None);
    assert!(page.needs_cards().is_none());
    let card10 = title_data(rich_film(10, "Alpha", None), None);
    assert!(page.cards(cards_data(request.request, TitleKind::Film, vec![card10])));
    let covered = page.visible(1, 2);
    assert!(covered.changed);
    assert_eq!(covered.cards, None);
    assert_eq!(covered.items, vec![ItemId(10)]);
    // The first answer lacked 30 and 20, which only a new list, visit or refresh asks for again.
    assert_eq!(page.visible(0, 3).cards, None);
    assert_eq!(page.visible(1, 2).cards, None);
    assert!(page.apply(TitlesChoice::Order(TitleOrder::Title)));
    assert!(take_list(&mut page, &[30, 10, 20]));
    let partial = page.visible(0, 3);
    assert!(partial.changed);
    assert_eq!(
        partial.cards,
        Some(CardsRequest {
            request: 2,
            kind: TitleKind::Film,
            ids: vec![ItemId(30), ItemId(20)],
        })
    );
    let moved = page.visible(2, 3);
    assert!(moved.changed);
    assert_eq!(
        moved.cards,
        Some(CardsRequest {
            request: 3,
            kind: TitleKind::Film,
            ids: vec![ItemId(20)],
        })
    );
    assert!(!page.cards(cards_data(
        2,
        TitleKind::Film,
        vec![title_data(rich_film(30, "Zed", None), None)]
    )));
    assert!(page.cards(cards_data(3, TitleKind::Film, Vec::new())));
    let clamped = page.visible(1, 0);
    assert_eq!(clamped.items, Vec::new());
    assert!(clamped.changed);
    let beyond = page.visible(10, 20);
    assert_eq!(beyond.items, Vec::new());
    assert_eq!(beyond.cards, None);
    assert_eq!(page.visible_items(), Vec::new());
    assert!(beyond.changed);

    let reset = page.visible(0, 2);
    assert!(reset.changed);
    // The list changes under the same span, so the visible cells change too.
    page.refresh();
    let list = page.needs_list().expect("list");
    assert!(page.list(list_data(1, list.request, TitleKind::Film, &[20, 30, 40])));
    let changed_cells = page.visible(0, 2);
    assert!(changed_cells.changed);
    assert_eq!(changed_cells.items, vec![ItemId(20), ItemId(30)]);
}

#[test]
fn cards_cache_cap_never_evicts_span_and_touches_used_cards() {
    let cards: Vec<TitleData> = (1..=512)
        .map(|id| title_data(rich_film(id, &format!("Title {id}"), None), None))
        .collect();
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    let ids: Vec<i64> = (1..=513).collect();
    assert!(take_list(&mut page, &ids));
    let first = page.visible(0, 1);
    let request = first.cards.expect("first cards");
    assert_eq!(request.ids, vec![ItemId(1)]);
    assert!(page.cards(cards_data(request.request, TitleKind::Film, cards)));
    assert!(format!("{page:?}").contains("cards: 512"));
    let (_, _) = page.show(&Strings::english(), None);
    let next = page.visible(512, 513);
    let request = next.cards.expect("last card");
    assert_eq!(request.ids, vec![ItemId(513)]);
    let last = title_data(rich_film(513, "Last", None), None);
    assert!(page.cards(cards_data(request.request, TitleKind::Film, vec![last])));
    assert!(format!("{page:?}").contains("cards: 512"));
    let evicted = page.visible(1, 2);
    assert_eq!(
        evicted.cards,
        Some(CardsRequest {
            request: request.request + 1,
            kind: TitleKind::Film,
            ids: vec![ItemId(2)],
        })
    );
    let kept = page.visible(0, 1);
    assert_eq!(kept.cards, None);
}

#[test]
fn cards_cache_cap_keeps_a_span_larger_than_the_cap() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    let ids: Vec<i64> = (1..=513).collect();
    assert!(take_list(&mut page, &ids));
    let all = page.visible(0, 513);
    let request = all.cards.expect("all cards");
    let cards: Vec<TitleData> = (1..=513)
        .map(|id| title_data(rich_film(id, "Any", None), None))
        .collect();
    assert!(page.cards(cards_data(request.request, TitleKind::Film, cards)));
    assert!(format!("{page:?}").contains("cards: 513"));
    let repeated = page.visible(0, 513);
    assert!(!repeated.changed);
    assert_eq!(repeated.cards, None);
}

#[test]
fn cards_wrong_serial_keeps_the_waiting_request() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[10]));
    let request = page.visible(0, 1).cards.expect("card request");
    assert!(!page.cards(cards_data(request.request + 1, TitleKind::Film, Vec::new())));
    assert!(page.cards(cards_data(request.request, TitleKind::Film, Vec::new())));
}

#[test]
fn wrong_kind_answers_are_rejected_without_consuming_the_request() {
    let mut page = TitlesPage::new(TitleKind::Film, 3);
    let list = page.needs_list().expect("list request");
    assert!(!page.list(list_data(3, list.request, TitleKind::Show, &[30])));
    assert!(page.list(list_data(3, list.request, TitleKind::Film, &[30])));
    let genres = page.needs_genres().expect("genres request");
    assert!(!page.genres(genres_data(
        3,
        genres.request,
        TitleKind::Show,
        &["Western"]
    )));
    assert!(page.genres(genres_data(
        3,
        genres.request,
        TitleKind::Film,
        &["Western"]
    )));
    let request = page.visible(0, 1).cards.expect("cards request");
    let card = title_data(rich_film(30, "Zed", None), None);
    assert!(!page.cards(cards_data(
        request.request,
        TitleKind::Show,
        vec![card.clone()]
    )));
    assert!(page.cards(cards_data(request.request, TitleKind::Film, vec![card])));
    let (view, _) = page.show(&Strings::english(), None);
    assert_eq!(view.cells[0].title, "Zed");
}

#[test]
fn refresh_marks_cached_cards_stale_and_rereads_changes() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10]));
    let request = page.visible(0, 2).cards.expect("first cards request");
    let old30 = title_data(rich_film(30, "Zed", Some("poster-a")), Some([1, 2, 3]));
    let old10 = title_data(rich_film(10, "Alpha", Some("poster-b")), None);
    assert!(page.cards(cards_data(
        request.request,
        TitleKind::Film,
        vec![old10, old30]
    )));
    page.refresh();
    let genres = page.needs_genres().expect("refreshed genres");
    assert!(page.genres(genres_data(1, genres.request, TitleKind::Film, &["Drama"])));
    let list = page.needs_list().expect("refreshed list");
    assert!(page.list(list_data(1, list.request, TitleKind::Film, &[30, 10])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.cells[0].title, "Zed");
    assert!(view.cells[0].loaded);
    assert_eq!(view.cells[1].title, "Alpha");
    assert!(view.cells[1].loaded);

    let reread = page.visible(0, 2);
    assert!(!reread.changed);
    let reread = reread.cards.expect("stale cards requested again");
    assert_eq!(reread.ids, vec![ItemId(30), ItemId(10)]);
    assert!(reread.request > request.request);
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.cells[0].title, "Zed");
    assert!(view.cells[0].loaded);

    let mut updated30 = rich_film(30, "Zed renewed", Some("poster-new"));
    updated30.progress = Progress::Watched;
    let new30 = title_data(updated30, Some([7, 8, 9]));
    let new10 = title_data(rich_film(10, "Alpha changed", Some("poster-b2")), None);
    assert!(page.cards(cards_data(
        reread.request,
        TitleKind::Film,
        vec![new30, new10]
    )));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.cells[0].title, "Zed renewed");
    assert_eq!(view.cells[0].state, TitleState::Watched);
    assert_eq!(
        view.cells[0]
            .picture
            .as_ref()
            .map(|picture| picture.key.as_str()),
        Some("poster-new")
    );
    assert_eq!(view.cells[1].title, "Alpha changed");
    assert!(view.cells[1].loaded);
    assert_eq!(page.wanted()[0].key, "poster-new");
    assert!(page.needs_cards().is_none());
}

#[test]
fn a_title_the_cards_answer_left_out_is_not_asked_for_again() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10, 20]));
    let request = page.visible(0, 3).cards.expect("cards are due");
    // Title 10 left the library between the list and this read.
    let answer = vec![
        title_data(rich_film(20, "Beta", None), None),
        title_data(rich_film(30, "Zed", None), None),
    ];
    assert!(page.cards(cards_data(request.request, TitleKind::Film, answer)));
    assert_eq!(page.needs_cards(), None);
    assert_eq!(page.visible(1, 2).cards, None);
    assert_eq!(page.visible(0, 3).cards, None);
}

/// A page with the list [30, 10, 20] whose cards answer held 20 and 30 only.
fn page_without_a_card_of_10() -> TitlesPage {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10, 20]));
    let request = page.visible(0, 3).cards.expect("cards are due");
    let answer = vec![
        title_data(rich_film(20, "Beta", None), None),
        title_data(rich_film(30, "Zed", None), None),
    ];
    assert!(page.cards(cards_data(request.request, TitleKind::Film, answer)));
    page
}

fn asked_ids(page: &mut TitlesPage) -> Vec<ItemId> {
    page.needs_cards().map_or_else(Vec::new, |cards| cards.ids)
}

#[test]
fn a_new_list_visit_or_refresh_asks_for_a_left_out_title_again() {
    let mut page = page_without_a_card_of_10();
    assert!(page.apply(TitlesChoice::Order(TitleOrder::Title)));
    assert_eq!(asked_ids(&mut page), Vec::new(), "no new list yet");
    assert!(take_list(&mut page, &[30, 10, 20]));
    assert_eq!(asked_ids(&mut page), vec![ItemId(10)]);

    let mut page = page_without_a_card_of_10();
    page.visit(2);
    assert_eq!(
        asked_ids(&mut page),
        vec![ItemId(30), ItemId(10), ItemId(20)]
    );

    let mut page = page_without_a_card_of_10();
    page.refresh();
    assert_eq!(
        asked_ids(&mut page),
        vec![ItemId(30), ItemId(10), ItemId(20)]
    );
}

#[test]
fn a_stale_card_the_answer_left_out_is_not_asked_for_again() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10]));
    let first = page.visible(0, 2).cards.expect("cards are due");
    let answer = vec![
        title_data(rich_film(30, "Zed", None), None),
        title_data(rich_film(10, "Alpha", None), None),
    ];
    assert!(page.cards(cards_data(first.request, TitleKind::Film, answer)));
    page.refresh();
    let again = page.needs_cards().expect("stale cards are due");
    let answer = vec![title_data(rich_film(30, "Zed", None), None)];
    assert!(page.cards(cards_data(again.request, TitleKind::Film, answer)));
    assert_eq!(page.needs_cards(), None);
}

#[test]
fn a_new_view_starts_the_span_again_and_the_shown_view_does_not() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10, 20]));
    assert!(page.visible(0, 3).cards.is_some());
    assert!(
        !page.set_view(TitlesMode::Grid),
        "the grid is already shown"
    );
    assert_eq!(
        page.visible_items(),
        vec![ItemId(30), ItemId(10), ItemId(20)]
    );
    assert!(page.set_view(TitlesMode::List));
    assert_eq!(page.visible_items(), Vec::new());
    assert!(page.show(&Strings::english(), None).0.cells.is_empty());
    let reported = page.visible(0, 3);
    assert!(reported.changed);
    assert!(!page.set_view(TitlesMode::List));
    assert_eq!(page.visible_items().len(), 3);
    assert!(page.set_view(TitlesMode::Grid));
    assert!(page.visible_items().is_empty());
}

#[test]
fn refresh_drops_in_flight_card_request() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10]));
    let old = page.visible(0, 2).cards.expect("first cards request");
    page.refresh();
    let answer = || vec![title_data(rich_film(30, "Zed", None), None)];
    assert!(!page.cards(cards_data(old.request, TitleKind::Film, answer())));
    let list = page.needs_list().expect("refreshed list");
    let genres = page.needs_genres().expect("refreshed genres");
    assert!(page.list(list_data(1, list.request, TitleKind::Film, &[30, 10])));
    assert!(page.genres(genres_data(1, genres.request, TitleKind::Film, &["Drama"])));
    assert!(!page.cards(cards_data(old.request, TitleKind::Film, answer())));
    let fresh = page.visible(0, 2).cards.expect("fresh cards request");
    assert_eq!(fresh.ids, vec![ItemId(30), ItemId(10)]);
    assert_eq!(fresh.request, old.request + 2);
    assert!(page.cards(cards_data(fresh.request, TitleKind::Film, answer())));
    let (view, _) = page.show(&Strings::english(), None);
    assert_eq!(view.cells[0].title, "Zed");
    assert!(view.cells[0].loaded);
}

#[test]
fn genres_clearing_missing_genre_supersedes_in_flight_list() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Show, 4);
    assert!(take_genres(&mut page, &["Western", "Drama"]));
    assert!(page.apply(TitlesChoice::Genre(Some("Western".to_owned()))));
    page.visit(5);
    let old_list = page.needs_list().expect("list request");
    assert_eq!(old_list.query.genre.as_deref(), Some("Western"));
    let genres = page.needs_genres().expect("genres request");
    assert!(page.genres(genres_data(
        5,
        genres.request,
        TitleKind::Show,
        &["Drama", "Comedy"]
    )));
    assert!(!page.list(list_data(5, old_list.request, TitleKind::Show, &[7])));
    let next = page.needs_list().expect("list after genre cleared");
    assert_eq!(next.query.genre, None);
    assert!(next.request > old_list.request);
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.sort_label, "Recently added");
    assert!(page.list(list_data(5, next.request, TitleKind::Show, &[7])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.count, "1 show");
}

#[test]
fn clear_filters_keeps_no_matches_note_until_new_list() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 2);
    assert!(take_genres(&mut page, &["Western"]));
    assert!(page.apply(TitlesChoice::Show(ShowFilter::InProgress)));
    assert!(page.apply(TitlesChoice::Genre(Some("Western".to_owned()))));
    assert!(take_list(&mut page, &[]));
    let (view, _) = page.show(&strings, None);
    assert_eq!(
        view.note.as_ref().map(|note| note.title.as_str()),
        Some("No matches")
    );
    page.clear_filters();
    let (view, moved) = page.show(&strings, Some("clear-filters"));
    assert_eq!(view.sort_label, "Recently added");
    assert_eq!(view.count, "0 films, western, in progress");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No matches".to_owned(),
            body: "No films match these filters.".to_owned(),
            clear_filters: true,
            add_files: false,
        })
    );
    assert_eq!(moved, None);
    let request = page.needs_list().expect("cleared list request");
    assert!(page.list(list_data(2, request.request, TitleKind::Film, &[])));
    let (view, moved) = page.show(&strings, Some("clear-filters"));
    assert_eq!(view.count, "0 films");
    assert_eq!(
        view.note,
        Some(Note {
            title: "No films yet".to_owned(),
            body: "Add a folder. Koma finds the films and shows in it and brings their artwork and details here."
                .to_owned(),
            clear_filters: false,
            add_files: true,
        })
    );
    assert_eq!(moved, Some(("clear-filters".to_owned(), "sort".to_owned())));
}

#[test]
fn visible_preserves_in_flight_cards_when_missing_set_is_unchanged() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10, 40, 20]));
    let first = page.visible(0, 1).cards.expect("first cards request");
    assert_eq!(first.ids, vec![ItemId(30)]);
    assert!(page.cards(cards_data(
        first.request,
        TitleKind::Film,
        vec![
            title_data(rich_film(30, "Zed", None), None),
            title_data(rich_film(40, "Beta", None), None),
        ]
    )));
    let waiting = page.visible(1, 3).cards.expect("waiting cards request");
    assert_eq!(waiting.ids, vec![ItemId(10)]);
    let narrower = page.visible(1, 2);
    assert!(narrower.changed);
    assert_eq!(narrower.items, vec![ItemId(10)]);
    assert_eq!(narrower.cards, None);
    let wider = page.visible(1, 3);
    assert!(wider.changed);
    assert_eq!(wider.cards, None);
    assert!(page.needs_cards().is_none());
    assert!(page.cards(cards_data(
        waiting.request,
        TitleKind::Film,
        vec![title_data(rich_film(10, "Alpha", None), None)]
    )));
    let (view, _) = page.show(&Strings::english(), None);
    assert_eq!(view.cells[0].title, "Alpha");
    assert_eq!(view.cells[1].title, "Beta");
}

#[test]
fn visible_clears_in_flight_cards_when_new_range_has_no_missing_cards() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10, 40]));
    let first = page.visible(0, 1).cards.expect("first cards request");
    assert!(page.cards(cards_data(
        first.request,
        TitleKind::Film,
        vec![title_data(rich_film(30, "Zed", None), None)]
    )));
    let waiting = page.visible(1, 2).cards.expect("waiting cards request");
    assert_eq!(waiting.ids, vec![ItemId(10)]);
    let covered = page.visible(0, 1);
    assert!(covered.changed);
    assert_eq!(covered.items, vec![ItemId(30)]);
    assert_eq!(covered.cards, None);
    assert!(!page.cards(cards_data(
        waiting.request,
        TitleKind::Film,
        vec![title_data(rich_film(10, "Alpha", None), None)]
    )));
    let renewed = page.visible(1, 2).cards.expect("renewed cards request");
    assert_eq!(renewed.ids, vec![ItemId(10)]);
    assert!(renewed.request > waiting.request);
    assert!(page.cards(cards_data(
        renewed.request,
        TitleKind::Film,
        vec![title_data(rich_film(10, "Alpha", None), None)]
    )));
    let (view, _) = page.show(&Strings::english(), None);
    assert_eq!(view.cells[0].title, "Alpha");
}

#[test]
fn cards_response_replaces_cached_card_and_touches_recency() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    let ids: Vec<i64> = (1..=513).collect();
    assert!(take_list(&mut page, &ids));
    let first = page.visible(0, 1).cards.expect("first cards request");
    let cards: Vec<TitleData> = (1..=512)
        .map(|id| title_data(rich_film(id, &format!("Title {id}"), None), None))
        .collect();
    assert!(page.cards(cards_data(first.request, TitleKind::Film, cards)));
    assert!(format!("{page:?}").contains("cards: 512"));
    let next = page.visible(512, 513).cards.expect("last cards request");
    assert_eq!(next.ids, vec![ItemId(513)]);
    let replacement = title_data(rich_film(1, "Replaced", Some("new-key")), Some([7, 8, 9]));
    let last = title_data(rich_film(513, "Last", None), None);
    assert!(page.cards(cards_data(
        next.request,
        TitleKind::Film,
        vec![replacement, last]
    )));
    assert!(format!("{page:?}").contains("cards: 512"));
    let evicted = page.visible(1, 2);
    assert!(evicted.changed);
    assert_eq!(
        evicted.cards.expect("untouched card 2 evicted").ids,
        vec![ItemId(2)]
    );
    let replaced = page.visible(0, 1);
    assert!(replaced.changed);
    assert_eq!(replaced.items, vec![ItemId(1)]);
    assert_eq!(replaced.cards, None);
    let (view, _) = page.show(&Strings::english(), None);
    assert_eq!(view.cells[0].title, "Replaced");
    assert_eq!(view.cells[0].placeholder, Some([7, 8, 9]));
    assert_eq!(page.wanted()[0].key, "new-key");
}

#[test]
fn cards_response_evicts_multiple_entries_beyond_cap() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    let ids: Vec<i64> = (1..=515).collect();
    assert!(take_list(&mut page, &ids));
    let first = page.visible(0, 1).cards.expect("first cards request");
    let cards: Vec<TitleData> = (1..=512)
        .map(|id| title_data(rich_film(id, &format!("Title {id}"), None), None))
        .collect();
    assert!(page.cards(cards_data(first.request, TitleKind::Film, cards)));
    let next = page.visible(512, 513).cards.expect("next cards request");
    assert_eq!(next.ids, vec![ItemId(513)]);
    let batch = vec![
        title_data(rich_film(513, "Alpha", None), None),
        title_data(rich_film(514, "Beta", None), None),
        title_data(rich_film(515, "Gamma", None), None),
    ];
    assert!(page.cards(cards_data(next.request, TitleKind::Film, batch)));
    assert!(format!("{page:?}").contains("cards: 512"));
    for (first, last, id) in [(0, 1, 1), (1, 2, 2), (2, 3, 3)] {
        assert_eq!(
            page.visible(first, last)
                .cards
                .expect("oldest card evicted")
                .ids,
            vec![ItemId(id)]
        );
    }
    let kept = page.visible(3, 4);
    assert!(kept.changed);
    assert_eq!(kept.cards, None);
    let (view, _) = page.show(&Strings::english(), None);
    assert_eq!(view.cells[0].title, "Title 4");
}

#[test]
fn wanted_keeps_order_and_shared_picture_keys() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10, 20]));
    let request = page.visible(0, 3).cards.expect("card request");
    let shared_a = title_data(rich_film(30, "Zed", Some("shared-key")), Some([1, 2, 3]));
    let shared_b = title_data(rich_film(10, "Alpha", Some("shared-key")), None);
    let no_poster = title_data(rich_film(20, "Mid", None), None);
    let off_span = title_data(rich_film(40, "Outside", Some("other-key")), None);
    assert!(page.cards(cards_data(
        request.request,
        TitleKind::Film,
        vec![shared_b, no_poster, shared_a, off_span]
    )));
    assert_eq!(
        page.wanted(),
        vec![
            PictureRequest {
                key: "shared-key".to_owned(),
                item: ItemId(30),
                size: PictureSize::Grid,
            },
            PictureRequest {
                key: "shared-key".to_owned(),
                item: ItemId(10),
                size: PictureSize::Grid,
            },
        ]
    );
    assert!(page.set_view(TitlesMode::List));
    assert!(page.wanted().is_empty(), "the rows report their span");
    assert_eq!(page.visible(0, 3).cards, None);
    assert_eq!(
        page.wanted(),
        vec![
            PictureRequest {
                key: "shared-key".to_owned(),
                item: ItemId(30),
                size: PictureSize::Row,
            },
            PictureRequest {
                key: "shared-key".to_owned(),
                item: ItemId(10),
                size: PictureSize::Row,
            },
        ]
    );
    let empty_span = page.visible(2, 3);
    assert_eq!(empty_span.cards, None);
    assert!(page.wanted().is_empty());

    let mut partial = TitlesPage::new(TitleKind::Film, 2);
    assert!(take_list(&mut partial, &[30, 10]));
    let request = partial.visible(0, 2).cards.expect("cards");
    let loaded = title_data(rich_film(30, "Loaded", Some("loaded-key")), None);
    assert!(partial.cards(cards_data(request.request, TitleKind::Film, vec![loaded])));
    let requests = partial.wanted();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].item, ItemId(30));
    assert_eq!(requests[0].key, "loaded-key");
}

#[test]
fn cells_show_loaded_fields_and_unloaded_defaults() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_list(&mut page, &[30, 10, 20]));
    let mut watched = rich_film(10, "Secret title", Some("poster-key"));
    watched.progress = Progress::Watched;
    let data = title_data(watched, Some([9, 8, 7]));
    let request = page.visible(1, 3).cards.expect("card request");
    assert_eq!(request.ids, vec![ItemId(10), ItemId(20)]);
    assert!(page.cards(cards_data(request.request, TitleKind::Film, vec![data])));
    let (view, _) = page.show(&strings, None);
    assert_eq!(view.total, 3);
    assert_eq!(view.cells.len(), 2);
    let loaded = &view.cells[0];
    assert_eq!(loaded.index, 1);
    assert!(loaded.loaded);
    assert_eq!(loaded.title, "Secret title");
    assert_eq!(loaded.line, "1994");
    assert_eq!(loaded.genres, "Western, Drama");
    assert_eq!(loaded.year, "1994");
    assert_eq!(loaded.length, "0h 45m");
    assert_eq!(loaded.score, "83%");
    assert_eq!(loaded.state, TitleState::Watched);
    assert_eq!(
        loaded.picture,
        Some(PictureRequest {
            key: "poster-key".to_owned(),
            item: ItemId(10),
            size: PictureSize::Grid,
        })
    );
    assert_eq!(loaded.placeholder, Some([9, 8, 7]));
    assert_eq!(loaded.description, "1994, Watched");
    assert_eq!(
        format!("{loaded:?}"),
        "TitleCell { index: 1, loaded: true, state: Watched, .. }"
    );
    let unloaded = &view.cells[1];
    assert_eq!(unloaded.index, 2);
    assert!(!unloaded.loaded);
    assert_eq!(unloaded.title, "");
    assert_eq!(unloaded.line, "");
    assert_eq!(unloaded.genres, "");
    assert_eq!(unloaded.year, "");
    assert_eq!(unloaded.length, "");
    assert_eq!(unloaded.score, "");
    assert_eq!(unloaded.state, TitleState::Unwatched);
    assert_eq!(unloaded.picture, None);
    assert_eq!(unloaded.placeholder, None);
    assert_eq!(unloaded.description, "");
    assert_eq!(
        format!("{unloaded:?}"),
        "TitleCell { index: 2, loaded: false, state: Unwatched, .. }"
    );

    assert!(page.set_view(TitlesMode::List));
    let _ = page.visible(1, 3);
    let (view, _) = page.show(&strings, None);
    assert!(!view.grid);
    let loaded = &view.cells[0];
    assert_eq!(
        loaded.description,
        "Western, Drama, 1994, 0h 45m, 83%, Watched"
    );
    assert_eq!(
        loaded.picture,
        Some(PictureRequest {
            key: "poster-key".to_owned(),
            item: ItemId(10),
            size: PictureSize::Row,
        })
    );
    let unloaded = &view.cells[1];
    assert_eq!(
        format!("{unloaded:?}"),
        "TitleCell { index: 2, loaded: false, state: Unwatched, .. }"
    );
}

#[test]
fn chosen_maps_nodes_and_activates_by_list_index() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert_eq!(
        page.chosen("grid-view"),
        Some(TitlesIntent::SetView(TitlesMode::Grid))
    );
    assert_eq!(
        page.chosen("list-view"),
        Some(TitlesIntent::SetView(TitlesMode::List))
    );
    assert_eq!(
        page.chosen("clear-filters"),
        Some(TitlesIntent::ClearFilters)
    );
    assert_eq!(page.chosen("add-files"), Some(TitlesIntent::AddFiles));
    assert_eq!(page.chosen("titles/0"), None);
    assert_eq!(page.chosen("titles/x"), None);
    assert_eq!(page.chosen("other/0"), None);
    assert_eq!(page.chosen("unknown"), None);
    assert!(take_list(&mut page, &[9, 2, 7]));
    assert_eq!(
        page.chosen("titles/0"),
        Some(TitlesIntent::Activate(ItemId(9)))
    );
    assert_eq!(
        page.chosen("titles/1"),
        Some(TitlesIntent::Activate(ItemId(2)))
    );
    assert_eq!(
        page.chosen("titles/2"),
        Some(TitlesIntent::Activate(ItemId(7)))
    );
    assert_eq!(page.chosen("titles/3"), None);
    assert_eq!(page.chosen("titles/"), None);
    assert_eq!(page.chosen("titles/+1"), None);
    assert_eq!(page.chosen("titles/0/1"), None);
    assert_eq!(
        page.chosen("titles/999999999999999999999999999999999999999999"),
        None
    );
    assert_eq!(
        format!("{:?}", page.chosen("titles/0")),
        "Some(Activate(ItemId(9)))"
    );
    assert_eq!(format!("{:?}", TitlesIntent::ClearFilters), "ClearFilters");
    assert_eq!(format!("{:?}", TitlesIntent::AddFiles), "AddFiles");
}

#[test]
fn debug_output_redacts_titles_genres_keys_and_descriptions() {
    let mut page = TitlesPage::new(TitleKind::Film, 1);
    assert!(take_genres(&mut page, &["Secret genre"]));
    assert!(page.apply(TitlesChoice::Genre(Some("Secret genre".to_owned()))));
    let list = page.needs_list().expect("list");
    assert!(page.list(list_data(1, list.request, TitleKind::Film, &[9])));
    let request = page.visible(0, 1).cards.expect("cards");
    let card = title_data(
        rich_film(9, "Secret title", Some("secret-key")),
        Some([1, 2, 3]),
    );
    assert!(page.cards(cards_data(request.request, TitleKind::Film, vec![card])));
    let (view, _) = page.show(&Strings::english(), None);
    let cell = format!("{:?}", view.cells[0]);
    let note = format!(
        "{:?}",
        Note {
            title: "Secret heading".to_owned(),
            body: "Secret body".to_owned(),
            clear_filters: true,
            add_files: false,
        }
    );
    let page_debug = format!("{page:?}");
    let view_debug = format!("{view:?}");
    let list_req_debug = format!(
        "{:?}",
        ListRequest {
            visit: 1,
            request: 2,
            kind: TitleKind::Film,
            query: query(
                TitleKind::Film,
                TitleOrder::Title,
                ShowFilter::Unwatched,
                Some("Secret genre"),
            ),
        }
    );
    let visible_debug = format!(
        "{:?}",
        VisibleChange {
            cards: None,
            items: vec![ItemId(9)],
            changed: true,
        }
    );
    let all = format!("{cell}|{note}|{page_debug}|{view_debug}|{list_req_debug}|{visible_debug}");
    assert!(!all.to_lowercase().contains("secret"), "{all}");
    assert_eq!(note, "Note { clear_filters: true, add_files: false, .. }");
    assert!(cell.contains("index: 0"));
    assert!(view_debug.contains("cells: 1"));
    assert!(page_debug.contains("has_genre: true"));
}

#[test]
fn title_focus_follows_its_item_across_a_refresh() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 3);
    assert!(take_list(&mut page, &[30, 10, 20]));
    let (_, moved) = page.show(&strings, None);
    assert_eq!(moved, None);

    // The old displayed list is kept until the next show resolves where the focus goes.
    page.refresh();
    let request = page.needs_list().expect("refreshed list");
    assert!(page.list(list_data(
        3,
        request.request,
        TitleKind::Film,
        &[10, 30, 20]
    )));
    let (_, moved) = page.show(&strings, Some("titles/1"));
    assert_eq!(moved, Some(("titles/1".to_owned(), "titles/0".to_owned())));

    // Same index and same item: nothing moves, and the displayed list is the new one now.
    let (_, moved) = page.show(&strings, Some("titles/0"));
    assert_eq!(moved, None);
    page.refresh();
    let request = page.needs_list().expect("second refreshed list");
    assert!(page.list(list_data(
        3,
        request.request,
        TitleKind::Film,
        &[20, 10, 30]
    )));
    let (_, moved) = page.show(&strings, Some("titles/0"));
    assert_eq!(moved, Some(("titles/0".to_owned(), "titles/1".to_owned())));
}

#[test]
fn title_focus_takes_the_next_then_previous_survivor_then_the_header() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 4);
    assert!(take_list(&mut page, &[30, 10, 20]));
    let (_, moved) = page.show(&strings, None);
    assert_eq!(moved, None);

    // The focused item is gone: the next surviving old item takes its place.
    page.refresh();
    let request = page.needs_list().expect("list without the focused item");
    assert!(page.list(list_data(4, request.request, TitleKind::Film, &[20, 30])));
    let (_, moved) = page.show(&strings, Some("titles/1"));
    assert_eq!(moved, Some(("titles/1".to_owned(), "titles/0".to_owned())));

    // No later survivor: the previous surviving old item takes its place.
    page.refresh();
    let request = page
        .needs_list()
        .expect("list for the previous-survivor case");
    assert!(page.list(list_data(
        4,
        request.request,
        TitleKind::Film,
        &[30, 10, 20]
    )));
    let (_, moved) = page.show(&strings, None);
    assert_eq!(moved, None);
    page.refresh();
    let request = page.needs_list().expect("list without the last item");
    assert!(page.list(list_data(4, request.request, TitleKind::Film, &[10, 30])));
    let (_, moved) = page.show(&strings, Some("titles/2"));
    assert_eq!(moved, Some(("titles/2".to_owned(), "titles/0".to_owned())));

    // Nothing survives: the focus goes to the first header entry that is there.
    page.refresh();
    let request = page.needs_list().expect("list for the fallback case");
    assert!(page.list(list_data(
        4,
        request.request,
        TitleKind::Film,
        &[30, 10, 20]
    )));
    let (_, moved) = page.show(&strings, None);
    assert_eq!(moved, None);
    page.refresh();
    let request = page.needs_list().expect("empty list");
    assert!(page.list(list_data(4, request.request, TitleKind::Film, &[])));
    let (_, moved) = page.show(&strings, Some("titles/1"));
    assert_eq!(moved, Some(("titles/1".to_owned(), "sort".to_owned())));
}

#[test]
fn title_focus_can_keep_its_node_when_another_item_takes_the_index() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 5);
    assert!(take_list(&mut page, &[30, 10, 20]));
    let (_, moved) = page.show(&strings, None);
    assert_eq!(moved, None);
    page.refresh();
    let request = page.needs_list().expect("list without the middle item");
    assert!(page.list(list_data(5, request.request, TitleKind::Film, &[30, 20])));
    // The next surviving old item, 20, keeps the node name "titles/1".
    let (_, moved) = page.show(&strings, Some("titles/1"));
    assert_eq!(moved, None);
}

#[test]
fn title_focus_ignores_stale_and_malformed_nodes_and_headers_do_not_need_the_list() {
    let strings = Strings::english();
    let mut page = TitlesPage::new(TitleKind::Film, 6);
    // Before any show nothing was displayed.
    assert!(take_list(&mut page, &[30, 10]));
    let (_, moved) = page.show(&strings, Some("titles/1"));
    assert_eq!(moved, None);
    let (_, moved) = page.show(&strings, None);
    assert_eq!(moved, None);

    for node in [
        "titles/2",
        "titles/999999999999999999999999999999999999999999",
        "titles/",
        "titles/x",
        "titles/+1",
        "titles/0/1",
    ] {
        let (_, moved) = page.show(&strings, Some(node));
        assert_eq!(moved, None, "{node}");
    }
    // Header entries do not resolve a list item, and keep their own follow rules.
    for node in ["sort", "grid-view", "list-view"] {
        let (_, moved) = page.show(&strings, Some(node));
        assert_eq!(moved, None, "{node}");
    }
    page.refresh();
    let request = page.needs_list().expect("list after refresh");
    assert!(page.list(list_data(6, request.request, TitleKind::Film, &[10, 30])));
    let (_, moved) = page.show(&strings, Some("list-view"));
    assert_eq!(moved, None);
}

#[test]
fn moved_from_returns_none_when_nothing_survives() {
    let old = vec!["sort".to_owned()];
    assert_eq!(moved_from(&old, &[], Some("sort")), None);
    assert_eq!(moved_from(&old, &["sort".to_owned()], Some("sort")), None);
    assert_eq!(moved_from(&old, &["sort".to_owned()], Some("other")), None);
    assert_eq!(moved_from(&old, &["sort".to_owned()], None), None);
    assert_eq!(
        moved_from(
            &["sort".to_owned(), "list-view".to_owned()],
            &["list-view".to_owned()],
            Some("sort"),
        ),
        Some(("sort".to_owned(), "list-view".to_owned()))
    );
}
