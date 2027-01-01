//! Films and Shows in `AppState`, and the pictures and jobs that the cards on screen ask for.

use koma_core::{TitleOrder, TitleQuery};
use koma_ui::data::{
    PictureRequest, PictureSize, TitlesCardsData, TitlesGenresData, TitlesListData,
};
use koma_ui::focus::Rect;
use koma_ui::overlay::ItemKind;
use koma_ui::shell::Anchor;
use koma_ui::titles::{CardsRequest, GenresRequest, ListRequest, TitleKind};

use super::*;

const FILM: TitleKind = TitleKind::Film;
const SHOW: TitleKind = TitleKind::Show;
const ANCHOR: Rect = Rect {
    x: 700.0,
    y: 80.0,
    width: 160.0,
    height: 40.0,
};

/// The state and the shell, as the window drives them.
struct Stage {
    app: AppState,
    shell: Shell,
    now: u64,
    /// The last list, genres and cards requests that were asked of the store.
    lists: Vec<ListRequest>,
    genres: Vec<GenresRequest>,
    cards: Vec<CardsRequest>,
}

impl Stage {
    fn new() -> Self {
        Self {
            app: AppState::new(true),
            shell: shell(),
            now: 0,
            lists: Vec::new(),
            genres: Vec::new(),
            cards: Vec::new(),
        }
    }

    /// Writes each action in a line, and keeps the requests for the store.
    fn brief(&mut self, actions: Vec<Action>) -> Vec<String> {
        actions
            .into_iter()
            .map(|action| match action {
                Action::Show(View::TitlesList(request), visit) => {
                    assert_eq!(request.visit, visit);
                    let line = format!("list {:?} v{visit} r{}", request.kind, request.request);
                    self.lists.push(request);
                    line
                }
                Action::Show(View::TitlesGenres(request), visit) => {
                    assert_eq!(request.visit, visit);
                    let line = format!("genres {:?} v{visit} r{}", request.kind, request.request);
                    self.genres.push(request);
                    line
                }
                Action::Show(View::TitlesCards(request), visit) => {
                    let line = format!(
                        "cards {:?} v{visit} {:?}",
                        request.kind,
                        numbers(&request.ids)
                    );
                    self.cards.push(request);
                    line
                }
                Action::RenderTitles { scope, kind } => format!("render {} {kind:?}", scope.0),
                Action::Want { scope, requests } => {
                    let items: Vec<i64> = requests.iter().map(|want| want.item.0).collect();
                    format!("want {} {items:?}", scope.0)
                }
                Action::RaiseVisible(ids) => format!("raise {:?}", numbers(&ids)),
                Action::ForgetPictures { scope, titles } => {
                    format!("forget {} {titles:?}", scope.0)
                }
                Action::RenderFolder(scope) => format!("folder {}", scope.0),
                Action::RenderAddFiles => "add files".to_owned(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    fn event(&mut self, event: Event) -> Vec<String> {
        let now = ms(self.now);
        let actions = self.app.on_event(event, &mut self.shell, now, &strings());
        self.brief(actions)
    }

    fn scope(&self) -> Scope {
        self.shell.pages().unwrap().current()
    }

    /// Opens a tab as a click in the top bar does: its page is inserted but still fading in.
    fn tab(&mut self, tab: Tab) -> Vec<String> {
        self.now += 1;
        self.shell.open_tab(tab, ms(self.now));
        self.shell.inserted(self.scope(), ms(self.now));
        self.event(Event::PageChanged)
    }

    fn push(&mut self, route: Route) -> Vec<String> {
        self.now += 1;
        self.shell.open_page(route, ms(self.now));
        self.shell.inserted(self.scope(), ms(self.now));
        self.event(Event::PageChanged)
    }

    fn back(&mut self) -> Vec<String> {
        self.now += 1;
        assert!(self.shell.pop_page(ms(self.now)));
        self.event(Event::PageChanged)
    }

    /// Lets every animation end, and hands on what the shell says.
    fn settle(&mut self) -> Vec<String> {
        self.now += 1_000;
        match self.shell.advance(ms(self.now)) {
            Some(event) => self.event(event),
            None => Vec::new(),
        }
    }

    fn updates(&mut self, updates: Updates) -> Vec<String> {
        let now = ms(self.now);
        let actions = self
            .app
            .on_updates(updates, &mut self.shell, now, &strings());
        self.brief(actions)
    }

    fn library_changed(&mut self) -> Vec<String> {
        self.updates(Updates {
            library_changed: true,
            ..Updates::default()
        })
    }

    fn visible(&mut self, scope: Scope, kind: TitleKind, first: usize, end: usize) -> Vec<String> {
        let actions = self.app.on_titles_visible(scope, kind, first, end);
        self.brief(actions)
    }

    fn chosen(&mut self, scope: Scope, kind: TitleKind, node: &str) -> Vec<String> {
        let now = ms(self.now);
        let actions = self
            .app
            .on_titles_chosen(scope, kind, node, &mut self.shell, now);
        self.brief(actions)
    }

    fn open_sort(&mut self, scope: Scope, kind: TitleKind) {
        self.now += 1;
        let now = ms(self.now);
        self.app
            .on_titles_open_sort(scope, kind, ANCHOR, &mut self.shell, now, &strings());
    }

    fn menu_scope(&self) -> Option<Scope> {
        let menu = self.shell.overlays().current_menu()?;
        Some(menu.layer.scope)
    }

    /// The menu's lines with their ticks, and the names in its Genre submenu.
    fn menu(&self) -> (Vec<String>, Vec<String>) {
        let menu = self.shell.overlays().current_menu().expect("an open menu");
        let ticked = menu.items().iter().filter(|item| item.tick == Some(true));
        let last = menu.items().last().expect("the Genre line");
        let ItemKind::Submenu(genres) = &last.kind else {
            panic!("a submenu");
        };
        (
            ticked.map(|item| item.label.clone()).collect(),
            genres.iter().map(|item| item.label.clone()).collect(),
        )
    }

    /// A choice in the open sort menu, as the shell reports it.
    fn choose(&mut self, token: i32) -> Vec<String> {
        let menu = self.menu_scope().expect("an open menu");
        self.event(Event::Chosen { menu, token })
    }

    fn list_answer(&self, ids: &[i64]) -> TitlesListData {
        let request = self.lists.last().expect("a list request");
        TitlesListData {
            visit: request.visit,
            request: request.request,
            kind: request.kind,
            ids: ids.iter().copied().map(ItemId).collect(),
        }
    }

    fn genres_answer(&self, names: &[&str]) -> TitlesGenresData {
        let request = self.genres.last().expect("a genres request");
        TitlesGenresData {
            visit: request.visit,
            request: request.request,
            kind: request.kind,
            names: names.iter().map(|&name| name.to_owned()).collect(),
        }
    }

    /// The cards of the last request, each with a poster.
    fn cards_answer(&self) -> TitlesCardsData {
        let request = self.cards.last().expect("a cards request");
        TitlesCardsData {
            request: request.request,
            kind: request.kind,
            cards: request.ids.iter().map(|id| title(id.0)).collect(),
        }
    }

    fn answer_list(&mut self, ids: &[i64]) -> Vec<String> {
        let titles_list = Some(self.list_answer(ids));
        self.updates(Updates {
            titles_list,
            ..Updates::default()
        })
    }

    fn answer_genres(&mut self, names: &[&str]) -> Vec<String> {
        let titles_genres = Some(self.genres_answer(names));
        self.updates(Updates {
            titles_genres,
            ..Updates::default()
        })
    }

    fn answer_cards(&mut self) -> Vec<String> {
        let titles_cards = Some(self.cards_answer());
        self.updates(Updates {
            titles_cards,
            ..Updates::default()
        })
    }

    /// The Films page with the titles 30, 10 and 20, the first two near the visible part and their cards there.
    fn films() -> (Self, Scope) {
        let mut stage = Self::new();
        stage.tab(Tab::Films);
        let scope = stage.scope();
        stage.answer_list(&[30, 10, 20]);
        stage.answer_genres(&["Drama", "Western"]);
        stage.visible(scope, FILM, 0, 2);
        stage.answer_cards();
        (stage, scope)
    }
}

fn numbers(ids: &[ItemId]) -> Vec<i64> {
    ids.iter().map(|id| id.0).collect()
}

fn title(id: i64) -> TitleData {
    TitleData {
        card: Card {
            id: ItemId(id),
            kind: CardKind::Film,
            key: None,
            title: format!("Secret title {id}"),
            show_title: None,
            year: None,
            state: ItemState::default(),
            progress: Progress::Unwatched,
            poster: Some(format!("secret-poster-{id}")),
            backdrop: None,
            blurhash: None,
            wash: None,
            length: None,
            rating_tenths: None,
            genres: Vec::new(),
        },
        placeholder: None,
    }
}

#[test]
fn opening_films_or_shows_asks_for_the_list_and_genres() {
    for (tab, kind) in [(Tab::Films, FILM), (Tab::Shows, SHOW)] {
        let mut stage = Stage::new();
        let actions = stage.tab(tab);
        let s = stage.scope().0;
        assert_eq!(
            actions,
            [
                format!("list {kind:?} v1 r2"),
                format!("genres {kind:?} v1 r2"),
                format!("render {s} {kind:?}"),
                format!("want {s} []"),
            ]
        );
        assert_eq!(
            stage.lists[0].query,
            TitleQuery {
                kind: Some(kind),
                progress: None,
                genre: None,
                favourite: false,
                order: TitleOrder::Added,
                limit: None,
            }
        );
    }
}

#[test]
fn the_answers_and_the_span_ask_for_cards_and_pictures_in_order() {
    let mut stage = Stage::new();
    stage.tab(Tab::Films);
    let scope = stage.scope();
    let s = scope.0;
    assert_eq!(
        stage.answer_list(&[30, 10, 20]),
        [
            format!("render {s} Film"),
            format!("want {s} []"),
            "raise []".to_owned()
        ]
    );
    // Nothing of the titles is near the visible part for the genres alone, and no job is raised for them.
    assert_eq!(
        stage.answer_genres(&["Drama"]),
        [format!("render {s} Film"), format!("want {s} []")]
    );
    assert_eq!(
        stage.visible(scope, FILM, 0, 2),
        [
            "cards Film v1 [30, 10]".to_owned(),
            format!("render {s} Film"),
            format!("want {s} []"),
            "raise [30, 10]".to_owned(),
        ]
    );
    assert_eq!(
        stage.answer_cards(),
        [format!("render {s} Film"), format!("want {s} [30, 10]")]
    );
    // Cards that are there are not asked for again.
    assert_eq!(
        stage.visible(scope, FILM, 0, 1),
        [
            format!("render {s} Film"),
            format!("want {s} [30]"),
            "raise [30]".to_owned(),
        ]
    );
    // An answer that comes twice is dropped.
    assert_eq!(stage.answer_cards(), Vec::<String>::new());
    assert_eq!(stage.answer_list(&[5]), Vec::<String>::new());
    assert_eq!(stage.answer_genres(&["Noir"]), Vec::<String>::new());
}

#[test]
fn a_batch_of_list_genres_and_cards_renders_once() {
    let (mut stage, scope) = Stage::films();
    let s = scope.0;
    assert_eq!(
        stage.library_changed(),
        [
            "list Film v1 r3".to_owned(),
            "cards Film v1 [30, 10]".to_owned(),
            "genres Film v1 r3".to_owned(),
        ],
        "the same visit, and the old grid stays as it is"
    );
    let updates = Updates {
        titles_list: Some(stage.list_answer(&[10, 30])),
        titles_genres: Some(stage.genres_answer(&["Drama"])),
        titles_cards: Some(stage.cards_answer()),
        ..Updates::default()
    };
    assert_eq!(
        stage.updates(updates),
        [
            format!("render {s} Film"),
            format!("want {s} [10, 30]"),
            "raise [10, 30]".to_owned(),
        ]
    );
}

#[test]
fn a_library_change_is_read_again_at_most_once_a_second() {
    let (mut stage, _) = Stage::films();
    assert_eq!(stage.library_changed().len(), 3);
    assert_eq!(stage.library_changed(), Vec::<String>::new());
    let wake = stage.app.next_wake().expect("a change waits");
    let actions = stage.app.on_tick(&mut stage.shell, wake, &strings());
    assert_eq!(
        stage.brief(actions),
        [
            "list Film v1 r4".to_owned(),
            "cards Film v1 [30, 10]".to_owned(),
            "genres Film v1 r4".to_owned(),
        ]
    );
}

#[test]
fn a_library_change_is_read_again_for_the_shows_page_too() {
    let mut stage = Stage::new();
    stage.tab(Tab::Shows);
    assert_eq!(
        stage.library_changed(),
        ["list Show v1 r3", "genres Show v1 r3"]
    );
}

#[test]
fn answers_for_a_page_that_is_gone_are_kept_and_not_shown() {
    let mut stage = Stage::new();
    stage.tab(Tab::Films);
    let films = stage.scope().0;
    stage.tab(Tab::Files);
    assert_eq!(stage.settle(), [format!("forget {films} Some(Film)")]);
    assert_eq!(stage.answer_list(&[30, 10]), Vec::<String>::new());
    assert_eq!(stage.answer_genres(&["Drama"]), Vec::<String>::new());
    assert!(
        format!("{:?}", stage.app.titles_page_mut(FILM)).contains("ids: Some(2), genres: 1"),
        "the page has them for its next visit"
    );
    assert_eq!(stage.settle(), Vec::<String>::new());
}

#[test]
fn a_page_that_leaves_is_forgotten_when_its_animation_ends() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    assert_eq!(stage.settle(), Vec::<String>::new(), "it came in");
    let actions = stage.tab(Tab::Shows);
    assert!(
        !actions.iter().any(|action| action.starts_with("forget")),
        "it still fades: {actions:?}"
    );
    let shows = stage.scope().0;
    assert_eq!(stage.settle(), [format!("forget {s} Some(Film)")]);
    stage.tab(Tab::Files);
    assert_eq!(stage.settle(), [format!("forget {shows} Some(Show)")]);
}

/// Films and Shows share the store's slots, so a request of the page that fades out would take the place of one of the
/// page that takes over, which would then wait for it without end.
#[test]
fn a_page_that_fades_out_is_drawn_and_asks_the_store_for_nothing() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    stage.settle();
    stage.tab(Tab::Shows);
    let shows = stage.scope();
    stage.answer_list(&[40]);
    let asked = stage.visible(shows, SHOW, 0, 1);
    assert_eq!(asked[0], "cards Show v2 [40]");
    // Still fading: a flick or a resize reports a span of Films, with a card that it does not have.
    assert_eq!(
        stage.visible(films, FILM, 0, 3),
        [format!("render {s} Film"), format!("want {s} [30, 10]"),]
    );
    assert_eq!(
        stage.chosen(films, FILM, "clear-filters"),
        [format!("render {s} Film")]
    );
    // The next visit asks for all of it.
    let back = stage.tab(Tab::Films);
    assert!(back[0].starts_with("list Film v3"), "{back:?}");
}

#[test]
fn an_answer_for_a_page_that_fades_out_asks_the_store_for_nothing() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    stage.settle();
    stage.library_changed();
    let request = stage.lists.last().unwrap().clone();
    stage.tab(Tab::Shows);
    // The new list has a title near the visible part whose card the page does not have.
    let titles_list = Some(TitlesListData {
        visit: request.visit,
        request: request.request,
        kind: request.kind,
        ids: vec![ItemId(50), ItemId(30)],
    });
    assert_eq!(
        stage.updates(Updates {
            titles_list,
            ..Updates::default()
        }),
        [format!("render {s} Film"), format!("want {s} [30]"),]
    );
}

#[test]
fn a_covered_page_keeps_its_pictures_and_one_that_went_at_once_does_not() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    stage.settle();
    stage.push(Route::Library);
    assert_eq!(stage.settle(), Vec::<String>::new());
    // Its elements are still there, so a new span of it counts.
    assert_eq!(
        stage.visible(films, FILM, 0, 1),
        [format!("render {s} Film"), format!("want {s} [30]")]
    );
    // A covered page cannot be seen, so the shell drops it with the tab switch and says nothing later.
    let actions = stage.tab(Tab::Files);
    assert_eq!(actions[0], format!("forget {s} Some(Film)"));
    assert_eq!(stage.visible(films, FILM, 0, 2), Vec::<String>::new());
}

/// The jobs keep the newest wish only, so a hidden page that raised its titles would put them before those on screen.
#[test]
fn a_films_page_under_a_folder_page_asks_for_no_card_and_raises_no_job() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    stage.settle();
    stage.library_changed();
    let titles_list = Some(stage.list_answer(&[50, 30, 10]));
    stage.push(Route::Folder(folder_route(S1, None)));
    stage.settle();
    assert_eq!(
        stage.updates(Updates {
            titles_list,
            ..Updates::default()
        }),
        [format!("render {s} Film"), format!("want {s} [30]")]
    );
    assert_eq!(
        stage.visible(films, FILM, 0, 3),
        [format!("render {s} Film"), format!("want {s} [30, 10]")]
    );
}

#[test]
fn an_uncovered_page_keeps_its_span_and_reads_again() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    stage.settle();
    stage.push(Route::Library);
    stage.settle();
    assert_eq!(
        stage.back(),
        [
            "list Film v3 r3".to_owned(),
            "cards Film v3 [30, 10]".to_owned(),
            "genres Film v3 r3".to_owned(),
            format!("render {s} Film"),
            format!("want {s} [30, 10]"),
        ]
    );
}

#[test]
fn a_new_page_starts_with_no_title_near_the_visible_part() {
    let (mut stage, first) = Stage::films();
    stage.settle();
    stage.open_sort(first, FILM);
    stage.choose(1);
    stage.tab(Tab::Shows);
    // Back to Films while the first Films page still fades: the new page takes its place.
    let actions = stage.tab(Tab::Films);
    let (old, new) = (first.0, stage.scope().0);
    assert_ne!(old, new);
    assert_eq!(
        actions,
        [
            "list Film v3 r4".to_owned(),
            "genres Film v3 r3".to_owned(),
            format!("render {new} Film"),
            format!("want {new} []"),
            format!("want {old} []"),
        ]
    );
    assert_eq!(
        stage.lists.last().unwrap().query.order,
        TitleOrder::Title,
        "the order stays"
    );
    assert!(stage.app.titles_page_mut(FILM).visible_items().is_empty());
    assert_eq!(stage.visible(first, FILM, 0, 2), Vec::<String>::new());
    // The page that took its place is the one the slot waits for.
    let shows = stage.settle();
    assert_eq!(shows.len(), 1, "{shows:?}");
    assert!(shows[0].ends_with("Some(Show)"), "{shows:?}");
}

#[test]
fn a_span_counts_only_for_the_page_it_is_of() {
    let (mut stage, films) = Stage::films();
    assert_eq!(stage.visible(films, SHOW, 0, 3), Vec::<String>::new());
    assert_eq!(
        stage.visible(Scope(films.0 + 1), FILM, 0, 3),
        Vec::<String>::new()
    );
    assert_eq!(stage.app.titles_page_mut(FILM).visible_items().len(), 2);
}

#[test]
fn a_new_view_waits_for_its_span_and_the_shown_view_changes_nothing() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    assert_eq!(stage.chosen(films, FILM, "grid-view"), Vec::<String>::new());
    assert_eq!(stage.app.titles_page_mut(FILM).wanted().len(), 2);
    assert_eq!(
        stage.chosen(films, FILM, "list-view"),
        [format!("render {s} Film"), format!("want {s} []")]
    );
    stage.visible(films, FILM, 0, 1);
    assert_eq!(
        stage.app.titles_page_mut(FILM).wanted(),
        [PictureRequest {
            key: "secret-poster-30".to_owned(),
            item: ItemId(30),
            size: PictureSize::Row,
        }]
    );
}

#[test]
fn the_links_of_a_titles_page_act_and_a_title_does_nothing_yet() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    assert_eq!(stage.chosen(films, FILM, "titles/0"), Vec::<String>::new());
    assert_eq!(stage.chosen(films, FILM, "nothing"), Vec::<String>::new());
    assert_eq!(stage.chosen(films, SHOW, "list-view"), Vec::<String>::new());
    assert_eq!(
        stage.chosen(Scope(999), FILM, "list-view"),
        Vec::<String>::new()
    );
    stage.open_sort(films, FILM);
    assert_eq!(
        stage.choose(11),
        ["list Film v1 r3".to_owned(), format!("render {s} Film")]
    );
    assert_eq!(
        stage.chosen(films, FILM, "clear-filters"),
        ["list Film v1 r4".to_owned(), format!("render {s} Film")]
    );
    assert_eq!(stage.lists.last().unwrap().query.progress, None);
    assert_eq!(stage.chosen(films, FILM, "add-files"), ["add files"]);
}

#[test]
fn the_sort_menu_opens_at_the_right_edge_of_its_button() {
    let (mut stage, films) = Stage::films();
    stage.open_sort(films, SHOW);
    stage.open_sort(Scope(999), FILM);
    assert_eq!(stage.menu_scope(), None);
    stage.open_sort(films, FILM);
    let (_, anchor) = stage.shell.menus().next().expect("a menu");
    assert_eq!(
        anchor,
        Anchor {
            rect: ANCHOR,
            at_right: true,
        }
    );
}

#[test]
fn an_order_keeps_the_sort_menu_open_and_moves_the_tick() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    stage.open_sort(films, FILM);
    assert_eq!(stage.menu().0, ["Recently added"]);
    assert_eq!(
        stage.choose(1),
        ["list Film v1 r3".to_owned(), format!("render {s} Film")]
    );
    assert_eq!(stage.menu().0, ["Title"]);
    // The same order again asks for nothing.
    assert_eq!(stage.choose(1), [format!("render {s} Film")]);
    assert_eq!(stage.choose(99), [format!("render {s} Film")]);
    assert_eq!(
        stage.event(Event::Chosen {
            menu: Scope(999),
            token: 2,
        }),
        Vec::<String>::new()
    );
    assert_eq!(stage.menu().0, ["Title"]);
}

#[test]
fn a_choice_without_a_titles_menu_or_page() {
    let (mut stage, films) = Stage::films();
    let choice = |menu| Event::Chosen { menu, token: 1 };
    assert_eq!(stage.event(choice(Scope(-1))), Vec::<String>::new());
    stage.open_sort(films, FILM);
    let menu = stage.menu_scope().expect("an open menu");
    stage.tab(Tab::Files);
    // The page still fades: it is drawn, and asks for nothing.
    assert_eq!(
        stage.event(choice(menu)),
        [format!("render {} Film", films.0)]
    );
    stage.settle();
    // No scope shows the page, so nothing is drawn; the order is kept for the next visit.
    assert_eq!(stage.event(choice(menu)), Vec::<String>::new());
    stage.tab(Tab::Films);
    assert_eq!(stage.lists.last().unwrap().query.order, TitleOrder::Title);
}

#[test]
fn a_new_genre_list_goes_into_the_open_menu_of_its_own_page() {
    let (mut stage, films) = Stage::films();
    stage.open_sort(films, FILM);
    stage.library_changed();
    stage.answer_genres(&["Animated", "Drama"]);
    assert_eq!(stage.menu().1, ["Any genre", "Animated", "Drama"]);
    // The first genre of the menu is now another one than before.
    stage.choose(101);
    assert_eq!(
        stage.lists.last().unwrap().query.genre.as_deref(),
        Some("Animated")
    );

    let (mut stage, films) = Stage::films();
    stage.open_sort(films, FILM);
    stage.tab(Tab::Shows);
    stage.answer_genres(&["Noir"]);
    assert_eq!(stage.menu().1, ["Any genre", "Drama", "Western"]);
}

#[test]
fn a_chosen_genre_that_vanished_asks_for_the_list_again() {
    let (mut stage, films) = Stage::films();
    let s = films.0;
    stage.open_sort(films, FILM);
    stage.choose(102);
    stage.library_changed();
    assert_eq!(
        stage.lists.last().unwrap().query.genre.as_deref(),
        Some("Western")
    );
    assert_eq!(
        stage.answer_genres(&["Drama"]),
        [
            "list Film v1 r5".to_owned(),
            format!("render {s} Film"),
            format!("want {s} [30, 10]"),
        ]
    );
    assert_eq!(stage.lists.last().unwrap().query.genre, None);
}

#[test]
fn a_new_scale_asks_every_page_for_its_pictures_again() {
    assert!(Stage::new().app.on_scale_changed().is_empty());
    let (mut stage, films) = Stage::films();
    stage.settle();
    let films = films.0;
    let actions = stage.app.on_scale_changed();
    assert_eq!(
        stage.brief(actions),
        [
            format!("render {films} Film"),
            format!("want {films} [30, 10]")
        ]
    );
    // A page that still fades and one that is covered keep their pictures wanted, so they get the new size too.
    stage.tab(Tab::Shows);
    let shows = stage.scope().0;
    stage.push(Route::Folder(folder_route(S1, None)));
    let folder = stage.scope();
    let visit = stage.app.folders[&folder.0].visit;
    let mut data = folder_of_films(visit, &[7]);
    data.titles = vec![title(7)];
    stage.updates(Updates {
        folder: Some(data),
        ..Updates::default()
    });
    let _ = stage.app.on_folder_titles_visible(folder, 0, 1);
    let folder = folder.0;
    let actions = stage.app.on_scale_changed();
    assert_eq!(
        stage.brief(actions),
        [
            format!("render {films} Film"),
            format!("want {films} [30, 10]"),
            format!("render {shows} Show"),
            format!("want {shows} []"),
            format!("folder {folder}"),
            format!("want {folder} [7]"),
        ]
    );
}

#[test]
fn a_folder_page_wants_its_cards_and_is_forgotten_when_it_is_gone() {
    let mut stage = Stage::new();
    stage.tab(Tab::Files);
    stage.settle();
    stage.push(Route::Folder(folder_route(S1, None)));
    stage.settle();
    let scope = stage.scope();
    let s = scope.0;
    let visit = stage.app.folders[&scope.0].visit;
    let mut data = folder_of_films(visit, &[7, 3]);
    data.titles = vec![title(7), title(3)];
    assert_eq!(
        stage.updates(Updates {
            folder: Some(data),
            ..Updates::default()
        }),
        [
            format!("folder {s}"),
            format!("want {s} []"),
            "raise []".to_owned(),
        ]
    );
    let actions = stage.app.on_folder_titles_visible(scope, 0, 2);
    assert_eq!(
        stage.brief(actions),
        [
            format!("folder {s}"),
            format!("want {s} [7, 3]"),
            "raise [7, 3]".to_owned(),
        ]
    );
    let back = stage.back();
    assert!(!back.iter().any(|action| action.starts_with("forget")));
    assert_eq!(stage.settle(), [format!("forget {s} None")]);
    assert!(stage.app.folder_page_mut(scope).is_none());
}

#[test]
fn the_actions_of_titles_keep_names_and_keys_out_of_debug() {
    let want = Action::Want {
        scope: Scope(4),
        requests: vec![PictureRequest {
            key: "secret-poster".to_owned(),
            item: ItemId(7),
            size: PictureSize::Grid,
        }],
    };
    assert_eq!(format!("{want:?}"), "Want { scope: Scope(4), requests: 1 }");
    let raise = Action::RaiseVisible(vec![ItemId(7), ItemId(9)]);
    assert_eq!(format!("{raise:?}"), "RaiseVisible(2)");
    let render = Action::RenderTitles {
        scope: Scope(4),
        kind: SHOW,
    };
    assert_eq!(
        format!("{render:?}"),
        "RenderTitles { scope: Scope(4), kind: Show }"
    );
    let forget = Action::ForgetPictures {
        scope: Scope(4),
        titles: Some(FILM),
    };
    assert_eq!(
        format!("{forget:?}"),
        "ForgetPictures { scope: Scope(4), titles: Some(Film) }"
    );
}

#[test]
fn an_item_menu_is_left_for_later() {
    let (mut stage, films) = Stage::films();
    let menu = Event::ItemMenu(koma_ui::focus::Target {
        scope: films,
        id: "titles/0".to_owned(),
    });
    assert_eq!(stage.event(menu), Vec::<String>::new());
}
