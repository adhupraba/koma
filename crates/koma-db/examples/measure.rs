//! Measures the queries of the screens on a made-up library against the budgets of `docs/testing/performance.md`.
//!
//! `cargo run --release -p koma-db --example measure` writes a library of 10,000 and one of 50,000 films and episodes to a
//! temporary folder, asks every question 200 times, and prints the median, the 95th percentile and the longest time in
//! milliseconds. It then asks the shelf questions again while another thread writes a long batch. Further libraries have
//! half of their files hidden, or every title added at the same time, as after a first scan. At the end it times what the
//! user and the player change on the first two libraries, and what happens to two shows of many episodes that get one
//! match and are cleaned up later. Last it times the choice of the next job in queues of up to 100,000, and a refresh
//! of 50,000 titles; `-- jobs` and `-- refresh` do only that.

// A developer benchmark reports on the terminal.
#![allow(clippy::print_stdout)]
// Its numbers are small.
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use std::error::Error;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use koma_core::{
    Credit, CreditRole, FileId, FileStat, HdrKind, ItemId, ItemKey, ItemKind, ItemMetadata,
    JobKind, MediaTime, ProbeInfo, Progress, SourceId, TitleKind, TitleOrder, TitleQuery, VPath,
};
use koma_db::{Databases, DbError, LibraryBatch};
use rusqlite::Connection;

const RUNS: usize = 200;
/// How many titles a row of Home asks for, and a page of a grid.
const ROW: u32 = 60;
const EPISODES: usize = 24;
/// How many credits a provider gives a title: four of the crew and the rest of the cast.
const CREDITS: usize = 20;
/// How many films with two versions, and how many shows of 300 matched episodes, are taken back.
const FILMS_TAKEN_BACK: usize = 20;
const SHOWS_TAKEN_BACK: usize = 5;
const SHOW_EPISODES: usize = 300;
/// The episodes of each of the two shows that are made one.
const LONG_SHOW: usize = 5_000;
/// Ten batches a day, so that titles are not all equally old: the 500 of one batch share the time they were added.
const BETWEEN_BATCHES: Duration = Duration::from_mins(144);
/// How many genres of a first scan have one film and one show each, those added to the library first.
const RARE: usize = 6;
/// The genres of films as a provider names them.
const GENRES: [&str; 19] = [
    "Action",
    "Adventure",
    "Animation",
    "Comedy",
    "Crime",
    "Documentary",
    "Drama",
    "Family",
    "Fantasy",
    "History",
    "Horror",
    "Music",
    "Mystery",
    "Romance",
    "Science Fiction",
    "TV Movie",
    "Thriller",
    "War",
    "Western",
];
const ORDERS: [TitleOrder; 5] = [
    TitleOrder::Added,
    TitleOrder::Title,
    TitleOrder::Year,
    TitleOrder::Rating,
    TitleOrder::Length,
];
const PROGRESS: [Option<Progress>; 3] =
    [None, Some(Progress::Unwatched), Some(Progress::InProgress)];

const FIRST: [&str; 24] = [
    "Glass",
    "Static",
    "Lantern",
    "Hollow",
    "Silver",
    "Quiet",
    "Broken",
    "Northern",
    "Paper",
    "Velvet",
    "Burning",
    "Distant",
    "Salt",
    "Winter",
    "Copper",
    "Élan",
    "Crimson",
    "Midnight",
    "Ivory",
    "Restless",
    "Forgotten",
    "Electric",
    "Amber",
    "Wandering",
];
const SECOND: [&str; 24] = [
    "Harbour",
    "Bloom",
    "Orchard",
    "Signal",
    "Meridian",
    "Tide",
    "Garden",
    "Parade",
    "Station",
    "Compass",
    "Mirror",
    "Railway",
    "Island",
    "Symphony",
    "Letter",
    "Horizon",
    "Canyon",
    "Market",
    "Lighthouse",
    "Shadow",
    "Carnival",
    "Voyage",
    "Cathedral",
    "Winter",
];

fn main() -> Result<(), Box<dyn Error>> {
    // `-- jobs` measures only the choice of the next job, `-- refresh` only the queueing of all details.
    match std::env::args().nth(1).as_deref() {
        Some("jobs") => return next_jobs(),
        Some("refresh") => return refresh(),
        _ => {}
    }
    for count in [10_000, 50_000] {
        let folder = tempfile::tempdir()?;
        let databases = Databases::open(folder.path())?;
        let started = Instant::now();
        let source = fill(&databases, folder.path(), count, BETWEEN_BATCHES)?;
        println!(
            "\n{count} films and episodes, written in {:.1?}",
            started.elapsed()
        );
        spread_episodes(folder.path())?;
        println!(
            "{:44} {:>7} {:>7} {:>7} {:>7}",
            "ms", "p50", "p95", "longest", "rows"
        );
        questions(&databases, source)?;

        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            let writer = scope.spawn(|| write_until(&databases, source, &stop));
            println!("while a batch is written:");
            let asked = shelves(&databases);
            stop.store(true, Ordering::Relaxed);
            let written = writer.join().map_err(|_| "the writer panicked")??;
            println!("{written} files in that batch");
            asked.map_err(Box::<dyn Error>::from)
        })?;
        changes(&databases, source)?;
        long_shows(&databases, source)?;
    }
    for count in [10_000, 50_000] {
        half_hidden(count)?;
    }
    for count in [10_000, 50_000] {
        first_scan(count)?;
    }
    next_jobs()?;
    refresh()
}

/// Measures the choice of the next job in queues of up to 100,000 jobs, written straight into the table.
fn next_jobs() -> Result<(), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let databases = Databases::open(folder.path())?;
    let library = Connection::open(folder.path().join("library.db"))?;
    let now = SystemTime::now();
    let soon = (now + Duration::from_mins(10))
        .duration_since(SystemTime::UNIX_EPOCH)?
        .as_millis() as i64;
    println!("\nthe next job:");
    println!(
        "{:44} {:>7} {:>7} {:>7} {:>7}",
        "ms", "p50", "p95", "longest", "rows"
    );
    let files = [JobKind::Fingerprint, JobKind::Probe];
    let all = [
        JobKind::Fingerprint,
        JobKind::Probe,
        JobKind::Match,
        JobKind::Enrich,
    ];
    let held = [JobKind::Fingerprint, JobKind::Probe, JobKind::Enrich];
    // Matches come before enrichments, so those that are held back are stepped over first.
    let (matches, details) = (("match", 0), ("enrich", -10));
    let queues: [(_, _, _, _, &[JobKind]); 6] = [
        (
            "all ready",
            (("fingerprint", 20), 50_000),
            (("probe", 0), 50_000),
            0,
            &files,
        ),
        (
            "half held back, as offline",
            (matches, 50_000),
            (details, 50_000),
            0,
            &held,
        ),
        (
            "all waiting",
            (matches, 50_000),
            (details, 50_000),
            soon,
            &all,
        ),
        (
            "100,000 held back, 1 ready",
            (matches, 100_000),
            (details, 1),
            0,
            &held,
        ),
        (
            "50,000 held back, 1,000 ready",
            (matches, 50_000),
            (details, 1_000),
            0,
            &held,
        ),
        (
            "50,000 held back, none ready",
            (matches, 50_000),
            (details, 0),
            0,
            &held,
        ),
    ];
    for (name, first, second, not_before, kinds) in queues {
        library.execute("DELETE FROM jobs", [])?;
        for ((kind, priority), count) in [first, second] {
            library.execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 WHERE ?4 > 0 UNION ALL SELECT i + 1 FROM n WHERE i < ?4)
                INSERT INTO jobs (kind, target, priority, not_before) SELECT ?1, i, ?2, ?3 FROM n",
                (kind, priority, not_before, count),
            )?;
        }
        time(name, || {
            let job = databases.next_job(now, kinds, None)?;
            Ok(usize::from(job.is_some()))
        })?;
    }
    Ok(())
}

/// Measures how long a refresh holds the lock of `library.db`: it queues the details of 50,000 titles in one statement,
/// into an empty queue and into one where each of them waits after a failure.
fn refresh() -> Result<(), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let databases = Databases::open(folder.path())?;
    fill(&databases, folder.path(), 50_000, BETWEEN_BATCHES)?;
    let library = Connection::open(folder.path().join("library.db"))?;
    library.execute(
        "UPDATE items SET state = 'found' WHERE id IN (SELECT id FROM items ORDER BY id LIMIT 50000)",
        [],
    )?;
    println!("\na refresh of 50,000 titles:");
    println!(
        "{:44} {:>7} {:>7} {:>7} {:>7}",
        "ms", "p50", "p95", "longest", "rows"
    );
    for (name, prepare) in [
        ("into an empty queue", "DELETE FROM jobs"),
        (
            "each title waits already",
            "UPDATE jobs SET attempts = 1, not_before = 1",
        ),
    ] {
        let mut times = Vec::with_capacity(RUNS);
        let mut rows = 0;
        for _ in 0..RUNS {
            library.execute(prepare, [])?;
            let started = Instant::now();
            rows = databases.queue_all_details()?;
            times.push(started.elapsed());
        }
        report(name, times, rows);
    }
    Ok(())
}

/// Measures a library that one scan has just written: every title was added at the same time, and a few genres have only
/// titles that were added to the library first.
fn first_scan(count: usize) -> Result<(), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let databases = Databases::open(folder.path())?;
    let source = fill(&databases, folder.path(), count, Duration::ZERO)?;
    for kind in [TitleKind::Film, TitleKind::Show] {
        // Added at the same time, so the last of them were added to the library first.
        let titles = databases.titles(&TitleQuery {
            kind: Some(kind),
            ..TitleQuery::default()
        })?;
        databases.write(SystemTime::now(), |batch| {
            for (number, &title) in titles.iter().rev().take(RARE).enumerate() {
                let mut rare = metadata(number, "");
                rare.genres.push(format!("Rare {number}"));
                // The title of the name stays.
                rare.title = None;
                batch.save_metadata(title, &rare)?;
            }
            Ok(())
        })?;
    }
    println!("\n{count} films and episodes, all added at one time:");
    println!(
        "{:44} {:>7} {:>7} {:>7} {:>7}",
        "ms", "p50", "p95", "longest", "rows"
    );
    questions(&databases, source)?;
    Ok(())
}

/// Measures `count` files where a second source holding the half with the episodes and other videos has been removed
/// before `clean_up` (while the kept half also has 1% gone and 3 excluded folders).
fn half_hidden(count: usize) -> Result<(), Box<dyn Error>> {
    let half = count / 2;
    let folder = tempfile::tempdir()?;
    let databases = Databases::open(folder.path())?;
    let kept = fill(&databases, folder.path(), half, BETWEEN_BATCHES)?;
    let removed = databases.user().add_source("Archive", "/archive")?;
    for chunk in 0..half / 500 {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + chunk as u64 * 8640);
        databases.write(now, |batch| {
            for offset in chunk * 500..(chunk + 1) * 500 {
                add(batch, removed, half + offset, count)?;
            }
            Ok(())
        })?;
    }
    databases.user().remove_source(removed)?;
    spread_episodes(folder.path())?;
    println!("\n{count} files, {half} hidden (removed source before clean_up):");
    println!(
        "{:44} {:>7} {:>7} {:>7} {:>7}",
        "ms", "p50", "p95", "longest", "rows"
    );
    // Measure one cold rebuild before steady-state timings.
    let cold_started = Instant::now();
    let _ = databases.titles(&row(None, None))?;
    println!(
        "{:44} {:7.2} ms (cold rebuild)",
        "cache rebuild",
        cold_started.elapsed().as_secs_f64() * 1000.0
    );
    questions(&databases, kept)?;
    let key = ItemKey::file(size(0), &hash(0));
    let mut times = Vec::with_capacity(RUNS);
    let mut rows = 0;
    for step in 1..=RUNS {
        databases.user().set_position(
            &key,
            koma_core::MediaTime::from_nanos(step as i64 * 1_000_000_000),
            SystemTime::now(),
        )?;
        let started = Instant::now();
        let ids = databases.titles(&row(None, None))?;
        rows = databases.cards(&ids)?.len();
        times.push(started.elapsed());
    }
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    println!(
        "{:44} {:7.2} {:7.2} {:7.2} {rows:7}",
        "row: recently added after set_position",
        ms(times[RUNS / 2]),
        ms(times[RUNS * 95 / 100]),
        ms(times[RUNS - 1]),
    );
    Ok(())
}

/// Every order of the grids, and the filters.
fn grids(databases: &Databases) -> Result<(), DbError> {
    let grid = |name: String, query: TitleQuery| {
        time(&name, || databases.titles(&query).map(|ids| ids.len()))
    };
    let named = |progress: Option<Progress>| {
        progress.map_or("all".to_owned(), |progress| format!("{progress:?}"))
    };
    for kind in [TitleKind::Film, TitleKind::Show] {
        for order in ORDERS {
            for progress in PROGRESS {
                let query = TitleQuery {
                    kind: Some(kind),
                    progress,
                    order,
                    ..TitleQuery::default()
                };
                grid(
                    format!("grid: {kind:?}, {order:?}, {}", named(progress)),
                    query,
                )?;
            }
        }
    }
    for progress in PROGRESS {
        let query = TitleQuery {
            progress,
            order: TitleOrder::Length,
            ..TitleQuery::default()
        };
        grid(format!("grid: both, Length, {}", named(progress)), query)?;
    }
    for order in ORDERS {
        let query = TitleQuery {
            kind: Some(TitleKind::Film),
            genre: Some("Drama".to_owned()),
            order,
            ..TitleQuery::default()
        };
        grid(format!("grid: films of one genre, {order:?}"), query)?;
    }
    let favourites = TitleQuery {
        favourite: true,
        order: TitleOrder::Title,
        ..TitleQuery::default()
    };
    grid("grid: favourites".to_owned(), favourites)?;
    Ok(())
}

fn questions(databases: &Databases, source: SourceId) -> Result<(), DbError> {
    shelves(databases)?;
    grids(databases)?;
    time("other videos", || {
        databases.other_videos().map(|ids| ids.len())
    })?;
    for kind in [TitleKind::Film, TitleKind::Show] {
        time(&format!("genres: {kind:?}"), || {
            databases.genres(kind).map(|genres| genres.len())
        })?;
    }
    let begun = TitleQuery {
        kind: Some(TitleKind::Show),
        progress: Some(Progress::InProgress),
        limit: Some(1),
        ..TitleQuery::default()
    };
    if let Some(&show) = databases.titles(&begun)?.first() {
        time("episode to play", || {
            databases
                .episode_to_play(show)
                .map(|episode| usize::from(episode.is_some()))
        })?;
        // From the first episode, so that there is one to find.
        if let Some(&episode) = databases.episodes(show)?.first() {
            time("next episode", || {
                databases
                    .next_episode(episode)
                    .map(|next| usize::from(next.is_some()))
            })?;
        }
    }
    let shows = databases.titles(&row(Some(TitleKind::Show), None))?;
    time("episodes of a show, with cards", || {
        let episodes = databases.episodes(shows[0])?;
        databases.cards(&episodes).map(|cards| cards.len())
    })?;
    time("cards of 60 shows", || {
        databases.cards(&shows).map(|cards| cards.len())
    })?;
    time("files of an item", || {
        databases.item_files(ItemId(1)).map(|files| files.len())
    })?;
    time("details of an item", || {
        databases
            .item_details(ItemId(1))
            .map(|details| usize::from(details.is_some()))
    })?;
    time("folder: the root", || {
        databases
            .folder_items(source, None)
            .map(|items| items.len())
    })?;
    let folder = path(source, "Films/1970");
    time("folder: a decade of films", || {
        databases
            .folder_items(source, Some(&folder))
            .map(|items| items.len())
    })?;
    time("files per source", || {
        databases.source_files().map(|sources| sources.len())
    })?;
    time("library counts", || databases.library_counts().map(|_| 1))?;
    time("titles to review", || {
        databases.to_review().map(|items| items.len())
    })?;
    for text in [
        "a",
        "s",
        "gl",
        "win",
        "glass harbour",
        "elan",
        "1994",
        "zzz",
        "東",
        "a b c d e",
    ] {
        time(&format!("search: {text}"), || {
            let hits = databases.search(text)?;
            Ok(hits.films.len() + hits.shows.len() + hits.episodes.len())
        })?;
    }
    Ok(())
}

/// The rows of Home, each with its cards.
fn shelves(databases: &Databases) -> Result<(), DbError> {
    for (name, query) in [
        ("recently added", row(None, None)),
        ("unwatched", row(None, Some(Progress::Unwatched))),
        ("shows", row(Some(TitleKind::Show), None)),
        (
            "top rated",
            TitleQuery {
                order: TitleOrder::Rating,
                limit: Some(ROW),
                ..TitleQuery::default()
            },
        ),
        (
            "documentaries",
            TitleQuery {
                genre: Some("Documentary".to_owned()),
                limit: Some(ROW),
                ..TitleQuery::default()
            },
        ),
    ] {
        time(&format!("row: {name}"), || {
            let ids = databases.titles(&query)?;
            databases.cards(&ids).map(|cards| cards.len())
        })?;
    }
    time("row: continue watching", || {
        let ids = databases.continue_watching(ROW)?;
        databases.cards(&ids).map(|cards| cards.len())
    })?;
    time("row: the hero, 5", || {
        let ids = databases.featured(5)?;
        databases.cards(&ids).map(|cards| cards.len())
    })
}

fn row(kind: Option<TitleKind>, progress: Option<Progress>) -> TitleQuery {
    TitleQuery {
        kind,
        progress,
        order: TitleOrder::Added,
        limit: Some(ROW),
        ..TitleQuery::default()
    }
}

fn time(name: &str, ask: impl Fn() -> Result<usize, DbError>) -> Result<(), DbError> {
    let mut times = Vec::with_capacity(RUNS);
    let mut rows = 0;
    for _ in 0..RUNS {
        let started = Instant::now();
        rows = ask()?;
        times.push(started.elapsed());
    }
    report(name, times, rows);
    Ok(())
}

fn report(name: &str, mut times: Vec<Duration>, rows: usize) {
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    println!(
        "{name:44} {:7.2} {:7.2} {:7.2} {rows:7}",
        ms(times[times.len() / 2]),
        ms(times[times.len() * 95 / 100]),
        ms(times[times.len() - 1]),
    );
}

/// Gives the episodes of each show different times, as scans on different days would, which the made-up batches do not.
fn spread_episodes(folder: &Path) -> Result<(), Box<dyn Error>> {
    let library = Connection::open(folder.join("library.db"))?;
    library.execute(
        "UPDATE items SET added = added + season * 100000000 + episode * 1000000 WHERE kind = 'episode'",
        [],
    )?;
    Ok(())
}

/// What the user and the player change, each on its own, with the wait for the disk. There is no budget for these.
fn changes(databases: &Databases, source: SourceId) -> Result<(), DbError> {
    println!("changes:");
    let show = databases.titles(&row(Some(TitleKind::Show), None))?[0];
    let film = databases.titles(&row(Some(TitleKind::Film), None))?[0];
    let nothing = |_| Ok(());
    time_changes("set_watched on a show", nothing, |run| {
        let marked = databases.set_watched(show, run % 2 == 0);
        marked.map(|marked| marked.marked())
    })?;
    let unwatch = |item| move |_| databases.set_watched(item, false).map(drop);
    time_changes("set_watched on a show, and its undo", unwatch(show), |_| {
        let marked = databases.set_watched(show, true)?;
        databases.undo(&marked).map(|()| marked.marked())
    })?;
    let played = databases.item_files(film)?[0].id;
    time_changes("finish", unwatch(film), |_| {
        databases.finish(played, SystemTime::now()).map(usize::from)
    })?;
    let details = [1, 2].map(|number| metadata(number, "Glass Harbour"));
    time_changes("save_metadata of a film", nothing, |run| {
        let details = &details[run % 2];
        databases
            .write(SystemTime::now(), |batch| {
                batch.save_metadata(film, details)
            })
            .map(usize::from)
    })?;
    let films = databases.write(SystemTime::now(), |batch| {
        (0..FILMS_TAKEN_BACK)
            .map(|number| two_versions(batch, source, 2_000_000 + 2 * number))
            .collect::<Result<Vec<_>, _>>()
    })?;
    keep_names(databases, "keep_name on a film with two versions", &films)?;
    let shows = databases.write(SystemTime::now(), |batch| {
        (0..SHOWS_TAKEN_BACK)
            .map(|number| matched_show(batch, source, number))
            .collect::<Result<Vec<_>, _>>()
    })?;
    keep_names(databases, "keep_name on a show of 300 episodes", &shows)
}

/// Times a change, each time after `prepare`, which is not timed. Every run has to write something else than the one
/// before: `SQLite` does not write a row that stays as it is, and so does not wait for the disk.
fn time_changes(
    name: &str,
    prepare: impl Fn(usize) -> Result<(), DbError>,
    change: impl Fn(usize) -> Result<usize, DbError>,
) -> Result<(), DbError> {
    let mut times = Vec::with_capacity(RUNS);
    let mut rows = 0;
    for run in 0..RUNS {
        prepare(run)?;
        let started = Instant::now();
        rows = change(run)?;
        times.push(started.elapsed());
    }
    report(name, times, rows);
    Ok(())
}

/// Takes the match of each of these back, once, and reports the items that the last one left.
fn keep_names(databases: &Databases, name: &str, items: &[ItemId]) -> Result<(), DbError> {
    let mut times = Vec::with_capacity(items.len());
    let mut rows = 0;
    for &item in items {
        let started = Instant::now();
        rows = databases
            .write(SystemTime::now(), |batch| batch.keep_name(item))?
            .len();
        times.push(started.elapsed());
    }
    report(name, times, rows);
    Ok(())
}

/// Gives two shows of many episodes one match, which makes them one, and cleans that show up when its files have been
/// gone for a month.
fn long_shows(databases: &Databases, source: SourceId) -> Result<(), DbError> {
    let key = ItemKey::show(4_000_000);
    let mut files = Vec::new();
    let second = databases.write(SystemTime::now(), |batch| {
        let first = long_show(batch, source, 0, &mut files)?;
        batch.set_match(first, &key, false)?;
        long_show(batch, source, 1, &mut files)
    })?;
    let started = Instant::now();
    databases.write(SystemTime::now(), |batch| {
        batch.set_match(second, &key, false)
    })?;
    println!(
        "two shows of {LONG_SHOW} episodes made one in {:.1?}",
        started.elapsed()
    );
    databases.write(SystemTime::now(), |batch| {
        files.iter().try_for_each(|&file| batch.file_gone(file))
    })?;
    let later = SystemTime::now() + Duration::from_hours(31 * 24);
    databases.write(later, |batch| batch.listed(source, later))?;
    let started = Instant::now();
    while databases.clean_up(later)? {}
    println!(
        "{} files that were gone cleaned up in {:.1?}",
        files.len(),
        started.elapsed()
    );
    Ok(())
}

/// A show without a match and its episodes, whose files are noted in `files`.
fn long_show(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    number: usize,
    files: &mut Vec<FileId>,
) -> Result<ItemId, DbError> {
    let name = format!("Long Show {number}");
    let key = ItemKey::unmatched_show(&name, None).unwrap_or_else(|| ItemKey::show(1));
    let show = batch.add_show(&key, &name, None)?;
    for index in number * LONG_SHOW..(number + 1) * LONG_SHOW {
        let stat = FileStat {
            size: size(4_000_000 + index),
            modified: SystemTime::UNIX_EPOCH,
        };
        let file = batch.save_file(&path(source, &format!("Long/{index}.mkv")), stat)?;
        let kind = ItemKind::Episode {
            show,
            season: Some((index / 100 + 1) as u16),
            episode: (index % 100 + 1) as u16,
        };
        let item = batch.add_item(kind, &name, None)?;
        batch.add_part(item, file, 1)?;
        batch.set_fingerprint(file, stat, &hash(4_000_000 + index))?;
        files.push(file);
    }
    Ok(show)
}

/// A film with a match and two versions, from the files `number` and the one after it.
fn two_versions(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    number: usize,
) -> Result<ItemId, DbError> {
    let mut matched = Vec::new();
    for number in [number, number + 1] {
        let title = title(number);
        let item = read_file(batch, source, number, ItemKind::Film, &title)?;
        matched.extend(batch.set_match(item, &ItemKey::movie(number as u64 / 2), false)?);
        batch.save_metadata(matched[matched.len() - 1], &metadata(number, &title))?;
    }
    Ok(matched[0])
}

/// A show with a match, and 300 episodes with theirs.
fn matched_show(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    number: usize,
) -> Result<ItemId, DbError> {
    let name = format!("Taken Back {number}");
    let key = ItemKey::unmatched_show(&name, None).unwrap_or_else(|| ItemKey::show(1));
    let show = batch.add_show(&key, &name, None)?;
    let tmdb = 3_000_000 + number as u64;
    batch.set_match(show, &ItemKey::show(tmdb), false)?;
    batch.save_metadata(show, &metadata(number, &name))?;
    for index in 0..SHOW_EPISODES {
        let (season, episode) = ((index / 20 + 1) as u16, (index % 20 + 1) as u16);
        let kind = ItemKind::Episode {
            show,
            season: Some(season),
            episode,
        };
        let file = 3_000_000 + number * SHOW_EPISODES + index;
        let item = read_file(batch, source, file, kind, &name)?;
        batch.set_match(item, &ItemKey::episode(tmdb, season, episode), false)?;
        batch.save_metadata(item, &metadata(file, &name))?;
    }
    Ok(show)
}

/// A file of its own with a fingerprint, and its item.
fn read_file(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    number: usize,
    kind: ItemKind,
    title: &str,
) -> Result<ItemId, DbError> {
    let stat = FileStat {
        size: size(number),
        modified: SystemTime::UNIX_EPOCH,
    };
    let file = batch.save_file(&path(source, &format!("Changes/{number}.mkv")), stat)?;
    let item = batch.add_item(kind, title, Some(2000))?;
    batch.add_part(item, file, 1)?;
    batch.set_fingerprint(file, stat, &hash(number))?;
    Ok(item)
}

/// Half films, nearly half episodes, and a few other videos. Of the shows a quarter was never watched and a quarter is watched; of
/// everything else two in three have a state. One file in a hundred is gone, and three folders are left out, one of them with a
/// seventh of the films. Each batch of 500 is added `apart` after the one before.
fn fill(
    databases: &Databases,
    folder: &Path,
    count: usize,
    apart: Duration,
) -> Result<SourceId, Box<dyn Error>> {
    let source = databases.user().add_source("Films", "/films")?;
    for number in 0..count.div_ceil(500) {
        let now =
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000) + apart * number as u32;
        databases.write(now, |batch| {
            for number in number * 500..((number + 1) * 500).min(count) {
                let file = add(batch, source, number, count)?;
                if number % 100 == 99 {
                    batch.file_gone(file)?;
                }
            }
            Ok(())
        })?;
    }
    databases.write(SystemTime::now(), |batch| {
        batch.listed(source, SystemTime::now())
    })?;
    for folder in ["Films/1960", "Shows/Silver Signal 1", "Clips"] {
        databases
            .user()
            .set_folder_included(&path(source, folder), false)?;
    }
    // At once, because each call of its own waits for the disk.
    let states = Connection::open(folder.join("user.db"))?;
    states.execute_batch("BEGIN")?;
    for number in 0..count {
        let show = is_episode(number, count).then_some(number / EPISODES % 4);
        if show == Some(0) || (show != Some(1) && number.is_multiple_of(3)) {
            continue;
        }
        let key = ItemKey::file(size(number), &hash(number));
        let position = if number % 50 == 1 && show != Some(1) {
            600_000_000_000_i64
        } else {
            0
        };
        let played = 1_700_000_000_000_i64 + number as i64;
        let favourite = number.is_multiple_of(10);
        states.execute(
            "INSERT INTO user_state (key, position, played, watched, favourite) VALUES (?1, ?2, ?3, ?4, ?5)",
            (key.as_str(), position, played, position == 0, favourite),
        )?;
    }
    for number in (count / 2..count).step_by(EPISODES * 10) {
        if let Some(key) = ItemKey::unmatched_show(&title(number / EPISODES), None) {
            states.execute(
                "INSERT OR IGNORE INTO user_state (key, favourite) VALUES (?1, 1)",
                [key.as_str()],
            )?;
        }
    }
    states.execute_batch("COMMIT")?;
    Ok(source)
}

fn add(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    number: usize,
    count: usize,
) -> Result<koma_core::FileId, DbError> {
    let year = 1950 + (number * 7 % 75) as u16;
    let (kind, title, file) = if number < count / 2 {
        let title = title(number);
        let decade = year / 10 * 10;
        // Most films have a folder of their own.
        let own = if number.is_multiple_of(40) {
            String::new()
        } else {
            format!("{title} ({year})/")
        };
        let file = format!("Films/{decade}/{own}{title} ({year}) [1080p].mkv");
        (ItemKind::Film, title, file)
    } else if !is_episode(number, count) {
        let folder = if number % 500 == 49 { "" } else { "Clips/" };
        (
            ItemKind::Other,
            format!("clip {number}"),
            format!("{folder}clip_{number}.mp4"),
        )
    } else {
        let show = title(number / EPISODES);
        let key = ItemKey::unmatched_show(&show, None);
        let key = key.unwrap_or_else(|| ItemKey::show(1));
        let (season, episode) = (number % EPISODES / 8 + 1, number % 8 + 1);
        let id = batch.add_show(&key, &show, None)?;
        // Once for each show, at its first episode.
        if number.is_multiple_of(EPISODES) || number == count / 2 {
            let show_metadata = ItemMetadata {
                runtime_secs: None,
                ..metadata(number, &show)
            };
            batch.save_metadata(id, &show_metadata)?;
        }
        let kind = ItemKind::Episode {
            show: id,
            season: Some(season as u16),
            episode: episode as u16,
        };
        let title = format!("{} {}", SECOND[number % 24], FIRST[number / 24 % 24]);
        let file = format!("Shows/{show}/Season {season}/{show} S0{season}E0{episode}.mkv");
        (kind, title, file)
    };
    let stat = FileStat {
        size: size(number),
        modified: SystemTime::UNIX_EPOCH,
    };
    let file = batch.save_file(&path(source, &file), stat)?;
    let item = batch.add_item(kind, &title, Some(year))?;
    // One film in ten has no match, so no metadata: no running time and no backdrop.
    if number >= count / 2 || number % 10 != 9 {
        batch.save_metadata(item, &metadata(number, &title))?;
    }
    batch.add_part(item, file, 1)?;
    batch.set_fingerprint(file, stat, &hash(number))?;
    let minutes = 20 + (number * 13 % 131) as i64;
    let info = ProbeInfo {
        duration: Some(MediaTime::from_nanos(minutes * 60_000_000_000)),
        width: Some(1920),
        height: Some(1080),
        video_codec: Some("hevc".to_owned()),
        hdr: HdrKind::Sdr,
        details_json: None,
    };
    batch.set_probe(file, stat, &info)?;
    if number % 1000 == 500 {
        batch.needs_review(item)?;
    }
    Ok(file)
}

/// What a match gives a title, with its title, two of the genres and 20 credits.
fn metadata(number: usize, title: &str) -> ItemMetadata {
    let first = number % GENRES.len();
    let second = (first + 1 + number / GENRES.len() % (GENRES.len() - 1)) % GENRES.len();
    ItemMetadata {
        overview: Some("A short synthetic overview stored for query timing checks.".to_owned()),
        tagline: Some("Synthetic tagline.".to_owned()),
        rating_tenths: Some((number % 101) as u8),
        certification: Some("PG-13".to_owned()),
        runtime_secs: Some(5400),
        poster_hash: Some(format!("poster_{number:08x}")),
        backdrop_hash: Some(format!("backdrop_{number:08x}")),
        logo_hash: Some(format!("logo_{number:08x}")),
        blurhash: Some("LGF5]+Yk^6#M@-5c,1J5@[or[Q6.".to_owned()),
        wash_rgb: Some([0x33, 0x2d, 0x30]),
        genres: vec![GENRES[first].to_owned(), GENRES[second].to_owned()],
        title: Some(title.to_owned()),
        imdb: Some(format!("tt{number:07}")),
        tvdb: Some(number as u64),
        released: Some("2000-01-02".to_owned()),
        credits: (0..CREDITS).map(|place| credit(number, place)).collect(),
        ..ItemMetadata::default()
    }
}

fn credit(number: usize, place: usize) -> Credit {
    let role = [
        CreditRole::Director,
        CreditRole::Writer,
        CreditRole::Music,
        CreditRole::Editor,
    ];
    let name = format!(
        "{} {}",
        FIRST[(number + place) % 24],
        SECOND[(number / 24 + place) % 24]
    );
    Credit {
        name,
        role: role.get(place).copied().unwrap_or(CreditRole::Cast),
        character: (place >= role.len()).then(|| "A character".to_owned()),
        photo_hash: Some(format!("photo_{number:08x}_{place}")),
    }
}

/// Adds files in one batch until it is told to stop.
fn write_until(
    databases: &Databases,
    source: SourceId,
    stop: &AtomicBool,
) -> Result<usize, DbError> {
    databases.write(SystemTime::now(), |batch| {
        let mut number = 1_000_000;
        while !stop.load(Ordering::Relaxed) {
            add(batch, source, number, usize::MAX)?;
            number += 1;
        }
        Ok(number - 1_000_000)
    })
}

fn is_episode(number: usize, count: usize) -> bool {
    number >= count / 2 && number % 50 != 49
}

fn title(number: usize) -> String {
    if number % 97 == 96 {
        return format!("東の港 {number}");
    }
    let (first, second) = (FIRST[number % 24], SECOND[number / 24 % 24]);
    let article = if number.is_multiple_of(5) { "The " } else { "" };
    format!("{article}{first} {second} {}", number / 576 + 1)
}

fn size(number: usize) -> u64 {
    1_000_000_000 + number as u64
}

/// Spread like a real hash.
fn hash(number: usize) -> [u8; 32] {
    let mut hash = [0; 32];
    let mut value = number as u64;
    for part in hash.chunks_mut(8) {
        value = (value ^ (value >> 31))
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(1);
        part.copy_from_slice(&value.to_be_bytes());
    }
    hash
}

/// The names above are all fit for a path.
fn path(source: SourceId, path: &str) -> VPath {
    VPath::new(source, path).unwrap_or_else(|error| unreachable!("{error}"))
}
