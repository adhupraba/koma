//! Measures the queries of the screens on a made-up library against the budgets of `docs/testing/performance.md`.
//!
//! `cargo run --release -p koma-db --example measure` writes a library of 10,000 and one of 50,000 films and episodes to a
//! temporary folder, asks every question 200 times, and prints the median, the 95th percentile and the longest time in
//! milliseconds. It then asks the shelf questions again while another thread writes a long batch.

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
    FileStat, ItemId, ItemKey, ItemKind, Progress, SourceId, TitleKind, TitleOrder, TitleQuery,
    VPath,
};
use koma_db::{Databases, DbError, ItemMetadata, LibraryBatch};
use rusqlite::Connection;

const RUNS: usize = 200;
/// How many titles a row of Home asks for, and a page of a grid.
const ROW: u32 = 60;
const EPISODES: usize = 24;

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
    for count in [10_000, 50_000] {
        let folder = tempfile::tempdir()?;
        let databases = Databases::open(folder.path())?;
        let started = Instant::now();
        let source = fill(&databases, folder.path(), count)?;
        println!(
            "\n{count} films and episodes, written in {:.1?}",
            started.elapsed()
        );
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
    }
    half_hidden()?;
    Ok(())
}

/// Measures 50,000 files where a second source holding 25,000 episodes and other videos has been removed before
/// `clean_up` (while the kept half also has 1% gone and 3 excluded folders).
fn half_hidden() -> Result<(), Box<dyn Error>> {
    let folder = tempfile::tempdir()?;
    let databases = Databases::open(folder.path())?;
    let kept = fill(&databases, folder.path(), 25_000)?;
    let removed = databases.user().add_source("Archive", "/archive")?;
    for chunk in 0..50 {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + chunk as u64 * 8640);
        databases.write(now, |batch| {
            for offset in chunk * 500..(chunk + 1) * 500 {
                add(batch, removed, 25_000 + offset, 50_000)?;
            }
            Ok(())
        })?;
    }
    databases.user().remove_source(removed)?;
    println!("\n50000 files, 25000 hidden (removed source before clean_up):");
    println!(
        "{:44} {:>7} {:>7} {:>7} {:>7}",
        "ms", "p50", "p95", "longest", "rows"
    );
    // Measure one cold rebuild before steady-state timings.
    let cold_started = Instant::now();
    let _ = databases.titles(row(None, None))?;
    println!(
        "{:44} {:7.2} ms (cold rebuild)",
        "cache rebuild",
        cold_started.elapsed().as_secs_f64() * 1000.0
    );
    shelves(&databases)?;
    for progress in [None, Some(Progress::Unwatched), Some(Progress::InProgress)] {
        let query = TitleQuery {
            kind: Some(TitleKind::Show),
            progress,
            order: TitleOrder::Added,
            limit: None,
            ..TitleQuery::default()
        };
        let name = format!(
            "grid: Show, Added, {}",
            progress.map_or("all".to_owned(), |p| format!("{p:?}"))
        );
        time(&name, || {
            databases.titles(query.clone()).map(|ids| ids.len())
        })?;
    }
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
        let ids = databases.titles(row(None, None))?;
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
    let _ = kept;
    Ok(())
}

fn questions(databases: &Databases, source: SourceId) -> Result<(), DbError> {
    shelves(databases)?;
    for kind in [TitleKind::Film, TitleKind::Show] {
        for order in [TitleOrder::Added, TitleOrder::Title, TitleOrder::Year] {
            for progress in [None, Some(Progress::Unwatched), Some(Progress::InProgress)] {
                let query = TitleQuery {
                    kind: Some(kind),
                    progress,
                    order,
                    limit: None,
                    ..TitleQuery::default()
                };
                let name = format!(
                    "grid: {kind:?}, {order:?}, {}",
                    progress.map_or("all".to_owned(), |progress| format!("{progress:?}"))
                );
                time(&name, || {
                    databases.titles(query.clone()).map(|ids| ids.len())
                })?;
            }
        }
    }
    let shows = databases.titles(row(Some(TitleKind::Show), None))?;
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
    ] {
        time(&format!("row: {name}"), || {
            let ids = databases.titles(query.clone())?;
            databases.cards(&ids).map(|cards| cards.len())
        })?;
    }
    time("row: continue watching", || {
        let ids = databases.continue_watching(ROW)?;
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
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    println!(
        "{name:44} {:7.2} {:7.2} {:7.2} {rows:7}",
        ms(times[RUNS / 2]),
        ms(times[RUNS * 95 / 100]),
        ms(times[RUNS - 1]),
    );
    Ok(())
}

/// Half films, nearly half episodes, and a few other videos. Of the shows a quarter was never watched and a quarter is watched; of
/// everything else two in three have a state. One file in a hundred is gone, and three folders are left out, one of them with a
/// seventh of the films.
fn fill(databases: &Databases, folder: &Path, count: usize) -> Result<SourceId, Box<dyn Error>> {
    let source = databases.user().add_source("Films", "/films")?;
    for number in 0..count.div_ceil(500) {
        // Ten batches a day, so that titles are not all equally old.
        let now =
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + number as u64 * 8640);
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
        states.execute(
            "INSERT INTO user_state (key, position, played, watched) VALUES (?1, ?2, ?3, ?4)",
            (key.as_str(), position, played, position == 0),
        )?;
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
        let kind = ItemKind::Episode {
            show: batch.add_show(&key, &show, None)?,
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
    let metadata = ItemMetadata {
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
        credits_json: Some("[{\"name\":\"Synthetic Actor\",\"role\":\"cast\"}]".to_owned()),
        genres: vec!["Drama".to_owned(), "Mystery".to_owned()],
    };
    batch.save_metadata(item, &metadata)?;
    batch.add_part(item, file, 1)?;
    batch.set_fingerprint(file, stat, &hash(number))?;
    if number % 1000 == 500 {
        batch.needs_review(item)?;
    }
    Ok(file)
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
