//! The made-up library (D3): 5,000 films and 5,000 shows of one episode, each with a poster of its own (film and show
//! *n* share one), in files that are really there.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, anyhow};
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder as _};
use koma_artwork::STORE_BYTES;
use koma_core::{
    FileStat, HdrKind, ItemKey, ItemKind, ItemMetadata, MediaTime, ProbeInfo, SourceId, VPath,
};
use koma_db::{Databases, DbError, LibraryBatch};
use koma_net::DiskCache;
use koma_platform::AppDirs;

/// How many films and how many shows there are.
pub const TITLES: usize = 5_000;
/// The films in the root of the source; the others are in `Films/`.
const AT_ROOT: usize = 200;
/// How many titles one batch writes.
const BATCH: usize = 500;
const POSTER_WIDTH: u32 = 500;
const POSTER_HEIGHT: u32 = 750;

/// A video file on the disk.
struct Video {
    path: String,
    stat: FileStat,
}

/// Writes the files below `root` and the databases and pictures into `dirs`. The databases are closed again.
pub fn seed(root: &Path, dirs: &AppDirs) -> anyhow::Result<()> {
    let media = root.join("media");
    let films = videos(&media, film_path)?;
    let shows = videos(&media, show_path)?;
    koma_platform::create_private(&dirs.cache).context("cannot create the cache folder")?;
    let store = DiskCache::open(&dirs.cache.join("artwork"), STORE_BYTES)?;
    let posters = posters(&store)?;

    let databases = Databases::open(&dirs.data)?;
    // No request leaves this machine, and no notice covers the pages.
    databases.user().set_offline_mode(true)?;
    databases.user().set_first_start_notice_seen(true)?;
    let name = media.to_str().context("a folder name is not Unicode")?;
    let source = databases.user().add_source("Library", name)?;
    let now = SystemTime::now();
    for first in (0..TITLES).step_by(BATCH) {
        databases.write(now, |batch| {
            for number in first..(first + BATCH).min(TITLES) {
                film(batch, source, number, &films[number], &posters[number])?;
                show(batch, source, number, &shows[number], &posters[number])?;
            }
            Ok(())
        })?;
    }
    databases.write(now, |batch| batch.listed(source, now))?;
    drop(databases);
    // New items queue work that would run during the scenes.
    rusqlite::Connection::open(dirs.data.join("library.db"))?.execute("DELETE FROM jobs", [])?;
    Ok(())
}

fn film_path(number: usize) -> String {
    let folder = if number < AT_ROOT { "" } else { "Films/" };
    format!("{folder}Film {number:04} (2000).mkv")
}

fn show_path(number: usize) -> String {
    format!("Shows/Show {number:04} S01E01.mkv")
}

/// A tiny file for each title, with the size and time that the file system gives it, or the first scan would change the
/// library.
fn videos(media: &Path, name: fn(usize) -> String) -> anyhow::Result<Vec<Video>> {
    (0..TITLES)
        .map(|number| {
            let path = name(number);
            let file = media.join(&path);
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder)?;
            }
            fs::write(&file, path.as_bytes())?;
            let metadata = fs::metadata(&file)?;
            let stat = FileStat {
                size: metadata.len(),
                modified: metadata.modified()?,
            };
            Ok(Video { path, stat })
        })
        .collect()
}

/// Stores one poster for each number and gives their names, on every processor.
fn posters(store: &DiskCache) -> anyhow::Result<Vec<String>> {
    let numbers: Vec<usize> = (0..TITLES).collect();
    let each = TITLES.div_ceil(thread::available_parallelism().map_or(1, Into::into));
    thread::scope(|scope| {
        let workers: Vec<_> = numbers
            .chunks(each)
            .map(|numbers| {
                scope.spawn(move || {
                    let put = |&number: &usize| {
                        let body = poster(number)?;
                        let week = Duration::from_hours(24 * 7);
                        Ok(store.put_content(&body, week, SystemTime::now())?)
                    };
                    numbers
                        .iter()
                        .map(put)
                        .collect::<anyhow::Result<Vec<String>>>()
                })
            })
            .collect();
        let mut names = Vec::with_capacity(TITLES);
        for worker in workers {
            names.extend(
                worker
                    .join()
                    .map_err(|_| anyhow!("a poster thread ended"))??,
            );
        }
        Ok(names)
    })
}

/// A PNG gradient with the number in its colours, so that no two are the same picture.
fn poster(number: usize) -> anyhow::Result<Vec<u8>> {
    let [low, high, ..] = number.to_le_bytes();
    let top = [low, high, 96];
    let bottom = [96, low.wrapping_mul(7), 255 - low];
    let mut pixels = Vec::new();
    for row in 0..POSTER_HEIGHT {
        let mix = |from: u8, to: u8| {
            let (from, to) = (u32::from(from), u32::from(to));
            let value = (from * (POSTER_HEIGHT - row) + to * row) / POSTER_HEIGHT;
            u8::try_from(value).unwrap_or(u8::MAX)
        };
        let colour = [0, 1, 2].map(|part| mix(top[part], bottom[part]));
        pixels.extend(colour.iter().cycle().take(POSTER_WIDTH as usize * 3));
    }
    let mut png = Vec::new();
    PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Up).write_image(
        &pixels,
        POSTER_WIDTH,
        POSTER_HEIGHT,
        ExtendedColorType::Rgb8,
    )?;
    Ok(png)
}

fn film(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    number: usize,
    video: &Video,
    poster: &str,
) -> Result<(), DbError> {
    let title = format!("Film {number:04}");
    let item = batch.add_item(ItemKind::Film, &title, Some(2000))?;
    batch.save_metadata(item, &metadata(&title, poster))?;
    part(batch, source, item, video, number)
}

fn show(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    number: usize,
    video: &Video,
    poster: &str,
) -> Result<(), DbError> {
    let title = format!("Show {number:04}");
    let key = ItemKey::unmatched_show(&title, None).unwrap_or_else(|| ItemKey::show(1));
    let show = batch.add_show(&key, &title, None)?;
    batch.save_metadata(show, &metadata(&title, poster))?;
    let kind = ItemKind::Episode {
        show,
        season: Some(1),
        episode: 1,
    };
    let item = batch.add_item(kind, &title, Some(2000))?;
    part(batch, source, item, video, TITLES + number)
}

/// The file of an item, as if it had been fingerprinted and probed. `number` is the file's own.
fn part(
    batch: &LibraryBatch<'_>,
    source: SourceId,
    item: koma_core::ItemId,
    video: &Video,
    number: usize,
) -> Result<(), DbError> {
    let path = VPath::new(source, &video.path).unwrap_or_else(|error| unreachable!("{error}"));
    let file = batch.save_file(&path, video.stat)?;
    batch.add_part(item, file, 1)?;
    let mut hash = [0; 32];
    hash[..8].copy_from_slice(&(number as u64 + 1).to_be_bytes());
    batch.set_fingerprint(file, video.stat, &hash)?;
    let info = ProbeInfo {
        duration: Some(MediaTime::from_nanos(5_400_000_000_000)),
        width: Some(1920),
        height: Some(1080),
        video_codec: Some("hevc".to_owned()),
        hdr: HdrKind::Sdr,
        details_json: None,
    };
    batch.set_probe(file, video.stat, &info)?;
    Ok(())
}

fn metadata(title: &str, poster: &str) -> ItemMetadata {
    ItemMetadata {
        title: Some(title.to_owned()),
        rating_tenths: Some(70),
        runtime_secs: Some(5400),
        poster_hash: Some(poster.to_owned()),
        genres: vec!["Drama".to_owned()],
        ..ItemMetadata::default()
    }
}
