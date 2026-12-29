//! Scans a local folder read-only into a temporary database, or benchmarks scan/probe throughput.
//!
//! Usage:
//!   `cargo run --release -p koma-ffmpeg --example scan -- <folder> [--list] [--watch]`
//!   `cargo run --release -p koma-ffmpeg --example scan -- --bench [count]`

// Developer CLI reports results on stdout.
#![allow(clippy::print_stdout)]
// Benchmark throughput conversion for small file counts.
#![allow(clippy::cast_precision_loss)]

use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use koma_core::{Interrupt, MediaSource, SourceId, TitleKind, TitleOrder, TitleQuery};
use koma_db::Databases;
use koma_ffmpeg::FfmpegProbe;
use koma_library::jobs::{JobServices, RunPolicy, run_ready_jobs};
use koma_library::scan::{scan_folder, scan_source};
use koma_library::watch::{FolderWatcher, WatchAction, WatchInbox};
use koma_sources::LocalSource;

const BENCH_RUNS: usize = 3;
const DEFAULT_BENCH_COUNT: usize = 200;

const H264_AAC_MP4: &[u8] = include_bytes!("../tests/media/h264-aac.mp4");
const HDR10_META_MKV: &[u8] = include_bytes!("../tests/media/hdr10-meta.mkv");
const HLG_MKV: &[u8] = include_bytes!("../tests/media/hlg.mkv");
const HEVC10_FEATURES_MKV: &[u8] = include_bytes!("../tests/media/hevc10-features.mkv");

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--bench") {
        let count = args
            .get(1)
            .map(|text| text.parse::<usize>())
            .transpose()?
            .unwrap_or(DEFAULT_BENCH_COUNT);
        return run_bench(count);
    }
    let Some(folder) = args.first() else {
        return Err("usage: scan <folder> [--list] [--watch] | scan --bench [count]".into());
    };
    let list = args.iter().any(|arg| arg == "--list");
    let watch = args.iter().any(|arg| arg == "--watch");
    scan_path(Path::new(folder), list, watch)
}

fn scan_path(root: &Path, list: bool, watch: bool) -> Result<(), Box<dyn Error>> {
    let db_dir = tempfile::tempdir()?;
    let databases = Databases::open(db_dir.path()).map_err(|_| "failed to open database")?;
    let root_str = root.to_str().ok_or("folder path must be valid UTF-8")?;
    let source_id = databases.user().add_source("Local", root_str)?;
    let source = LocalSource::new(root);
    let probe = FfmpegProbe;
    let interrupt = Interrupt::new();

    let scan_start = Instant::now();
    let report = scan_source(
        source_id,
        &source,
        &databases,
        SystemTime::now(),
        &interrupt,
    )?;
    let scan_elapsed = scan_start.elapsed();

    let job_start = Instant::now();
    let source_lookup = |id: SourceId| (id == source_id).then_some(&source as &dyn MediaSource);
    let services = JobServices {
        source: &source_lookup,
        probe: Some(&probe),
        search: None,
    };
    let jobs = run_ready_jobs(
        &databases,
        &services,
        RunPolicy::default(),
        SystemTime::now(),
        usize::MAX,
        &interrupt,
    )?;
    let total_elapsed = scan_elapsed + job_start.elapsed();
    let counts = databases.library_counts()?;

    println!(
        "available={} complete={} added={} changed={} returned={} gone={} unavailable={} folder_errors={}",
        report.available,
        report.complete,
        report.added,
        report.changed,
        report.returned,
        report.gone,
        report.unavailable,
        report.folder_errors
    );
    let shows = databases
        .titles(&TitleQuery {
            kind: Some(TitleKind::Show),
            order: TitleOrder::Title,
            ..TitleQuery::default()
        })?
        .len();
    println!(
        "counts: films={} shows={} episodes={} other={} review={} listed={}",
        counts.films,
        shows,
        counts.episodes,
        counts.other,
        counts.review,
        counts.listed.is_some()
    );
    println!(
        "jobs: completed={} deferred={} interrupted={}",
        jobs.completed, jobs.deferred, jobs.interrupted
    );
    println!(
        "timing: scan={:.1} ms total={:.1} ms ({:.1} files/s)",
        scan_elapsed.as_secs_f64() * 1000.0,
        total_elapsed.as_secs_f64() * 1000.0,
        rate(report.added, total_elapsed)
    );
    if list {
        for kind in [TitleKind::Film, TitleKind::Show] {
            let ids = databases.titles(&TitleQuery {
                kind: Some(kind),
                order: TitleOrder::Title,
                limit: Some(1000),
                ..TitleQuery::default()
            })?;
            for card in databases.cards(&ids)? {
                println!("{kind:?}: {} ({:?})", card.title, card.year);
            }
        }
    }
    if watch {
        watch_loop(source_id, root, &source, &databases, &services, &interrupt)?;
    }
    Ok(())
}

fn watch_loop(
    source_id: SourceId,
    root: &Path,
    source: &LocalSource,
    databases: &Databases,
    services: &JobServices<'_>,
    interrupt: &Interrupt,
) -> Result<(), Box<dyn Error>> {
    let inbox = Arc::new(WatchInbox::new(source_id, Vec::new()));
    let _watcher = FolderWatcher::new(root.to_path_buf(), &inbox)?;
    println!("watching for changes (Ctrl-C to stop)...");
    loop {
        let work = inbox.wait(Instant::now() + Duration::from_hours(1));
        if work.ended {
            break;
        }
        let Some(action) = work.scan else {
            continue;
        };
        match action {
            WatchAction::FullRescan => {
                let report =
                    scan_source(source_id, source, databases, SystemTime::now(), interrupt)?;
                println!(
                    "full rescan: added={} changed={} returned={} gone={} unavailable={} folder_errors={}",
                    report.added,
                    report.changed,
                    report.returned,
                    report.gone,
                    report.unavailable,
                    report.folder_errors
                );
            }
            WatchAction::ScanFolders(folders) => {
                for folder in &folders {
                    let report =
                        scan_folder(folder, source, databases, SystemTime::now(), interrupt)?;
                    println!(
                        "folder rescan: added={} changed={} returned={} gone={} unavailable={} folder_errors={}",
                        report.added,
                        report.changed,
                        report.returned,
                        report.gone,
                        report.unavailable,
                        report.folder_errors
                    );
                }
            }
        }
        let _ = run_ready_jobs(
            databases,
            services,
            RunPolicy::default(),
            SystemTime::now(),
            usize::MAX,
            interrupt,
        )?;
    }
    println!("watch stopped (the watcher ended)");
    Ok(())
}

fn run_bench(count: usize) -> Result<(), Box<dyn Error>> {
    let media_dir = tempfile::tempdir()?;
    build_synthetic_library(media_dir.path(), count)?;
    let source = LocalSource::new(media_dir.path());
    let probe = FfmpegProbe;
    let interrupt = Interrupt::new();

    println!("benchmark: {count} synthetic files, {BENCH_RUNS} runs");
    for run in 1..=BENCH_RUNS {
        let db_dir = tempfile::tempdir()?;
        let databases = Databases::open(db_dir.path()).map_err(|_| "failed to open database")?;
        let root_str = media_dir
            .path()
            .to_str()
            .ok_or("temp path must be valid UTF-8")?;
        let source_id = databases.user().add_source("Bench", root_str)?;

        let scan_start = Instant::now();
        let report = scan_source(
            source_id,
            &source,
            &databases,
            SystemTime::now(),
            &interrupt,
        )?;
        let scan_elapsed = scan_start.elapsed();

        let job_start = Instant::now();
        let source_lookup = |id: SourceId| (id == source_id).then_some(&source as &dyn MediaSource);
        let services = JobServices {
            source: &source_lookup,
            probe: Some(&probe),
            search: None,
        };
        let jobs = run_ready_jobs(
            &databases,
            &services,
            RunPolicy::default(),
            SystemTime::now(),
            usize::MAX,
            &interrupt,
        )?;
        let job_elapsed = job_start.elapsed();
        let total = scan_elapsed + job_elapsed;
        println!(
            "run {run}: added={} completed={} deferred={} scan={:.1} ms ({:.1} files/s) jobs={:.1} ms total={:.1} ms ({:.1} files/s)",
            report.added,
            jobs.completed,
            jobs.deferred,
            scan_elapsed.as_secs_f64() * 1000.0,
            rate(report.added, scan_elapsed),
            job_elapsed.as_secs_f64() * 1000.0,
            total.as_secs_f64() * 1000.0,
            rate(report.added, total)
        );
    }
    Ok(())
}

fn build_synthetic_library(root: &Path, count: usize) -> Result<(), Box<dyn Error>> {
    let clips: [(&str, &[u8]); 4] = [
        ("mp4", H264_AAC_MP4),
        ("mkv", HDR10_META_MKV),
        ("mkv", HLG_MKV),
        ("mkv", HEVC10_FEATURES_MKV),
    ];
    for idx in 0..count {
        let (ext, bytes) = clips[idx % clips.len()];
        let folder: PathBuf = if idx % 2 == 0 {
            root.join("Films").join(format!("Film {idx:04}"))
        } else {
            let show = (idx / 20) + 1;
            let ep = (idx % 20) + 1;
            root.join("Shows")
                .join(format!("Signal {show:02}"))
                .join("Season 01")
                .join(format!("ep-{ep:02}"))
        };
        std::fs::create_dir_all(&folder)?;
        let file_name = if idx % 2 == 0 {
            format!("Film {idx:04} ({}).{ext}", 1980 + (idx % 45))
        } else {
            let show = (idx / 20) + 1;
            let ep = (idx % 20) + 1;
            format!("Signal {show:02} S01E{ep:02}.{ext}")
        };
        std::fs::write(folder.join(file_name), bytes)?;
    }
    Ok(())
}

fn rate(files: usize, elapsed: Duration) -> f64 {
    let secs = elapsed.as_secs_f64();
    if secs <= 0.0 {
        0.0
    } else {
        files as f64 / secs
    }
}
