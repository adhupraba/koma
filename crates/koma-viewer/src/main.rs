//! Development video viewer (`koma-viewer <file> [--measure <secs>]`, ADR-0046).
// Slint's generated `ItemTreeVTable_static!` macro emits `#[allow(unsafe_code)]`, which
// conflicts with crate-level `#![forbid(unsafe_code)]`; every Koma module enforces `forbid`.
#![deny(unsafe_code)]

mod gpu;
mod ui;
mod viewer;
mod window;

use std::path::Path;
use std::process::ExitCode;
use std::sync::{Arc, mpsc};

use anyhow::{Context, Result, anyhow};
use koma_audio::CpalBackend;
use koma_core::{Command, Interrupt, MediaTime, Playable, SourceId, VPath};
use koma_ffmpeg::{Demuxer, StreamKind};
use koma_player::{Opener, Player, playable};
use koma_sources::LocalSource;

struct FilmInfo {
    title: String,
    playable: Playable,
    opener: Opener,
    film_size: (u32, u32),
    sample_aspect: (u32, u32),
    duration: Option<MediaTime>,
}

fn open_film(file: &Path) -> Result<FilmInfo> {
    let abs = std::path::absolute(file).context("resolve film path")?;
    let name = abs
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow!("invalid file name"))?
        .to_owned();
    let parent = abs
        .parent()
        .ok_or_else(|| anyhow!("file has no parent directory"))?;
    let location = VPath::new(SourceId(1), &name).context("build VPath")?;
    let source = LocalSource::new(parent);

    let interrupt = Interrupt::new();
    let reader = source
        .open(&location, interrupt.clone())
        .context("open film file")?;
    let info = Demuxer::open(Box::new(reader), interrupt)
        .context("demux film header")?
        .info()
        .clone();

    let (film_size, sample_aspect) = info
        .streams
        .iter()
        .find_map(|s| match &s.kind {
            StreamKind::Video(v) if !s.disposition.attached_pic => Some((
                (v.width.unwrap_or(0), v.height.unwrap_or(0)),
                v.sample_aspect_ratio.map_or((0, 1), |r| (r.num, r.den)),
            )),
            _ => None,
        })
        .unwrap_or(((0, 0), (0, 1)));
    let duration = info.duration;

    let movie = playable(&[(location, info)]).context("build Playable")?;
    let opener: Opener = Arc::new(move |loc, int| {
        let reader = source.open(loc, int)?;
        Ok(Box::new(reader))
    });
    Ok(FilmInfo {
        title: name,
        playable: movie,
        opener,
        film_size,
        sample_aspect,
        duration,
    })
}

fn run() -> Result<ExitCode> {
    tracing_subscriber::fmt()
        .with_target(false)
        .without_time()
        .init();

    let mut args = std::env::args_os().skip(1);
    let Some(path_arg) = args.next() else {
        tracing::error!("usage: koma-viewer <file> [--measure <seconds>]");
        return Ok(ExitCode::from(2));
    };
    let mut measure_secs = None;
    while let Some(arg) = args.next() {
        if arg == "--measure" {
            let secs_arg = args
                .next()
                .ok_or_else(|| anyhow!("--measure requires seconds"))?;
            let secs: u64 = secs_arg
                .to_str()
                .ok_or_else(|| anyhow!("--measure value must be UTF-8"))?
                .parse()
                .context("parse --measure seconds")?;
            measure_secs = Some(secs);
        } else {
            return Err(anyhow!("unknown option"));
        }
    }

    koma_ffmpeg::init().context("initialise FFmpeg")?;
    let film = open_film(Path::new(&path_arg))?;
    let gpu = gpu::init()?;
    tracing::info!(adapter = %gpu.adapter_label, "opened GPU device");

    let (tx, rx) = mpsc::channel();
    let player = Player::new(film.opener, Box::new(CpalBackend::default()), move |ev| {
        let _ = tx.send(ev);
    })
    .context("start Player")?;
    player.command(Command::Open {
        playable: film.playable,
        at: MediaTime::ZERO,
        paused: false,
    });

    window::run(
        gpu,
        player,
        rx,
        window::WindowOptions {
            title: film.title,
            film_size: film.film_size,
            sample_aspect: film.sample_aspect,
            duration: film.duration,
            measure_secs,
        },
    )?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            tracing::error!(%err, "koma-viewer failed");
            ExitCode::FAILURE
        }
    }
}
