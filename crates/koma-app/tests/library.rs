//! End-to-end step 11 integration test: real files, `SQLite` databases, notify watcher,
//! `koma-store`/`koma-scan`/`koma-watch`/`koma-jobs` worker threads, `Artwork`, `DiskCache`,
//! and a fake HTTP provider covering the full source-to-picture lifecycle (Task 24).
#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use image::{ImageBuffer, ImageFormat, Rgba};
use koma_app::artwork::{Artwork, load_picture};
use koma_app::job_thread::JobParts;
use koma_app::lifecycle::{
    QuestionBridge, StartupDriver, close_databases, end_workers, outcome_of, settle,
};
use koma_app::online::Online;
use koma_app::outbox::{Message, Outbox, Updates};
use koma_app::run::Ended;
use koma_app::shutdown::{SHUTDOWN_LIMIT, Shutdown, Stage};
use koma_app::source_root::local_roots;
use koma_app::startup::open_databases_in;
use koma_app::store_thread::Change;
use koma_app::workers::{Times, Workers};
use koma_artwork::{DecodedImage, PictureId, SizeBucket, Wanted};
use koma_core::{
    Card, Interrupt, ItemId, ItemKey, SourceId, SourceState, SourcesNow, TitleKind, TitleQuery,
};
use koma_db::Databases;
use koma_ffmpeg::FfmpegProbe;
use koma_metadata::keys::ApiKeys;
use koma_net::{DiskCache, HttpClient, HttpRequest, HttpResponse, NetError, OfflineFlag};

const LIMIT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(25);
const SAMPLE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../koma-ffmpeg/tests/media/h264-aac.mp4"
);
const SHORT_TIMES: Times = Times {
    look: Duration::from_millis(50),
    scan: Duration::from_hours(1),
    hourly: Duration::from_hours(1),
    settle: Duration::from_millis(50),
};

const SEARCH_ALPHA: &[u8] =
    br#"{"results":[{"id":42,"title":"Alpha","release_date":"2020-01-01"}]}"#;
const MOVIE_ALPHA: &[u8] = br#"{"id":42,"title":"Alpha","overview":"About Alpha.","release_date":"2020-01-01","poster_path":"/alpha.png"}"#;
const SEARCH_GAMMA: &[u8] =
    br#"{"results":[{"id":43,"title":"Gamma","release_date":"2022-01-01"}]}"#;
const MOVIE_GAMMA: &[u8] = br#"{"id":43,"title":"Gamma","overview":"About Gamma.","release_date":"2022-01-01","poster_path":"/gamma.png"}"#;
const SEARCH_SOLO: &[u8] = br#"{"results":[{"id":44,"title":"Solo","release_date":"2023-01-01"}]}"#;
const MOVIE_SOLO: &[u8] = br#"{"id":44,"title":"Solo","overview":"About Solo.","release_date":"2023-01-01","poster_path":"/alpha.png"}"#;
const SEARCH_BLOOM: &[u8] =
    br#"{"results":[{"id":77,"name":"Bloom","first_air_date":"2021-01-01"}]}"#;
const SHOW_BLOOM: &[u8] = br#"{"id":77,"name":"Bloom","overview":"About Bloom.","first_air_date":"2021-01-01","poster_path":"/bloom.png","seasons":[{"season_number":1,"name":"Season 1"}]}"#;
const SEASON_BLOOM_1: &[u8] = br#"{"season_number":1,"episodes":[{"episode_number":1,"name":"Pilot","overview":"First episode.","air_date":"2021-01-01"}]}"#;

fn make_png(color: [u8; 4]) -> Vec<u8> {
    let img = ImageBuffer::from_pixel(64, 64, Rgba(color));
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn ok_response(url: &str, content_type: &str, body: Vec<u8>) -> HttpResponse {
    HttpResponse {
        status: 200,
        headers: vec![("content-type".to_owned(), content_type.to_owned())],
        body,
        final_url: url.to_owned(),
    }
}

struct ProviderState {
    requests: AtomicUsize,
    fail_503: AtomicBool,
    saw_503: AtomicBool,
}

impl ProviderState {
    fn new() -> Self {
        Self {
            requests: AtomicUsize::new(0),
            fail_503: AtomicBool::new(false),
            saw_503: AtomicBool::new(false),
        }
    }
}

struct FakeProviderHttp {
    offline: OfflineFlag,
    state: Arc<ProviderState>,
    alpha_png: Vec<u8>,
    gamma_png: Vec<u8>,
    bloom_png: Vec<u8>,
}

impl HttpClient for FakeProviderHttp {
    fn send(
        &self,
        request: &HttpRequest,
        _interrupt: &Interrupt,
    ) -> Result<HttpResponse, NetError> {
        if self.offline.is_offline() {
            return Err(NetError::Offline);
        }
        self.state.requests.fetch_add(1, Ordering::SeqCst);
        let url = request.url.as_str();
        if self.state.fail_503.load(Ordering::SeqCst) {
            self.state.saw_503.store(true, Ordering::SeqCst);
            return Ok(HttpResponse {
                status: 503,
                headers: Vec::new(),
                body: Vec::new(),
                final_url: url.to_owned(),
            });
        }
        if url.contains("/search/movie") && url.contains("Gamma") {
            return Ok(ok_response(url, "application/json", SEARCH_GAMMA.to_vec()));
        }
        if url.contains("/search/movie") && url.contains("Solo") {
            return Ok(ok_response(url, "application/json", SEARCH_SOLO.to_vec()));
        }
        if url.contains("/search/movie") {
            return Ok(ok_response(url, "application/json", SEARCH_ALPHA.to_vec()));
        }
        if url.contains("/movie/42") {
            return Ok(ok_response(url, "application/json", MOVIE_ALPHA.to_vec()));
        }
        if url.contains("/movie/43") {
            return Ok(ok_response(url, "application/json", MOVIE_GAMMA.to_vec()));
        }
        if url.contains("/movie/44") {
            return Ok(ok_response(url, "application/json", MOVIE_SOLO.to_vec()));
        }
        if url.contains("/search/tv") {
            return Ok(ok_response(url, "application/json", SEARCH_BLOOM.to_vec()));
        }
        if url.contains("/tv/77/season/1") {
            return Ok(ok_response(
                url,
                "application/json",
                SEASON_BLOOM_1.to_vec(),
            ));
        }
        if url.contains("/tv/77") {
            return Ok(ok_response(url, "application/json", SHOW_BLOOM.to_vec()));
        }
        if url.contains("/alpha.png") {
            return Ok(ok_response(url, "image/png", self.alpha_png.clone()));
        }
        if url.contains("/gamma.png") {
            return Ok(ok_response(url, "image/png", self.gamma_png.clone()));
        }
        if url.contains("/bloom.png") {
            return Ok(ok_response(url, "image/png", self.bloom_png.clone()));
        }
        Ok(HttpResponse {
            status: 404,
            headers: Vec::new(),
            body: Vec::new(),
            final_url: url.to_owned(),
        })
    }
}

/// Collects snapshots and messages drained from [`Outbox`] across waits.
#[derive(Default)]
struct Collector {
    sources: Option<SourcesNow>,
    retry: BTreeSet<ItemId>,
    messages: Vec<Message>,
}

impl Collector {
    fn drain(&mut self, outbox: &Outbox) {
        let Updates {
            sources,
            retry,
            messages,
            ..
        } = outbox.take();
        if sources.is_some() {
            self.sources = sources;
        }
        self.retry.extend(retry);
        self.messages.extend(messages);
    }

    fn state_of(&self, id: SourceId) -> Option<SourceState> {
        self.sources
            .as_ref()?
            .sources
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.state)
    }
}

fn wait_until(label: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIMIT;
    while Instant::now() < deadline {
        if cond() {
            return;
        }
        std::thread::sleep(POLL);
    }
    assert!(cond(), "timed out waiting for: {label}");
}

fn write_unique_video(dest: &Path, tag: u8) {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut bytes = fs::read(SAMPLE).unwrap();
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 0x01, tag]);
    fs::write(dest, bytes).unwrap();
}

fn all_cards(db: &Databases, kind: TitleKind) -> Vec<Card> {
    let ids = db
        .titles(&TitleQuery {
            kind: Some(kind),
            ..TitleQuery::default()
        })
        .unwrap();
    db.cards(&ids).unwrap()
}

fn find_source_film(db: &Databases, source: SourceId, title: &str) -> Option<Card> {
    let ids = db
        .titles(&TitleQuery {
            kind: Some(TitleKind::Film),
            ..TitleQuery::default()
        })
        .unwrap();
    db.cards(&ids).unwrap().into_iter().find(|card| {
        card.title == title
            && db
                .item_files(card.id)
                .unwrap()
                .iter()
                .any(|file| file.path.source() == source)
    })
}

fn load_and_wait_poster(
    store: &DiskCache,
    workers: &Arc<Workers>,
    poster_key: &str,
    item: ItemId,
) -> (Artwork<DecodedImage, DecodedImage>, PictureId) {
    let store_for_load = store.clone();
    let workers_for_missing = Arc::clone(workers);
    let mut artwork: Artwork<DecodedImage, DecodedImage> = Artwork::start(
        move |wanted, interrupt| {
            load_picture(
                &store_for_load,
                wanted,
                SystemTime::now(),
                interrupt,
                |pic| Some(pic.clone()),
            )
        },
        || {},
        move |missing| workers_for_missing.picture_missing(missing),
    )
    .unwrap();
    let pic_id = PictureId::new(poster_key.to_owned().into(), SizeBucket::Shelf, 1.0);
    artwork.want(
        1,
        vec![Wanted {
            id: pic_id.clone(),
            item,
        }],
    );
    (artwork, pic_id)
}

fn wait_picture_arrived(
    artwork: &mut Artwork<DecodedImage, DecodedImage>,
    expected: &PictureId,
    label: &str,
) {
    wait_until(label, || {
        let arrived = artwork.before_frame(|staged| staged.into_iter().map(Some).collect(), |_| {});
        arrived.iter().any(|id| id == expected) || artwork.picture(expected).is_some()
    });
}

struct Harness {
    root: tempfile::TempDir,
    data_dir: std::path::PathBuf,
    pictures_dir: std::path::PathBuf,
    source_a: std::path::PathBuf,
    source_b: std::path::PathBuf,
    source_b_away: std::path::PathBuf,
    moved_out: std::path::PathBuf,
    pictures: DiskCache,
    outbox: Arc<Outbox>,
    provider: Arc<ProviderState>,
    db: Arc<Databases>,
    workers: Arc<Workers>,
    question: Arc<QuestionBridge>,
    driver: StartupDriver,
    collector: Collector,
}

impl Harness {
    fn start() -> Self {
        let root = tempfile::tempdir().unwrap();
        let data_dir = root.path().join("data");
        let answers_dir = root.path().join("answers");
        let pictures_dir = root.path().join("pictures");
        let source_a = root.path().join("source_a");
        let source_b = root.path().join("source_b");
        let source_b_away = root.path().join("source_b_away");
        let moved_out = root.path().join("moved_out");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&source_a).unwrap();
        fs::create_dir_all(&source_b).unwrap();
        fs::create_dir_all(&moved_out).unwrap();

        let answers = DiskCache::open(&answers_dir, 16 * 1024 * 1024).unwrap();
        let pictures = DiskCache::open(&pictures_dir, 16 * 1024 * 1024).unwrap();
        let outbox = Arc::new(Outbox::new(|| {}));
        let online = Arc::new(Online::new());
        let provider = Arc::new(ProviderState::new());
        let parts = JobParts {
            probe: Box::new(FfmpegProbe),
            http: Box::new(FakeProviderHttp {
                offline: online.flag(),
                state: Arc::clone(&provider),
                alpha_png: make_png([220, 40, 40, 255]),
                gamma_png: make_png([40, 200, 80, 255]),
                bloom_png: make_png([40, 80, 220, 255]),
            }),
            keys: ApiKeys::with_built_in(Some("test-tmdb-key"), None),
            answers: Some(answers),
            pictures: Some(pictures.clone()),
        };
        let workers = Arc::new(Workers::new(
            Arc::clone(&outbox),
            online,
            data_dir.clone(),
            local_roots(),
            SHORT_TIMES,
            parts,
        ));
        let question = Arc::new(QuestionBridge::new(|_| {}));
        let db_slot: Arc<Mutex<Option<Arc<Databases>>>> = Arc::new(Mutex::new(None));
        let db_for_open = Arc::clone(&db_slot);
        let open_dir = data_dir.clone();
        let workers_open = Arc::clone(&workers);
        let q_open = Arc::clone(&question);
        let mut driver = StartupDriver::start(
            move || {
                let opened = open_databases_in(&open_dir, &mut |q| q_open.ask(q));
                if let Ok(Some(ref opened)) = opened {
                    *db_for_open.lock().unwrap_or_else(PoisonError::into_inner) =
                        Some(Arc::clone(&opened.databases));
                }
                outcome_of(opened, &|databases| workers_open.databases_open(databases))
            },
            |_| {},
            {
                let workers_ff = Arc::clone(&workers);
                move |_| workers_ff.first_frame_drawn(true)
            },
        )
        .unwrap();
        wait_until("databases opened", || {
            db_slot
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .is_some()
        });
        let db = db_slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap();
        driver.signal_first_frame();

        Self {
            root,
            data_dir,
            pictures_dir,
            source_a,
            source_b,
            source_b_away,
            moved_out,
            pictures,
            outbox,
            provider,
            db,
            workers,
            question,
            driver,
            collector: Collector::default(),
        }
    }

    fn shutdown(self) -> (tempfile::TempDir, bool, Ended) {
        let Self {
            root,
            db,
            workers,
            question,
            mut driver,
            ..
        } = self;
        drop(db);
        let (joined, outcome) = end_workers(&workers, &question, &mut driver, |_| true);
        drop(workers);
        let (databases, ended) = settle(joined, outcome);
        let start = Instant::now();
        let clock = move || start.elapsed();
        let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
        close_databases(&mut shutdown, databases);
        let panicked = shutdown.run_through(Stage::End);
        assert!(panicked.is_empty(), "shutdown panicked: {panicked:?}");
        (root, joined, ended.unwrap())
    }

    fn wait_source_state(&mut self, id: SourceId, want: SourceState, label: &str) {
        wait_until(label, || {
            self.collector.drain(&self.outbox);
            self.collector.state_of(id) == Some(want)
        });
    }
}

fn verify_steps_one_to_five(h: &mut Harness) -> (SourceId, SourceId, Card) {
    // 1. Add two sources with equal relative paths; nothing goes out before the notice closes.
    write_unique_video(&h.source_a.join("Films/Alpha (2020).mp4"), 1);
    write_unique_video(&h.source_b.join("Films/Alpha (2020).mp4"), 2);
    h.workers.store().change(Change::AddSource {
        name: "Source A".to_owned(),
        root: h.source_a.to_str().unwrap().to_owned(),
    });
    h.workers.store().change(Change::AddSource {
        name: "Source B".to_owned(),
        root: h.source_b.to_str().unwrap().to_owned(),
    });
    wait_until("both sources stored", || {
        h.db.user().sources().unwrap().len() == 2
    });
    let sources = h.db.user().sources().unwrap();
    let id_a = sources.iter().find(|s| s.name == "Source A").unwrap().id;
    let id_b = sources.iter().find(|s| s.name == "Source B").unwrap().id;
    wait_until("both files fingerprinted before notice", || {
        let a = h.db.files(id_a).unwrap();
        let b = h.db.files(id_b).unwrap();
        a.len() == 1 && b.len() == 1 && a[0].fingerprinted && b[0].fingerprinted
    });
    assert_eq!(
        h.provider.requests.load(Ordering::SeqCst),
        0,
        "no HTTP requests allowed before the notice closes"
    );

    // 2. Close the notice and wait for titles, details, posters in DiskCache, and Artwork load.
    // Both sources share TMDB movie 42, so Koma merges them into one film with two source files.
    h.workers.store().change(Change::NoticeSeen);
    wait_until("Alpha film merged across both sources and enriched", || {
        let films = all_cards(&h.db, TitleKind::Film);
        if films.len() != 1 {
            return false;
        }
        let alpha = &films[0];
        let alpha_files = h.db.item_files(alpha.id).unwrap();
        let sources: BTreeSet<SourceId> = alpha_files.iter().map(|f| f.path.source()).collect();
        alpha.title == "Alpha"
            && alpha.poster.is_some()
            && h.db.item_details(alpha.id).unwrap().is_some()
            && sources.contains(&id_a)
            && sources.contains(&id_b)
    });
    assert!(h.provider.requests.load(Ordering::SeqCst) > 0);
    let alpha_a = find_source_film(&h.db, id_a, "Alpha").unwrap();
    let alpha_poster = alpha_a.poster.clone().unwrap();
    let (mut artwork, pic_id) =
        load_and_wait_poster(&h.pictures, &h.workers, &alpha_poster, alpha_a.id);
    wait_picture_arrived(&mut artwork, &pic_id, "Alpha poster loaded");
    artwork.stop();
    assert!(artwork.join_within(LIMIT));

    // 3. Mark Source A's Alpha as watched.
    let _ = h.db.set_watched(alpha_a.id, true).unwrap();
    assert!(
        h.db.user().item_state(&ItemKey::movie(42)).unwrap().watched,
        "Alpha should be marked watched"
    );

    // 4. Copy a season in and wait for watcher -> settle -> scan -> match -> enrich.
    write_unique_video(
        &h.source_a.join("Shows/Bloom/Season 01/Bloom S01E01.mp4"),
        3,
    );
    wait_until("Bloom show and episode enriched", || {
        let shows = all_cards(&h.db, TitleKind::Show);
        shows.len() == 1
            && shows[0].title == "Bloom"
            && shows[0].poster.is_some()
            && !h.db.episodes(shows[0].id).unwrap().is_empty()
    });

    // 5. Rename Films -> Cinema inside Source A; item and watched mark stay intact.
    fs::rename(h.source_a.join("Films"), h.source_a.join("Cinema")).unwrap();
    wait_until("renamed film appears under Cinema", || {
        let Some(film) = find_source_film(&h.db, id_a, "Alpha") else {
            return false;
        };
        let files = h.db.item_files(film.id).unwrap();
        files
            .iter()
            .any(|f| f.path.path() == "Cinema/Alpha (2020).mp4")
            && film.state.watched
    });
    let alpha_after = find_source_film(&h.db, id_a, "Alpha").unwrap();
    (id_a, id_b, alpha_after)
}

fn verify_steps_six_to_nine(h: &mut Harness, id_a: SourceId, id_b: SourceId, alpha_a: &Card) {
    // 6. Take Source B's root away and bring it back.
    fs::rename(&h.source_b, &h.source_b_away).unwrap();
    h.wait_source_state(id_b, SourceState::Away, "Source B becomes Away");
    fs::rename(&h.source_b_away, &h.source_b).unwrap();
    h.wait_source_state(id_b, SourceState::Connected, "Source B reconnects");

    verify_step_seven(h, id_a, id_b);
    verify_steps_eight_and_nine(h, id_a, alpha_a);
}

fn verify_step_seven(h: &mut Harness, id_a: SourceId, id_b: SourceId) {
    // 7. Add a single-source watched film (Solo), then move both Alpha and Solo out of Source A
    // (keeping Bloom so source stays non-empty). Run a full scan so `listings.started` advances
    // past `gone`, clean up +40 days, verify file row and single-source item row are dropped
    // while watched state stays in user.db, then restore both and confirm watched is preserved.
    let cinema_solo = h.source_a.join("Cinema/Solo (2023).mp4");
    let parked_solo = h.moved_out.join("Solo (2023).mp4");
    write_unique_video(&cinema_solo, 5);
    wait_until("Solo enriched in Source A", || {
        find_source_film(&h.db, id_a, "Solo").is_some_and(|c| c.poster.is_some())
    });
    let solo_card = find_source_film(&h.db, id_a, "Solo").unwrap();
    let _ = h.db.set_watched(solo_card.id, true).unwrap();

    let cinema_alpha = h.source_a.join("Cinema/Alpha (2020).mp4");
    let parked_alpha = h.moved_out.join("Alpha (2020).mp4");
    fs::rename(&cinema_alpha, &parked_alpha).unwrap();
    fs::rename(&cinema_solo, &parked_solo).unwrap();
    wait_until("Alpha and Solo marked missing in Source A", || {
        let files = h.db.files(id_a).unwrap();
        files
            .iter()
            .any(|f| f.path.path() == "Cinema/Alpha (2020).mp4" && f.gone)
            && files
                .iter()
                .any(|f| f.path.path() == "Cinema/Solo (2023).mp4" && f.gone)
    });
    let max_gone: i64 = {
        let conn = rusqlite::Connection::open(h.data_dir.join("library.db")).unwrap();
        conn.query_row(
            "SELECT MAX(gone) FROM files WHERE gone IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    h.workers.scan(None);
    wait_until("full scan advances listings past missing files", || {
        let conn = rusqlite::Connection::open(h.data_dir.join("library.db")).unwrap();
        let min_started: Option<i64> = conn
            .query_row("SELECT MIN(started) FROM listings", [], |r| r.get(0))
            .ok();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM listings", [], |r| r.get(0))
            .unwrap();
        count == 2 && min_started.is_some_and(|s| s >= max_gone)
    });
    let future = SystemTime::now() + Duration::from_hours(40 * 24);
    while h.db.clean_up(future).unwrap() {}
    assert!(
        !h.db
            .files(id_a)
            .unwrap()
            .iter()
            .any(|f| f.path.path() == "Cinema/Alpha (2020).mp4"),
        "clean_up should drop Source A's missing Alpha file row"
    );
    assert!(
        find_source_film(&h.db, id_a, "Solo").is_none(),
        "clean_up should drop single-source Solo's library item row"
    );
    assert!(
        h.db.files(id_b)
            .unwrap()
            .iter()
            .any(|f| f.path.path() == "Films/Alpha (2020).mp4"),
        "Source B's Alpha file row must stay untouched"
    );
    assert!(
        h.db.user().item_state(&ItemKey::movie(42)).unwrap().watched,
        "Alpha watched mark must survive clean_up"
    );
    assert!(
        h.db.user().item_state(&ItemKey::movie(44)).unwrap().watched,
        "Solo watched mark must survive clean_up"
    );
    fs::rename(&parked_alpha, &cinema_alpha).unwrap();
    fs::rename(&parked_solo, &cinema_solo).unwrap();
    wait_until(
        "restored Alpha and Solo re-matched and still watched",
        || {
            find_source_film(&h.db, id_a, "Alpha").is_some_and(|c| c.state.watched)
                && find_source_film(&h.db, id_a, "Solo").is_some_and(|c| c.state.watched)
        },
    );
}

fn verify_steps_eight_and_nine(h: &mut Harness, id_a: SourceId, alpha_a: &Card) {
    // 8. Provider fails (503) -> pause -> restore + refresh_details lifts pause immediately;
    // retry_source clears the failed match job's per-job backoff so Gamma completes at once.
    h.provider.fail_503.store(true, Ordering::SeqCst);
    write_unique_video(&h.source_a.join("Cinema/Gamma (2022).mp4"), 4);
    wait_until("provider saw 503 failure and job backed off", || {
        if !h.provider.saw_503.load(Ordering::SeqCst) {
            return false;
        }
        let conn = rusqlite::Connection::open(h.data_dir.join("library.db")).unwrap();
        let backed_off: i64 = conn
            .query_row("SELECT COUNT(*) FROM jobs WHERE attempts > 0", [], |r| {
                r.get(0)
            })
            .unwrap();
        backed_off > 0
    });
    h.provider.fail_503.store(false, Ordering::SeqCst);
    h.db.retry_source(id_a).unwrap();
    h.workers.refresh_details();
    wait_until("Gamma enriched after refresh lifts pause", || {
        find_source_film(&h.db, id_a, "Gamma").is_some_and(|c| {
            c.poster.is_some()
                && h.db
                    .item_details(c.id)
                    .unwrap()
                    .is_some_and(|d| d.metadata.overview.is_some())
        })
    });

    // 9. Delete a stored poster from pictures DiskCache; Artwork reports missing -> koma-jobs
    // re-fetches -> Updates::retry -> Artwork::retry loads it back.
    let alpha_now = find_source_film(&h.db, id_a, "Alpha").unwrap_or_else(|| alpha_a.clone());
    let poster_key = alpha_now.poster.clone().unwrap();
    let cache_file = h.pictures_dir.join(format!("{poster_key}.cache"));
    assert!(cache_file.exists(), "poster cache file should exist");
    fs::remove_file(&cache_file).unwrap();
    h.collector.drain(&h.outbox);
    h.collector.retry.clear();
    let (mut artwork, pic_id) =
        load_and_wait_poster(&h.pictures, &h.workers, &poster_key, alpha_now.id);
    wait_until("missing poster queued for retry", || {
        h.collector.drain(&h.outbox);
        h.collector.retry.contains(&alpha_now.id)
    });
    assert!(
        cache_file.exists(),
        "poster cache file should be re-fetched"
    );
    artwork.retry(alpha_now.id);
    wait_picture_arrived(&mut artwork, &pic_id, "re-fetched poster loaded");
    artwork.stop();
    assert!(artwork.join_within(LIMIT));
}

#[test]
fn folder_to_pictures_and_back() {
    let mut h = Harness::start();
    let (id_a, id_b, alpha_a) = verify_steps_one_to_five(&mut h);
    verify_steps_six_to_nine(&mut h, id_a, id_b, &alpha_a);

    // 10. Quit during a scan, reopen databases, verify nothing lost and no stuck job.
    let data_dir = h.data_dir.clone();
    h.workers.scan(None);
    let (_root, joined, ended) = h.shutdown();
    assert!(joined, "all writer threads should join cleanly");
    assert_eq!(ended, Ended::Normally);

    let reopened = Databases::open(&data_dir).unwrap();
    assert_eq!(reopened.user().sources().unwrap().len(), 2);
    assert!(
        reopened
            .user()
            .item_state(&ItemKey::movie(42))
            .unwrap()
            .watched
    );
    assert!(
        find_source_film(&reopened, id_a, "Alpha").is_some_and(|c| c.state.watched),
        "Source A Alpha should survive restart with watched mark"
    );
    assert!(find_source_film(&reopened, id_a, "Gamma").is_some());
    assert_eq!(all_cards(&reopened, TitleKind::Show).len(), 1);
    let conn = rusqlite::Connection::open(data_dir.join("library.db")).unwrap();
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok", "library.db integrity after shutdown");
    let delayed: i64 = conn
        .query_row("SELECT COUNT(*) FROM jobs WHERE attempts > 0", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(
        delayed, 0,
        "no job should remain failing/stuck after shutdown"
    );
    reopened.close().unwrap();
}
