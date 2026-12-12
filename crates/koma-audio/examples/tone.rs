//! Plays a tone on each speaker in turn and compares the audio clock with the system's, to check a sound device by hand.
//!
//! `cargo run -p koma-audio --example tone -- [speed in thousandths]`

// A developer's tool reports on the terminal.
#![allow(clippy::print_stdout)]

use std::error::Error;
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use koma_audio::device::plan;
use koma_audio::{Backend, CpalBackend, Speed, pipe};
use koma_core::{ChannelPosition, MediaTime};

/// Not the usual device rate, so the resampler works too.
const RATE: u32 = 44_100;

/// Frames in each block: 10 ms.
const BLOCK: u32 = RATE / 100;

/// Blocks for each speaker: 1 s.
const TURN: u32 = 100;

fn main() -> Result<(), Box<dyn Error>> {
    let speed = std::env::args()
        .nth(1)
        .map_or(Ok(1_000), |arg| arg.parse())?;
    let speed = Speed::new(speed).ok_or("the speed must be 250 to 2000")?;

    let mut backend = CpalBackend::default();
    let device = backend.device()?;
    let plan = plan(device);
    let speakers: Vec<ChannelPosition> = (plan.format.layout.iter().copied())
        .filter(|speaker| *speaker != ChannelPosition::Unknown)
        .collect();
    println!(
        "{device:?}, buffer {:?}, speakers {speakers:?}",
        plan.buffer
    );

    let (mut writer, renderer, mut clock, controls) = pipe(&plan.format);
    writer.set_source(RATE, speakers.len(), &speakers)?;
    writer.set_speed(speed);
    writer.flush(1, MediaTime::ZERO);
    controls.set_paused(true);

    let origin = Instant::now();
    let now = || i64::try_from(origin.elapsed().as_nanos()).unwrap_or(i64::MAX);
    let ended = Box::new(|error| println!("ended: {error}"));
    let stream = backend.open(&plan, renderer, origin, ended)?;
    stream.play()?;
    controls.set_paused(false);

    let mut first = None;
    let mut frame = 0_u32;
    for block in 0..TURN * u32::try_from(speakers.len())? {
        let speaker = (block / TURN) as usize;
        // A different tone for each speaker: 400 Hz, 500 Hz and so on.
        let pitch = 400 + 100 * (block / TURN);
        let mut samples = vec![0.0; BLOCK as usize * speakers.len()];
        for out in samples.chunks_exact_mut(speakers.len()) {
            // The remainder is far below 2^24, so it is exact.
            #[allow(clippy::cast_precision_loss)]
            let turn = (frame * pitch % RATE) as f32 / RATE as f32;
            out[speaker] = 0.1 * (TAU * turn).sin();
            frame = (frame + 1) % RATE;
        }
        while !writer.drain() {
            std::thread::sleep(Duration::from_millis(5));
        }
        writer.write(&samples, None);
        let at = now();
        if let Some(position) = clock.position(at).filter(|_| block % 50 == 49) {
            let media = position.media.as_nanos();
            let (at_first, media_first) = *first.get_or_insert((at, media));
            let wanted = (at - at_first) * i64::from(speed.thousandths()) / 1_000;
            let off = (media - media_first - wanted) / 1_000;
            println!("heard {} ms, {off} us off", media / 1_000_000);
        }
    }
    writer.finish(None);
    let end = Instant::now() + Duration::from_secs(5);
    while !(writer.drain() && clock.is_finished(now())) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    println!(
        "underruns {}, failed {}",
        controls.underruns(),
        controls.has_failed()
    );
    Ok(())
}
