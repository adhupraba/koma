use std::time::SystemTime;

use koma_core::{Credit, CreditRole, FileId, FileStat, ItemKind};
use rusqlite::hooks::{AuthAction, Authorization};
use tempfile::TempDir;

use super::*;
use crate::{LibraryBatch, Marked};

struct Library {
    // Before the folder, because Windows deletes no open file.
    databases: Databases,
    folder: TempDir,
    source: SourceId,
}

fn day(number: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs((20_000 + number) * 86_400)
}

const ALL: TitleQuery = TitleQuery {
    kind: None,
    progress: None,
    genre: None,
    favourite: false,
    order: TitleOrder::Added,
    limit: None,
};

impl Library {
    fn new() -> Library {
        let folder = tempfile::tempdir().unwrap();
        let databases = Databases::open(folder.path()).ok().unwrap();
        let source = databases.user().add_source("Films", "/films").unwrap();
        Library {
            databases,
            folder,
            source,
        }
    }

    fn write<T>(&self, now: u64, change: impl FnOnce(&LibraryBatch<'_>) -> T) -> T {
        let write = self.databases.write(day(now), |batch| Ok(change(batch)));
        write.unwrap()
    }

    fn path(&self, path: &str) -> VPath {
        VPath::new(self.source, path).unwrap()
    }

    /// Adds a file whose fingerprint comes from its path.
    fn file(&self, path: &str) -> FileId {
        let stat = stat(path);
        self.write(0, |batch| {
            let file = batch.save_file(&self.path(path), stat).unwrap();
            assert!(batch.set_fingerprint(file, stat, &hash(path)).unwrap());
            file
        })
    }

    fn item(&self, kind: ItemKind, title: &str, year: Option<u16>, path: &str, now: u64) -> ItemId {
        let file = self.file(path);
        self.write(now, |batch| {
            let item = batch.add_item(kind, title, year).unwrap();
            batch.add_part(item, file, 1).unwrap();
            item
        })
    }

    fn film(&self, title: &str, year: u16, now: u64) -> ItemId {
        let path = format!("{title} {year}.mkv");
        self.item(ItemKind::Film, title, Some(year), &path, now)
    }

    /// A show with an episode for each season and number, in the folder of its title.
    fn show(
        &self,
        title: &str,
        episodes: &[(Option<u16>, u16)],
        now: u64,
    ) -> (ItemId, Vec<ItemId>) {
        let key = ItemKey::unmatched_show(title, None).unwrap();
        let show = self.write(now, |batch| batch.add_show(&key, title, None).unwrap());
        let episode = |&(season, episode): &(Option<u16>, u16)| {
            let kind = ItemKind::Episode {
                show,
                season,
                episode,
            };
            let name = format!("Part {episode}");
            let path = format!("{title}/{season:?} {episode}.mkv");
            self.item(kind, &name, None, &path, now)
        };
        (show, episodes.iter().map(episode).collect())
    }

    fn card(&self, item: ItemId) -> Card {
        self.databases.cards(&[item]).unwrap().remove(0)
    }

    fn file_id(&self, path: &str) -> FileId {
        let files = self.databases.files(self.source).unwrap();
        files
            .iter()
            .find(|file| file.path.path() == path)
            .unwrap()
            .id
    }

    fn probe(&self, path: &str, seconds: i64) {
        let info = koma_core::ProbeInfo {
            duration: Some(MediaTime::from_nanos(seconds * 1_000_000_000)),
            width: None,
            height: None,
            video_codec: None,
            hdr: koma_core::HdrKind::Sdr,
            details_json: None,
        };
        let file = self.file_id(path);
        let set = self.write(1, |batch| batch.set_probe(file, stat(path), &info));
        assert_eq!(set, Ok(true));
    }

    fn describe(&self, item: ItemId, metadata: &ItemMetadata) {
        let saved = self.write(1, |batch| batch.save_metadata(item, metadata));
        assert_eq!(saved, Ok(true));
    }

    fn position(&self, item: ItemId, seconds: i64, now: u64) {
        let key = self.card(item).key.unwrap();
        let position = MediaTime::from_nanos(seconds * 1_000_000_000);
        let user = self.databases.user();
        user.set_position(&key, position, day(now)).unwrap();
    }

    fn watch(&self, item: ItemId) {
        let key = self.card(item).key.unwrap();
        let keys = [key.as_str().to_owned()];
        self.databases.user().mark(&keys, true, None).unwrap();
    }

    /// What the player does when a video has run to its end.
    fn finish(&self, item: ItemId, now: u64) {
        let sql = "SELECT file FROM item_files WHERE item = ?1 ORDER BY version, part DESC LIMIT 1";
        let library = self.databases.library.lock();
        let file = library
            .query_row(sql, [item.0], |row| row.get(0))
            .map(FileId)
            .unwrap();
        drop(library);
        assert_eq!(self.databases.finish(file, day(now)), Ok(true));
    }

    /// The row Continue watching.
    fn going(&self) -> Vec<ItemId> {
        self.databases.continue_watching(9).unwrap()
    }

    fn next(&self, episode: ItemId) -> Option<ItemId> {
        self.databases.next_episode(episode).unwrap()
    }

    fn to_play(&self, show: ItemId) -> Option<ItemId> {
        self.databases.episode_to_play(show).unwrap()
    }

    /// Adds another episode of the show, with a file of its own at this path.
    fn episode(&self, show: ItemId, season: u16, episode: u16, path: &str) -> ItemId {
        let kind = ItemKind::Episode {
            show,
            season: Some(season),
            episode,
        };
        self.item(kind, path, None, path, 1)
    }

    /// Adds another episode of the show whose file is that of an episode that there is.
    fn episode_of_file(&self, show: ItemId, season: u16, episode: u16, path: &str) -> ItemId {
        let kind = ItemKind::Episode {
            show,
            season: Some(season),
            episode,
        };
        let file = self.file_id(path);
        self.write(1, |batch| {
            let item = batch.add_item(kind, "Part", None).unwrap();
            batch.add_part(item, file, 1).unwrap();
            item
        })
    }

    /// Makes the file a second version of the item, as a copy with the same match becomes.
    fn second_version(&self, item: ItemId, file: FileId) {
        let sql = "INSERT INTO item_files (item, file, version, part) VALUES (?1, ?2, 2, 1)";
        let connection = self.databases.library.lock();
        connection.execute(sql, [item.0, file.0]).unwrap();
    }

    fn leave_out(&self, folder: &str) {
        let user = self.databases.user();
        user.set_folder_included(&self.path(folder), false).unwrap();
    }

    fn gone(&self, path: &str) {
        let files = self.databases.files(self.source).unwrap();
        let file = files.iter().find(|file| file.path.path() == path).unwrap();
        self.write(1, |batch| batch.file_gone(file.id).unwrap());
    }

    fn titles(&self, query: &TitleQuery) -> Vec<String> {
        self.names(&self.databases.titles(query).unwrap())
    }

    fn names(&self, items: &[ItemId]) -> Vec<String> {
        let cards = self.databases.cards(items).unwrap();
        cards.into_iter().map(|card| card.title).collect()
    }

    /// The films, shows and episodes that a search finds, each group after a `|`.
    fn search(&self, text: &str) -> String {
        let hits = self.databases.search(text).unwrap();
        let group = |items: &[ItemId]| self.names(items).join(", ");
        format!(
            "{}|{}|{}",
            group(&hits.films),
            group(&hits.shows),
            group(&hits.episodes)
        )
    }
}

fn full_metadata() -> ItemMetadata {
    ItemMetadata {
        overview: Some("A synthetic overview.".to_owned()),
        tagline: Some("A synthetic tagline.".to_owned()),
        rating_tenths: Some(83),
        certification: Some("PG-13".to_owned()),
        runtime_secs: Some(6120),
        poster_hash: Some("poster".to_owned()),
        backdrop_hash: Some("backdrop".to_owned()),
        logo_hash: Some("logo".to_owned()),
        blurhash: Some("L00000".to_owned()),
        wash_rgb: Some([1, 2, 3]),
        genres: vec!["Mystery".to_owned(), "Animation".to_owned()],
        ..ItemMetadata::default()
    }
}

fn stat(path: &str) -> FileStat {
    FileStat {
        size: 1000 + path.len() as u64,
        modified: day(0),
    }
}

fn hash(path: &str) -> [u8; 32] {
    let mut hash = [0_u8; 32];
    for (at, byte) in path.bytes().enumerate() {
        hash[at % 32] = byte.wrapping_add(hash[at % 32].wrapping_mul(31));
    }
    hash
}

#[test]
fn films_and_shows_come_in_every_order() {
    let library = Library::new();
    library.film("The Lantern", 1994, 1);
    library.film("Glass Harbour", 2001, 2);
    library.film("Élan", 2001, 3);
    library.film("Lantern", 1950, 5);
    library.show("Static Bloom", &[(Some(1), 1)], 4);
    library.item(ItemKind::Other, "clip", None, "clip.mp4", 6);
    let titles = |kind, order, limit| {
        library.titles(&TitleQuery {
            kind,
            order,
            limit,
            ..TitleQuery::default()
        })
    };
    assert_eq!(
        titles(None, TitleOrder::Added, None),
        [
            "Lantern",
            "Static Bloom",
            "Élan",
            "Glass Harbour",
            "The Lantern"
        ]
    );
    assert_eq!(
        titles(None, TitleOrder::Title, None),
        [
            "Élan",
            "Glass Harbour",
            "Lantern",
            "The Lantern",
            "Static Bloom"
        ]
    );
    assert_eq!(
        titles(None, TitleOrder::Year, None),
        [
            "Élan",
            "Glass Harbour",
            "The Lantern",
            "Lantern",
            "Static Bloom"
        ]
    );
    assert_eq!(
        titles(Some(TitleKind::Film), TitleOrder::Added, Some(2)),
        ["Lantern", "Élan"]
    );
    assert_eq!(
        titles(Some(TitleKind::Show), TitleOrder::Title, None),
        ["Static Bloom"]
    );
}

fn rated(rating_tenths: Option<u8>) -> ItemMetadata {
    ItemMetadata {
        rating_tenths,
        ..ItemMetadata::default()
    }
}

fn running(runtime_secs: u32) -> ItemMetadata {
    ItemMetadata {
        runtime_secs: Some(runtime_secs),
        ..ItemMetadata::default()
    }
}

fn of_genres(genres: &[&str]) -> ItemMetadata {
    ItemMetadata {
        genres: genres.iter().map(|&genre| genre.to_owned()).collect(),
        ..ItemMetadata::default()
    }
}

#[test]
fn films_and_shows_come_by_rating() {
    let library = Library::new();
    let films = ["Great", "Zeta", "Alpha", "Unrated"].map(|title| library.film(title, 2000, 1));
    let (show, _) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    for (item, rating) in [(films[0], 90), (films[1], 70), (films[2], 70)] {
        library.describe(item, &rated(Some(rating)));
    }
    library.describe(show, &rated(Some(80)));
    let by_rating = TitleQuery {
        order: TitleOrder::Rating,
        ..ALL
    };
    assert_eq!(
        library.titles(&by_rating),
        ["Great", "Static Bloom", "Alpha", "Zeta", "Unrated"]
    );
}

#[test]
fn films_and_shows_come_by_length() {
    let library = Library::new();
    let long = library.film("Long", 2000, 1);
    library.film("Short", 2000, 1);
    library.film("Unknown", 2000, 1);
    library.describe(long, &running(7200));
    library.probe("Short 2000.mkv", 3600);
    library.show("Extra", &[(Some(1), 1), (Some(0), 1)], 1);
    library.show("Big", &[(Some(1), 1), (Some(1), 2), (Some(1), 3)], 1);
    library.show("Two", &[(Some(1), 1), (Some(2), 1)], 1);
    library.show("Alpha", &[(Some(1), 1), (Some(1), 2)], 1);
    let by_length = |kind| {
        library.titles(&TitleQuery {
            kind,
            order: TitleOrder::Length,
            ..ALL
        })
    };
    assert_eq!(
        by_length(Some(TitleKind::Film)),
        ["Long", "Short", "Unknown"]
    );
    // By seasons, then episodes; the special is an episode and no season.
    assert_eq!(
        by_length(Some(TitleKind::Show)),
        ["Two", "Big", "Alpha", "Extra"]
    );
    assert_eq!(
        by_length(None),
        ["Long", "Short", "Two", "Big", "Alpha", "Extra", "Unknown"]
    );
}

#[test]
fn a_genre_filters_films_and_shows() {
    let library = Library::new();
    let films = ["One", "Two", "Three"].map(|title| library.film(title, 2000, 1));
    let (show, _) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    library.describe(films[0], &of_genres(&["Drama"]));
    library.describe(films[1], &of_genres(&["Drama", "Mystery"]));
    library.describe(films[2], &of_genres(&["Dramatic"]));
    library.describe(show, &of_genres(&["Drama"]));
    library.watch(films[0]);
    let drama = || Some("Drama".to_owned());
    let of = |query: TitleQuery| {
        library.titles(&TitleQuery {
            order: TitleOrder::Title,
            ..query
        })
    };
    let all = TitleQuery {
        genre: drama(),
        ..ALL
    };
    assert_eq!(of(all.clone()), ["One", "Static Bloom", "Two"]);
    let kind = TitleQuery {
        kind: Some(TitleKind::Film),
        ..all.clone()
    };
    assert_eq!(of(kind.clone()), ["One", "Two"]);
    let unwatched = TitleQuery {
        progress: Some(Progress::Unwatched),
        ..kind.clone()
    };
    assert_eq!(of(unwatched), ["Two"]);
    let limited = TitleQuery {
        limit: Some(1),
        ..kind
    };
    assert_eq!(of(limited), ["One"]);
    let unknown = TitleQuery {
        genre: Some("Comedy".to_owned()),
        ..ALL
    };
    assert_eq!(of(unknown), [""; 0]);
    let cased = TitleQuery {
        genre: Some("drama".to_owned()),
        ..ALL
    };
    assert_eq!(of(cased), [""; 0]);
}

#[test]
fn favourites_are_films_and_shows_with_the_mark() {
    let library = Library::new();
    let films = ["Liked", "Other"].map(|title| library.film(title, 2000, 1));
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    let (_, unmarked) = library.show("Glass Harbour", &[(Some(1), 1)], 1);
    let mark = |item| {
        let key = library.card(item).key.unwrap();
        library.databases.user().set_favourite(&key, true).unwrap();
    };
    mark(films[0]);
    mark(show);
    // A mark on an episode does not count for its show.
    mark(unmarked[0]);
    mark(episodes[0]);
    // A title with a state is no favourite by that.
    library.watch(films[1]);
    // A title without a key has no mark.
    library.write(1, |batch| {
        let file = batch.save_file(&library.path("new.mkv"), stat("new.mkv"));
        let item = batch.add_item(ItemKind::Film, "New", None).unwrap();
        batch.add_part(item, file.unwrap(), 1).unwrap();
    });
    let favourites = TitleQuery {
        favourite: true,
        order: TitleOrder::Title,
        ..ALL
    };
    assert_eq!(library.titles(&favourites), ["Liked", "Static Bloom"]);
}

#[test]
fn other_videos_come_by_title() {
    let library = Library::new();
    let other = |title: &str, path: &str| library.item(ItemKind::Other, title, None, path, 1);
    let second = other("The Bee", "b.mp4");
    let first = other("Ant", "c.mp4");
    other("Gone", "gone.mp4");
    other("Left out", "Old/d.mp4");
    library.film("Glass Harbour", 1994, 1);
    library.show("Static Bloom", &[(Some(1), 1)], 1);
    library.gone("gone.mp4");
    library.leave_out("Old");
    assert_eq!(library.databases.other_videos(), Ok(vec![first, second]));
}

#[test]
fn a_filter_tells_how_far_the_user_is() {
    let library = Library::new();
    let films = ["New", "Begun", "Seen", "Again"].map(|title| library.film(title, 2000, 1));
    library.position(films[1], 60, 1);
    library.watch(films[2]);
    library.watch(films[3]);
    library.position(films[3], 60, 1);
    let episodes = [(Some(1), 1), (Some(1), 2)];
    let show = |title: &str| library.show(title, &episodes, 1).1;
    show("Untouched");
    library.position(show("Started")[1], 60, 1);
    library.watch(show("Half")[0]);
    let whole = show("Whole");
    library.watch(whole[0]);
    library.watch(whole[1]);
    let twice = show("Twice");
    library.watch(twice[0]);
    library.watch(twice[1]);
    library.position(twice[0], 60, 1);

    for (progress, films, shows) in [
        (Progress::Unwatched, vec!["New"], vec!["Untouched"]),
        (
            Progress::InProgress,
            vec!["Again", "Begun"],
            vec!["Half", "Started", "Twice"],
        ),
        (Progress::Watched, vec!["Seen"], vec!["Whole"]),
    ] {
        for (kind, expected) in [(TitleKind::Film, films), (TitleKind::Show, shows)] {
            let query = TitleQuery {
                kind: Some(kind),
                progress: Some(progress),
                order: TitleOrder::Title,
                ..TitleQuery::default()
            };
            let found = library.databases.titles(&query).unwrap();
            assert_eq!(library.names(&found), expected, "{progress:?}");
            let cards = library.databases.cards(&found).unwrap();
            assert!(cards.iter().all(|card| card.progress == progress));
        }
    }
}

#[test]
fn a_mark_on_the_key_of_a_show_does_not_watch_it() {
    let library = Library::new();
    let (show, _) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    library.watch(show);
    let card = library.card(show);
    assert_eq!(card.progress, Progress::Unwatched);
    assert!(card.state.watched);
}

#[test]
fn a_card_holds_what_is_stored() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    library.position(film, 75, 1);
    let key = library.card(film).key.unwrap();
    library.databases.user().set_favourite(&key, true).unwrap();
    let path = "Glass Harbour 1994.mkv";
    let expected = Card {
        id: film,
        kind: CardKind::Film,
        key: Some(ItemKey::file(stat(path).size, &hash(path))),
        title: "Glass Harbour".to_owned(),
        show_title: None,
        year: Some(1994),
        state: ItemState {
            position: MediaTime::from_nanos(75_000_000_000),
            watched: false,
            favourite: true,
        },
        progress: Progress::InProgress,
        poster: None,
        backdrop: None,
        blurhash: None,
        wash: None,
        length: None,
        rating_tenths: None,
        genres: Vec::new(),
    };
    assert_eq!(library.card(film), expected);

    let numbers = [(Some(1), 1), (Some(1), 2), (Some(2), 1), (Some(0), 4)];
    let (show, episodes) = library.show("Static Bloom", &numbers, 1);
    library.watch(episodes[1]);
    let card = library.card(show);
    let kind = CardKind::Show {
        seasons: 2,
        episodes: 4,
        watched: 1,
    };
    assert_eq!((card.kind, card.progress), (kind, Progress::InProgress));
    let card = library.card(episodes[3]);
    let kind = CardKind::Episode {
        show,
        season: Some(0),
        episode: 4,
    };
    assert_eq!(card.kind, kind);
    assert_eq!(card.show_title.as_deref(), Some("Static Bloom"));
    assert_eq!((card.year, card.state), (None, ItemState::default()));

    let other = library.write(1, |batch| {
        let clip = batch.save_file(&library.path("clip.mp4"), stat("clip.mp4"));
        let item = batch.add_item(ItemKind::Other, "clip", None).unwrap();
        batch.add_part(item, clip.unwrap(), 1).unwrap();
        item
    });
    let card = library.card(other);
    // Without a fingerprint there is no key yet.
    assert!(card.kind == CardKind::Other && card.key.is_none());
    assert_eq!(card.progress, Progress::Unwatched);

    let wanted = [show, ItemId(999), film, show];
    assert_eq!(
        library.names(&wanted),
        ["Static Bloom", "Glass Harbour", "Static Bloom"]
    );
    assert_eq!(library.databases.cards(&[]), Ok(vec![]));
}

#[test]
fn a_card_holds_what_the_metadata_and_the_probe_tell() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let bare = library.film("Lantern", 1950, 1);
    library.describe(film, &full_metadata());
    library.probe("Glass Harbour 1994.mkv", 75);
    let card = library.card(film);
    assert_eq!(card.poster.as_deref(), Some("poster"));
    assert_eq!(card.backdrop.as_deref(), Some("backdrop"));
    assert_eq!(card.blurhash.as_deref(), Some("L00000"));
    assert_eq!(card.wash, Some([1, 2, 3]));
    // The file's own duration comes before the running time.
    assert_eq!(card.length, Some(MediaTime::from_nanos(75_000_000_000)));
    assert_eq!(card.rating_tenths, Some(83));
    assert_eq!(card.genres, ["Animation", "Mystery"]);
    let card = library.card(bare);
    assert_eq!(
        (card.poster, card.backdrop, card.blurhash, card.wash),
        (None, None, None, None)
    );
    assert_eq!((card.length, card.rating_tenths), (None, None));
    assert_eq!(card.genres, [""; 0]);
}

#[test]
fn an_episode_borrows_the_backdrop_and_colour_of_its_show() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    library.describe(show, &full_metadata());
    let still = ItemMetadata {
        backdrop_hash: Some("still".to_owned()),
        wash_rgb: Some([9, 9, 9]),
        ..ItemMetadata::default()
    };
    library.describe(episodes[1], &still);
    let card = library.card(episodes[0]);
    assert_eq!(card.backdrop.as_deref(), Some("backdrop"));
    assert_eq!(card.wash, Some([1, 2, 3]));
    assert_eq!(
        (card.poster, card.blurhash, card.rating_tenths),
        (None, None, None)
    );
    assert_eq!(card.genres, [""; 0]);
    let card = library.card(episodes[1]);
    assert_eq!(card.backdrop.as_deref(), Some("still"));
    assert_eq!(card.wash, Some([9, 9, 9]));
}

#[test]
fn cards_that_are_asked_for_twice_are_whole() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let (show, _) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    library.describe(film, &full_metadata());
    library.describe(show, &full_metadata());
    let cards = library.databases.cards(&[film, show, film]).unwrap();
    assert_eq!(cards.len(), 3);
    assert_eq!(cards[0], cards[2]);
    assert_eq!(cards[2].genres, ["Animation", "Mystery"]);
    assert_eq!(cards[1].genres, ["Animation", "Mystery"]);
    assert_eq!(cards[1].id, show);
}

#[test]
fn a_card_needs_each_of_its_statements() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    for column in ["poster_hash", "genre"] {
        let deny = move |context: rusqlite::hooks::AuthContext<'_>| match context.action {
            AuthAction::Read { column_name, .. } if column_name == column => Authorization::Deny,
            _ => Authorization::Allow,
        };
        sqlite::lock(&library.databases.reader)
            .connection
            .authorizer(Some(deny))
            .unwrap();
        let denied = Err(DbError::Sqlite {
            file: DbFile::Library,
            code: 23,
        });
        assert_eq!(library.databases.cards(&[film]), denied, "{column}");
    }
}

#[test]
fn episodes_come_by_number_and_specials_last() {
    let library = Library::new();
    let numbers = [
        (Some(0), 1),
        (Some(2), 1),
        (Some(1), 10),
        (Some(1), 9),
        (None, 3),
    ];
    let (show, episodes) = library.show("Static Bloom", &numbers, 1);
    library.show("Glass Harbour", &[(Some(1), 1)], 1);
    let order = [4, 3, 2, 1, 0].map(|at: usize| episodes[at]);
    assert_eq!(library.databases.episodes(show), Ok(order.to_vec()));
}

const SEASONS: [(Option<u16>, u16); 4] = [(Some(1), 1), (Some(1), 2), (Some(1), 3), (Some(2), 1)];

#[test]
fn after_an_episode_the_next_one_waits() {
    let library = Library::new();
    let (_, episodes) = library.show("Static Bloom", &SEASONS, 1);
    let (_, others) = library.show("Glass Harbour", &[(Some(1), 1)], 1);
    assert_eq!(library.going(), []);
    for (finished, next) in [(0, 1), (1, 2), (2, 3)] {
        library.finish(episodes[finished], 1 + finished as u64);
        assert_eq!(library.going(), [episodes[next]]);
    }
    library.finish(episodes[3], 5);
    assert_eq!(library.going(), []);
    // The episode of another show is not the next one.
    library.finish(others[0], 6);
    assert_eq!(library.going(), []);
}

#[test]
fn a_watched_episode_is_passed_over() {
    let library = Library::new();
    let (_, episodes) = library.show("Static Bloom", &SEASONS, 1);
    library.watch(episodes[2]);
    library.finish(episodes[1], 1);
    assert_eq!(library.going(), [episodes[3]]);
}

#[test]
fn a_show_has_one_card() {
    let library = Library::new();
    let (_, episodes) = library.show("Static Bloom", &SEASONS, 1);
    library.position(episodes[2], 60, 1);
    library.position(episodes[0], 60, 2);
    assert_eq!(library.going(), [episodes[0]]);
    library.position(episodes[2], 70, 3);
    assert_eq!(library.going(), [episodes[2]]);
}

#[test]
fn taking_a_card_away_takes_the_show_away() {
    let library = Library::new();
    let (_, begun) = library.show("Static Bloom", &SEASONS, 1);
    library.position(begun[0], 60, 1);
    assert_eq!(library.going(), [begun[0]]);
    library.position(begun[0], 0, 2);
    assert_eq!(library.going(), []);
    library.position(begun[1], 60, 3);
    assert_eq!(library.going(), [begun[1]]);
    library.position(begun[1], 0, 4);
    // One that was only offered.
    let (_, offered) = library.show("Glass Harbour", &SEASONS, 1);
    library.finish(offered[0], 5);
    assert_eq!(library.going(), [offered[1]]);
    library.position(offered[1], 0, 6);
    assert_eq!(library.going(), []);
    library.position(offered[0], 30, 7);
    assert_eq!(library.going(), [offered[0]]);
}

#[test]
fn an_offered_episode_can_be_brought_back() {
    let library = Library::new();
    let (_, episodes) = library.show("Static Bloom", &SEASONS, 1);
    library.finish(episodes[0], 1);
    library.position(episodes[1], 0, 2);
    assert_eq!(library.going(), []);
    let key = library.card(episodes[1]).key.unwrap();
    let user = library.databases.user();
    user.set_position(&key, MediaTime::ZERO, UNIX_EPOCH)
        .unwrap();
    assert_eq!(library.going(), [episodes[1]]);
}

#[test]
fn specials_come_only_after_specials() {
    let library = Library::new();
    let numbers = [(Some(1), 1), (Some(0), 1), (Some(0), 2), (Some(1), 2)];
    let (_, episodes) = library.show("Static Bloom", &numbers, 1);
    library.finish(episodes[0], 1);
    assert_eq!(library.going(), [episodes[3]]);
    assert_eq!(library.next(episodes[3]), None);
    assert_eq!(library.next(episodes[1]), Some(episodes[2]));
    library.finish(episodes[3], 2);
    assert_eq!(library.going(), []);
    library.finish(episodes[1], 3);
    assert_eq!(library.going(), [episodes[2]]);
}

#[test]
fn a_finished_special_leaves_a_begun_show_in_the_row() {
    let library = Library::new();
    let numbers = [(Some(1), 1), (Some(1), 2), (Some(1), 3), (Some(0), 1)];
    let (_, episodes) = library.show("Static Bloom", &numbers, 1);
    let film = library.film("Glass Harbour", 1994, 1);
    library.position(episodes[1], 60, 1);
    library.position(film, 60, 2);
    library.finish(episodes[3], 3);
    // The show is where the special was played.
    assert_eq!(library.going(), [episodes[1], film]);
    library.finish(episodes[1], 4);
    library.finish(episodes[3], 5);
    assert_eq!(library.going(), [episodes[2], film]);

    let numbers = [(Some(1), 1), (Some(0), 1), (Some(0), 2)];
    let (_, more) = library.show("Tide", &numbers, 1);
    library.position(more[0], 60, 6);
    library.finish(more[1], 7);
    assert_eq!(library.going()[0], more[2]);
}

#[test]
fn a_special_that_is_taken_away_takes_the_show_away() {
    let library = Library::new();
    let numbers = [(Some(1), 1), (Some(1), 2), (Some(0), 1)];
    let (_, episodes) = library.show("Static Bloom", &numbers, 1);
    library.position(episodes[0], 60, 1);
    library.position(episodes[2], 60, 2);
    library.position(episodes[2], 0, 3);
    assert_eq!(library.going(), []);
}

#[test]
fn both_episodes_of_one_file_are_over_together() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 3)], 1);
    library.episode_of_file(show, 1, 2, "Static Bloom/Some(1) 1.mkv");
    assert_eq!(library.next(episodes[0]), Some(episodes[1]));
    library.finish(episodes[0], 1);
    assert_eq!(library.going(), [episodes[1]]);
    assert_eq!(library.to_play(show), Some(episodes[1]));

    // After a match each has a key of its own, and both are marked.
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 3)], 1);
    let other = library.episode_of_file(show, 1, 2, "Static Bloom/Some(1) 1.mkv");
    library.write(1, |batch| {
        for (item, number) in [(episodes[0], 1), (other, 2)] {
            let key = ItemKey::episode(7, 1, number);
            assert_eq!(batch.set_match(item, &key, false), Ok(Some(item)));
        }
    });
    library.finish(episodes[0], 1);
    library.watch(other);
    assert_eq!(library.going(), [episodes[1]]);
    assert_eq!(library.to_play(show), Some(episodes[1]));
    let card = library.card(show);
    let kind = CardKind::Show {
        seasons: 1,
        episodes: 3,
        watched: 2,
    };
    assert_eq!((card.kind, card.progress), (kind, Progress::InProgress));
}

#[test]
fn a_shared_file_in_a_later_version_does_not_hide_the_next_episode() {
    // A double file as version 2 of both.
    let library = Library::new();
    let (_, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    let double = library.file("double.mkv");
    for &episode in &episodes {
        library.second_version(episode, double);
    }
    library.finish(episodes[0], 1);
    assert_eq!(library.going(), [episodes[1]]);
    assert_eq!(library.next(episodes[0]), Some(episodes[1]));

    // The file of one is version 2 of the other.
    for (of, other) in [(0, 1), (1, 0)] {
        let library = Library::new();
        let (_, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
        let file = library.file_id(&format!("Static Bloom/Some(1) {}.mkv", of + 1));
        library.second_version(episodes[other], file);
        assert_eq!(library.next(episodes[0]), Some(episodes[1]), "{of}");
    }
}

#[test]
fn a_copy_with_the_same_number_is_not_next() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    let copy = library.episode(show, 1, 1, "Static Bloom/copy.mkv");
    assert_eq!(library.next(episodes[0]), None);
    assert_eq!(library.next(copy), None);
    library.finish(episodes[0], 1);
    assert_eq!(library.going(), []);
}

#[test]
fn of_two_copies_the_first_one_added_is_next() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    let first = library.episode(show, 1, 2, "Static Bloom/b.mkv");
    let second = library.episode(show, 1, 2, "Static Bloom/a.mkv");
    // The keys are in the other order, so it is the id that decides.
    let key = |item| library.card(item).key.unwrap().as_str().to_owned();
    assert!(key(first) > key(second), "{} {}", key(first), key(second));
    assert_eq!(library.next(episodes[0]), Some(first));
    assert_eq!(library.to_play(show), Some(episodes[0]));
    library.watch(episodes[0]);
    assert_eq!(library.to_play(show), Some(first));
}

#[test]
fn of_episodes_played_together_the_first_one_stands() {
    let library = Library::new();
    let (show, _) = library.show("Static Bloom", &[(Some(3), 9)], 1);
    let path = "Static Bloom/Some(3) 9.mkv";
    // Added in another order than that of their numbers.
    library.episode_of_file(show, 0, 1, path);
    library.episode_of_file(show, 2, 1, path);
    library.episode_of_file(show, 1, 2, path);
    let first = library.episode_of_file(show, 1, 1, path);
    let again = library.episode_of_file(show, 1, 1, path);
    library.position(first, 60, 1);
    assert_eq!(library.going(), [first]);
    assert!(first.0 < again.0);
}

#[test]
fn a_deleted_episode_still_tells_what_comes_next() {
    let library = Library::new();
    let (_, episodes) = library.show("Static Bloom", &SEASONS, 1);
    library.finish(episodes[0], 1);
    library.gone("Static Bloom/Some(1) 1.mkv");
    assert_eq!(library.going(), [episodes[1]]);
    library.position(episodes[1], 60, 2);
    library.gone("Static Bloom/Some(1) 2.mkv");
    // What was begun and is gone does not count.
    assert_eq!(library.going(), [episodes[2]]);
}

#[test]
fn episodes_without_seasons_follow_their_numbers() {
    let library = Library::new();
    let numbers = [(None, 1), (None, 2), (None, 10)];
    let (show, episodes) = library.show("Static Bloom", &numbers, 1);
    library.finish(episodes[0], 1);
    assert_eq!(library.going(), [episodes[1]]);
    library.finish(episodes[1], 2);
    assert_eq!(library.going(), [episodes[2]]);
    assert_eq!(library.to_play(show), Some(episodes[2]));
}

#[test]
fn marking_by_hand_brings_no_show_into_the_row() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &SEASONS, 1);
    library.watch(episodes[0]);
    assert_eq!(library.going(), []);
    assert_eq!(library.to_play(show), Some(episodes[1]));
}

#[test]
fn films_played_at_the_same_time_come_by_id() {
    let library = Library::new();
    let first = library.film("Zeta", 2000, 1);
    let second = library.film("Alpha", 2000, 1);
    library.position(second, 60, 1);
    library.position(first, 60, 1);
    assert_eq!(library.going(), [first, second]);
}

#[test]
fn the_next_episode_in_the_player_may_be_watched() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &SEASONS, 1);
    let film = library.film("Glass Harbour", 1994, 1);
    library.watch(episodes[1]);
    assert_eq!(library.next(episodes[0]), Some(episodes[1]));
    assert_eq!(library.next(episodes[2]), Some(episodes[3]));
    assert_eq!(library.next(episodes[3]), None);
    assert_eq!(library.next(film), None);
    assert_eq!(library.next(show), None);
    assert_eq!(library.next(ItemId(999)), None);
}

#[test]
fn a_show_is_played_from_where_the_user_is() {
    let library = Library::new();
    // New: the first regular episode, also when a special comes before it by number.
    let numbers = [(Some(0), 1), (Some(1), 1), (Some(1), 2), (Some(2), 1)];
    let (show, episodes) = library.show("Static Bloom", &numbers, 1);
    assert_eq!(library.to_play(show), Some(episodes[1]));
    library.watch(episodes[1]);
    assert_eq!(library.to_play(show), Some(episodes[2]));
    library.watch(episodes[2]);
    assert_eq!(library.to_play(show), Some(episodes[3]));
    library.position(episodes[2], 60, 1);
    assert_eq!(library.to_play(show), Some(episodes[2]));
    // All regular ones watched: the first of them, though a special is not watched.
    library.position(episodes[2], 0, 1);
    library.watch(episodes[3]);
    assert_eq!(library.to_play(show), Some(episodes[1]));

    // Only specials.
    let (specials, only) = library.show("Tide", &[(Some(0), 1), (Some(0), 2)], 1);
    assert_eq!(library.to_play(specials), Some(only[0]));
    library.watch(only[0]);
    assert_eq!(library.to_play(specials), Some(only[1]));

    let (hidden, _) = library.show("Bloom", &[(Some(1), 1)], 1);
    library.gone("Bloom/Some(1) 1.mkv");
    assert_eq!(library.to_play(hidden), None);
    assert_eq!(library.to_play(ItemId(999)), None);
}

/// A backdrop and these genres.
fn pictured(genres: &[&str]) -> ItemMetadata {
    ItemMetadata {
        backdrop_hash: Some("backdrop".to_owned()),
        ..of_genres(genres)
    }
}

#[test]
fn the_hero_shows_what_is_in_progress_first() {
    let library = Library::new();
    let films = [
        ("Begun", 1),
        ("Plain begun", 1),
        ("Old", 3),
        ("New", 4),
        ("Seen", 9),
        ("Plain new", 9),
        ("Same day", 4),
    ]
    .map(|(title, added)| library.film(title, 2000, added));
    let [begun, plain_begun, old, new, seen, _, same_day] = films;
    let other = library.item(ItemKind::Other, "clip", None, "clip.mp4", 9);
    let (going, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    let (_, plain) = library.show("Tide", &[(Some(1), 1)], 1);
    let (fresh, _) = library.show("Glass Harbour", &[(Some(1), 1)], 5);
    for item in [begun, old, new, seen, same_day, other, going, fresh] {
        library.describe(item, &pictured(&[]));
    }
    // Only the show counts, not the still of its episode.
    library.describe(plain[0], &pictured(&[]));
    library.position(begun, 60, 2);
    library.position(plain_begun, 60, 8);
    library.position(other, 60, 8);
    library.position(plain[0], 60, 8);
    library.position(episodes[1], 60, 3);
    library.watch(seen);
    let hero = |limit| library.databases.featured(limit).unwrap();
    assert_eq!(hero(9), [going, begun, fresh, same_day, new, old]);
    assert_eq!(hero(3), [going, begun, fresh]);
    assert_eq!(hero(1), [going]);
    assert_eq!(hero(0), []);
}

#[test]
fn what_was_played_at_the_same_time_comes_by_id_in_the_hero() {
    let library = Library::new();
    let films = ["Zeta", "Alpha"].map(|title| library.film(title, 2000, 1));
    for film in films {
        library.describe(film, &pictured(&[]));
        library.position(film, 60, 2);
    }
    assert_eq!(library.databases.featured(9), Ok(films.to_vec()));
}

#[test]
fn the_hero_shows_no_title_twice() {
    let library = Library::new();
    let films = [1, 2, 3].map(|added| library.film(&format!("Film {added}"), 2000, added));
    // Only the watched episode is deleted, so the show counts as unwatched and still goes on.
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 4);
    for item in films.into_iter().chain([show]) {
        library.describe(item, &pictured(&[]));
    }
    library.finish(episodes[0], 5);
    library.gone("Static Bloom/Some(1) 1.mkv");
    assert_eq!(library.card(show).progress, Progress::Unwatched);
    let hero = |limit| library.databases.featured(limit).unwrap();
    assert_eq!(hero(2), [show, films[2]]);
    assert_eq!(hero(9), [show, films[2], films[1], films[0]]);
}

#[test]
fn genres_come_by_name_with_a_picture() {
    let library = Library::new();
    let add = |title: &str, added, metadata: ItemMetadata| {
        let film = library.film(title, 2000, added);
        library.describe(film, &metadata);
        film
    };
    add("Old drama", 1, pictured(&["Drama"]));
    let drama = add("Drama", 2, pictured(&["Drama"]));
    add("Newer drama without", 3, of_genres(&["Drama"]));
    let first = add("First", 4, pictured(&["Mystery", "Action"]));
    let second = add("Second", 4, pictured(&["Mystery"]));
    add("Third", 4, of_genres(&["Mystery"]));
    add("Plain", 5, of_genres(&["Western"]));
    add("Gone", 6, pictured(&["Drama", "Lost"]));
    add("Hidden twin", 4, pictured(&["Action"]));
    // Added to the library after the others, at an earlier time.
    add("Older find", 1, pictured(&["Mystery"]));
    library.gone("Gone 2000.mkv");
    library.gone("Hidden twin 2000.mkv");
    let (show, _) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    library.describe(show, &pictured(&["Animation"]));
    // A show without an episode to be seen gives no genre and no picture.
    let (empty, _) = library.show("Lost Signal", &[(Some(1), 1)], 7);
    library.describe(empty, &pictured(&["Animation", "Mystery"]));
    library.gone("Lost Signal/Some(1) 1.mkv");
    let genres = |kind| {
        let genres = library.databases.genres(kind).unwrap();
        genres
            .into_iter()
            .map(|genre| (genre.name, genre.title))
            .collect::<Vec<_>>()
    };
    let named = |name: &str, title| (name.to_owned(), title);
    assert_eq!(
        genres(TitleKind::Film),
        [
            named("Action", Some(first)),
            named("Drama", Some(drama)),
            named("Mystery", Some(second)),
            named("Western", None),
        ]
    );
    assert_eq!(genres(TitleKind::Show), [named("Animation", Some(show))]);
}

#[test]
fn of_two_films_with_one_key_the_first_stands() {
    let library = Library::new();
    let first = library.film("Harbour", 1990, 1);
    let second = library.film("Harbour again", 1991, 2);
    let sql = "UPDATE items SET key = (SELECT key FROM items WHERE id = ?1) WHERE id = ?2";
    library
        .databases
        .library
        .lock()
        .execute(sql, [first.0, second.0])
        .unwrap();
    library.position(first, 60, 3);
    assert_eq!(library.going(), [first]);
}

#[test]
fn an_episode_with_a_state_but_not_watched_is_played_first() {
    let library = Library::new();
    let (show, episodes) = library.show("Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    let key = library.card(episodes[0]).key.unwrap();
    library.databases.user().set_favourite(&key, true).unwrap();
    assert_eq!(library.to_play(show), Some(episodes[0]));
}

#[test]
fn the_hero_takes_the_unwatched_titles_added_last() {
    let library = Library::new();
    let films: Vec<_> = (1..=4)
        .map(|day| {
            let film = library.film(&format!("Film {day}"), 1990, day);
            library.describe(film, &pictured(&[]));
            film
        })
        .collect();
    assert_eq!(library.databases.featured(1).unwrap(), [films[3]]);
    // Of two added at the same time, the one added to the library last.
    let twin = library.film("Twin", 1990, 4);
    library.describe(twin, &pictured(&[]));
    assert_eq!(library.databases.featured(1).unwrap(), [twin]);
    // One that is gone is not shown.
    library.gone("Film 4 1990.mkv");
    assert_eq!(library.databases.featured(2).unwrap(), [twin, films[2]]);
}

#[test]
fn a_title_of_both_parts_of_the_hero_stands_at_its_first_place() {
    let library = Library::new();
    let (show, episodes) = library.show("Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    library.describe(show, &pictured(&[]));
    library.finish(episodes[0], 1);
    // The show counts only what is to be seen, so without the watched episode it is unwatched too.
    library.gone("Bloom/Some(1) 1.mkv");
    let film = library.film("Harbour", 1990, 2);
    library.describe(film, &pictured(&[]));
    assert_eq!(library.databases.featured(9).unwrap(), [show, film]);
}

#[test]
fn a_genre_shows_a_title_of_its_own_kind() {
    let library = Library::new();
    let film = library.film("Harbour", 1990, 1);
    let (show, _) = library.show("Bloom", &[(Some(1), 1)], 1);
    library.describe(film, &pictured(&["Drama"]));
    library.describe(show, &pictured(&["Drama"]));
    let genres = library.databases.genres(TitleKind::Film).unwrap();
    assert_eq!(genres[0].title, Some(film));
}

#[test]
fn titles_that_tie_come_in_the_order_they_were_added() {
    let library = Library::new();
    let twins = [library.film("Twin", 1991, 1), library.film("Twin", 1990, 1)];
    for order in [TitleOrder::Rating, TitleOrder::Length] {
        let query = TitleQuery { order, ..ALL };
        assert_eq!(
            library.databases.titles(&query).unwrap(),
            twins,
            "{order:?}"
        );
    }
}

/// Gives `first` the key that sorts after that of `second`, against the order of their ids.
fn keys_against_ids(library: &Library, first: ItemId, second: ItemId) {
    let connection = library.databases.library.lock();
    let key = |item: ItemId| -> String {
        let sql = "SELECT key FROM items WHERE id = ?1";
        connection
            .query_row(sql, [item.0], |row| row.get(0))
            .unwrap()
    };
    let mut keys = [key(first), key(second)];
    keys.sort();
    for (item, key) in [(first, &keys[1]), (second, &keys[0])] {
        let sql = "UPDATE items SET key = ?2 WHERE id = ?1";
        connection.execute(sql, (item.0, key)).unwrap();
    }
}

#[test]
fn episodes_go_by_their_numbers_not_by_when_they_came() {
    let library = Library::new();
    let numbers = [(Some(1), 1), (Some(1), 3), (Some(1), 2)];
    let (show, episodes) = library.show("Bloom", &numbers, 1);
    let (first, second) = (episodes[0], episodes[2]);
    assert_eq!(library.next(first), Some(second));
    // Watched by hand, so Play takes the first unwatched one.
    library.watch(first);
    assert_eq!(library.to_play(show), Some(second));
    library.finish(first, 2);
    assert_eq!(library.going(), [second]);
    assert_eq!(library.to_play(show), Some(second));
}

#[test]
fn of_two_episodes_with_one_number_the_first_added_stands_whatever_their_keys() {
    let library = Library::new();
    let (show, episodes) = library.show("Bloom", &[(Some(1), 1)], 1);
    let first = episodes[0];
    let copy = library.episode(show, 1, 1, "Bloom/copy.mkv");
    keys_against_ids(&library, first, copy);
    library.position(first, 60, 2);
    library.position(copy, 60, 2);
    assert_eq!(library.going(), [first]);
    assert_eq!(library.databases.episodes(show).unwrap(), [first, copy]);
}

#[test]
fn a_show_and_a_film_played_at_the_same_time_come_by_id() {
    let library = Library::new();
    let (show, episodes) = library.show("Bloom", &[(Some(1), 1)], 1);
    let film = library.film("Harbour", 1990, 1);
    for title in [show, film] {
        library.describe(title, &pictured(&[]));
    }
    library.position(episodes[0], 60, 2);
    library.position(film, 60, 2);
    assert_eq!(library.going(), [episodes[0], film]);
    assert_eq!(library.databases.featured(2).unwrap(), [show, film]);
}

#[test]
fn the_hero_goes_by_the_time_added_not_by_when_a_title_came() {
    let library = Library::new();
    let newer = library.film("Harbour", 1990, 5);
    let older = library.film("Signal", 1990, 1);
    for film in [newer, older] {
        library.describe(film, &pictured(&[]));
    }
    assert_eq!(library.databases.featured(1).unwrap(), [newer]);
    assert_eq!(library.databases.featured(2).unwrap(), [newer, older]);
}

#[test]
fn the_year_comes_before_the_title() {
    let library = Library::new();
    library.film("Alpha", 1990, 1);
    library.film("Beta", 2000, 1);
    let query = TitleQuery {
        order: TitleOrder::Year,
        ..ALL
    };
    assert_eq!(library.titles(&query), ["Beta", "Alpha"]);
}

#[test]
fn what_was_played_last_comes_first() {
    let library = Library::new();
    let films = ["One", "Two", "Three", "Four"].map(|title| library.film(title, 2000, 1));
    let (_, episodes) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    library.position(films[0], 60, 3);
    library.position(films[1], 60, 5);
    library.position(films[2], 0, 6);
    library.watch(films[3]);
    library.position(episodes[0], 60, 4);
    let watching = |limit| library.databases.continue_watching(limit).unwrap();
    assert_eq!(watching(9), [films[1], episodes[0], films[0]]);
    assert_eq!(watching(2), [films[1], episodes[0]]);
    // The state of something that is not in the library stands for nothing.
    let user = library.databases.user();
    user.set_position(&ItemKey::movie(7), MediaTime::from_nanos(9), day(9))
        .unwrap();
    assert_eq!(watching(1), [films[1]]);
}

#[test]
fn two_episodes_of_one_file_are_watched_as_one() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    let file = library.databases.files(library.source).unwrap()[0].id;
    let kind = ItemKind::Episode {
        show,
        season: Some(1),
        episode: 2,
    };
    library.write(1, |batch| {
        let second = batch.add_item(kind, "Part 2", None).unwrap();
        batch.add_part(second, file, 1).unwrap();
    });
    library.position(episodes[0], 60, 2);
    let watching = library.databases.continue_watching(9);
    assert_eq!(watching, Ok(vec![episodes[0]]));
}

#[test]
fn what_is_gone_or_left_out_is_not_seen() {
    let library = Library::new();
    let film = |title: &str, path: &str| library.item(ItemKind::Film, title, None, path, 1);
    let shown = film("Shown", "Noir 2/a.mkv");
    let gone = film("Gone", "gone.mkv");
    let left_out = film("Left out", "Noir/Old/b.mkv");
    // Seen as long as one version is.
    let versions = film("Versions", "Noir/c.mkv");
    let second = library.file("c.mkv");
    library.write(1, |batch| {
        batch.add_part(versions, second, 2).unwrap();
        batch.needs_review(versions).unwrap();
        batch.needs_review(gone).unwrap();
    });
    let (bloom, episodes) = library.show("Bloom", &[(Some(1), 1), (Some(2), 1)], 1);
    let (tide, lost) = library.show("Tide", &[(Some(1), 1)], 1);
    for item in [
        shown,
        gone,
        left_out,
        versions,
        episodes[0],
        episodes[1],
        lost[0],
    ] {
        library.position(item, 60, 2);
    }
    library.watch(episodes[0]);
    library.leave_out("Noir");
    // One inside a folder that is left out changes nothing.
    let inside = library.path("Noir/Old");
    let user = library.databases.user();
    user.set_folder_included(&inside, true).unwrap();
    library.gone("gone.mkv");
    library.gone("Bloom/Some(1) 1.mkv");
    library.gone("Tide/Some(1) 1.mkv");

    let databases = &library.databases;
    assert_eq!(library.titles(&ALL), ["Bloom", "Versions", "Shown"]);
    let watched = databases.continue_watching(9).unwrap();
    assert!(watched.contains(&shown) && watched.contains(&episodes[1]));
    assert_eq!(watched.len(), 3);
    assert_eq!(databases.episodes(bloom), Ok(vec![episodes[1]]));
    assert_eq!(databases.episodes(tide), Ok(vec![]));
    let kind = CardKind::Show {
        seasons: 1,
        episodes: 1,
        watched: 0,
    };
    assert_eq!(library.card(bloom).kind, kind);
    let paths = |item| -> Vec<String> {
        let files = databases.item_files(item).unwrap();
        files
            .iter()
            .map(|file| file.path.path().to_owned())
            .collect()
    };
    assert_eq!(paths(versions), ["c.mkv"]);
    assert_eq!(paths(gone), [""; 0]);
    assert_eq!(databases.source_files(), Ok(vec![(library.source, 3)]));
    let counts = databases.library_counts().unwrap();
    assert_eq!((counts.films, counts.episodes, counts.review), (2, 1, 1));
    let review = databases.to_review().unwrap();
    assert_eq!(review, [(versions, library.path("c.mkv"))]);
    let folder = |path: &str| databases.folder_items(library.source, Some(&library.path(path)));
    assert_eq!(folder("Noir"), Ok(vec![]));
    assert_eq!(folder("Bloom").unwrap().len(), 1);
    for (text, found) in [
        ("shown", "Shown||"),
        ("gone", "||"),
        ("left", "||"),
        ("bloom", "|Bloom|"),
        ("tide", "||"),
        ("part", "||Part 1"),
    ] {
        assert_eq!(library.search(text), found, "{text}");
    }
    // Choosing the folder again brings its films back.
    user.set_folder_included(&library.path("Noir"), true)
        .unwrap();
    assert!(library.titles(&ALL).contains(&"Left out".to_owned()));
}

#[test]
fn a_hidden_item_still_has_a_card() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1)], 1);
    library.watch(film);
    library.watch(episodes[0]);
    library.gone("Glass Harbour 1994.mkv");
    library.gone("Static Bloom/Some(1) 1.mkv");
    let cards = library.databases.cards(&[show, film, episodes[0]]).unwrap();
    let progress: Vec<_> = cards.iter().map(|card| card.progress).collect();
    let expected = [Progress::Unwatched, Progress::Watched, Progress::Watched];
    assert_eq!(progress, expected);
    let kind = CardKind::Show {
        seasons: 0,
        episodes: 0,
        watched: 0,
    };
    assert_eq!(cards[0].kind, kind);
    let unwatched = TitleQuery {
        progress: Some(Progress::Unwatched),
        ..ALL
    };
    assert_eq!(library.titles(&unwatched), [""; 0]);
}

#[test]
fn only_real_seasons_are_counted() {
    let library = Library::new();
    let seasons = |title: &str, numbers: &[(Option<u16>, u16)]| {
        let (show, _) = library.show(title, numbers, 1);
        match library.card(show).kind {
            CardKind::Show {
                seasons, episodes, ..
            } => (seasons, episodes),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(seasons("Specials", &[(Some(0), 1), (Some(0), 2)]), (0, 2));
    assert_eq!(seasons("Through", &[(None, 1), (None, 2)]), (0, 2));
}

#[test]
fn as_many_titles_are_counted_for_review_as_listed() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let gone = library.film("Lantern", 1994, 1);
    let (seen, _) = library.show("Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    let (hidden, _) = library.show("Tide", &[(Some(1), 1)], 1);
    library.write(1, |batch| {
        for item in [film, gone, seen, hidden] {
            batch.needs_review(item).unwrap();
        }
    });
    let review = || {
        let listed = library.databases.to_review().unwrap().len();
        let counted = library.databases.library_counts().unwrap().review;
        assert_eq!(usize::try_from(counted), Ok(listed));
        listed
    };
    assert_eq!(review(), 4);
    library.gone("Lantern 1994.mkv");
    library.gone("Bloom/Some(1) 1.mkv");
    library.gone("Tide/Some(1) 1.mkv");
    assert_eq!(review(), 2);
}

#[test]
fn the_files_of_a_removed_source_are_not_seen() {
    let library = Library::new();
    let user = library.databases.user();
    let others = ["/b", "/c", "/d"].map(|root| user.add_source("More", root).unwrap());
    let kept = library.film("Kept", 1994, 1);
    for (at, source) in others.into_iter().enumerate() {
        let path = VPath::new(source, "a.mkv").unwrap();
        library.write(1, |batch| {
            let title = format!("More {at}");
            let file = batch.save_file(&path, stat("a.mkv")).unwrap();
            let item = batch.add_item(ItemKind::Film, &title, None).unwrap();
            batch.add_part(item, file, 1).unwrap();
        });
    }
    user.remove_source(others[0]).unwrap();
    user.remove_source(others[2]).unwrap();
    assert_eq!(library.titles(&ALL), ["More 1", "Kept"]);
    let files = vec![(library.source, 1), (others[1], 1)];
    assert_eq!(library.databases.source_files(), Ok(files));
    let folder = library.databases.folder_items(others[0], None);
    assert_eq!(folder, Ok(vec![]));
    user.remove_source(library.source).unwrap();
    assert_eq!(library.titles(&ALL), ["More 1"]);
    assert_eq!(library.card(kept).title, "Kept");
}

#[test]
fn a_show_whose_seen_episodes_are_watched_is_watched() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    library.watch(episodes[0]);
    library.gone("Static Bloom/Some(1) 2.mkv");
    assert_eq!(library.card(show).progress, Progress::Watched);
    let watched = TitleQuery {
        progress: Some(Progress::Watched),
        ..ALL
    };
    assert_eq!(library.titles(&watched), ["Static Bloom"]);
}

#[test]
fn the_files_of_an_item_come_by_version_and_part() {
    let library = Library::new();
    let second = library.file("cd2.mkv");
    let film = library.film("Glass Harbour", 1994, 1);
    let copy = library.film("Glass Harbour", 1995, 1);
    library.write(1, |batch| {
        batch.add_part(film, second, 2).unwrap();
        for item in [film, copy] {
            batch.set_match(item, &ItemKey::movie(7), false).unwrap();
        }
    });
    let part_of = |version, part, path: &str| ItemFile {
        id: library.file_id(path),
        version,
        part,
        path: library.path(path),
        size: stat(path).size,
    };
    let expected = vec![
        part_of(1, 1, "Glass Harbour 1994.mkv"),
        part_of(1, 2, "cd2.mkv"),
        part_of(2, 1, "Glass Harbour 1995.mkv"),
    ];
    assert_eq!(library.databases.item_files(film), Ok(expected));
}

#[test]
fn a_folder_shows_only_its_own_files() {
    let library = Library::new();
    let film = |path: &str| library.item(ItemKind::Film, path, None, path, 1);
    let root = film("A.mkv");
    let inside = film("Noir/b.mkv");
    film("Noir/Old/c.mkv");
    film("Noir 2/d.mkv");
    film("Noir0/e.mkv");
    let (show, _) = library.show("Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    // A file with two episodes comes once.
    let double = library.file("Bloom/Some(1) 2.mkv");
    let kind = ItemKind::Episode {
        show,
        season: Some(1),
        episode: 3,
    };
    library.write(1, |batch| {
        let third = batch.add_item(kind, "Part 3", None).unwrap();
        batch.add_part(third, double, 1).unwrap();
    });
    let other = library
        .databases
        .user()
        .add_source("More", "/more")
        .unwrap();
    let databases = &library.databases;
    assert_eq!(
        databases.folder_items(library.source, None),
        Ok(vec![(library.path("A.mkv"), root)])
    );
    assert_eq!(databases.folder_items(other, None), Ok(vec![]));
    let folder = |path: &str| databases.folder_items(library.source, Some(&library.path(path)));
    assert_eq!(
        folder("Noir"),
        Ok(vec![(library.path("Noir/b.mkv"), inside)])
    );
    assert_eq!(
        folder("Bloom"),
        Ok(vec![
            (library.path("Bloom/Some(1) 1.mkv"), show),
            (library.path("Bloom/Some(1) 2.mkv"), show)
        ])
    );
}

#[test]
fn the_library_is_counted() {
    let library = Library::new();
    let databases = &library.databases;
    let empty = LibraryCounts {
        films: 0,
        episodes: 0,
        other: 0,
        review: 0,
        listed: None,
    };
    assert_eq!(databases.library_counts(), Ok(empty));
    assert_eq!(databases.source_files(), Ok(vec![]));

    let film = library.film("Glass Harbour", 1994, 1);
    library.film("The Lantern", 1994, 1);
    library.show(
        "Static Bloom",
        &[(Some(1), 1), (Some(1), 2), (Some(1), 3)],
        1,
    );
    library.item(ItemKind::Other, "clip", None, "clip.mp4", 1);
    let more = databases.user().add_source("More", "/more").unwrap();
    library.write(1, |batch| {
        batch.needs_review(film).unwrap();
        batch.listed(library.source, day(9)).unwrap();
        batch.listed(more, day(8)).unwrap();
        let path = VPath::new(more, "a.mkv").unwrap();
        let part = batch.save_file(&path, stat("a.mkv")).unwrap();
        batch.add_part(film, part, 2).unwrap();
    });
    let counts = LibraryCounts {
        films: 2,
        episodes: 3,
        other: 1,
        review: 1,
        listed: Some(day(9)),
    };
    assert_eq!(databases.library_counts(), Ok(counts));
    let files = vec![(library.source, 6), (more, 1)];
    assert_eq!(databases.source_files(), Ok(files));
}

#[test]
fn titles_to_review_come_with_their_first_file() {
    let library = Library::new();
    let second = library.file("cd2.mkv");
    let lantern = library.film("The Lantern", 1994, 1);
    let harbours = [2001, 1950, 1970].map(|year| library.film("Glass Harbour", year, 1));
    library.film("Sure", 1994, 1);
    let (show, _) = library.show(
        "Bloom",
        &[(Some(0), 1), (Some(2), 1), (Some(1), 2), (Some(1), 1)],
        1,
    );
    library.write(1, |batch| {
        batch.add_part(lantern, second, 2).unwrap();
        batch.needs_review(lantern).unwrap();
        batch.needs_review(show).unwrap();
        for item in harbours {
            batch.needs_review(item).unwrap();
        }
    });
    let expected = vec![
        (show, library.path("Bloom/Some(1) 1.mkv")),
        (harbours[1], library.path("Glass Harbour 1950.mkv")),
        (harbours[2], library.path("Glass Harbour 1970.mkv")),
        (harbours[0], library.path("Glass Harbour 2001.mkv")),
        (lantern, library.path("The Lantern 1994.mkv")),
    ];
    assert_eq!(library.databases.to_review(), Ok(expected));
}

#[test]
fn a_search_finds_the_beginnings_of_words() {
    let library = Library::new();
    library.film("The Glass Harbour", 1994, 1);
    library.film("Harbour Lights", 2001, 1);
    library.film("Amélie's Lantern", 1950, 1);
    library.film("1994", 1951, 1);
    library.film("Say \"Bloom\" OR Not", 2002, 1);
    library.show("Harbour Watch", &[(Some(1), 2), (Some(1), 1)], 1);
    library.show("A Bloom", &[(Some(1), 1)], 1);
    library.item(ItemKind::Other, "harbour clip", None, "clip.mp4", 1);
    for (text, found) in [
        // What begins with the text comes first, whatever its article, then by title.
        (
            "harbour",
            "Harbour Lights, The Glass Harbour|Harbour Watch|",
        ),
        ("HARB", "Harbour Lights, The Glass Harbour|Harbour Watch|"),
        ("the glass", "The Glass Harbour||"),
        ("harbour gla", "The Glass Harbour||"),
        ("arbour", "||"),
        ("amelie", "Amélie's Lantern||"),
        ("AMÉLIE'S", "Amélie's Lantern||"),
        ("1994", "1994, The Glass Harbour||"),
        ("harbour 1994", "The Glass Harbour||"),
        // Episodes by show, then by number.
        ("part", "||Part 1, Part 1, Part 2"),
        // Nothing in the text is an operator.
        ("harbour OR lantern", "||"),
        ("bloom or", "Say \"Bloom\" OR Not||"),
        ("\"bloom\"", "Say \"Bloom\" OR Not|A Bloom|"),
        ("bloom\"or", "Say \"Bloom\" OR Not||"),
        ("title:harbour", "||"),
        ("harbour - & lights", "Harbour Lights||"),
        (" lights ", "Harbour Lights||"),
        ("", "||"),
        ("  ", "||"),
        ("?!", "||"),
    ] {
        assert_eq!(library.search(text), found, "{text}");
    }
    let episodes = library.databases.search("part").unwrap().episodes;
    let cards = library.databases.cards(&episodes).unwrap();
    let shows: Vec<_> = cards
        .iter()
        .map(|card| card.show_title.as_deref())
        .collect();
    let expected = ["A Bloom", "Harbour Watch", "Harbour Watch"].map(Some);
    assert_eq!(shows, expected);
}

#[test]
fn films_with_one_title_are_found_by_year() {
    let library = Library::new();
    let films = [2001, 1950, 1970].map(|year| library.film("Glass Harbour", year, 1));
    let hits = library.databases.search("glass").unwrap();
    assert_eq!(hits.films, [films[1], films[2], films[0]]);
}

#[test]
fn chinese_and_japanese_words_are_found_anywhere() {
    let library = Library::new();
    library.film("ガラスの港", 1994, 1);
    library.film("港の灯", 2001, 1);
    library.film("Glass 港", 2001, 2);
    library.item(ItemKind::Other, "港", None, "clip.mp4", 1);
    for (text, found) in [
        ("港", "港の灯, Glass 港, ガラスの港||"),
        ("ガラス", "ガラスの港||"),
        ("カラス", "||"),
        ("港 ガラス", "ガラスの港||"),
        ("港 1994", "ガラスの港||"),
        ("港 GLASS", "Glass 港||"),
        ("灯台", "||"),
    ] {
        assert_eq!(library.search(text), found, "{text}");
    }
}

#[test]
fn every_title_is_found_by_its_own_text() {
    let titles = [
        "「港の灯」",
        "The 港",
        "“The 「灯」 & 港”",
        "...ガラス ?",
        "The Glass Harbour",
        "(The) Élan",
        "“Bloom” - Again",
        // Korean in decomposed form, as macOS gives file names, and in composed form.
        "\u{1112}\u{1161}\u{11BC}\u{1100}\u{116E}",
        "\u{BC14}\u{B2E4}",
        "Paper\0Tide\u{1}",
    ];
    let library = Library::new();
    for (title, year) in titles.into_iter().zip(1950..) {
        let path = format!("{year}.mkv");
        let film = library.item(ItemKind::Film, title, Some(year), &path, 1);
        let films = library.databases.search(title).unwrap().films;
        assert!(films.contains(&film), "{title:?}");
    }
    for (text, found) in [
        ("\u{D56D}\u{AD6C}", "\u{D56D}\u{AD6C}||"),
        ("\u{1107}\u{1161}\u{1103}\u{1161}", "\u{BC14}\u{B2E4}||"),
        ("harbour\0glass", "The Glass Harbour||"),
        ("\0", "||"),
    ] {
        assert_eq!(library.search(text), found, "{text:?}");
    }
    // A show title stored in decomposed form must also be normalized to NFC by `add_show`.
    let decomposed_show = "\u{1112}\u{1161}\u{11BC}\u{1100}\u{116E} 쇼";
    let (show, _) = library.show(decomposed_show, &[(Some(1), 1)], 2);
    assert!(
        library
            .databases
            .search("\u{D56D}\u{AD6C} 쇼")
            .unwrap()
            .shows
            .contains(&show)
    );
    assert!(
        library
            .databases
            .search(decomposed_show)
            .unwrap()
            .shows
            .contains(&show)
    );
}

#[test]
fn scripts_without_spaces_are_known_by_their_letters() {
    for (letters, unspaced) in [
        (
            "\u{3040}あア\u{30FF}\u{3400}\u{4DBF}\u{4E00}港\u{9FFF}\u{F900}\u{FAFF}\u{20000}\u{3FFFF}",
            true,
        ),
        (
            "aé1 д한\u{303F}\u{3100}\u{33FF}\u{4DC0}\u{A000}\u{F8FF}\u{FB00}\u{1FFFF}\u{40000}",
            false,
        ),
    ] {
        for letter in letters.chars() {
            assert_eq!(is_unspaced(letter), unspaced, "{letter:?}");
        }
    }
}

#[test]
fn only_the_first_words_of_a_long_text_count() {
    let library = Library::new();
    library.film("Glass 港", 1994, 1);
    for first in ["glass", "港"] {
        let text = |count: usize| format!("{}none", format!("{first} ").repeat(count));
        assert_eq!(library.search(&text(16)), "Glass 港||");
        assert_eq!(library.search(&text(15)), "||");
        // More than SQLite would take.
        assert_eq!(library.search(&text(5000)), "Glass 港||");
    }
}

#[test]
fn the_search_follows_the_items() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let change = |sql: &str| {
        let connection = library.databases.library.lock();
        connection.execute(sql, [film.0]).unwrap();
    };
    change("UPDATE items SET title = 'Lantern' WHERE id = ?1");
    for (text, found) in [
        ("glass", "||"),
        ("2001", "||"),
        ("lantern 1994", "Lantern||"),
    ] {
        assert_eq!(library.search(text), found, "{text}");
    }
    change("UPDATE items SET year = 1970 WHERE id = ?1");
    for (text, found) in [("1994", "||"), ("lantern 1970", "Lantern||")] {
        assert_eq!(library.search(text), found, "{text}");
    }
    change("DELETE FROM items WHERE id = ?1");
    let left = library.databases.library.lock().query_row(
        "SELECT count(*) FROM search('lantern')",
        [],
        |row| row.get(0),
    );
    assert_eq!(left, Ok(0));
}

#[test]
fn reading_does_not_wait_for_a_batch() {
    let library = Library::new();
    library.film("Glass Harbour", 1994, 1);
    library.write(1, |batch| {
        batch.add_show(&ItemKey::show(1), "Bloom", None).unwrap();
        batch.listed(library.source, day(1)).unwrap();
        // This thread holds the batch, so a read that waited for it would never end.
        assert_eq!(library.titles(&ALL), ["Glass Harbour"]);
        assert_eq!(library.databases.library_counts().unwrap().listed, None);
    });
    let counts = library.databases.library_counts().unwrap();
    assert_eq!(counts.listed, Some(day(1)));
}

type Question = fn(&Library) -> Result<(), DbError>;

/// Every question once.
const QUESTIONS: [Question; 22] = [
    |library| library.databases.titles(&ALL).map(drop),
    |library| library.databases.other_videos().map(drop),
    |library| library.databases.featured(5).map(drop),
    |library| library.databases.genres(TitleKind::Film).map(drop),
    |library| library.databases.continue_watching(9).map(drop),
    |library| library.databases.next_episode(ItemId(1)).map(drop),
    |library| library.databases.episode_to_play(ItemId(1)).map(drop),
    |library| library.databases.episodes(ItemId(1)).map(drop),
    |library| library.databases.cards(&[ItemId(1)]).map(drop),
    |library| library.databases.item_files(ItemId(1)).map(drop),
    |library| {
        library
            .databases
            .folder_items(library.source, None)
            .map(drop)
    },
    |library| library.databases.source_files().map(drop),
    |library| library.databases.subfolders(library.source, None).map(drop),
    |library| library.databases.library_counts().map(drop),
    |library| library.databases.to_review().map(drop),
    |library| library.databases.search("a").map(drop),
    |library| library.databases.item_details(ItemId(1)).map(drop),
    |library| library.databases.set_watched(ItemId(1), true).map(drop),
    |library| library.databases.undo(&Marked::default()),
    |library| library.databases.finish(FileId(1), day(1)).map(drop),
    |library| library.databases.has_files(library.source).map(drop),
    |library| library.databases.library_folders().map(drop),
];

#[test]
fn a_file_that_cannot_be_read_is_an_error() {
    let library = Library::new();
    for question in QUESTIONS {
        assert_eq!(question(&library), Ok(()));
    }
    let deny = |context: rusqlite::hooks::AuthContext<'_>| match context.action {
        AuthAction::Select => Authorization::Deny,
        _ => Authorization::Allow,
    };
    let mut reader = sqlite::lock(&library.databases.reader);
    reader.connection.authorizer(Some(deny)).unwrap();
    reader.cache = None;
    drop(reader);
    for (number, question) in QUESTIONS.iter().enumerate() {
        let error = DbError::Sqlite {
            file: DbFile::Library,
            code: 23,
        };
        assert_eq!(question(&library), Err(error), "question {number}");
    }
    assert_eq!(sqlite::lock(&library.databases.reader).rebuilds, 1);

    // Denying visibility reads or temp refreshes on a cold cache fails without advancing `cache`.
    for denied in ["sources", "source_folders", "hidden_files", "hidden"] {
        let mut reader = sqlite::lock(&library.databases.reader);
        reader.cache = None;
        reader
            .connection
            .authorizer(Some(move |context: rusqlite::hooks::AuthContext<'_>| {
                if matches!(context.action, AuthAction::Read { table_name, .. } if table_name == denied)
                    || matches!(context.action, AuthAction::Delete { table_name } if table_name == denied)
                {
                    Authorization::Deny
                } else {
                    Authorization::Allow
                }
            }))
            .unwrap();
        drop(reader);
        assert_eq!(
            library.databases.titles(&ALL),
            Err(DbError::Sqlite {
                file: DbFile::Library,
                code: 23
            }),
            "denied {denied}"
        );
        assert!(sqlite::lock(&library.databases.reader).cache.is_none());
    }

    // Denying `items` on a warm cache bypasses `ensure_hidden` and exercises the query error path.
    let mut reader = sqlite::lock(&library.databases.reader);
    reader
        .connection
        .authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> Authorization>)
        .unwrap();
    drop(reader);
    assert_eq!(library.databases.titles(&ALL), Ok(vec![]));
    let mut reader = sqlite::lock(&library.databases.reader);
    reader
        .connection
        .authorizer(Some(|context: rusqlite::hooks::AuthContext<'_>| {
            if matches!(
                context.action,
                AuthAction::Read {
                    table_name: "items",
                    ..
                }
            ) {
                Authorization::Deny
            } else {
                Authorization::Allow
            }
        }))
        .unwrap();
    drop(reader);
    assert_eq!(
        library.databases.titles(&ALL),
        Err(DbError::Sqlite {
            file: DbFile::Library,
            code: 23
        })
    );
}

#[test]
fn a_path_that_koma_does_not_write_is_an_unknown_value() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    library.write(1, |batch| batch.needs_review(film).unwrap());
    let connection = library.databases.library.lock();
    let changed = connection.execute("UPDATE files SET path = 'a\\b'", []);
    assert_eq!(changed, Ok(1));
    drop(connection);
    let databases = &library.databases;
    let error = DbError::UnknownValue(DbFile::Library);
    assert_eq!(databases.item_files(film), Err(error.clone()));
    assert_eq!(databases.to_review(), Err(error.clone()));
    let folder = databases.folder_items(library.source, None);
    assert_eq!(folder, Err(error));
}

#[test]
fn the_folders_below_a_folder_are_those_with_a_file_further_down() {
    let library = Library::new();
    // `Shows.old` comes before `Shows/` in the order of the paths and after it in that of the names.
    for path in [
        "Zed/z.mkv",
        "Shows/Top.mkv",
        "Shows/Bloom/Season 1/a.mkv",
        "Shows/Bloom/b.mkv",
        "Shows/Alder/c.mkv",
        "Shows.old/d.mkv",
        "Shows0/e.mkv",
        "Shows f.mkv",
        "A/g.mkv",
        "Gone/h.mkv",
        "Noir/i.mkv",
        "Noir/Old/j.mkv",
        "Top.mkv",
    ] {
        library.file(path);
    }
    library.gone("Gone/h.mkv");
    library.leave_out("Noir");
    let other = library
        .databases
        .user()
        .add_source("More", "/more")
        .unwrap();
    let databases = &library.databases;
    let below = |folder: Option<&str>| -> Vec<String> {
        let folder = folder.map(|path| library.path(path));
        let found = databases.subfolders(library.source, folder.as_ref());
        let found = found.unwrap();
        assert!(found.iter().all(|one| one.source() == library.source));
        found.iter().map(|one| one.path().to_owned()).collect()
    };
    assert_eq!(below(None), ["A", "Shows", "Shows.old", "Shows0", "Zed"]);
    assert_eq!(below(Some("Shows")), ["Shows/Alder", "Shows/Bloom"]);
    assert_eq!(below(Some("Shows/Bloom")), ["Shows/Bloom/Season 1"]);
    assert_eq!(below(Some("Shows/Alder")), [""; 0]);
    assert_eq!(below(Some("Noir")), [""; 0]);
    assert_eq!(below(Some("Nowhere")), [""; 0]);
    assert_eq!(databases.subfolders(other, None), Ok(vec![]));
}

#[test]
fn the_folders_below_a_folder_are_sought_in_the_index_of_paths() {
    let library = Library::new();
    library.databases.subfolders(library.source, None).unwrap();
    let plan = plan(&library, SUBFOLDERS);
    let seek = "SEARCH files USING COVERING INDEX sqlite_autoindex_files_1 (source=? AND path>? AND path<?)";
    // One seek for the first folder and one for each that follows.
    assert_eq!(plan.matches(seek).count(), 2, "{plan}");
    assert!(!plan.contains("SCAN files"), "{plan}");
}

#[test]
fn both_files_must_be_there() {
    let library = Library::new();
    let other = tempfile::tempdir().unwrap();
    let missing = |folder: &TempDir, file| {
        let error = DbError::Sqlite { file, code: 14 };
        assert_eq!(open(folder.path()).err(), Some(error));
    };
    missing(&other, DbFile::Library);
    let folder = library.folder;
    drop(library.databases);
    std::fs::copy(
        folder.path().join("library.db"),
        other.path().join("library.db"),
    )
    .unwrap();
    missing(&other, DbFile::User);
}

/// How `SQLite` answers a statement, a line for each step.
fn plan(library: &Library, sql: &str) -> String {
    let reader = sqlite::lock(&library.databases.reader);
    // The plan is made before the values are known.
    let mut statement = reader
        .connection
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap();
    let values = vec![0; statement.parameter_count()];
    let steps = statement
        .query_map(params_from_iter(values), |row| row.get::<_, String>(3))
        .unwrap();
    steps.map(|step| step.unwrap() + "\n").collect()
}

/// That a list of titles reads the index of its order and neither a table nor the genres whole.
fn assert_reads_only_the_index(plan: &str, index: &str) {
    let scan = format!("SCAN i USING COVERING INDEX {index}\n");
    assert!(plan.starts_with(&scan), "{plan}");
    for read in [
        "SCAN files",
        "SEARCH files",
        "SCAN item_genres",
        "SCAN e",
        "SCAN user_state",
    ] {
        assert!(!plan.contains(read), "{plan}");
    }
}

#[test]
fn lists_come_from_indexes() {
    let library = Library::new();
    // Continue watching reads the shows from an index of films and shows, and no table whole.
    let watching = plan(&library, CONTINUE_WATCHING);
    assert!(
        watching.contains("SCAN i USING COVERING INDEX titles_by_"),
        "{watching}"
    );
    for sql in [CONTINUE_WATCHING, NEXT_EPISODE, EPISODE_TO_PLAY] {
        let plan = plan(&library, sql);
        for read in [
            "SCAN e\n",
            "SCAN n\n",
            "SCAN items",
            "SCAN item_files",
            "SCAN files",
        ] {
            assert!(!plan.contains(read), "{plan}");
        }
        assert!(
            plan.contains("SEARCH n USING COVERING INDEX episodes_by_show (show=?)"),
            "{plan}"
        );
    }
    // No order of titles is sorted anew, and no table is read whole.
    for (sql, index) in [
        (titles!("i.added DESC, i.id DESC"), "titles_by_added"),
        (titles!("i.sort_title, i.year, i.id"), "titles_by_title"),
        (titles!("i.year DESC, i.sort_title, i.id"), "titles_by_year"),
        (
            titles!("i.rating_tenths DESC, i.sort_title, i.id"),
            "titles_by_rating",
        ),
    ] {
        let plan = plan(&library, sql);
        assert_reads_only_the_index(&plan, index);
        assert!(!plan.contains("ORDER BY"), "{plan}");
    }
    // Shows are ordered by their seasons and episodes, so only the last terms are sorted anew.
    let by_length = plan(&library, titles!(by_length!()));
    assert_reads_only_the_index(&by_length, "titles_by_length");
    assert!(!by_length.contains("B-TREE FOR ORDER BY"), "{by_length}");
    // The genres and their pictures come from one pass over the titles. Nothing is looked up for each genre, because
    // after a first scan all titles share one added time.
    let genres = plan(&library, GENRES);
    let titles: Vec<_> = genres
        .lines()
        .filter(|step| step.starts_with("SCAN i ") || step.starts_with("SEARCH i "))
        .collect();
    assert_eq!(titles, ["SCAN i USING INDEX titles_by_added"], "{genres}");
    assert!(!genres.contains("SCAN g"), "{genres}");
    let others = plan(&library, OTHER_VIDEOS);
    assert!(
        others.starts_with("SCAN i USING COVERING INDEX others_by_title\n"),
        "{others}"
    );
    assert!(!others.contains("ORDER BY"), "{others}");
    let progress = plan(&library, titles!("i.added DESC, i.id DESC"));
    assert!(
        progress.contains("SEARCH e USING COVERING INDEX episodes_by_show (show=?)"),
        "{progress}"
    );
    // The triggers that keep the time of a show take the latest of its episodes from an index.
    let latest = plan(
        &library,
        "UPDATE items SET added = (SELECT max(e.added) FROM items e WHERE e.show = items.id) WHERE id = ?1",
    );
    assert!(
        latest.contains("SEARCH e USING COVERING INDEX episodes_by_added (show=?)"),
        "{latest}"
    );
    let refresh_files = plan(&library, REFRESH_HIDDEN_FILES);
    assert!(
        refresh_files.contains("USING COVERING INDEX files_gone"),
        "{refresh_files}"
    );
    assert!(!refresh_files.contains("SCAN files"), "{refresh_files}");
    let refresh_items = plan(&library, REFRESH_HIDDEN_ITEMS);
    assert!(
        refresh_items.contains("USING COVERING INDEX item_files_by_file"),
        "{refresh_items}"
    );
    assert!(
        refresh_items.contains("SEARCH o USING PRIMARY KEY (item=?)"),
        "{refresh_items}"
    );
    assert!(
        !refresh_items.contains("SCAN item_files"),
        "{refresh_items}"
    );
}

#[test]
fn hidden_cache_tracks_visibility_without_rebuilding_for_playback_state() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let kept = library.item(
        ItemKind::Film,
        "Second Copy",
        Some(1995),
        "Excluded/keep.mkv",
        2,
    );
    let kept_other = library.file("Kept/copy.mkv");
    library.write(2, |batch| {
        batch.add_part(kept, kept_other, 2).unwrap();
    });
    let removed_source = library.databases.user().add_source("Old", "/old").unwrap();
    let old_stat = stat("old.mkv");
    let old_film = library.write(3, |batch| {
        let old_file = batch
            .save_file(&VPath::new(removed_source, "old.mkv").unwrap(), old_stat)
            .unwrap();
        let item = batch
            .add_item(ItemKind::Film, "Old Film", Some(1990))
            .unwrap();
        batch.add_part(item, old_file, 1).unwrap();
        item
    });

    assert_eq!(
        library.databases.titles(&ALL).unwrap(),
        vec![old_film, kept, film]
    );
    assert_eq!(sqlite::lock(&library.databases.reader).rebuilds, 1);

    // Repeating a query with no database writes hits the data_version fast path.
    assert_eq!(library.databases.titles(&ALL).unwrap().len(), 3);
    assert_eq!(sqlite::lock(&library.databases.reader).rebuilds, 1);

    // Saving position or watched state changes user_db only and must not rebuild temp tables.
    let v_before = sqlite::lock(&library.databases.reader)
        .cache
        .as_ref()
        .unwrap()
        .user_version;
    library.position(film, 42, 4);
    library.watch(kept);
    assert_eq!(
        library.databases.titles(&ALL).unwrap(),
        vec![old_film, kept, film]
    );
    assert_eq!(sqlite::lock(&library.databases.reader).rebuilds, 1);
    assert_ne!(
        sqlite::lock(&library.databases.reader)
            .cache
            .as_ref()
            .unwrap()
            .user_version,
        v_before
    );

    // Excluding a folder invalidates and rebuilds; `kept` stays visible via its second file.
    library.leave_out("Excluded");
    assert_eq!(
        library.databases.titles(&ALL).unwrap(),
        vec![old_film, kept, film]
    );
    assert_eq!(sqlite::lock(&library.databases.reader).rebuilds, 2);

    // Removing a source invalidates and hides its files immediately before `clean_up`.
    library
        .databases
        .user()
        .remove_source(removed_source)
        .unwrap();
    assert_eq!(library.databases.titles(&ALL).unwrap(), vec![kept, film]);
    assert_eq!(sqlite::lock(&library.databases.reader).rebuilds, 3);

    // Marking a file gone in `library.db` invalidates and rebuilds immediately.
    // Failing the query on a stale or cold cache rolls back temp tables without advancing cache state.
    library.gone("Glass Harbour 1994.mkv");
    assert_denied_items_rolls_back(&library, false, 3, kept);
    assert_denied_items_rolls_back(&library, true, 4, kept);
}

fn assert_denied_items_rolls_back(
    library: &Library,
    cold: bool,
    rebuilds_before: u32,
    kept: ItemId,
) {
    {
        let mut reader = sqlite::lock(&library.databases.reader);
        if cold {
            reader.cache = None;
        }
        reader
            .connection
            .authorizer(Some(|context: rusqlite::hooks::AuthContext<'_>| {
                if matches!(
                    context.action,
                    AuthAction::Read {
                        table_name: "items",
                        ..
                    }
                ) {
                    Authorization::Deny
                } else {
                    Authorization::Allow
                }
            }))
            .unwrap();
    }
    assert_eq!(
        library.databases.titles(&ALL),
        Err(DbError::Sqlite {
            file: DbFile::Library,
            code: 23
        })
    );
    {
        let reader = sqlite::lock(&library.databases.reader);
        assert_eq!(reader.cache.is_none(), cold);
        assert_eq!(reader.rebuilds, rebuilds_before);
    }
    sqlite::lock(&library.databases.reader)
        .connection
        .authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert_eq!(library.databases.titles(&ALL).unwrap(), vec![kept]);
    assert_eq!(
        sqlite::lock(&library.databases.reader).rebuilds,
        rebuilds_before + 1
    );
}

#[test]
fn item_details_round_trips_metadata_genres_constraints_and_redaction() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    assert_eq!(library.databases.item_details(ItemId(999)), Ok(None));

    let metadata = ItemMetadata {
        overview: Some("Secret synopsis.".to_owned()),
        tagline: Some("Secret tagline.".to_owned()),
        rating_tenths: Some(83),
        certification: Some("PG-13".to_owned()),
        runtime_secs: Some(6120),
        poster_hash: Some("poster_secret".to_owned()),
        backdrop_hash: Some("backdrop_secret".to_owned()),
        logo_hash: Some("logo_secret".to_owned()),
        blurhash: Some("blur_secret".to_owned()),
        wash_rgb: Some([0x12, 0x34, 0x56]),
        genres: vec![
            "Mystery".to_owned(),
            "  Drama  ".to_owned(),
            "   ".to_owned(),
            "Drama".to_owned(),
        ],
        // A combining accent, which is stored composed.
        title: Some("E\u{301}lan".to_owned()),
        year: Some(2031),
        imdb: Some("tt0000042".to_owned()),
        tvdb: Some(u64::MAX),
        released: Some("2031-03-02".to_owned()),
        credits: vec![
            credit("Zed Harrow", CreditRole::Director, None, None),
            credit(
                "  Yara Quill ",
                CreditRole::Writer,
                None,
                Some("photo_secret"),
            ),
            credit("   ", CreditRole::Cast, Some("Nobody"), None),
            credit("Xan Moor", CreditRole::Music, None, None),
            credit("Wren Vale", CreditRole::Editor, None, None),
            credit(
                "Alice Reed",
                CreditRole::Cast,
                Some("Keeper"),
                Some("cast_secret"),
            ),
        ],
    };
    let dbg = format!("{metadata:?}");
    for secret in [
        "Secret synopsis",
        "Secret tagline",
        "PG-13",
        "poster_secret",
        "backdrop_secret",
        "logo_secret",
        "blur_secret",
        "18",
        "52",
        "86",
        "0x12",
        "Mystery",
    ] {
        assert!(!dbg.contains(secret), "leaked {secret} in {dbg}");
    }
    assert!(dbg.contains("rating_tenths: Some(83)"));
    assert!(dbg.contains("has_wash_rgb: true"));
    assert!(dbg.contains("genres_len: 4"));

    library.write(1, |batch| {
        assert_eq!(batch.save_metadata(ItemId(999), &metadata), Ok(false));
        assert_eq!(batch.save_metadata(film, &metadata), Ok(true));
    });
    let details = library.databases.item_details(film).unwrap().unwrap();
    let mut credits = metadata.credits.clone();
    credits[1].name = "Yara Quill".to_owned();
    credits.remove(2);
    let expected = ItemMetadata {
        genres: vec!["Drama".to_owned(), "Mystery".to_owned()],
        title: Some("\u{C9}lan".to_owned()),
        credits,
        ..metadata
    };
    assert_eq!(
        details,
        ItemDetails {
            id: film,
            metadata: expected
        }
    );

    // Saving again replaces all of it, and what is missing is gone.
    let again = ItemMetadata {
        credits: vec![credit("Bo Lind", CreditRole::Cast, None, None)],
        ..ItemMetadata::default()
    };
    library.write(2, |batch| {
        assert_eq!(batch.save_metadata(film, &again), Ok(true));
    });
    let expected = ItemMetadata {
        title: Some("Glass Harbour".to_owned()),
        year: Some(1994),
        ..again
    };
    let details = library.databases.item_details(film).unwrap().unwrap();
    assert_eq!(details.metadata, expected);
}

fn credit(
    name: &str,
    role: CreditRole,
    character: Option<&str>,
    photo_hash: Option<&str>,
) -> Credit {
    Credit {
        name: name.to_owned(),
        role,
        character: character.map(str::to_owned),
        photo_hash: photo_hash.map(str::to_owned),
    }
}

#[test]
fn a_provider_names_an_item() {
    let library = Library::new();
    // The names would put this film last by title and by year.
    let film = library.film("Zodiac Tide", 1950, 1);
    library.film("Middle Ground", 2000, 2);
    let named = ItemMetadata {
        title: Some("The Aurora".to_owned()),
        year: Some(2010),
        ..ItemMetadata::default()
    };
    library.describe(film, &named);
    let card = library.card(film);
    assert_eq!((card.title.as_str(), card.year), ("The Aurora", Some(2010)));
    for order in [TitleOrder::Title, TitleOrder::Year] {
        let query = TitleQuery { order, ..ALL };
        assert_eq!(library.titles(&query), ["The Aurora", "Middle Ground"]);
    }
    assert_eq!(library.search("aurora"), "The Aurora||");
    assert_eq!(library.search("zodiac"), "||");
}

#[test]
fn without_a_title_the_name_stands() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 3)], 1);
    let names = [
        (film, "Glass Harbour", Some(1994)),
        (show, "Static Bloom", None),
        (episodes[0], "Part 3", None),
    ];
    let shown = |item| {
        let card = library.card(item);
        (card.title, card.year)
    };
    let provider = ItemMetadata {
        title: Some("Provider".to_owned()),
        year: Some(2030),
        ..ItemMetadata::default()
    };
    for (item, name, year) in names {
        for none in [None, Some("  ".to_owned())] {
            library.describe(item, &provider);
            assert_eq!(shown(item), ("Provider".to_owned(), Some(2030)));
            let blank = ItemMetadata {
                title: none,
                ..ItemMetadata::default()
            };
            library.describe(item, &blank);
            assert_eq!(shown(item), (name.to_owned(), year));
        }
        // The year and the title each on its own.
        let dated = ItemMetadata {
            year: Some(1971),
            ..ItemMetadata::default()
        };
        library.describe(item, &dated);
        assert_eq!(shown(item), (name.to_owned(), Some(1971)));
        let titled = ItemMetadata {
            title: Some("Provider".to_owned()),
            ..ItemMetadata::default()
        };
        library.describe(item, &titled);
        assert_eq!(shown(item), ("Provider".to_owned(), year));
    }
}

#[test]
fn item_details_checks_boundaries_and_cascade() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    for (rating, runtime, wash) in [(0, 1, [0, 0, 0]), (100, 3600, [255, 255, 255])] {
        let valid = ItemMetadata {
            rating_tenths: Some(rating),
            runtime_secs: Some(runtime),
            wash_rgb: Some(wash),
            genres: vec!["Drama".to_owned()],
            ..ItemMetadata::default()
        };
        library.write(1, |batch| {
            assert_eq!(batch.save_metadata(film, &valid), Ok(true));
        });
    }

    let conn = library.databases.library.lock();
    for sql in [
        "UPDATE items SET wash_rgb = -1 WHERE id = ?1",
        "UPDATE items SET wash_rgb = 16777216 WHERE id = ?1",
        "INSERT INTO item_genres (item, genre) VALUES (?1, '')",
        "INSERT INTO credits (item, place, role, name) VALUES (?1, 1, 'cast', '')",
    ] {
        assert_eq!(
            DbFile::Library.sqlite(conn.execute(sql, [film.0])),
            Err(DbError::Sqlite {
                file: DbFile::Library,
                code: 275
            })
        );
    }

    // Bypassing CHECK simulates a corrupted stored wash_rgb.
    conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    conn.execute("UPDATE items SET wash_rgb = -1 WHERE id = ?1", [film.0])
        .unwrap();
    conn.execute_batch("PRAGMA ignore_check_constraints = OFF;")
        .unwrap();
    drop(conn);
    assert_eq!(
        library.databases.item_details(film),
        Err(DbError::UnknownValue(DbFile::Library))
    );

    // Deleting an item cascades into `item_genres` and `credits`.
    let cast = ItemMetadata {
        genres: vec!["Drama".to_owned()],
        credits: vec![credit("Bo Lind", CreditRole::Cast, None, None)],
        ..ItemMetadata::default()
    };
    library
        .databases
        .library
        .lock()
        .execute("UPDATE items SET wash_rgb = NULL WHERE id = ?1", [film.0])
        .unwrap();
    library.write(2, |batch| {
        assert_eq!(batch.save_metadata(film, &cast), Ok(true));
    });
    let conn = library.databases.library.lock();
    conn.execute("DELETE FROM items WHERE id = ?1", [film.0])
        .unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM item_genres WHERE item = ?1",
            [film.0],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM credits WHERE item = ?1",
            [film.0],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn the_credits_of_one_item_are_not_those_of_another() {
    let library = Library::new();
    let films = [
        (library.film("Glass Harbour", 1994, 1), "Bo Lind"),
        (library.film("Paper Tide", 2001, 2), "Zed Harrow"),
    ];
    for (film, name) in films {
        let metadata = ItemMetadata {
            credits: vec![credit(name, CreditRole::Cast, None, None)],
            ..ItemMetadata::default()
        };
        library.write(1, |batch| {
            assert_eq!(batch.save_metadata(film, &metadata), Ok(true));
        });
    }
    for (film, name) in films {
        let details = library.databases.item_details(film).unwrap().unwrap();
        let expected = [credit(name, CreditRole::Cast, None, None)];
        assert_eq!(details.metadata.credits, expected);
    }
}

#[test]
fn item_details_validates_constraints_and_errors() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let seeded = ItemMetadata {
        genres: vec!["Drama".to_owned()],
        ..ItemMetadata::default()
    };
    library.write(1, |batch| {
        assert_eq!(batch.save_metadata(film, &seeded), Ok(true));
    });

    // Overwriting clears old genres; invalid rating/runtime fail constraint check 275.
    let cleared = ItemMetadata {
        genres: Vec::new(),
        ..ItemMetadata::default()
    };
    library.write(2, |batch| {
        assert_eq!(batch.save_metadata(film, &cleared), Ok(true));
    });
    assert!(
        library
            .databases
            .item_details(film)
            .unwrap()
            .unwrap()
            .metadata
            .genres
            .is_empty()
    );
    let bad_rating = ItemMetadata {
        rating_tenths: Some(101),
        ..ItemMetadata::default()
    };
    let bad_runtime = ItemMetadata {
        runtime_secs: Some(0),
        ..ItemMetadata::default()
    };
    library.write(3, |batch| {
        assert_eq!(
            batch.save_metadata(film, &bad_rating),
            Err(DbError::Sqlite {
                file: DbFile::Library,
                code: 275
            })
        );
        assert_eq!(
            batch.save_metadata(film, &bad_runtime),
            Err(DbError::Sqlite {
                file: DbFile::Library,
                code: 275
            })
        );
    });
    assert_eq!(crate::library::unpack_rgb(0x0100_0000), None);
    assert_eq!(crate::library::unpack_rgb(-1), None);
    assert_eq!(
        crate::library::unpack_rgb(0x0012_3456),
        Some([0x12, 0x34, 0x56])
    );

    // Dropping `item_genres` exercises the second SELECT error path in `item_details`.
    library
        .databases
        .library
        .lock()
        .execute_batch("DROP TABLE item_genres;")
        .unwrap();
    assert_eq!(
        library.databases.item_details(film),
        Err(DbError::Sqlite {
            file: DbFile::Library,
            code: 1
        })
    );
}

#[test]
fn a_credit_that_cannot_be_written_or_read_is_an_error() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    // A credit that cannot be written leaves nothing of the change.
    let cast = ItemMetadata {
        title: Some("Provider".to_owned()),
        credits: vec![credit("Bo Lind", CreditRole::Cast, None, None)],
        ..ItemMetadata::default()
    };
    let deny = |context: rusqlite::hooks::AuthContext<'_>| match context.action {
        AuthAction::Insert {
            table_name: "credits",
        } => Authorization::Deny,
        _ => Authorization::Allow,
    };
    library
        .databases
        .library
        .lock()
        .authorizer(Some(deny))
        .unwrap();
    let saved = library
        .databases
        .write(day(4), |batch| batch.save_metadata(film, &cast));
    assert_eq!(
        saved,
        Err(DbError::Sqlite {
            file: DbFile::Library,
            code: 23
        })
    );
    library
        .databases
        .library
        .lock()
        .authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> Authorization>)
        .unwrap();
    assert_eq!(library.card(film).title, "Glass Harbour");

    // The third SELECT of `item_details`.
    library
        .databases
        .library
        .lock()
        .execute_batch("DROP TABLE credits;")
        .unwrap();
    assert_eq!(
        library.databases.item_details(film),
        Err(DbError::Sqlite {
            file: DbFile::Library,
            code: 1
        })
    );
}

/// The position in seconds, the time it was saved and the mark that is stored for an item.
fn stored_of(library: &Library, item: ItemId) -> (i64, Option<i64>, bool) {
    let key = library.card(item).key.unwrap();
    stored_under(library, key.as_str())
}

fn stored_under(library: &Library, key: &str) -> (i64, Option<i64>, bool) {
    let sql = "SELECT position, played, watched FROM user_state WHERE key = ?1";
    let connection = library.databases.user().connection();
    let row = connection.query_row(sql, [key], |row| <(i64, Option<i64>, bool)>::try_from(row));
    let day = |played: Option<i64>| played.map(|played| played / 86_400_000 - 20_000);
    row.map_or((0, None, false), |(position, played, watched)| {
        (position / 1_000_000_000, day(played), watched)
    })
}

#[test]
fn a_show_is_watched_when_it_is_marked() {
    let library = Library::new();
    let numbers = [(Some(1), 1), (Some(1), 2), (Some(0), 1), (Some(1), 3)];
    let (show, episodes) = library.show("Static Bloom", &numbers, 1);
    let [first, second, special, left_out] = episodes[..] else {
        unreachable!()
    };
    library.finish(first, 1);
    library.position(second, 60, 2);
    library.position(left_out, 30, 3);
    library.gone("Static Bloom/Some(1) 3.mkv");
    let states = || [first, second, special].map(|item| stored_of(&library, item));
    let before = states();
    assert_eq!(library.going(), [second]);

    let marked = library.databases.set_watched(show, true).unwrap();
    assert_eq!((marked.marked(), marked.without_key()), (3, 0));
    assert_eq!(library.card(show).progress, Progress::Watched);
    assert_eq!(library.going(), []);
    assert_eq!(
        states(),
        [(0, Some(1), true), (0, Some(2), true), (0, None, true)]
    );
    // The show itself has no mark, and what is left out stays.
    assert_eq!(stored_of(&library, show), (0, None, false));
    let key = library.card(left_out).key.unwrap();
    assert_eq!(stored_under(&library, key.as_str()), (30, Some(3), false));

    let unmarked = library.databases.set_watched(show, false).unwrap();
    assert_eq!(unmarked.marked(), 3);
    assert_eq!(library.card(show).progress, Progress::Unwatched);
    assert_eq!(library.going(), []);

    library.databases.undo(&unmarked).unwrap();
    assert_eq!(library.card(show).progress, Progress::Watched);
    library.databases.undo(&marked).unwrap();
    assert_eq!(states(), before);
    assert_eq!(library.going(), [second]);
}

#[test]
fn marking_a_begun_film_takes_it_out_of_the_row() {
    let library = Library::new();
    let films = ["Alpha", "Zeta"].map(|title| library.film(title, 2000, 1));
    library.position(films[0], 60, 1);
    library.position(films[1], 60, 2);
    assert_eq!(library.going(), [films[1], films[0]]);
    let marked = library.databases.set_watched(films[1], true).unwrap();
    assert_eq!((marked.marked(), marked.without_key()), (1, 0));
    assert_eq!(library.going(), [films[0]]);
    assert_eq!(stored_of(&library, films[1]), (0, Some(2), true));
    library.databases.undo(&marked).unwrap();
    assert_eq!(library.going(), [films[1], films[0]]);
    assert_eq!(stored_of(&library, films[1]), (60, Some(2), false));
}

#[test]
fn an_item_without_a_key_cannot_be_marked() {
    let library = Library::new();
    // A file whose content is not known yet.
    let unread = |name: &str| {
        library.write(1, |batch| {
            let path = library.path(name);
            batch.save_file(&path, stat(name)).unwrap()
        })
    };
    let new_file = unread("unread.mkv");
    let film = library.write(1, |batch| {
        let item = batch.add_item(ItemKind::Film, "unread", None).unwrap();
        batch.add_part(item, new_file, 1).unwrap();
        item
    });
    let marked = library.databases.set_watched(film, true).unwrap();
    assert_eq!((marked.marked(), marked.without_key()), (0, 1));
    let count = "SELECT count(*) FROM user_state";
    let count: i64 = library
        .databases
        .user()
        .connection()
        .query_row(count, [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(library.databases.finish(new_file, day(1)), Ok(false));

    let (show, _) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    let third = unread("Static Bloom/3.mkv");
    library.write(1, |batch| {
        let kind = ItemKind::Episode {
            show,
            season: Some(1),
            episode: 3,
        };
        let item = batch.add_item(kind, "Part", None).unwrap();
        batch.add_part(item, third, 1).unwrap();
    });
    let marked = library.databases.set_watched(show, true).unwrap();
    assert_eq!((marked.marked(), marked.without_key()), (2, 1));
    let marked = library.databases.set_watched(ItemId(999), true).unwrap();
    assert_eq!((marked.marked(), marked.without_key()), (0, 0));
    // An item that has no key any more when a mark is undone is passed over.
    let (_, episodes) = library.show("Static", &[(Some(1), 1)], 1);
    let marked = library.databases.set_watched(episodes[0], true).unwrap();
    let sql = "UPDATE items SET key = NULL WHERE id = ?1";
    library
        .databases
        .library
        .lock()
        .execute(sql, [episodes[0].0])
        .unwrap();
    assert_eq!(library.databases.undo(&marked), Ok(()));
}

#[test]
fn undo_follows_the_item_to_its_match() {
    // The match is found, or the file gets other content.
    for case in 0..2 {
        let library = Library::new();
        let film = library.film("Glass Harbour", 1994, 1);
        library.position(film, 60, 1);
        let old = library.card(film).key.unwrap();
        let marked = library.databases.set_watched(film, true).unwrap();
        if case == 0 {
            let key = ItemKey::movie(7);
            library.write(1, |batch| batch.set_match(film, &key, false).unwrap());
        } else {
            let path = "Glass Harbour 1994.mkv";
            let same = library.file_id(path);
            let changed = FileStat {
                size: 9,
                ..stat(path)
            };
            library.write(1, |batch| {
                batch.save_file(&library.path(path), changed).unwrap();
                assert!(batch.set_fingerprint(same, changed, &[9; 32]).unwrap());
            });
        }
        let new = library.card(film).key.unwrap();
        assert_ne!(new, old);
        assert_eq!(stored_under(&library, new.as_str()), (0, Some(1), true));
        library.databases.undo(&marked).unwrap();
        for key in [old, new] {
            assert_eq!(
                stored_under(&library, key.as_str()),
                (60, Some(1), false),
                "{case}"
            );
        }
    }

    // An item that went into another one has no key to find, and that is no error.
    let library = Library::new();
    let kept = library.film("Glass Harbour", 1994, 1);
    let other = library.film("Glass Harbour copy", 1994, 1);
    let marked = library.databases.set_watched(other, true).unwrap();
    library.write(1, |batch| {
        batch.set_match(kept, &ItemKey::movie(7), false).unwrap();
        batch.set_match(other, &ItemKey::movie(7), false).unwrap();
    });
    assert_eq!(library.databases.undo(&marked), Ok(()));
}

/// What the user did under the key of a match, before the match came or after it, is not what the mark left there.
#[test]
fn undo_leaves_the_history_that_a_match_brought() {
    let movie = ItemKey::movie(7);
    // Under the match: a film that was stopped, one that was finished later, one that was marked by hand against the
    // mark, and one that was stopped at the very time of the mark. Only one thing sets each apart from what the mark left.
    for (case, watched) in [
        ("stopped", true),
        ("finished", true),
        ("by hand", false),
        ("same time", true),
    ] {
        let library = Library::new();
        let film = library.film("Glass Harbour", 1994, 1);
        if case != "by hand" {
            library.position(film, 60, 1);
        }
        let old = library.card(film).key.unwrap();
        let earlier = stored_under(&library, old.as_str());
        let marked = library.databases.set_watched(film, watched).unwrap();
        let user = library.databases.user();
        let keys = [movie.as_str().to_owned()];
        let stop = |number| {
            let position = MediaTime::from_nanos(77_000_000_000);
            user.set_position(&movie, position, day(number)).unwrap();
        };
        match case {
            "stopped" => stop(5),
            "finished" => drop(user.mark(&keys, true, Some(day(5))).unwrap()),
            "by hand" => drop(user.mark(&keys, true, None).unwrap()),
            _ => {}
        }
        library.write(1, |batch| batch.set_match(film, &movie, false).unwrap());
        if case == "same time" {
            stop(1);
        }
        let kept = stored_under(&library, movie.as_str());
        library.databases.undo(&marked).unwrap();
        assert_eq!(stored_under(&library, old.as_str()), earlier, "{case}");
        assert_eq!(stored_under(&library, movie.as_str()), kept, "{case}");
    }
}

/// A film that was never played has no time, neither before the mark nor after it. A key that neither the mark nor the
/// match touched stays, also when it holds the same.
#[test]
fn undo_takes_a_mark_off_the_key_that_a_match_gave() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let other = library.film("Lantern", 1994, 1);
    let old = library.card(film).key.unwrap();
    let marked = library.databases.set_watched(film, true).unwrap();
    library.watch(other);
    let movie = ItemKey::movie(7);
    library.write(1, |batch| batch.set_match(film, &movie, false).unwrap());
    library.databases.undo(&marked).unwrap();
    for key in [old, movie] {
        assert_eq!(stored_under(&library, key.as_str()), (0, None, false));
    }
    assert_eq!(stored_of(&library, other), (0, None, true));
}

#[test]
fn undo_of_a_show_leaves_the_history_that_a_match_brought() {
    let library = Library::new();
    let (show, episodes) = library.show("Static Bloom", &[(Some(1), 1), (Some(1), 2)], 1);
    library.position(episodes[0], 60, 1);
    library.position(episodes[1], 30, 2);
    let old = episodes.iter().map(|&item| library.card(item).key.unwrap());
    let old: Vec<_> = old.collect();
    let marked = library.databases.set_watched(show, true).unwrap();
    let matches = [1, 2].map(|number| ItemKey::episode(7, 1, number));
    let user = library.databases.user();
    let keys = [matches[1].as_str().to_owned()];
    user.mark(&keys, true, Some(day(5))).unwrap();
    library.write(1, |batch| {
        for (&episode, key) in episodes.iter().zip(&matches) {
            batch.set_match(episode, key, false).unwrap();
        }
    });
    library.databases.undo(&marked).unwrap();
    let states = |keys: &[ItemKey]| -> Vec<_> {
        let states = keys.iter().map(|key| stored_under(&library, key.as_str()));
        states.collect()
    };
    assert_eq!(states(&old), [(60, Some(1), false), (30, Some(2), false)]);
    assert_eq!(states(&matches), [(60, Some(1), false), (0, Some(5), true)]);
}

#[test]
fn the_end_of_a_file_is_the_end_of_all_its_episodes() {
    let library = Library::new();
    let (show, _) = library.show("Static Bloom", &[(Some(1), 3)], 1);
    let file = library.file("double.mkv");
    let double = [1, 2].map(|episode| {
        let kind = ItemKind::Episode {
            show,
            season: Some(1),
            episode,
        };
        library.write(1, |batch| {
            let item = batch.add_item(kind, "Part", None).unwrap();
            batch.add_part(item, file, 1).unwrap();
            item
        })
    });
    let third = library.databases.episodes(show).unwrap()[2];
    for (item, number) in double.into_iter().zip([1, 2]) {
        let key = ItemKey::episode(7, 1, number);
        library.write(1, |batch| batch.set_match(item, &key, false).unwrap());
    }
    let done = double.map(|item| stored_of(&library, item).2);
    assert_eq!(done, [false, false]);
    assert_eq!(library.databases.finish(file, day(2)), Ok(true));
    let done = double.map(|item| stored_of(&library, item));
    assert_eq!(done, [(0, Some(2), true); 2]);
    assert_eq!(library.going(), [third]);

    // A version of its own for one episode holds only that one.
    for item in double {
        let key = library.card(item).key.unwrap();
        let keys = [key.as_str().to_owned()];
        library.databases.user().mark(&keys, false, None).unwrap();
    }
    let own = library.file("own.mkv");
    library.second_version(double[0], own);
    assert_eq!(library.databases.finish(own, day(3)), Ok(true));
    let done = double.map(|item| stored_of(&library, item).2);
    assert_eq!(done, [true, false]);
    assert_eq!(library.databases.finish(FileId(999), day(3)), Ok(false));
}

#[test]
fn marks_do_not_wait_for_a_batch() {
    let library = Library::new();
    let film = library.film("Glass Harbour", 1994, 1);
    let played = library.file_id("Glass Harbour 1994.mkv");
    std::thread::scope(|scope| {
        library.write(2, |batch| {
            batch.save_file(&library.path("a"), stat("a")).unwrap();
            let (sender, receiver) = std::sync::mpsc::channel();
            let databases = &library.databases;
            scope.spawn(move || {
                let marked = databases.set_watched(film, true);
                let done = marked.and_then(|marked| {
                    databases.undo(&marked)?;
                    databases.finish(played, day(2))
                });
                sender.send(done).unwrap();
            });
            let done = receiver.recv_timeout(Duration::from_secs(20));
            assert_eq!(done, Ok(Ok(true)));
        });
    });
}

#[test]
fn has_files_counts_missing_ones() {
    let library = Library::new();
    let other = library
        .databases
        .user()
        .add_source("Other", "/other")
        .unwrap();
    assert_eq!(library.databases.has_files(library.source), Ok(false));
    assert_eq!(library.databases.has_files(other), Ok(false));
    let file = library.file("film.mkv");
    assert_eq!(library.databases.has_files(library.source), Ok(true));
    assert_eq!(library.databases.has_files(other), Ok(false));
    library.write(2, |batch| batch.file_gone(file).unwrap());
    assert_eq!(library.databases.has_files(library.source), Ok(true));
}

#[test]
fn a_folder_left_out_before_its_first_scan_is_listed() {
    let library = Library::new();
    let user = library.databases.user();
    let other = user.add_source("Other", "/other").unwrap();
    let excluded = VPath::new(library.source, "Hidden").unwrap();
    let nested = VPath::new(library.source, "Films/Old").unwrap();
    let live_fav = VPath::new(library.source, "Series").unwrap();
    let fav = VPath::new(other, "Favs").unwrap();
    user.set_folder_included(&excluded, false).unwrap();
    user.set_folder_included(&nested, false).unwrap();
    user.set_folder_favourite(&live_fav, true).unwrap();
    user.set_folder_favourite(&fav, true).unwrap();
    library.file("Films/a.mkv");
    library.file("Films/Sub/b.mkv");
    library.file("Series/ep1.mkv");
    let listed = library.databases.library_folders().unwrap();
    assert_eq!(
        listed,
        vec![
            koma_core::SourceFolder {
                path: VPath::new(library.source, "Films").unwrap(),
                included: true,
                favourite: false,
            },
            koma_core::SourceFolder {
                path: excluded,
                included: false,
                favourite: false,
            },
            koma_core::SourceFolder {
                path: live_fav,
                included: true,
                favourite: true,
            },
            koma_core::SourceFolder {
                path: fav,
                included: true,
                favourite: true,
            },
        ]
    );
}

#[test]
fn a_folder_without_videos_is_not_listed() {
    let library = Library::new();
    let user = library.databases.user();
    let other = user.add_source("Removed", "/removed").unwrap();
    let gone = library.file("Empty/gone.mkv");
    library.write(2, |batch| batch.file_gone(gone).unwrap());
    library.write(1, |batch| {
        batch
            .save_file(&VPath::new(other, "Shows/ep.mkv").unwrap(), stat("ep"))
            .unwrap()
    });
    user.remove_source(other).unwrap();
    assert_eq!(library.databases.library_folders(), Ok(Vec::new()));
}

#[test]
fn files_in_the_root_make_no_folder() {
    let library = Library::new();
    library.file("root.mkv");
    assert_eq!(library.databases.library_folders(), Ok(Vec::new()));
}

#[test]
fn file_at_finds_a_file_and_not_a_gone_one() {
    let library = Library::new();
    let file = library.file("Films/a.mkv");
    let path = library.path("Films/a.mkv");
    let found = library.databases.file_at(&path).unwrap().unwrap();
    assert_eq!(found.id, file);
    assert_eq!(found.path, path);
    assert_eq!(found.stat, stat("Films/a.mkv"));
    assert!(found.fingerprinted);
    assert!(!found.gone);
    let other = library.path("Films/b.mkv");
    assert_eq!(library.databases.file_at(&other).unwrap(), None);
    library.gone("Films/a.mkv");
    assert_eq!(library.databases.file_at(&path).unwrap(), None);
}

#[test]
fn file_at_tells_sources_apart() {
    let library = Library::new();
    let file = library.file("a.mkv");
    let second = library
        .databases
        .user()
        .add_source("More", "/more")
        .unwrap();
    let there = VPath::new(second, "a.mkv").unwrap();
    assert_eq!(library.databases.file_at(&there).unwrap(), None);
    let other = library.write(0, |batch| batch.save_file(&there, stat("a.mkv")).unwrap());
    let found = library.databases.file_at(&there).unwrap().unwrap();
    assert_eq!(found.id, other);
    assert!(!found.fingerprinted);
    let first = library.databases.file_at(&library.path("a.mkv")).unwrap();
    assert_eq!(first.unwrap().id, file);
}

#[test]
fn file_at_reports_a_table_that_cannot_be_read() {
    let library = Library::new();
    library.file("a.mkv");
    library
        .databases
        .library
        .lock()
        .execute_batch("ALTER TABLE files RENAME COLUMN size TO bytes;")
        .unwrap();
    let found = library.databases.file_at(&library.path("a.mkv"));
    assert!(matches!(
        found,
        Err(DbError::Sqlite {
            file: DbFile::Library,
            ..
        })
    ));
}

#[test]
fn items_of_file_gives_both_episodes() {
    let library = Library::new();
    let (show, episodes) = library.show("Signal", &[(Some(1), 1)], 1);
    let file = library.file_id("Signal/Some(1) 1.mkv");
    let second = library.write(2, |batch| {
        let kind = ItemKind::Episode {
            show,
            season: Some(1),
            episode: 2,
        };
        let item = batch.add_item(kind, "Part 2", None).unwrap();
        batch.add_part(item, file, 1).unwrap();
        item
    });
    assert_eq!(
        library.databases.items_of_file(file).unwrap(),
        [episodes[0], second]
    );
    let alone = library.file("alone.mkv");
    assert_eq!(library.databases.items_of_file(alone).unwrap(), []);
}
