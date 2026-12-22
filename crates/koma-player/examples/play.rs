//! Plays a file without a window and reports how that went, to check the engine by hand.
//!
//! `cargo run --release -p koma-player --example play -- <file> [--hw] [--speed THOUSANDTHS] [--seek SECONDS]... [--scrub SECONDS]...`
//!
//! Each seek follows 1 s after playback began. The last one plays for 2 s, and without any the file plays to its end. `--scrub` is a drag: the keyframe
//! near the place first, and then a seek. It prints no path.

// A developer's tool reports on the terminal.
#![allow(clippy::print_stdout)]

use std::error::Error;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use koma_audio::CpalBackend;
use koma_core::{
    Command, Interrupt, MediaTime, Playable, PlayerEvent, PlayerState, SourceId, Speed, VPath,
};
use koma_ffmpeg::{Demuxer, HardwareDevice};
use koma_player::{Opener, Player, VideoConfig, playable};
use koma_render::{HwDecodeCap, SharedGpu};
use koma_sources::LocalSource;

/// The time between two pictures of the display that is not there.
const REFRESH: Duration = Duration::from_nanos(16_666_667);

/// The engine tells the position four times a second. An older one says nothing about a picture.
const RECENT: Duration = Duration::from_millis(400);

struct Options {
    file: String,
    hw: bool,
    speed: Speed,
    /// Where to go, and whether by a drag.
    seeks: Vec<(MediaTime, bool)>,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, Box<dyn Error>> {
        let mut options = Self {
            file: args.next().ok_or("which file?")?,
            hw: false,
            speed: Speed::NORMAL,
            seeks: Vec::new(),
        };
        while let Some(option) = args.next() {
            if option == "--hw" {
                options.hw = true;
                continue;
            }
            let value = args.next().ok_or("an option lacks its value")?;
            match option.as_str() {
                "--speed" => {
                    let speed = Speed::new(value.parse()?);
                    options.speed = speed.ok_or("the speed must be 250 to 2000")?;
                }
                "--seek" | "--scrub" => {
                    let to = MediaTime::from_millis(value.parse::<i64>()?.saturating_mul(1_000));
                    let to = to.ok_or("no such time")?;
                    options.seeks.push((to, option == "--scrub"));
                }
                _ => return Err("the options are --hw, --speed, --seek and --scrub".into()),
            }
        }
        options.seeks.reverse();
        Ok(options)
    }
}

fn open_hardware(
    enable: bool,
) -> Result<(Option<SharedGpu>, Option<HardwareDevice>), Box<dyn Error>> {
    if !enable {
        return Ok((None, None));
    }
    let gpu = koma_render::open_device()?;
    let (hardware, mode) = match &gpu.hw_decode {
        HwDecodeCap::Vulkan(vk) => (Some(HardwareDevice::vulkan(vk)?), "vulkan"),
        #[cfg(target_os = "linux")]
        HwDecodeCap::Vaapi(node) => (Some(HardwareDevice::vaapi(node)?), "vaapi"),
        HwDecodeCap::None => (None, "software"),
    };
    println!("hardware decode: {mode} on {}", gpu.adapter_label);
    Ok((Some(gpu), hardware))
}

/// The film of one file, and how to open it.
fn open(file: &str) -> Result<(Playable, Opener), Box<dyn Error>> {
    let path = std::path::absolute(Path::new(file))?;
    let name = path.file_name().and_then(|name| name.to_str());
    let location = VPath::new(SourceId(1), name.ok_or("no such file name")?)?;
    let source = LocalSource::new(path.parent().ok_or("not a file")?);

    let interrupt = Interrupt::new();
    let reader = source.open(&location, interrupt.clone())?;
    let info = Demuxer::open(Box::new(reader), interrupt)?.info().clone();
    let movie = playable(&[(location, info)], &[])?;
    let opener: Opener = Arc::new(move |location, interrupt| {
        let file = source.open(location, interrupt)?;
        Ok(Box::new(file))
    });
    Ok((movie, opener))
}

/// What was measured.
#[derive(Default)]
struct Report {
    pictures: u64,
    hw_pictures: u64,
    skipped: u64,
    /// How often playback waited for data.
    stalls: u32,
    /// How far the clock was ahead of the picture's time: the least and the most, in microseconds.
    behind: Option<(i128, i128)>,
    /// From each seek to its first picture.
    seeks: Vec<Duration>,
    /// From each scrub to its picture.
    scrubs: Vec<Duration>,
}

impl Report {
    fn print(mut self) {
        let first_picture = self.seeks.first().copied().unwrap_or_default();
        println!("opened after {first_picture:.1?}");
        print_times("seeks", self.seeks.split_off(1.min(self.seeks.len())));
        print_times("scrubs", self.scrubs);
        let (least, most) = self.behind.unwrap_or_default();
        println!(
            "{} pictures ({} hw), {} skipped, {} stalls, picture behind the clock by {least} to {most} us",
            self.pictures, self.hw_pictures, self.skipped, self.stalls
        );
    }
}

/// Prints the middle one and the longest.
fn print_times(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    if let (Some(middle), Some(most)) = (times.get(times.len() / 2), times.last()) {
        let count = times.len();
        println!("{count} {name}: median {middle:.1?}, most {most:.1?}");
    }
}

fn play(
    mut player: Player,
    events: &mpsc::Receiver<(Instant, PlayerEvent)>,
    mut options: Options,
    begin: Instant,
    first: i64,
) -> Result<Report, Box<dyn Error>> {
    let mut report = Report::default();
    let has_seeks = !options.seeks.is_empty();
    let mut state = PlayerState::Opening;
    let mut asked = None;
    let mut dragged_to = None;
    let mut playing_since = None;
    let mut position = None;
    let mut next = begin;
    loop {
        next += REFRESH;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        for (at, event) in events.try_iter() {
            let after = at - begin;
            match event {
                PlayerEvent::State(new) => {
                    println!("{after:8.3?} {new:?}");
                    let stalls = (state, new) == (PlayerState::Playing, PlayerState::Buffering);
                    report.stalls += u32::from(stalls);
                    state = new;
                    playing_since = (state == PlayerState::Playing).then_some(at);
                    position = None;
                }
                PlayerEvent::Position(media) => position = Some((at, media)),
                PlayerEvent::Picture => {
                    let took = at - asked.take().unwrap_or(begin);
                    println!("{after:8.3?} first picture after {took:.1?}");
                    if let Some(to) = dragged_to.take() {
                        report.scrubs.push(took);
                        asked = Some(Instant::now());
                        player.command(Command::Seek(to));
                    } else {
                        report.seeks.push(took);
                    }
                }
                other => println!("{after:8.3?} {other:?}"),
            }
        }

        let picture = player.frame_at(next);
        report.pictures += u64::from(picture.fresh);
        if picture.fresh && picture.frame.is_some_and(|f| f.hw_surface().is_some()) {
            report.hw_pictures += 1;
        }
        report.skipped = picture.skipped;
        let time = picture.frame.and_then(koma_ffmpeg::VideoFrame::pts);
        let recent = position.filter(|(at, _)| next.saturating_duration_since(*at) < RECENT);
        if let (Some(time), Some((at, media)), Some(_)) = (time, recent, playing_since) {
            let went = next.saturating_duration_since(at).as_nanos();
            let went = i128::try_from(went)? * i128::from(options.speed.thousandths()) / 1_000;
            let clock = i128::from(media.as_nanos()) + went;
            let behind = (clock - i128::from(time.as_nanos() - first)) / 1_000;
            let (least, most) = report.behind.unwrap_or((behind, behind));
            report.behind = Some((least.min(behind), most.max(behind)));
        }

        let lasted = playing_since.map_or(Duration::ZERO, |since| next - since);
        if matches!(state, PlayerState::Ended | PlayerState::Error(_)) {
            break;
        } else if lasted >= Duration::from_secs(1) && !options.seeks.is_empty() {
            let (to, is_drag) = options.seeks.pop().unwrap_or_default();
            let name = if is_drag { "scrub" } else { "seek" };
            println!("{:8.3?} {name} to {} ms", next - begin, to.as_millis());
            asked = Some(Instant::now());
            playing_since = None;
            if is_drag {
                dragged_to = Some(to);
                player.command(Command::Scrub(to));
            } else {
                player.command(Command::Seek(to));
            }
        } else if lasted >= Duration::from_secs(2) && has_seeks {
            break;
        }
    }

    let closing = Instant::now();
    drop(player);
    println!("closed after {:.1?}", closing.elapsed());
    Ok(report)
}

fn main() -> Result<(), Box<dyn Error>> {
    let options = Options::parse(std::env::args().skip(1))?;
    koma_ffmpeg::init()?;
    let (film, opener) = open(&options.file)?;
    let first = film
        .segments()
        .first()
        .map_or(0, |part| part.start.as_nanos());
    let (_gpu, hardware) = open_hardware(options.hw)?;
    let (tell, events) = mpsc::channel();
    let on_event = move |event| {
        // At the end nobody listens any longer.
        let _ = tell.send((Instant::now(), event));
    };
    let video = VideoConfig {
        hardware,
        staging_device: None,
    };
    let player = Player::with_video(opener, Box::new(CpalBackend::default()), video, on_event)?;
    let begin = Instant::now();
    player.command(Command::SetSpeed(options.speed));
    player.command(Command::Open {
        playable: film,
        at: MediaTime::ZERO,
        paused: false,
    });
    let report = play(player, &events, options, begin, first)?;
    report.print();
    Ok(())
}
