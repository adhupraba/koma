//! The Films page from end to end without a window: a folder of videos, `koma-jobs` with a fake provider,
//! `koma-store` answering the requests of the page model, and the artwork service loading the posters that the page
//! wants.
#![forbid(unsafe_code)]
// Test code outside `#[test]` functions too: a failed unwrap or expect is a failed test.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use image::{ImageBuffer, ImageFormat, Rgba};
use koma_app::artwork::{Artwork, load_picture};
use koma_app::job_thread::JobParts;
use koma_app::lifecycle::{
    QuestionBridge, StartupDriver, close_databases, end_workers, outcome_of, settle,
};
use koma_app::online::Online;
use koma_app::outbox::{Outbox, Updates};
use koma_app::pictures::Wants;
use koma_app::shutdown::{SHUTDOWN_LIMIT, Shutdown, Stage};
use koma_app::source_root::local_roots;
use koma_app::startup::open_databases_in;
use koma_app::store_thread::{Change, View};
use koma_app::workers::{Times, Workers};
use koma_artwork::{DecodedImage, mix_room_rgb};
use koma_core::{Interrupt, TitleKind, TitleQuery};
use koma_db::Databases;
use koma_ffmpeg::FfmpegProbe;
use koma_metadata::keys::ApiKeys;
use koma_net::{DiskCache, HttpClient, HttpRequest, HttpResponse, NetError};
use koma_ui::focus::Scope;
use koma_ui::titles::TitlesPage;

/// How long the test waits for what has to happen.
const LIMIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(25);
const SAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../koma-ffmpeg/tests/media/h264-aac.mp4"
);
const TIMES: Times = Times {
    look: Duration::from_millis(50),
    scan: Duration::from_hours(1),
    hourly: Duration::from_hours(1),
    settle: Duration::from_millis(50),
};

const SEARCH_ALPHA: &str = r#"{"results":[{"id":42,"title":"Alpha","release_date":"2020-01-01"}]}"#;
const SEARCH_BRAVO: &str = r#"{"results":[{"id":43,"title":"Bravo","release_date":"2021-01-01"}]}"#;
const MOVIE_ALPHA: &str = r#"{"id":42,"title":"Alpha","release_date":"2020-01-01","poster_path":"/alpha.png","genres":[{"id":18,"name":"Drama"}]}"#;
const MOVIE_BRAVO: &str = r#"{"id":43,"title":"Bravo","release_date":"2021-01-01","poster_path":"/bravo.png","genres":[{"id":35,"name":"Comedy"}]}"#;

fn png(color: [u8; 4]) -> Vec<u8> {
    let picture = ImageBuffer::from_pixel(64, 96, Rgba(color));
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A provider that knows the two films.
struct Provider;

impl HttpClient for Provider {
    fn send(
        &self,
        request: &HttpRequest,
        _interrupt: &Interrupt,
    ) -> Result<HttpResponse, NetError> {
        let url = request.url.as_str();
        let bravo = url.contains("Bravo");
        let (status, body) = if url.contains("/search/movie") {
            let found = if bravo { SEARCH_BRAVO } else { SEARCH_ALPHA };
            (200, found.into())
        } else if url.contains("/movie/42") {
            (200, MOVIE_ALPHA.into())
        } else if url.contains("/movie/43") {
            (200, MOVIE_BRAVO.into())
        } else if url.contains("/alpha.png") {
            (200, png([220, 40, 40, 255]))
        } else if url.contains("/bravo.png") {
            (200, png([40, 80, 220, 255]))
        } else {
            (404, Vec::new())
        };
        let content_type = if url.contains(".png") {
            "image/png"
        } else {
            "application/json"
        };
        Ok(HttpResponse {
            status,
            headers: vec![("content-type".to_owned(), content_type.to_owned())],
            body,
            final_url: url.to_owned(),
        })
    }
}

fn wait_until(label: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for: {label}");
        std::thread::sleep(POLL);
    }
}

/// Takes from the outbox until what `wanted` picks is there.
fn answer<T>(outbox: &Outbox, label: &str, wanted: fn(Updates) -> Option<T>) -> T {
    let mut found = None;
    wait_until(label, || {
        found = wanted(outbox.take());
        found.is_some()
    });
    found.unwrap()
}

fn write_video(path: &Path, tag: u8) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut bytes = fs::read(SAMPLE).unwrap();
    // Every file has its own fingerprint.
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, tag]);
    fs::write(path, bytes).unwrap();
}

/// Whether both films have their details and a poster.
fn enriched(databases: &Databases) -> bool {
    let query = TitleQuery {
        kind: Some(TitleKind::Film),
        ..TitleQuery::default()
    };
    let cards = databases.cards(&databases.titles(&query).unwrap()).unwrap();
    cards.len() == 2
        && cards
            .iter()
            .all(|card| card.poster.is_some() && !card.genres.is_empty())
}

#[test]
fn titles_list_cards_and_pictures() {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let source = root.path().join("source");
    fs::create_dir_all(&data).unwrap();
    // Every file is there before the source is added, so nothing depends on the watcher.
    write_video(&source.join("Bravo (2021).mp4"), 1);
    write_video(&source.join("Alpha (2020).mp4"), 2);
    let store = DiskCache::open(&root.path().join("pictures"), 16 * 1024 * 1024).unwrap();
    let outbox = Arc::new(Outbox::new(|| {}));
    let workers = Arc::new(Workers::new(
        Arc::clone(&outbox),
        Arc::new(Online::new()),
        data.clone(),
        local_roots(),
        TIMES,
        JobParts {
            probe: Box::new(FfmpegProbe),
            http: Box::new(Provider),
            keys: ApiKeys::with_built_in(Some("test-tmdb-key"), None),
            answers: None,
            pictures: Some(store.clone()),
        },
    ));

    let question = Arc::new(QuestionBridge::new(|_| {}));
    let opened_databases: Arc<Mutex<Option<Arc<Databases>>>> = Arc::default();
    let slot = Arc::clone(&opened_databases);
    let open_workers = Arc::clone(&workers);
    let open_question = Arc::clone(&question);
    let frame_workers = Arc::clone(&workers);
    let mut driver = StartupDriver::start(
        move || {
            let opened = open_databases_in(&data, &mut |asked| open_question.ask(asked));
            if let Ok(Some(ref opened)) = opened {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) =
                    Some(Arc::clone(&opened.databases));
            }
            outcome_of(opened, &|databases| open_workers.databases_open(databases))
        },
        |_| {},
        move |_| frame_workers.first_frame_drawn(true),
    )
    .unwrap();
    wait_until("the databases are open", || {
        opened_databases
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    });
    let databases = opened_databases
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap();
    driver.signal_first_frame();

    workers.store().change(Change::AddSource {
        name: "Films".to_owned(),
        root: source.to_str().unwrap().to_owned(),
    });
    workers.store().change(Change::NoticeSeen);
    wait_until("both films are enriched", || enriched(&databases));

    show_films(&workers, &outbox, &databases, &store);

    drop(databases);
    let (joined, outcome) = end_workers(&workers, &question, &mut driver, |_| true);
    assert!(joined);
    drop(workers);
    let (databases, _) = settle(joined, outcome);
    let start = Instant::now();
    let clock = move || start.elapsed();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    close_databases(&mut shutdown, databases);
    assert!(shutdown.run_through(Stage::End).is_empty());
}

/// What the Films page does from its first visit until its posters are there.
fn show_films(workers: &Arc<Workers>, outbox: &Outbox, databases: &Databases, store: &DiskCache) {
    let mut page = TitlesPage::new(TitleKind::Film, 1);

    let list_request = page.needs_list().unwrap();
    workers
        .store()
        .show(View::TitlesList(list_request), page.visit_number());
    let list = answer(outbox, "the list", |updates| updates.titles_list);
    let cards = databases.cards(&list.ids).unwrap();
    let titles: Vec<&str> = cards.iter().map(|card| card.title.as_str()).collect();
    let mut sorted = titles.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, ["Alpha", "Bravo"]);
    // An answer of another visit is not taken, and one that is taken is taken once.
    assert!(!TitlesPage::new(TitleKind::Film, 2).list(list.clone()));
    assert!(page.list(list.clone()));
    assert!(!page.list(list.clone()));

    let genres_request = page.needs_genres().unwrap();
    workers
        .store()
        .show(View::TitlesGenres(genres_request), page.visit_number());
    let genres = answer(outbox, "the genres", |updates| updates.titles_genres);
    assert_eq!(genres.names, ["Comedy", "Drama"]);
    assert!(page.genres(genres));

    let change = page.visible(0, 2);
    assert_eq!(change.items, list.ids);
    workers.store().show(
        View::TitlesCards(change.cards.unwrap()),
        page.visit_number(),
    );
    let answered = answer(outbox, "the cards", |updates| updates.titles_cards);
    let answered_ids: Vec<_> = answered.cards.iter().map(|title| title.card.id).collect();
    assert_eq!(answered_ids, list.ids);
    for title in &answered.cards {
        assert_eq!(title.placeholder, title.card.wash.map(mix_room_rgb));
        assert!(title.placeholder.is_some());
    }
    assert!(page.cards(answered));

    let requests = page.wanted();
    assert_eq!(requests.len(), 2);
    let mut wants = Wants::new();
    let (number, wanted) = wants.set(Scope(1), &requests);
    let ids: HashSet<_> = wanted.iter().map(|one| one.id.clone()).collect();
    assert_eq!(ids.len(), 2);

    let load_from = store.clone();
    let missing = Arc::clone(workers);
    let mut artwork: Artwork<DecodedImage, DecodedImage> = Artwork::start(
        move |wanted, interrupt| {
            load_picture(
                &load_from,
                wanted,
                SystemTime::now(),
                interrupt,
                |picture| Some(picture.clone()),
            )
        },
        || {},
        move |item| missing.picture_missing(item),
    )
    .unwrap();
    artwork.want(number, wanted);
    let mut arrived = Vec::new();
    wait_until("both posters", || {
        arrived
            .extend(artwork.before_frame(|staged| staged.into_iter().map(Some).collect(), |_| {}));
        arrived.len() == ids.len()
    });
    let mut shown: Vec<_> = wants
        .arrived(&arrived)
        .into_iter()
        .map(|(id, request)| {
            assert_eq!(wants.id(&request), id);
            request.item
        })
        .collect();
    shown.sort_unstable();
    let mut listed = list.ids.clone();
    listed.sort_unstable();
    assert_eq!(shown, listed);
    artwork.stop();
    assert!(artwork.join_within(LIMIT));
}
