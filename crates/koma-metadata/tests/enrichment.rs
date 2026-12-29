//! The whole way of a library: scanned, matched and given its details and pictures, with the real databases, providers
//! and picture store. Only the network is a fake, and in the first test the media source.
// The helpers of a test may panic as its functions do; clippy.toml allows that only inside them.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

use koma_artwork::{Pictures, STORE_BYTES};
use koma_core::fakes::MemorySource;
use koma_core::{
    Card, Entry, EntryKind, FileStat, Interrupt, ItemId, ItemKey, ItemMetadata, ItemState,
    JobStore, JobTarget, MediaSource, SourceId, TitleQuery, job_priority,
};
use koma_db::Databases;
use koma_library::jobs::{EnrichServices, JobServices, RunPolicy, RunReport, run_ready_jobs};
use koma_library::scan::scan_source;
use koma_metadata::{ApiKeys, Catalogue, FanartClient, TmdbClient};
use koma_net::fake::FakeHttpClient;
use koma_net::{DiskCache, HttpClient, HttpRequest, HttpResponse, NetError};
use koma_sources::LocalSource;
use tempfile::TempDir;

/// A picture of 4 by 6 pixels, which every picture address gives.
const PICTURE: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x06, 0x08, 0x02, 0x00, 0x00, 0x00, 0x6b, 0x5b, 0xa8,
    0x22, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x88, 0x92, 0x93, 0x83,
    0x23, 0x06, 0x4a, 0x39, 0x00, 0x2a, 0x7c, 0x0e, 0x11, 0x1e, 0xe9, 0x12, 0x56, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
/// Another one, which lies beside a film.
const POSTER_FILE: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x06, 0x08, 0x02, 0x00, 0x00, 0x00, 0x6b, 0x5b, 0xa8,
    0x22, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x90, 0x93, 0x8b, 0x82,
    0x23, 0x06, 0x4a, 0x39, 0x00, 0x1f, 0x3c, 0x0e, 0x11, 0x27, 0xd0, 0xe0, 0x6d, 0x00, 0x00, 0x00,
    0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const NFO: &str =
    r#"<movie><title>Glass Harbour</title><uniqueid type="tmdb">7</uniqueid></movie>"#;

/// Answers each address with what belongs to it, whatever the order, and remembers what was asked.
#[derive(Default)]
struct Providers(FakeHttpClient);

impl Providers {
    /// The addresses that were asked, without their parameters, in alphabetical order.
    fn asked(&self) -> Vec<String> {
        let requests = self.0.requests().into_iter();
        let mut asked: Vec<String> = requests.map(|request| address(&request.url)).collect();
        asked.sort();
        asked
    }
}

fn address(url: &str) -> String {
    url.split('?').next().unwrap().replace("https://", "")
}

impl HttpClient for Providers {
    fn send(&self, request: &HttpRequest, interrupt: &Interrupt) -> Result<HttpResponse, NetError> {
        let url = request.url.as_str();
        let (status, body) = answer(url);
        self.0.push(Ok(HttpResponse {
            status,
            headers: Vec::new(),
            body,
            final_url: url.to_owned(),
        }));
        self.0.send(request, interrupt)
    }
}

fn answer(url: &str) -> (u16, Vec<u8>) {
    let address = address(url);
    if address.starts_with("image.tmdb.org/") || address.starts_with("assets.fanart.tv/") {
        return (200, PICTURE.to_vec());
    }
    let body = match address.as_str() {
        "api.themoviedb.org/3/movie/7" => film(7, "Glass Harbour", "2019-03-01"),
        "api.themoviedb.org/3/movie/8" => film(8, "Paper Lanterns", "2021-05-01"),
        "api.themoviedb.org/3/search/movie" if url.contains("Paper") => {
            r#"{"results": [{"id": 8, "title": "Paper Lanterns", "release_date": "2021-05-01"}]}"#
                .to_owned()
        }
        "api.themoviedb.org/3/search/movie" => r#"{"results": []}"#.to_owned(),
        "api.themoviedb.org/3/search/tv" => {
            r#"{"results": [{"id": 9, "name": "Bloom", "first_air_date": "2020-01-01"}]}"#.to_owned()
        }
        "api.themoviedb.org/3/tv/9" => r#"{"id": 9, "name": "Bloom", "overview": "A garden.",
            "first_air_date": "2020-01-01", "external_ids": {"tvdb_id": 55},
            "genres": [{"name": "Drama"}],
            "credits": {"cast": [{"name": "Ada Fern", "character": "June", "profile_path": "/ada.png"}]},
            "images": {"posters": [{"file_path": "/bloom-poster.png", "iso_639_1": "en"}],
                "backdrops": [{"file_path": "/bloom-back.png", "iso_639_1": "en"}]}}"#
            .to_owned(),
        "api.themoviedb.org/3/tv/9/season/1" => r#"{"episodes": [
            {"id": 92, "season_number": 1, "episode_number": 2, "name": "Rain",
                "overview": "It rains.", "still_path": "/rain.png"},
            {"id": 91, "season_number": 1, "episode_number": 1, "name": "Seeds",
                "overview": "It begins.", "still_path": "/seeds.png"}]}"#
            .to_owned(),
        "webservice.fanart.tv/v3.2/tv/55" => {
            r#"{"hdtvlogo": [{"url": "https://assets.fanart.tv/fanart/bloom-logo.png", "lang": "en"}]}"#
                .to_owned()
        }
        _ => return (404, Vec::new()),
    };
    (200, body.into_bytes())
}

/// What TMDB says of a film. It has no logo, so Fanart.tv is asked for one, and knows none.
fn film(id: u64, title: &str, released: &str) -> String {
    format!(
        r#"{{"id": {id}, "title": "{title}", "release_date": "{released}", "overview": "About {title}.",
        "genres": [{{"name": "Drama"}}],
        "credits": {{"cast": [{{"name": "Ada Fern", "character": "June", "profile_path": "/ada.png"}}],
            "crew": [{{"name": "Milo Stone", "job": "Director", "profile_path": "/milo-{id}.png"}}]}},
        "images": {{"posters": [{{"file_path": "/poster-{id}.png", "iso_639_1": "en"}}],
            "backdrops": [{{"file_path": "/back-{id}.png", "iso_639_1": "en"}}]}}}}"#
    )
}

/// What one program run has: the databases, both caches and the network.
struct Koma {
    databases: Databases,
    json: DiskCache,
    artwork: DiskCache,
    http: Providers,
    source: SourceId,
}

impl Koma {
    fn new(folder: &Path) -> Koma {
        let databases = Databases::open(&folder.join("data")).unwrap();
        let source = databases.user().add_source("Videos", "/videos").unwrap();
        Koma {
            databases,
            json: DiskCache::open(&folder.join("json"), 64 << 20).unwrap(),
            artwork: DiskCache::open(&folder.join("artwork"), STORE_BYTES).unwrap(),
            http: Providers::default(),
            source,
        }
    }

    fn scan(&self, media: &dyn MediaSource) {
        let report = scan_source(
            self.source,
            media,
            &self.databases,
            SystemTime::now(),
            &Interrupt::new(),
        )
        .unwrap();
        assert!(report.complete);
    }

    /// Runs the jobs that are ready `later` from now.
    fn run(&self, media: &dyn MediaSource, later: Duration) -> RunReport {
        let keys = ApiKeys::with_built_in(Some("T"), Some("F"));
        let tmdb = TmdbClient::new(&self.http, keys.clone()).with_cache(&self.json);
        let fanart = FanartClient::new(&self.http, keys).with_cache(&self.json);
        let catalogue = Catalogue::new(&tmdb, &fanart);
        let pictures = Pictures::new(&self.http, &self.artwork);
        let lookup = |_: SourceId| Some(media);
        let services = JobServices {
            source: &lookup,
            probe: None,
            search: Some(&tmdb),
            enrich: Some(EnrichServices {
                details: &catalogue,
                pictures: &pictures,
            }),
        };
        run_ready_jobs(
            &self.databases,
            &services,
            RunPolicy::default(),
            SystemTime::now() + later,
            100,
            &Interrupt::new(),
        )
        .unwrap()
    }

    /// The films and shows by their titles.
    fn titles(&self) -> BTreeMap<String, Card> {
        let ids = self.databases.titles(&TitleQuery::default()).unwrap();
        let cards = self.databases.cards(&ids).unwrap();
        cards
            .into_iter()
            .map(|card| (card.title.clone(), card))
            .collect()
    }

    fn details(&self, item: ItemId) -> ItemMetadata {
        self.databases.item_details(item).unwrap().unwrap().metadata
    }

    fn is_stored(&self, key: &str) -> bool {
        self.artwork.get_named(key, SystemTime::now()).is_some()
    }

    /// Whether the details name pictures, and every one of them is in the store.
    fn has_its_pictures(&self, details: &ItemMetadata) -> bool {
        let own = [
            &details.poster_hash,
            &details.backdrop_hash,
            &details.logo_hash,
        ];
        let photos = details.credits.iter().map(|credit| &credit.photo_hash);
        let keys: Vec<&String> = own.into_iter().chain(photos).flatten().collect();
        !keys.is_empty() && keys.iter().all(|key| self.is_stored(key))
    }
}

/// A source with these files, listed folder by folder. Each video has its own content.
fn memory(files: &[(&str, &[u8])]) -> MemorySource {
    let stat = |size| {
        Some(FileStat {
            size,
            modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        })
    };
    let mut folders: BTreeMap<String, BTreeMap<String, (EntryKind, u64)>> = BTreeMap::new();
    let mut media = MemorySource::new();
    for (path, content) in files {
        media = media.with_file(path, content.to_vec());
        let names: Vec<&str> = path.split('/').collect();
        for depth in 0..names.len() {
            let entry = if depth + 1 == names.len() {
                (EntryKind::File, content.len() as u64)
            } else {
                (EntryKind::Folder, 0)
            };
            let folder = names[..depth].join("/");
            let entries = folders.entry(folder).or_default();
            entries.insert(names[depth].to_owned(), entry);
        }
    }
    folders.into_iter().fold(media, |media, (folder, entries)| {
        let entries = entries
            .into_iter()
            .map(|(name, (kind, size))| (Entry { name, kind }, stat(size)))
            .collect();
        media.with_dir((!folder.is_empty()).then_some(folder.as_str()), entries)
    })
}

/// What a first run asks for: each thing once, so the season once for its two episodes.
fn was_asked_once(asked: &[String]) {
    let api = "api.themoviedb.org/3";
    let images = "image.tmdb.org/t/p";
    let mut expected = vec![
        format!("{api}/movie/7"),
        format!("{api}/movie/8"),
        format!("{api}/search/movie"),
        format!("{api}/search/movie"),
        format!("{api}/search/tv"),
        format!("{api}/tv/9"),
        format!("{api}/tv/9/season/1"),
        "webservice.fanart.tv/v3.2/movies/7".to_owned(),
        "webservice.fanart.tv/v3.2/movies/8".to_owned(),
        "webservice.fanart.tv/v3.2/tv/55".to_owned(),
        "assets.fanart.tv/fanart/bloom-logo.png".to_owned(),
    ];
    // The pictures of TMDB, each in the size that the client chose, and each only once.
    let pictures: Vec<&str> = asked
        .iter()
        .filter(|address| address.starts_with(images))
        .map(|address| address.rsplit('/').next().unwrap())
        .collect();
    let mut names = pictures.clone();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "ada.png",
            "back-7.png",
            "back-8.png",
            "bloom-back.png",
            "bloom-poster.png",
            "milo-7.png",
            "milo-8.png",
            "poster-7.png",
            "rain.png",
            "seeds.png",
        ]
    );
    let others: Vec<String> = asked
        .iter()
        .filter(|address| !address.starts_with(images))
        .cloned()
        .collect();
    expected.sort();
    assert_eq!(others, expected);
}

#[test]
fn a_library_gets_its_details_and_pictures() {
    let folder = TempDir::new().unwrap();
    let koma = Koma::new(folder.path());
    let media = memory(&[
        ("Glass Harbour (2019)/Glass Harbour (2019).mkv", b"glass"),
        ("Glass Harbour (2019)/movie.nfo", NFO.as_bytes()),
        ("Paper Lanterns (2021)/Paper Lanterns (2021).mkv", b"paper"),
        ("Paper Lanterns (2021)/poster.png", POSTER_FILE),
        ("Nothing Here (2001)/Nothing Here (2001).mkv", b"nothing"),
        ("Bloom (2020)/Season 1/Bloom S01E01.mkv", b"seeds"),
        ("Bloom (2020)/Season 1/Bloom S01E02.mkv", b"rain"),
    ]);
    koma.scan(&media);
    let report = koma.run(&media, Duration::ZERO);
    assert_eq!((report.deferred, report.interrupted), (0, false));

    let titles = koma.titles();
    let names: Vec<&str> = titles.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        ["Bloom", "Glass Harbour", "Nothing Here", "Paper Lanterns"]
    );
    for (title, key, year) in [
        ("Bloom", ItemKey::show(9), 2020),
        ("Glass Harbour", ItemKey::movie(7), 2019),
        ("Paper Lanterns", ItemKey::movie(8), 2021),
    ] {
        let card = &titles[title];
        assert_eq!((card.key.as_ref(), card.year), (Some(&key), Some(year)));
        assert_eq!(card.state, ItemState::default());
        assert!(koma.is_stored(card.poster.as_ref().unwrap()), "{title}");
        let details = koma.details(card.id);
        assert!(koma.has_its_pictures(&details), "{title}");
        assert_eq!(details.genres, ["Drama"]);
        assert!(details.blurhash.is_some() && details.wash_rgb.is_some());
        assert!(
            details
                .credits
                .iter()
                .all(|credit| credit.photo_hash.is_some())
        );
        assert_eq!(details.credits[0].character.as_deref(), Some("June"));
    }
    let glass = koma.details(titles["Glass Harbour"].id);
    assert_eq!(glass.overview.as_deref(), Some("About Glass Harbour."));
    assert_eq!(glass.credits[1].name, "Milo Stone");
    let bloom = koma.details(titles["Bloom"].id);
    assert!(bloom.logo_hash.is_some(), "from Fanart.tv");
    // The poster beside the film is the one that is shown.
    let paper = koma.details(titles["Paper Lanterns"].id);
    let stored = koma
        .artwork
        .get_named(paper.poster_hash.as_ref().unwrap(), SystemTime::now());
    assert_eq!(stored.unwrap().body, POSTER_FILE);

    let nothing = &titles["Nothing Here"];
    assert_eq!(nothing.poster, None);
    assert_eq!(koma.details(nothing.id).overview, None);

    let episodes = koma.databases.episodes(titles["Bloom"].id).unwrap();
    let episodes: Vec<(String, Option<String>, bool)> = episodes
        .into_iter()
        .map(|id| {
            let details = koma.details(id);
            let pictures = koma.has_its_pictures(&details);
            (details.title.unwrap(), details.overview, pictures)
        })
        .collect();
    let episode = |title: &str, text: &str| (title.to_owned(), Some(text.to_owned()), true);
    assert_eq!(
        episodes,
        [episode("Seeds", "It begins."), episode("Rain", "It rains.")]
    );

    let asked = koma.http.asked();
    was_asked_once(&asked);
    let again = koma.run(&media, Duration::from_hours(48));
    assert_eq!(again, RunReport::default());
    assert_eq!(koma.http.asked(), asked);
}

#[test]
fn a_folder_that_is_emptied_or_removed_keeps_its_job_waiting() {
    let folder = TempDir::new().unwrap();
    let koma = Koma::new(folder.path());
    let videos = folder.path().join("videos");
    let film = videos.join("Paper Lanterns (2021)");
    let video = film.join("Paper Lanterns (2021).mkv");
    std::fs::create_dir_all(&film).unwrap();
    std::fs::write(&video, b"paper").unwrap();
    let media = LocalSource::new(&videos);
    koma.scan(&media);
    assert_eq!(koma.run(&media, Duration::ZERO).deferred, 0);
    let id = koma.titles()["Paper Lanterns"].id;
    let details = koma.details(id);
    assert!(koma.has_its_pictures(&details));

    koma.databases
        .write_jobs(SystemTime::now(), &mut |batch| {
            batch.enqueue_job(JobTarget::Enrich(id), job_priority::VISIBLE)
        })
        .unwrap();
    let asked = koma.http.asked();
    let waits = RunReport {
        deferred: 1,
        ..RunReport::default()
    };
    // Emptied, as the folder of a share that is not mounted is; then removed. An hour is the longest wait of a job.
    std::fs::remove_file(&video).unwrap();
    assert_eq!(koma.run(&media, Duration::ZERO), waits);
    std::fs::remove_dir(&film).unwrap();
    assert_eq!(koma.run(&media, Duration::from_hours(2)), waits);
    assert_eq!(koma.details(id), details);
    assert_eq!(koma.http.asked(), asked);
}
