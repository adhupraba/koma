use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use koma_core::fakes::{
    AskedPicture, FakeDetails, FakePictures, FakeSearch, MemorySource, SeenRequest,
};
use koma_core::{
    Credit, CreditRole, Details, DetailsRequest, DetailsSource, FileStat, Interrupt, ItemId,
    ItemKey, ItemKind, ItemMetadata, JobKind, JobStore, JobTarget, KEEP_DETAILS_FOR, MatchItemKind,
    MediaSource, NfoHint, PictureError, PictureStore, Saved, SearchError, SearchKind, SourceError,
    SourceId, TmdbId, job_priority,
};

use crate::beside::tests::{Faulty, faulty, source};
use crate::jobs::tests::{InterceptStore, TestDb, ts};
use crate::jobs::{EnrichServices, JobServices, StepOutcome, run_next_job};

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
        run_next_job(store, &services, now, &Interrupt::new())
    }

    fn at(&self, db: &TestDb, now: SystemTime) -> StepOutcome {
        self.on(&db.databases, now).unwrap()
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

fn saved(db: &TestDb, item: ItemId) -> Saved {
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
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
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
    assert_eq!(saved(&db, item), Saved::Files);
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
        assert_eq!(saved(&db, item), Saved::Never);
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
    assert_eq!(saved(&db, item), Saved::Files);
    assert_eq!(attempts(&db, item), Some(1));
    // The next try saves nothing and asks for nothing but the provider.
    assert_eq!(run.at(&db, ts(400)), deferred(item));
    assert_eq!(saved(&db, item), Saved::Files);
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
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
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
        let expected = if kept {
            Saved::Provider(ts(9))
        } else {
            Saved::Files
        };
        assert_eq!(saved(&db, item), expected);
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
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
    assert_eq!(attempts(&db, item), Some(1));
    let pictures = FakePictures::new();
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        completed(item)
    );
    assert_eq!(stored(&db, item).poster_hash, key("poster"));
    assert_eq!(saved(&db, item), Saved::Provider(ts(100)));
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
            .write(ts(1), |batch| batch.fail_job(job.id, job.attempts, ts(1)))
            .unwrap();
    }
}

/// Makes the job of the item one that has come back `times` times for a picture.
fn missed(db: &TestDb, times: u32) {
    let job = db
        .databases
        .next_job(ts(1) + LATER, &[JobKind::Enrich], None)
        .unwrap()
        .unwrap();
    db.databases
        .write(ts(1), |batch| {
            (0..times).try_for_each(|_| batch.count_miss(job.id))
        })
        .unwrap();
}

fn misses(db: &TestDb) -> Option<u32> {
    let job = db
        .databases
        .next_job(ts(1) + LATER, &[JobKind::Enrich], None)
        .unwrap()?;
    Some(job.misses)
}

fn no_poster() -> FakePictures {
    FakePictures::new().with_url_error(&url("poster"), PictureError::Unavailable)
}

#[test]
fn after_eight_tries_a_title_stays_without_the_picture() {
    for (before, outcome) in [(7, deferred as fn(ItemId) -> StepOutcome), (8, completed)] {
        let db = TestDb::new();
        let item = matched(&db);
        missed(&db, before);
        let (media, details, pictures) = (beside(&[]), knows(), no_poster());
        assert_eq!(
            run(&media, &details, &pictures).at(&db, ts(100)),
            outcome(item)
        );
        assert_eq!(saved(&db, item), Saved::Provider(ts(100)));
        assert_eq!(misses(&db), (before == 7).then_some(8));
    }
}

#[test]
fn failures_of_the_drive_and_the_provider_use_up_no_tries() {
    let db = TestDb::new();
    let item = matched(&db);
    failed(&db, 9);
    let media = beside(&["poster.jpg"]);
    let file_fails =
        |store: FakePictures| store.with_file_error(b"poster.jpg", PictureError::Unavailable);
    let (details, pictures) = (offline(), file_fails(FakePictures::new()));
    let without_provider = run(&media, &details, &pictures);
    assert_eq!(without_provider.at(&db, ts(100)), deferred(item));
    assert_eq!(misses(&db), Some(0));
    let (details, pictures) = (knows(), file_fails(no_poster()));
    let online = run(&media, &details, &pictures);
    assert_eq!(online.at(&db, ts(100) + DAY), deferred(item));
    assert_eq!(misses(&db), Some(1));
}

#[test]
fn a_refresh_keeps_the_old_picture_and_its_age() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let before = stored(&db, item);
    let (media, details, pictures) = (beside(&[]), knows(), no_poster());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        deferred(item)
    );
    assert_eq!(stored(&db, item), before);
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
    assert_eq!(attempts(&db, item), Some(1));
}

fn picture(name: &str) -> koma_core::Picture {
    let pictures = FakePictures::new();
    pictures.keep_url(&url(name), &Interrupt::new()).unwrap()
}

/// New details of the film, with pictures at new addresses, of which these cannot be had.
fn refreshed(db: &TestDb, item: ItemId, unavailable: &[&str]) -> ItemMetadata {
    let answer = Details {
        posters: urls(&["poster2"]),
        backdrops: urls(&["backdrop2"]),
        logos: urls(&["logo2"]),
        ..provided()
    };
    let details =
        FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
    let pictures = unavailable.iter().fold(FakePictures::new(), |store, name| {
        store.with_url_error(&url(name), PictureError::Unavailable)
    });
    let media = beside(&[]);
    let outcome = run(&media, &details, &pictures).at(db, ts(100));
    assert_eq!(outcome, deferred(item));
    stored(db, item)
}

#[test]
fn a_picture_that_stays_keeps_its_placeholder_and_colour() {
    // With the pictures that stay: the hashes, the placeholder and the colour.
    let cases = [
        (
            &["poster2", "backdrop2", "logo2"][..],
            ["poster", "backdrop", "logo"],
            ("poster", "backdrop"),
        ),
        (
            &["poster2"],
            ["poster", "backdrop2", "logo2"],
            ("poster", "backdrop2"),
        ),
        (
            &["backdrop2"],
            ["poster2", "backdrop", "logo2"],
            ("poster2", "backdrop"),
        ),
        (
            &["logo2"],
            ["poster2", "backdrop2", "logo"],
            ("poster2", "backdrop2"),
        ),
    ];
    for (unavailable, hashes, (placeholder, wash)) in cases {
        let db = TestDb::new();
        let item = matched(&db);
        saved_at(&db, item, ts(9));
        let stored = refreshed(&db, item, unavailable);
        let kept = [stored.poster_hash, stored.backdrop_hash, stored.logo_hash];
        assert_eq!(kept, hashes.map(key), "{unavailable:?}");
        assert_eq!(stored.blurhash, Some(picture(placeholder).blurhash));
        assert_eq!(stored.wash_rgb, Some(picture(wash).wash_rgb));
        assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
    }
}

#[test]
fn a_refresh_without_pictures_leaves_none() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let answer = Details {
        metadata: provided().metadata,
        ..Details::default()
    };
    let details =
        FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
    let (media, pictures) = (beside(&[]), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        completed(item)
    );
    let stored = stored(&db, item);
    assert_eq!((stored.poster_hash, stored.blurhash), (None, None));
    assert_eq!(stored.wash_rgb, None);
}

#[test]
fn a_refresh_that_changes_nothing_still_notes_its_time() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        completed(item)
    );
    assert_eq!(saved(&db, item), Saved::Provider(ts(100)));
}

#[test]
fn a_photo_stays_with_its_name_and_role() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let mut answer = provided();
    answer.metadata.credits = vec![
        credit("Mara Quill", CreditRole::Writer),
        credit("Ulf Reed", CreditRole::Director),
        credit("Mara Quill", CreditRole::Director),
    ];
    answer.photos = vec![Some(url("gone")), Some(url("gone")), Some(url("gone"))];
    let details =
        FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
    let pictures = FakePictures::new().with_url_error(&url("gone"), PictureError::Unavailable);
    let media = beside(&[]);
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        deferred(item)
    );
    let credits = stored(&db, item).credits;
    let photos: Vec<Option<String>> = credits.into_iter().map(|c| c.photo_hash).collect();
    assert_eq!(photos, [None, None, key("photo")]);
    // It counts for the age, like any other picture that stays.
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
}

#[test]
fn details_that_a_provider_confirms_get_its_time() {
    // Saved from the files, or too old: the same texts again still have to be noted.
    for before in [Saved::Files, Saved::Provider(ts(9))] {
        let db = TestDb::new();
        let item = matched(&db);
        let metadata = local().metadata;
        db.databases
            .write(ts(9), |batch| batch.save_details(item, &metadata, before))
            .unwrap();
        let answer = Details {
            posters: urls(&["poster"]),
            ..local()
        };
        let details =
            FakeDetails::new().with_details(MatchItemKind::Film, Some(TmdbId::Movie(7)), answer);
        let (media, pictures) = (beside(&[]), no_poster());
        let now = ts(9) + KEEP_DETAILS_FOR;
        assert_eq!(
            run(&media, &details, &pictures).at(&db, now),
            deferred(item)
        );
        assert_eq!(saved(&db, item), Saved::Provider(now), "{before:?}");
    }
}

/// What the provider does, in the table of what a run keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Says {
    Answers,
    Away,
    No,
}

/// The NFO file gives a tagline and the provider an overview and a poster.
struct Table(Says);

impl DetailsSource for Table {
    fn hint(&self, _: &[u8], _: SearchKind, _: &Interrupt) -> Result<NfoHint, SearchError> {
        Ok(NfoHint::default())
    }

    fn details(&self, request: &DetailsRequest<'_>, _: &Interrupt) -> Result<Details, SearchError> {
        if !request.local_only && self.0 == Says::Away {
            return Err(SearchError::Unavailable);
        }
        let mut answer = Details::default();
        answer.metadata.tagline = request.nfo.map(|_| "file".to_owned());
        if !request.local_only && self.0 == Says::Answers {
            answer.metadata.overview = Some("new".to_owned());
            answer.posters = urls(&["new"]);
        }
        Ok(answer)
    }
}

/// What was saved before a run, in the table.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Before {
    Nothing,
    Empty,
    Files,
    Fresh,
    Old,
    Expired,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Poster {
    Loads,
    Unavailable,
    Refused,
}

/// Overview, tagline and poster.
type Shown = [Option<&'static str>; 3];

fn saved_before(before: Before, now: SystemTime) -> Saved {
    match before {
        Before::Nothing => Saved::Never,
        Before::Empty => Saved::Empty,
        Before::Files => Saved::Files,
        Before::Fresh => Saved::Provider(now - DAY),
        Before::Old => Saved::Provider(now - 160 * DAY),
        Before::Expired => Saved::Provider(now - 200 * DAY),
    }
}

/// What a run leaves: what is shown, what it came from, and whether the job stays.
fn row(
    before: Before,
    says: Says,
    drive: bool,
    poster: Poster,
    now: SystemTime,
) -> (Shown, Saved, bool) {
    use Before::{Empty, Expired, Files, Fresh, Nothing, Old};
    // Saved with nothing in it, there is nothing to show.
    let text = |value| (before != Empty).then_some(value);
    let shown = [text("old"), text("was"), text("old")];
    let kept = (shown, saved_before(before, now), true);
    let provider = Saved::Provider(now);
    let loads = (poster == Poster::Loads).then_some("new");
    if !drive {
        return match (before, says) {
            (Files | Fresh | Old, _) | (Empty, Says::Away) => kept,
            (Nothing, Says::Away) => ([None; 3], Saved::Never, true),
            (Expired, Says::Away) => ([None; 3], Saved::Empty, true),
            (_, Says::No) => ([None; 3], provider, true),
            (_, Says::Answers) => ([Some("new"), None, loads], provider, true),
        };
    }
    match (says, before, poster) {
        (Says::No, ..) => ([None, Some("file"), None], provider, false),
        (Says::Away, Files | Fresh | Old, _) => kept,
        (Says::Away, ..) => ([None, Some("file"), None], Saved::Files, true),
        (Says::Answers, _, Poster::Loads | Poster::Refused) => {
            ([Some("new"), Some("file"), loads], provider, false)
        }
        (Says::Answers, _, Poster::Unavailable) => {
            let old = matches!(before, Files | Fresh | Old).then_some("old");
            // With a picture from before, its age counts.
            let saved = match before {
                Fresh | Old => saved_before(before, now),
                Nothing | Empty | Files | Expired => provider,
            };
            ([Some("new"), Some("file"), old], saved, true)
        }
    }
}

#[test]
fn what_a_run_keeps_and_gets() {
    let now = ts(100) + 300 * DAY;
    let befores = [
        Before::Nothing,
        Before::Empty,
        Before::Files,
        Before::Fresh,
        Before::Old,
        Before::Expired,
    ];
    let mut cases = Vec::new();
    for before in befores {
        for says in [Says::Answers, Says::Away, Says::No] {
            for drive in [true, false] {
                let posters = [Poster::Loads, Poster::Unavailable, Poster::Refused];
                cases.extend(posters.map(|poster| (before, says, drive, poster)));
            }
        }
    }
    let there = beside(&["Glass.nfo"]);
    let away = Faulty {
        list: Some(SourceError::Unavailable),
        ..faulty(beside(&["Glass.nfo"]))
    };
    for case @ (before, says, drive, poster) in cases {
        let db = TestDb::new();
        let item = matched(&db);
        if before != Before::Nothing {
            let mut old = ItemMetadata {
                overview: Some("old".to_owned()),
                tagline: Some("was".to_owned()),
                poster_hash: Some("old".to_owned()),
                ..ItemMetadata::default()
            };
            if before == Before::Empty {
                old = ItemMetadata::default();
            }
            let saved = saved_before(before, now);
            db.databases
                .write(now, |batch| batch.save_details(item, &old, saved))
                .unwrap();
        }
        let failure = match poster {
            Poster::Loads => None,
            Poster::Unavailable => Some(PictureError::Unavailable),
            Poster::Refused => Some(PictureError::Unusable),
        };
        let pictures = failure
            .into_iter()
            .fold(FakePictures::new(), |store, error| {
                store.with_url_error(&url("new"), error)
            });
        let media: &dyn MediaSource = if drive { &there } else { &away };
        let details = Table(says);
        let run = run(media, &details, &pictures);
        let store = InterceptStore::new(&db.databases);
        let outcome = run.on(&store, now).unwrap();
        let (shown, saved_now, stays) = row(before, says, drive, poster, now);
        let expected = if stays {
            deferred(item)
        } else {
            completed(item)
        };
        assert_eq!(outcome, expected, "{case:?}");
        assert_eq!(saved(&db, item), saved_now, "{case:?}");
        let stored = stored(&db, item);
        let poster_hash = shown[2].and_then(|name| match name {
            "new" => key("new"),
            old => Some(old.to_owned()),
        });
        assert_eq!(
            [stored.overview, stored.tagline, stored.poster_hash],
            [
                shown[0].map(str::to_owned),
                shown[1].map(str::to_owned),
                poster_hash
            ],
            "{case:?}"
        );
        // Only a run that got as far as a picture that the provider named counts a try.
        let asked_for_it =
            drive || matches!(before, Before::Nothing | Before::Empty | Before::Expired);
        let tried = says == Says::Answers && poster == Poster::Unavailable && asked_for_it;
        assert_eq!(misses(&db), stays.then_some(u32::from(tried)), "{case:?}");
        // An hour later nothing has changed, so nothing is written again.
        if stays {
            let writes = store.saves.load(Ordering::SeqCst);
            let again = run.on(&store, now + DAY / 24);
            assert_eq!(again, Ok(deferred(item)), "{case:?}");
            assert_eq!(store.saves.load(Ordering::SeqCst), writes, "{case:?}");
        }
    }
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
    assert_eq!(saved(&db, item), Saved::Never);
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
    let outcome = run.on(&store, ts(9));
    assert_eq!(outcome, Ok(deferred(item)));
    assert_eq!(run.at(&db, ts(9)), completed(item));
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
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
            assert_eq!(attempts(&db, item), Some(1));
            // A matched title gets what the provider says; a kept one has only its files.
            if key.is_some() {
                assert_eq!(details.requests(), [request(Some(7), true, false, None)]);
                assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
            } else {
                assert_eq!(details.requests(), []);
                assert_eq!(saved(&db, item), Saved::Never);
            }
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
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
    assert_eq!(details.requests(), []);
    let now = ts(9) + KEEP_DETAILS_FOR + DAY;
    assert_eq!(run.at(&db, now), deferred(item));
    assert_eq!(details.requests(), [request(Some(7), false, false, None)]);
    assert_eq!(saved(&db, item), Saved::Provider(now));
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
fn files_come_back_to_a_title_that_both_outages_emptied() {
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    let (details, pictures) = (Table(Says::Away), FakePictures::new());
    // Drive and provider are away for 180 days: everything goes.
    let away = Run {
        media: None,
        details: &details,
        pictures: &pictures,
    };
    let now = ts(9) + KEEP_DETAILS_FOR;
    assert_eq!(away.at(&db, now), deferred(item));
    assert_eq!(saved(&db, item), Saved::Empty);
    assert_eq!(stored(&db, item).poster_hash, None);
    // The drive is back, the provider is not.
    let media = beside(&["Glass.nfo", "poster.jpg"]);
    let back = run(&media, &details, &pictures);
    assert_eq!(back.at(&db, now + DAY), deferred(item));
    let stored = stored(&db, item);
    assert_eq!(stored.tagline.as_deref(), Some("file"));
    assert_eq!(stored.poster_hash, file_key(b"poster.jpg"));
    assert_eq!(saved(&db, item), Saved::Files);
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
    // Nothing is saved yet: the pictures of the provider will do.
    let db = TestDb::new();
    let item = matched(&db);
    let (details, pictures) = (knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        deferred(item)
    );
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
    assert_eq!(stored(&db, item).poster_hash, key("poster"));
    // What is saved is still good: wait.
    let db = TestDb::new();
    let item = matched(&db);
    saved_at(&db, item, ts(9));
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        deferred(item)
    );
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
    // Old details go anyway, and the job stays.
    let now = ts(9) + KEEP_DETAILS_FOR;
    assert_eq!(
        run(&media, &details, &pictures).at(&db, now),
        deferred(item)
    );
    assert_eq!(saved(&db, item), Saved::Provider(now));
    assert_eq!(stored(&db, item).poster_hash, key("poster"));
}

#[test]
fn a_picture_of_the_user_stays_while_the_drive_is_away() {
    let db = TestDb::new();
    let item = matched(&db);
    let (media, details, pictures) = (beside(&["poster.jpg"]), knows(), FakePictures::new());
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(9)),
        completed(item)
    );
    queue(&db, item);
    let media = Faulty {
        read: Some(SourceError::Unavailable),
        ..faulty(beside(&["poster.jpg"]))
    };
    assert_eq!(
        run(&media, &details, &pictures).at(&db, ts(100)),
        deferred(item)
    );
    assert_eq!(stored(&db, item).poster_hash, file_key(b"poster.jpg"));
    assert_eq!(saved(&db, item), Saved::Provider(ts(9)));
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
        assert_ne!(saved(&db, item), Saved::Never);
    }
}

#[test]
fn nothing_is_fetched_while_a_video_plays() {
    let db = TestDb::new();
    let item = matched(&db);
    let (media, details, pictures) = (beside(&[]), knows(), FakePictures::new());
    let run = run(&media, &details, &pictures);
    db.databases.set_playing(Some(ItemId(999))).unwrap();
    let outcome = run.on(&db.databases, ts(9));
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
    for (services, playing) in [(all, Some(ItemId(999))), (services(None), None)] {
        db.databases.set_playing(playing).unwrap();
        let misbehaving = InterceptStore::new(&db.databases).with_next_job(job);
        let outcome = run_next_job(&misbehaving, &services, ts(9), &interrupt);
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
    db.databases.set_playing(Some(ItemId(999))).unwrap();
    let outcome = run_next_job(&db.databases, &services, ts(9), &Interrupt::new());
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
    // Saved and failed (at least five minutes while the provider is away), then not saved and failed.
    for (at, wait) in [(ts(100), 300), (ts(500), 300)] {
        assert_eq!(run.at(&db, at), deferred(item));
        assert!(!ready(at + Duration::from_secs(wait - 1)));
        assert!(ready(at + Duration::from_secs(wait)));
    }
    // Past five minutes, the exponential delay takes over (attempt 6 -> 320 s).
    failed(&db, 4);
    assert_eq!(run.at(&db, ts(900)), deferred(item));
    assert!(!ready(ts(900) + Duration::from_secs(319)));
    assert!(ready(ts(900) + Duration::from_secs(320)));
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
    let steps: [(&dyn MediaSource, &dyn DetailsSource, FakePictures); 10] = [
        (&listing, &known, store()),
        (&nfo, &known, store()),
        (&plain, &stopped, store()),
        (&plain, &StopsLocally, store()),
        (&picture, &known, store()),
        (&with_poster, &known, file_stopped),
        (&plain, &known, url_stopped("poster")),
        (&plain, &known, url_stopped("backdrop")),
        (&plain, &known, url_stopped("logo")),
        (&plain, &known, url_stopped("photo")),
    ];
    for (number, (media, details, pictures)) in steps.into_iter().enumerate() {
        let db = TestDb::new();
        let item = matched(&db);
        let outcome = run(media, details, &pictures).at(&db, ts(9));
        let interrupted = StepOutcome::Interrupted(JobTarget::Enrich(item));
        assert_eq!(outcome, interrupted, "step {number}");
        assert_eq!(attempts(&db, item), Some(0));
        assert_eq!(saved(&db, item), Saved::Never);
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
    let loads: fn() -> FakePictures = FakePictures::new;
    let cases = [
        (film, knows(), loads, 6),
        (film, knows(), no_poster, 7),
        (film, offline(), loads, 6),
        (review, knows(), loads, 3),
        (gone, knows(), loads, 2),
    ];
    for (setup, details, pictures, calls) in cases {
        let pictures = pictures();
        let mut failures = 0;
        for call in 1.. {
            let db = TestDb::new();
            setup(&db);
            let store = InterceptStore::new(&db.databases);
            store.fail_on_call(call);
            let outcome = run(&media, &details, &pictures).on(&store, ts(9));
            if outcome.is_ok() {
                break;
            }
            failures = call;
        }
        assert!(failures >= calls, "{failures} of {calls}");
    }
}

#[test]
fn an_outage_waits_five_minutes() {
    let media = beside(&[]);
    let pictures = FakePictures::new();
    let outage = knows().with_error(SearchError::Failed("down".to_owned()));

    // Bare item falls back to local details, yet still waits at least five minutes.
    let db = TestDb::new();
    let item = matched(&db);
    assert_eq!(
        run(&media, &outage, &pictures).at(&db, ts(9)),
        deferred(item)
    );
    let job = db
        .databases
        .next_job(
            ts(9) + crate::jobs::PROVIDER_BACKOFF,
            &[JobKind::Enrich],
            None,
        )
        .unwrap()
        .unwrap();
    assert_eq!(job.not_before, ts(9) + crate::jobs::PROVIDER_BACKOFF);
    assert_eq!(
        db.databases.next_job(
            ts(9) + crate::jobs::PROVIDER_BACKOFF - Duration::from_millis(1),
            &[JobKind::Enrich],
            None
        ),
        Ok(None)
    );

    // Matched item with drive away too still waits at least five minutes when the provider is down.
    let db_away = TestDb::new();
    let item_away = matched(&db_away);
    let no_drive = MemorySource::new();
    assert_eq!(
        run(&no_drive, &outage, &pictures).at(&db_away, ts(9)),
        deferred(item_away)
    );
    let away_job = db_away
        .databases
        .next_job(
            ts(9) + crate::jobs::PROVIDER_BACKOFF,
            &[JobKind::Enrich],
            None,
        )
        .unwrap()
        .unwrap();
    assert_eq!(away_job.not_before, ts(9) + crate::jobs::PROVIDER_BACKOFF);

    // Non-bare fresh item returns ProviderAway directly from details() without fallback.
    let db_fresh = TestDb::new();
    let item_fresh = matched(&db_fresh);
    db_fresh
        .databases
        .write(ts(1), |batch| {
            batch.save_details(item_fresh, &ItemMetadata::default(), Saved::Files)
        })
        .unwrap();
    assert_eq!(
        run(&media, &outage, &pictures).at(&db_fresh, ts(9)),
        deferred(item_fresh)
    );
    let fresh_job = db_fresh
        .databases
        .next_job(
            ts(9) + crate::jobs::PROVIDER_BACKOFF,
            &[JobKind::Enrich],
            None,
        )
        .unwrap()
        .unwrap();
    assert_eq!(fresh_job.not_before, ts(9) + crate::jobs::PROVIDER_BACKOFF);

    // Expired provider details fall back to local details and still wait at least five minutes.
    let db_expired = TestDb::new();
    let item_expired = matched(&db_expired);
    db_expired
        .databases
        .write(ts(1), |batch| {
            batch.save_details(
                item_expired,
                &ItemMetadata::default(),
                Saved::Provider(ts(1)),
            )
        })
        .unwrap();
    let expired_at = ts(1) + KEEP_DETAILS_FOR + SECOND;
    assert_eq!(
        run(&media, &outage, &pictures).at(&db_expired, expired_at),
        deferred(item_expired)
    );
    let expired_job = db_expired
        .databases
        .next_job(
            expired_at + crate::jobs::PROVIDER_BACKOFF,
            &[JobKind::Enrich],
            None,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        expired_job.not_before,
        expired_at + crate::jobs::PROVIDER_BACKOFF
    );
}

#[test]
fn a_missing_drive_waits_five_seconds() {
    let db = TestDb::new();
    let item = add(&db, ItemKind::Other, "Glass/Glass.mkv");
    let no_drive = MemorySource::new();
    let pictures = FakePictures::new();
    assert_eq!(
        run(&no_drive, &knows(), &pictures).at(&db, ts(9)),
        deferred(item)
    );
    let job = db
        .databases
        .next_job(
            ts(9) + crate::jobs::INITIAL_BACKOFF,
            &[JobKind::Enrich],
            None,
        )
        .unwrap()
        .unwrap();
    assert_eq!(job.not_before, ts(9) + crate::jobs::INITIAL_BACKOFF);
}

#[test]
fn a_missing_picture_keeps_its_own_wait() {
    let db = TestDb::new();
    let item = matched(&db);
    let media = beside(&[]);
    assert_eq!(
        run(&media, &knows(), &no_poster()).at(&db, ts(9)),
        deferred(item)
    );
    let job = db
        .databases
        .next_job(
            ts(9) + crate::jobs::INITIAL_BACKOFF,
            &[JobKind::Enrich],
            None,
        )
        .unwrap()
        .unwrap();
    assert_eq!(job.not_before, ts(9) + crate::jobs::INITIAL_BACKOFF);
}
