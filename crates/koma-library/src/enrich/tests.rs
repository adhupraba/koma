use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use koma_core::fakes::{
    AskedPicture, FakeDetails, FakePictures, FakeSearch, MemorySource, SeenRequest,
};
use koma_core::{
    Credit, CreditRole, Details, DetailsRequest, DetailsSource, FileStat, Interrupt, ItemId,
    ItemKey, ItemKind, ItemMetadata, JobKind, JobStore, JobTarget, KEEP_DETAILS_FOR, MatchItemKind,
    MediaSource, NfoHint, PictureError, PictureStore, SearchError, SearchKind, SourceError,
    SourceId, TmdbId, job_priority,
};

use crate::beside::tests::{Faulty, faulty, source};
use crate::jobs::tests::{InterceptStore, TestDb, ts};
use crate::jobs::{EnrichServices, JobServices, RunPolicy, StepOutcome, run_next_job};

const DAY: Duration = Duration::from_hours(24);
const SECOND: Duration = Duration::from_secs(1);
/// Long after anything a test saves.
const LATER: Duration = Duration::from_hours(1000 * 24);

/// A film with the match `key`, or without one, from the file at `path`. Its job is queued by the database.
fn film(db: &TestDb, path: &str, key: Option<&ItemKey>, by_user: bool) -> ItemId {
    let item = add(db, ItemKind::Film, path);
    db.databases
        .write(ts(1), |batch| match key {
            Some(key) => batch.set_match(item, key, by_user).map(drop),
            None => batch.keep_name(item).map(drop),
        })
        .unwrap();
    item
}

fn matched(db: &TestDb) -> ItemId {
    film(db, "Glass/Glass.mkv", Some(&ItemKey::movie(7)), false)
}

fn add(db: &TestDb, kind: ItemKind, path: &str) -> ItemId {
    let stat = FileStat {
        size: 1,
        modified: ts(1),
    };
    db.databases
        .write(ts(1), |batch| {
            let file = batch.save_file(&db.path(path), stat)?;
            let item = batch.add_item(kind, "Glass", Some(2020))?;
            batch.add_part(item, file, 1)?;
            Ok(item)
        })
        .unwrap()
}

fn show(db: &TestDb) -> ItemId {
    let key = ItemKey::unmatched_show("Bloom", None).unwrap();
    db.databases
        .write(ts(1), |batch| batch.add_show(&key, "Bloom", None))
        .unwrap()
}

fn episode(db: &TestDb, show: ItemId, season: Option<u16>) -> ItemId {
    let kind = ItemKind::Episode {
        show,
        season,
        episode: 1,
    };
    add(db, kind, "Bloom/1.mkv")
}

fn url(name: &str) -> String {
    format!("https://example.test/{name}")
}

fn urls(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| url(name)).collect()
}

/// The key that the fake store gives the picture at an address, to compare with a stored one.
#[allow(clippy::unnecessary_wraps)] // The stored field is an `Option`.
fn key(name: &str) -> Option<String> {
    let picture = FakePictures::new().keep_url(&url(name), &Interrupt::new());
    Some(picture.unwrap().key)
}

#[allow(clippy::unnecessary_wraps)] // The stored field is an `Option`.
fn file_key(bytes: &[u8]) -> Option<String> {
    Some(FakePictures::new().keep_file(bytes).unwrap().key)
}

fn credit(name: &str, role: CreditRole) -> Credit {
    Credit {
        name: name.to_owned(),
        role,
        character: None,
        photo_hash: None,
    }
}

/// What a provider knows about the film.
fn provided() -> Details {
    Details {
        metadata: ItemMetadata {
            title: Some("Glass Harbour".to_owned()),
            overview: Some("Provider text.".to_owned()),
            credits: vec![
                credit("Mara Quill", CreditRole::Director),
                credit("Ulf Reed", CreditRole::Writer),
            ],
            ..ItemMetadata::default()
        },
        posters: urls(&["poster"]),
        backdrops: urls(&["backdrop"]),
        logos: urls(&["logo"]),
        photos: vec![Some(url("photo")), None],
    }
}

/// What the files beside the film say.
fn local() -> Details {
    Details {
        metadata: ItemMetadata {
            title: Some("From the file".to_owned()),
            ..ItemMetadata::default()
        },
        ..Details::default()
    }
}

fn knows() -> FakeDetails {
    FakeDetails::new()
        .with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), provided())
        .with_details(MatchItemKind::Film, None, local())
}

fn offline() -> FakeDetails {
    knows().with_error(SearchError::Unavailable)
}

/// The film's folder with these files beside the video, each with its name as its content.
fn beside(files: &[&str]) -> MemorySource {
    let mut all = vec!["Glass/Glass.mkv".to_owned()];
    all.extend(files.iter().map(|name| format!("Glass/{name}")));
    let paths: Vec<&str> = all.iter().map(String::as_str).collect();
    files.iter().fold(source(&paths), |media, name| {
        media.with_file(&format!("Glass/{name}"), name.as_bytes().to_vec())
    })
}

struct Run<'a> {
    media: Option<&'a dyn MediaSource>,
    details: &'a dyn DetailsSource,
    pictures: &'a dyn PictureStore,
}

impl Run<'_> {
    fn on(
        &self,
        store: &dyn JobStore,
        policy: RunPolicy,
        now: SystemTime,
    ) -> Result<StepOutcome, koma_core::StoreError> {
        let lookup = |_: SourceId| self.media;
        let services = JobServices {
            source: &lookup,
            probe: None,
            search: None,
            enrich: Some(EnrichServices {
                details: self.details,
                pictures: self.pictures,
            }),
        };
        run_next_job(store, &services, policy, now, &Interrupt::new())
    }

    fn at(&self, db: &TestDb, now: SystemTime) -> StepOutcome {
        self.on(&db.databases, RunPolicy::default(), now).unwrap()
    }
}

fn run<'a>(
    media: &'a dyn MediaSource,
    details: &'a dyn DetailsSource,
    pictures: &'a dyn PictureStore,
) -> Run<'a> {
    Run {
        media: Some(media),
        details,
        pictures,
    }
}

fn completed(item: ItemId) -> StepOutcome {
    StepOutcome::Completed(JobTarget::Enrich(item))
}

fn deferred(item: ItemId) -> StepOutcome {
    StepOutcome::Deferred(JobTarget::Enrich(item))
}

fn stored(db: &TestDb, item: ItemId) -> ItemMetadata {
    let details = db.databases.item_details(item).unwrap();
    details.unwrap().metadata
}

fn saved(db: &TestDb, item: ItemId) -> Option<SystemTime> {
    db.databases.details_item(item).unwrap().unwrap().saved
}

/// How often the job of `item` has failed; `None` when it is gone.
fn attempts(db: &TestDb, item: ItemId) -> Option<u32> {
    let job = db
        .databases
        .next_job(ts(1) + LATER, &[JobKind::Enrich], None)
        .unwrap()?;
    assert_eq!(job.target, JobTarget::Enrich(item));
    Some(job.attempts)
}

fn queue(db: &TestDb, item: ItemId) {
    db.databases
        .write(ts(1), |batch| {
            batch.enqueue_job(JobTarget::Enrich(item), job_priority::DETAILS)
        })
        .unwrap();
}

/// Saves the provider's details of the matched film at `at`, with every picture.
fn saved_at(db: &TestDb, item: ItemId, at: SystemTime) {
    let (details, pictures) = (knows(), FakePictures::new());
    let media = beside(&[]);
    assert_eq!(run(&media, &details, &pictures).at(db, at), completed(item));
    queue(db, item);
}

fn asked(pictures: &FakePictures) -> Vec<AskedPicture> {
    pictures.asked()
}

fn url_asked(names: &[&str]) -> Vec<AskedPicture> {
    names
        .iter()
        .map(|name| AskedPicture::Url(url(name)))
        .collect()
}

fn request(id: Option<u64>, chosen: bool, local_only: bool, nfo: Option<&[u8]>) -> SeenRequest {
    SeenRequest {
        kind: MatchItemKind::Film,
        id: id.map(TmdbId::Movie),
        chosen,
        local_only,
        nfo: nfo.map(<[u8]>::to_vec),
    }
}

#[test]
fn a_matched_film_gets_details_and_pictures() {
    let db = TestDb::new();
    let item = matched(&db);
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    let run = run(&media, &details, &pictures);
    assert_eq!(run.at(&db, ts(9)), completed(item));
    assert_eq!(details.requests(), [request(Some(7), false, false, None)]);
    assert_eq!(
        asked(&pictures),
        url_asked(&["poster", "backdrop", "logo", "photo"])
    );
    let poster = FakePictures::new()
        .keep_url(&url("poster"), &Interrupt::new())
        .unwrap();
    let backdrop = FakePictures::new()
        .keep_url(&url("backdrop"), &Interrupt::new())
        .unwrap();
    let mut expected = provided().metadata;
    expected.poster_hash = key("poster");
    expected.backdrop_hash = key("backdrop");
    expected.logo_hash = key("logo");
    expected.blurhash = Some(poster.blurhash);
    expected.wash_rgb = Some(backdrop.wash_rgb);
    expected.credits[0].photo_hash = key("photo");
    expected.year = Some(2020);
    assert_eq!(stored(&db, item), expected);
    assert_eq!(saved(&db, item), Some(ts(9)));
    assert_eq!(attempts(&db, item), None);
}

#[test]
fn a_chosen_match_is_named_as_chosen() {
    let db = TestDb::new();
    let item = film(&db, "Glass/Glass.mkv", Some(&ItemKey::movie(7)), true);
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    assert_eq!(details.requests(), [request(Some(7), true, false, None)]);
}

#[test]
fn a_kept_title_uses_only_its_files() {
    let db = TestDb::new();
    let item = film(&db, "Glass/Glass.mkv", None, true);
    let media = beside(&["Glass.nfo", "poster.jpg"]);
    let (details, pictures) = (offline(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    let nfo: &[u8] = b"Glass.nfo";
    assert_eq!(details.requests(), [request(None, true, false, Some(nfo))]);
    let stored = stored(&db, item);
    assert_eq!(stored.title.as_deref(), Some("From the file"));
    assert_eq!(stored.poster_hash, file_key(b"poster.jpg"));
    assert_eq!(
        asked(&pictures),
        [AskedPicture::File(b"poster.jpg".to_vec())]
    );
}

#[test]
fn a_film_in_review_gets_nothing() {
    // And one that was not looked at yet.
    for review in [true, false] {
        let db = TestDb::new();
        let item = add(&db, ItemKind::Film, "Glass/Glass.mkv");
        if review {
            db.databases
                .write(ts(1), |batch| batch.needs_review(item))
                .unwrap();
        }
        queue(&db, item);
        let media = beside(&["Glass.nfo", "poster.jpg"]);
        let (details, pictures) = (knows(), FakePictures::new());
        assert_eq!(
            run(&media, &details, &pictures).at(&db, ts(9)),
            completed(item)
        );
        assert_eq!(details.requests(), []);
        assert_eq!(asked(&pictures), []);
        assert_eq!(saved(&db, item), None);
    }
}

#[test]
fn a_show_without_a_match_gets_nothing() {
    let db = TestDb::new();
    let item = show(&db);
    queue(&db, item);
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    assert_eq!(details.requests(), []);
}

/// Runs the job of an episode or other video whose files are `Bloom/1.*` and checks that it took them.
fn takes_its_own_files(db: &TestDb, item: ItemId, kind: MatchItemKind) {
    let media = source(&["Bloom/1.mkv", "Bloom/1.nfo", "Bloom/1-thumb.jpg"])
        .with_file("Bloom/1.nfo", b"nfo".to_vec())
        .with_file("Bloom/1-thumb.jpg", b"thumb".to_vec());
    let details = FakeDetails::new().with_details(kind, None, local());
    let pictures = FakePictures::new();
    assert_eq!(
        run(&media, &details, &pictures).at(db, ts(9)),
        completed(item)
    );
    let seen = details.requests();
    assert_eq!((seen[0].kind, seen[0].id), (kind, None));
    assert_eq!(seen[0].nfo.as_deref(), Some(b"nfo".as_slice()));
    let stored = stored(db, item);
    assert_eq!(stored.title.as_deref(), Some("From the file"));
    assert_eq!(stored.backdrop_hash, file_key(b"thumb"));
}

#[test]
fn an_episode_of_a_show_in_review_uses_its_files() {
    let db = TestDb::new();
    let show = show(&db);
    db.databases
        .write(ts(1), |batch| batch.needs_review(show))
        .unwrap();
    let item = episode(&db, show, Some(1));
    let kind = MatchItemKind::Episode {
        show,
        season: Some(1),
        episode: 1,
    };
    takes_its_own_files(&db, item, kind);
}

#[test]
fn an_episode_without_a_season_uses_its_files() {
    let db = TestDb::new();
    let show = show(&db);
    let item = episode(&db, show, None);
    let kind = MatchItemKind::Episode {
        show,
        season: None,
        episode: 1,
    };
    takes_its_own_files(&db, item, kind);
}

#[test]
fn an_other_video_uses_its_nfo() {
    let db = TestDb::new();
    let item = add(&db, ItemKind::Other, "Bloom/1.mkv");
    takes_its_own_files(&db, item, MatchItemKind::Other);
}

#[test]
fn a_still_becomes_the_backdrop() {
    let db = TestDb::new();
    let show = show(&db);
    db.databases
        .write(ts(1), |batch| {
            batch.set_match(show, &ItemKey::show(7), false)
        })
        .unwrap();
    let item = episode(&db, show, Some(1));
    db.databases
        .write(ts(1), |batch| {
            batch.set_match(item, &ItemKey::episode(7, 1, 1), false)
        })
        .unwrap();
    let kind = MatchItemKind::Episode {
        show,
        season: Some(1),
        episode: 1,
    };
    let id = TmdbId::Episode {
        show: 7,
        season: 1,
        episode: 1,
    };
    let still = Details {
        backdrops: urls(&["still"]),
        ..Details::default()
    };
    let details = FakeDetails::new().with_details(kind, Some(id), still);
    let pictures = FakePictures::new();
    let media = source(&["Bloom/1.mkv"]);
    // The show comes first: it was queued first.
    let run = run(&media, &details, &pictures);
    assert_eq!(run.at(&db, ts(9)), completed(show));
    assert_eq!(run.at(&db, ts(9)), completed(item));
    let stored = stored(&db, item);
    assert_eq!(stored.backdrop_hash, key("still"));
    assert_eq!(stored.poster_hash, None);
    let still = FakePictures::new()
        .keep_url(&url("still"), &Interrupt::new())
        .unwrap();
    assert_eq!(stored.blurhash, Some(still.blurhash));
    assert_eq!(stored.wash_rgb, Some(still.wash_rgb));
}

#[test]
fn local_pictures_come_first() {
    let db = TestDb::new();
    let item = matched(&db);
    let media = beside(&["poster.jpg", "fanart.jpg", "logo.png"]);
    let (details, pictures) = (knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    let stored = stored(&db, item);
    assert_eq!(
        [stored.poster_hash, stored.backdrop_hash, stored.logo_hash],
        [
            file_key(b"poster.jpg"),
            file_key(b"fanart.jpg"),
            file_key(b"logo.png")
        ]
    );
    let file = |name: &str| AskedPicture::File(name.as_bytes().to_vec());
    let mut expected = vec![file("poster.jpg"), file("fanart.jpg"), file("logo.png")];
    expected.extend(url_asked(&["photo"]));
    assert_eq!(asked(&pictures), expected);
}

#[test]
fn a_broken_local_picture_falls_back() {
    // Not a picture, listed but not there, and more than the largest that is read.
    let broken = beside(&["poster.jpg"]);
    let unreadable = source(&["Glass/Glass.mkv", "Glass/poster.jpg"]);
    let large = source(&["Glass/Glass.mkv", "Glass/poster.jpg"])
        .with_file("Glass/poster.jpg", vec![0; (32 << 20) + 1]);
    for media in [broken, unreadable, large] {
        let db = TestDb::new();
        let item = matched(&db);
        let pictures = FakePictures::new().with_file_error(b"poster.jpg", PictureError::Unusable);
        let details = knows();
        assert_eq!(
            run(&media, &details, &pictures).at(&db, ts(9)),
            completed(item)
        );
        assert_eq!(stored(&db, item).poster_hash, key("poster"));
    }
    // The largest size is still read.
    let db = TestDb::new();
    let item = matched(&db);
    let bytes = vec![0; 32 << 20];
    let media = source(&["Glass/Glass.mkv", "Glass/poster.jpg"])
        .with_file("Glass/poster.jpg", bytes.clone());
    let (details, pictures) = (knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    assert_eq!(stored(&db, item).poster_hash, file_key(&bytes));
}

#[test]
fn an_unreadable_nfo_or_folder_does_not_stop_the_job() {
    let unreadable_file = source(&["Glass/Glass.mkv", "Glass/Glass.nfo"]);
    let unreadable_folder =
        MemorySource::new().with_dir_error(Some("Glass"), SourceError::PermissionDenied);
    for media in [unreadable_file, unreadable_folder] {
        let db = TestDb::new();
        let item = matched(&db);
        let (details, pictures) = (knows(), FakePictures::new());
        assert_eq!(
            run(&media, &details, &pictures).at(&db, ts(9)),
            completed(item)
        );
        assert_eq!(details.requests(), [request(Some(7), false, false, None)]);
    }
}

#[test]
fn the_fourth_address_is_not_tried() {
    let db = TestDb::new();
    let item = matched(&db);
    let answer = Details {
        posters: urls(&["a", "b", "c", "d"]),
        ..Details::default()
    };
    let details =
        FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
    let pictures = ["a", "b", "c"]
        .iter()
        .fold(FakePictures::new(), |store, name| {
            store.with_url_error(&url(name), PictureError::Unusable)
        });
    let media = beside(&[]);
    // Trying again does not help with a picture that cannot be used.
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    assert_eq!(asked(&pictures), url_asked(&["a", "b", "c"]));
    assert_eq!(stored(&db, item).poster_hash, None);
}

#[test]
fn offline_saves_the_local_part_once() {
    let db = TestDb::new();
    let item = matched(&db);
    let media = beside(&["Glass.nfo"]);
    let (details, pictures) = (offline(), FakePictures::new());
    let run = run(&media, &details, &pictures);
    assert_eq!(run.at(&db, ts(9)), deferred(item));
    let nfo: &[u8] = b"Glass.nfo";
    assert_eq!(
        details.requests(),
        [
            request(Some(7), false, false, Some(nfo)),
            request(Some(7), false, true, Some(nfo)),
        ]
    );
    assert_eq!(stored(&db, item).title.as_deref(), Some("From the file"));
    assert_eq!(saved(&db, item), Some(ts(9)));
    assert_eq!(attempts(&db, item), Some(1));
    // The next try saves nothing and asks for nothing but the provider.
    assert_eq!(run.at(&db, ts(100)), deferred(item));
    assert_eq!(saved(&db, item), Some(ts(9)));
    assert_eq!(details.requests().len(), 3);
    assert_eq!(attempts(&db, item), Some(2));
}

#[test]
fn offline_keeps_good_details() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let before = stored(&db, item);
    let (media, details, pictures) = (beside(&[]), offline(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        deferred(item)
    );
    assert_eq!(stored(&db, item), before);
    assert_eq!(saved(&db, item), Some(ts(9)));
    assert_eq!(asked(&pictures), []);
}

#[test]
fn details_of_180_days_do_not_survive_offline() {
    for (age, kept) in [
        (KEEP_DETAILS_FOR.checked_sub(SECOND).unwrap(), true),
        (KEEP_DETAILS_FOR, false),
    ] {
        let db = TestDb::new();
        let item = matched(&db);
        saved_at(&db, item, ts(9));
        let (media, details, pictures) = (beside(&[]), offline(), FakePictures::new());
        let now = ts(9) + age;
        assert_eq!(
            run(&media, &details, &pictures).at(&db, now),
            deferred(item)
        );
        assert_eq!(stored(&db, item).overview.is_some(), kept);
        assert_eq!(saved(&db, item), Some(if kept { ts(9) } else { now }));
    }
}

#[test]
fn details_from_the_future_are_old() {
    for (ahead, kept) in [(DAY, true), (DAY + SECOND, false)] {
        let db = TestDb::new();
        let item = matched(&db);
        saved_at(&db, item, ts(9) + ahead);
        let (media, details, pictures) = (beside(&[]), offline(), FakePictures::new());
        assert_eq!(
            run(&media, &details, &pictures).at(&db, ts(9)),
            deferred(item)
        );
        assert_eq!(stored(&db, item).overview.is_some(), kept, "{ahead:?}");
    }
}

#[test]
fn a_missing_picture_is_saved_without_and_tried_again() {
    let db = TestDb::new();
    let item = matched(&db);
    let media = beside(&[]);
    let details = knows();
    let pictures = FakePictures::new().with_url_error(&url("poster"), PictureError::Unavailable);
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        deferred(item)
    );
    let first = stored(&db, item);
    assert_eq!(first.poster_hash, None);
    assert_eq!(first.backdrop_hash, key("backdrop"));
    assert_eq!(saved(&db, item), Some(ts(9)));
    assert_eq!(attempts(&db, item), Some(1));
    let pictures = FakePictures::new();
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        completed(item)
    );
    assert_eq!(stored(&db, item).poster_hash, key("poster"));
    assert_eq!(saved(&db, item), Some(ts(100)));
}

#[test]
fn a_photo_that_is_missing_is_tried_again_too() {
    let db = TestDb::new();
    let item = matched(&db);
    let (media, details) = (beside(&[]), knows());
    let pictures = FakePictures::new().with_url_error(&url("photo"), PictureError::Unavailable);
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        deferred(item)
    );
    assert_eq!(stored(&db, item).credits[0].photo_hash, None);
}

#[test]
fn a_local_picture_that_cannot_be_stored_is_tried_again() {
    let db = TestDb::new();
    let item = matched(&db);
    let media = beside(&["clearlogo.png"]);
    let answer = Details::default();
    let details =
        FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
    let pictures = FakePictures::new().with_file_error(b"clearlogo.png", PictureError::Unavailable);
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        deferred(item)
    );
}

/// Makes the job of the item one that has failed `times` times.
fn failed(db: &TestDb, times: u32) {
    for _ in 0..times {
        let job = db
            .databases
            .next_job(ts(1) + LATER, &[JobKind::Enrich], None)
            .unwrap()
            .unwrap();
        db.databases
            .write(ts(1), |batch| batch.fail_job(job.id, ts(1)))
            .unwrap();
    }
}

#[test]
fn after_eight_tries_a_title_stays_without_the_picture() {
    for (before, outcome) in [(7, deferred as fn(ItemId) -> StepOutcome), (8, completed)] {
        let db = TestDb::new();
        let item = matched(&db);
        saved_at(&db, item, ts(9));
        failed(&db, before);
        let (media, details) = (beside(&[]), knows());
        let pictures =
            FakePictures::new().with_url_error(&url("poster"), PictureError::Unavailable);
        assert_eq!(
            run(&media, &details, &pictures).at(&db, ts(100)),
            outcome(item)
        );
        // The seventh time the old details stay; the eighth time the title is saved without its poster.
        assert_eq!(stored(&db, item).poster_hash.is_some(), before == 7);
    }
}

#[test]
fn a_refresh_keeps_the_old_picture_until_then() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let before = stored(&db, item);
    let (media, details) = (beside(&[]), knows());
    let pictures = FakePictures::new().with_url_error(&url("poster"), PictureError::Unavailable);
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        deferred(item)
    );
    assert_eq!(stored(&db, item), before);
    assert_eq!(saved(&db, item), Some(ts(9)));
    assert_eq!(attempts(&db, item), Some(1));
}

#[test]
fn the_other_host_is_asked_when_one_is_silent() {
    let db = TestDb::new();
    let item = matched(&db);
    let answer = Details {
        posters: urls(&["silent", "other"]),
        ..Details::default()
    };
    let details =
        FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
    let pictures = FakePictures::new().with_url_error(&url("silent"), PictureError::Unavailable);
    let media = beside(&[]);
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    assert_eq!(stored(&db, item).poster_hash, key("other"));
}

/// Does something to the library while the provider is asked.
struct Meanwhile<'a> {
    inner: FakeDetails,
    change: Mutex<Option<Box<dyn FnOnce() + Send + 'a>>>,
}

impl DetailsSource for Meanwhile<'_> {
    fn hint(
        &self,
        nfo: &[u8],
        kind: SearchKind,
        interrupt: &Interrupt,
    ) -> Result<NfoHint, SearchError> {
        self.inner.hint(nfo, kind, interrupt)
    }

    fn details(
        &self,
        request: &DetailsRequest<'_>,
        interrupt: &Interrupt,
    ) -> Result<Details, SearchError> {
        if let Some(change) = self.change.lock().unwrap().take() {
            change();
        }
        self.inner.details(request, interrupt)
    }
}

#[test]
fn a_match_that_changed_meanwhile_is_not_overwritten() {
    let db = TestDb::new();
    let item = matched(&db);
    let other = Details {
        metadata: ItemMetadata {
            title: Some("Another".to_owned()),
            ..ItemMetadata::default()
        },
        ..Details::default()
    };
    let details = Meanwhile {
        inner: knows().with_details(MatchItemKind::Film, Some(TmdbId::Movie(8)), other),
        change: Mutex::new(Some(Box::new(|| {
            db.databases
                .write(ts(5), |batch| {
                    batch.set_match(item, &ItemKey::movie(8), true)
                })
                .unwrap();
        }))),
    };
    let (media, pictures) = (beside(&[]), FakePictures::new());
    let run = run(&media, &details, &pictures);
    assert_eq!(run.at(&db, ts(9)), deferred(item));
    assert_eq!(saved(&db, item), None);
    assert_eq!(stored(&db, item).overview, None);
    assert_eq!(attempts(&db, item), Some(0));
    assert_eq!(run.at(&db, ts(9)), completed(item));
    assert_eq!(stored(&db, item).title.as_deref(), Some("Another"));
}

#[test]
fn a_match_made_while_a_title_in_review_is_read_keeps_its_job() {
    let db = TestDb::new();
    let item = add(&db, ItemKind::Film, "Glass/Glass.mkv");
    db.databases
        .write(ts(1), |batch| batch.needs_review(item))
        .unwrap();
    queue(&db, item);
    let store = InterceptStore::new(&db.databases).after_details_item(|| {
        db.databases
            .write(ts(5), |batch| {
                batch.set_match(item, &ItemKey::movie(7), true)
            })
            .unwrap();
    });
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    let run = run(&media, &details, &pictures);
    let outcome = run.on(&store, RunPolicy::default(), ts(9));
    assert_eq!(outcome, Ok(deferred(item)));
    assert_eq!(run.at(&db, ts(9)), completed(item));
    assert_eq!(saved(&db, item), Some(ts(9)));
}

#[test]
fn a_failure_for_the_old_match_does_not_hold_up_the_new_one() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    failed(&db, 3);
    let details = Meanwhile {
        inner: offline(),
        change: Mutex::new(Some(Box::new(|| {
            db.databases
                .write(ts(5), |batch| {
                    batch.set_match(item, &ItemKey::movie(8), true)
                })
                .unwrap();
        }))),
    };
    let (media, pictures) = (beside(&[]), FakePictures::new());
    let run = run(&media, &details, &pictures);
    assert_eq!(run.at(&db, ts(100)), deferred(item));
    assert_eq!(attempts(&db, item), Some(0));
}

#[test]
fn an_item_that_went_away_meanwhile() {
    let db = TestDb::new();
    queue(&db, ItemId(999));
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    let outcome = run(&media, &details, &pictures).at(&db, ts(9));
    assert_eq!(outcome, completed(ItemId(999)));
    assert_eq!(attempts(&db, ItemId(999)), None);
}

#[test]
fn a_source_that_is_away_defers() {
    let empty = MemorySource::new().with_dir(None, Vec::new());
    for media in [None, Some(&empty as &dyn MediaSource)] {
        for key in [Some(&ItemKey::movie(7)), None] {
            let db = TestDb::new();
            let item = film(&db, "Glass/Glass.mkv", key, true);
            let (details, pictures) = (knows(), FakePictures::new());
            let run = Run {
                media,
                details: &details,
                pictures: &pictures,
            };
            assert_eq!(run.at(&db, ts(9)), deferred(item));
            assert_eq!(details.requests(), []);
            assert_eq!(saved(&db, item), None);
            assert_eq!(attempts(&db, item), Some(1));
        }
    }
}

#[test]
fn after_180_days_a_matched_title_goes_on_without_its_source() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let (details, pictures) = (knows(), FakePictures::new());
    let run = Run {
        media: None,
        details: &details,
        pictures: &pictures,
    };
    assert_eq!(
        run.at(&db, ts(9) + KEEP_DETAILS_FOR.checked_sub(SECOND).unwrap()),
        deferred(item)
    );
    assert_eq!(saved(&db, item), Some(ts(9)));
    assert_eq!(details.requests(), []);
    let now = ts(9) + KEEP_DETAILS_FOR + DAY;
    assert_eq!(run.at(&db, now), deferred(item));
    assert_eq!(details.requests(), [request(Some(7), false, false, None)]);
    assert_eq!(saved(&db, item), Some(now));
    assert_eq!(stored(&db, item).poster_hash, key("poster"));
    assert!(attempts(&db, item).is_some());
}

/// Gives the text of the NFO file as the overview, as far as there is one.
struct Echo;

impl DetailsSource for Echo {
    fn hint(&self, _: &[u8], _: SearchKind, _: &Interrupt) -> Result<NfoHint, SearchError> {
        Ok(NfoHint::default())
    }

    fn details(&self, request: &DetailsRequest<'_>, _: &Interrupt) -> Result<Details, SearchError> {
        let text = request.nfo.map(String::from_utf8_lossy);
        let mut details = provided();
        if let Some(text) = text {
            details.metadata.overview = Some(text.into_owned());
        }
        Ok(details)
    }
}

#[test]
fn when_the_drive_is_back_its_details_return() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let pictures = FakePictures::new();
    let away = Run {
        media: None,
        details: &Echo,
        pictures: &pictures,
    };
    let now = ts(9) + KEEP_DETAILS_FOR;
    assert_eq!(away.at(&db, now), deferred(item));
    assert_eq!(
        stored(&db, item).overview.as_deref(),
        Some("Provider text.")
    );
    let media = beside(&["Glass.nfo", "poster.jpg"]);
    let back = run(&media, &Echo, &pictures);
    assert_eq!(back.at(&db, now + DAY), completed(item));
    let stored = stored(&db, item);
    assert_eq!(stored.overview.as_deref(), Some("Glass.nfo"));
    assert_eq!(stored.poster_hash, file_key(b"poster.jpg"));
}

#[test]
fn a_kept_title_waits_for_its_source_for_ever() {
    let db = TestDb::new();
    let item = film(&db, "Glass/Glass.mkv", None, true);
    let media = beside(&["poster.jpg"]);
    let (details, pictures) = (knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    let before = stored(&db, item);
    queue(&db, item);
    let away = Run {
        media: None,
        details: &details,
        pictures: &pictures,
    };
    assert_eq!(away.at(&db, ts(9) + 200 * DAY), deferred(item));
    assert_eq!(stored(&db, item), before);
    assert_eq!(before.poster_hash, file_key(b"poster.jpg"));
}

#[test]
fn a_source_that_goes_away_while_a_picture_is_read() {
    let media = Faulty {
        read: Some(SourceError::Unavailable),
        ..faulty(source(&["Glass/Glass.mkv", "Glass/poster.jpg"]))
    };
    // Nothing is saved yet, or what is saved is still good: wait.
    let db = TestDb::new();
    let item = matched(&db);
    let (details, pictures) = (knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        deferred(item)
    );
    assert_eq!(saved(&db, item), None);
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        deferred(item)
    );
    assert_eq!(saved(&db, item), Some(ts(9)));
    // Old details go anyway, and the job stays.
    let now = ts(9) + KEEP_DETAILS_FOR;
    assert_eq!(
        run(&media, &details, &pictures).at(&db, now),
        deferred(item)
    );
    assert_eq!(saved(&db, item), Some(now));
    assert_eq!(stored(&db, item).poster_hash, key("poster"));
}

#[test]
fn an_nfo_with_only_an_imdb_id_does_not_undo_fix_match() {
    // The source of details leaves such a file out. It needs the match, the choice and the file, also offline.
    for details in [knows(), offline()] {
        let db = TestDb::new();
        let item = film(&db, "Glass/Glass.mkv", Some(&ItemKey::movie(7)), true);
        let media = beside(&["Glass.nfo"]);
        let pictures = FakePictures::new();
        run(&media, &details, &pictures).at(&db, ts(9));
        let nfo: &[u8] = b"Glass.nfo";
        let seen = details.requests();
        for (number, seen) in seen.iter().enumerate() {
            assert_eq!(*seen, request(Some(7), true, number > 0, Some(nfo)));
        }
        assert!(saved(&db, item).is_some());
    }
}

#[test]
fn nothing_is_fetched_while_a_video_plays() {
    let db = TestDb::new();
    let item = matched(&db);
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    let run = run(&media, &details, &pictures);
    let playing = RunPolicy {
        playing_item: Some(ItemId(999)),
    };
    let outcome = run.on(&db.databases, playing, ts(9));
    assert_eq!(outcome, Ok(StepOutcome::Idle));
    assert_eq!(details.requests(), []);
    assert_eq!(attempts(&db, item), Some(0));
    // Nor when a store gives the job anyway, or without the services.
    let job = db
        .databases
        .next_job(ts(9), &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    let lookup = |_: SourceId| Some(&media as &dyn MediaSource);
    let search = FakeSearch::new();
    let services = |enrich| JobServices {
        source: &lookup,
        probe: None,
        search: Some(&search),
        enrich,
    };
    let interrupt = Interrupt::new();
    let all = services(Some(EnrichServices {
        details: &details,
        pictures: &pictures,
    }));
    for (services, policy) in [(all, playing), (services(None), RunPolicy::default())] {
        let misbehaving = InterceptStore::new(&db.databases).with_next_job(job);
        let outcome = run_next_job(&misbehaving, &services, policy, ts(9), &interrupt);
        assert_eq!(outcome, Ok(StepOutcome::Idle));
    }
    assert_eq!(details.requests(), []);
    assert_eq!(attempts(&db, item), Some(0));
}

#[test]
fn a_waiting_picture_job_does_not_hold_up_others_while_a_video_plays() {
    let db = TestDb::new();
    let item = matched(&db);
    db.databases
        .write(ts(1), |batch| {
            batch.enqueue_job(JobTarget::Enrich(item), job_priority::VISIBLE)?;
            batch.enqueue_job(JobTarget::Match(item), job_priority::NORMAL)
        })
        .unwrap();
    let lookup = |_: SourceId| None;
    let (details, pictures, search) = (knows(), FakePictures::new(), FakeSearch::new());
    let services = JobServices {
        source: &lookup,
        probe: None,
        search: Some(&search),
        enrich: Some(EnrichServices {
            details: &details,
            pictures: &pictures,
        }),
    };
    let playing = RunPolicy {
        playing_item: Some(ItemId(999)),
    };
    let outcome = run_next_job(&db.databases, &services, playing, ts(9), &Interrupt::new());
    assert_eq!(outcome, Ok(StepOutcome::Completed(JobTarget::Match(item))));
}

#[test]
fn a_job_that_comes_back_waits_longer_each_time() {
    let db = TestDb::new();
    let item = matched(&db);
    let (media, details, pictures) = (beside(&[]), offline(), FakePictures::new());
    let run = run(&media, &details, &pictures);
    let ready = |now| {
        let job = db.databases.next_job(now, &[JobKind::Enrich], None);
        job.unwrap().is_some()
    };
    // Saved and failed, then not saved and failed.
    for (at, wait) in [(ts(100), 5), (ts(200), 10)] {
        assert_eq!(run.at(&db, at), deferred(item));
        assert!(!ready(at + Duration::from_secs(wait - 1)));
        assert!(ready(at + Duration::from_secs(wait)));
    }
}

/// Answers the request without a provider as interrupted.
struct StopsLocally;

impl DetailsSource for StopsLocally {
    fn hint(&self, _: &[u8], _: SearchKind, _: &Interrupt) -> Result<NfoHint, SearchError> {
        Ok(NfoHint::default())
    }

    fn details(&self, request: &DetailsRequest<'_>, _: &Interrupt) -> Result<Details, SearchError> {
        Err(if request.local_only {
            SearchError::Interrupted
        } else {
            SearchError::Unavailable
        })
    }
}

#[test]
fn an_interrupt_in_each_step_leaves_the_job_ready() {
    let listing = Faulty {
        list: Some(SourceError::Interrupted),
        ..faulty(beside(&[]))
    };
    let nfo = Faulty {
        read: Some(SourceError::Interrupted),
        ..faulty(source(&["Glass/Glass.mkv", "Glass/Glass.nfo"]))
    };
    let picture = Faulty {
        read: Some(SourceError::Interrupted),
        ..faulty(source(&["Glass/Glass.mkv", "Glass/poster.jpg"]))
    };
    let plain = beside(&[]);
    let with_poster = beside(&["poster.jpg"]);
    let stopped = || knows().with_error(SearchError::Interrupted);
    let store = FakePictures::new;
    let url_stopped =
        |name| FakePictures::new().with_url_error(&url(name), PictureError::Interrupted);
    let file_stopped =
        FakePictures::new().with_file_error(b"poster.jpg", PictureError::Interrupted);
    let (stopped, known) = (stopped(), knows());
    let steps: [(&dyn MediaSource, &dyn DetailsSource, FakePictures); 8] = [
        (&listing, &known, store()),
        (&nfo, &known, store()),
        (&plain, &stopped, store()),
        (&plain, &StopsLocally, store()),
        (&picture, &known, store()),
        (&with_poster, &known, file_stopped),
        (&plain, &known, url_stopped("poster")),
        (&plain, &known, url_stopped("photo")),
    ];
    for (number, (media, details, pictures)) in steps.into_iter().enumerate() {
        let db = TestDb::new();
        let item = matched(&db);
        let outcome = run(media, details, &pictures).at(&db, ts(9));
        let interrupted = StepOutcome::Interrupted(JobTarget::Enrich(item));
        assert_eq!(outcome, interrupted, "step {number}");
        assert_eq!(attempts(&db, item), Some(0));
        assert_eq!(saved(&db, item), None);
    }
}

#[test]
fn placeholder_and_colour_fall_back() {
    let picture = |name: &str| {
        FakePictures::new()
            .keep_url(&url(name), &Interrupt::new())
            .unwrap()
    };
    let posters = Details {
        posters: urls(&["poster"]),
        ..Details::default()
    };
    let backdrops = Details {
        backdrops: urls(&["backdrop"]),
        ..Details::default()
    };
    for (answer, name) in [(posters, "poster"), (backdrops, "backdrop")] {
        let db = TestDb::new();
        let item = matched(&db);
        let details =
            FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
        let (media, pictures) = (beside(&[]), FakePictures::new());
        assert_eq!(
            run(&media, &details, &pictures).at(&db, ts(9)),
            completed(item)
        );
        let stored = stored(&db, item);
        assert_eq!(stored.blurhash, Some(picture(name).blurhash));
        assert_eq!(stored.wash_rgb, Some(picture(name).wash_rgb));
    }
}

#[test]
fn every_store_call_of_an_enrichment_can_fail() {
    // With a folder that has to be asked about, saved and completed, saved and failed, and for items that get nothing.
    let media = beside(&["movie.nfo"]);
    let film: fn(&TestDb) = |db| {
        matched(db);
    };
    let review: fn(&TestDb) = |db| {
        let item = add(db, ItemKind::Film, "Glass/Glass.mkv");
        queue(db, item);
    };
    let gone: fn(&TestDb) = |db| queue(db, ItemId(999));
    let cases = [
        (film, knows(), 5),
        (film, offline(), 5),
        (review, knows(), 3),
        (gone, knows(), 3),
    ];
    for (setup, details, calls) in cases {
        let pictures = FakePictures::new();
        let mut failures = 0;
        for call in 1.. {
            let db = TestDb::new();
            setup(&db);
            let store = InterceptStore::new(&db.databases);
            store.fail_on_call(call);
            let outcome = run(&media, &details, &pictures).on(&store, RunPolicy::default(), ts(9));
            if outcome.is_ok() {
                break;
            }
            failures = call;
        }
        assert!(failures >= calls, "{failures} of {calls}");
    }
}
