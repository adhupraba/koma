use std::ops::Range;
use std::sync::mpsc;

use koma_audio::{ClockReader, OutputError};
use koma_core::PlaybackError;
use koma_ffmpeg::{Packet, StreamKind};

use super::*;
use crate::core::{Lane, Level};
use crate::packets::{Item, Part};
use crate::test_media::{
    AV1_FLAC_MKV, FakeDevice, H264_AAC_MP4, HEVC10_FEATURES_MKV, SINES, damaged, demuxer,
};
use crate::worker::Wake;

/// Frames that the fade at the start changes, and by which the limiter delays everything.
const FADE: usize = 240;

/// Frames in a second.
const RATE: usize = 48_000;

fn ms(millis: i64) -> MediaTime {
    MediaTime::from_millis(millis).unwrap()
}

type Queue = Arc<PacketQueue<AudioDecoder>>;

/// A sound worker without its thread, on a device that the test runs.
struct Bench {
    worker: AudioWorker,
    device: FakeDevice,
    told: mpsc::Receiver<Message>,
    queue: Queue,
    reader: Option<ClockReader>,
    /// What was heard since the last [`attach`](Self::attach), without the limiter's delay.
    heard: Vec<f32>,
}

impl Bench {
    /// Without a stream yet.
    fn closed(rate: u32, channels: u16) -> Self {
        let device = FakeDevice::new(rate, channels);
        let (tell, told) = mpsc::channel();
        let tell = move |message| tell.send(message).unwrap();
        Self {
            worker: AudioWorker::new(Box::new(device.clone()), Instant::now(), tell),
            device,
            told,
            queue: queue(),
            reader: None,
            heard: Vec::new(),
        }
    }

    /// On a stereo device of 48 kHz that plays.
    fn new() -> Self {
        let mut bench = Self::closed(48_000, 2);
        bench.open(1);
        bench
    }

    fn open(&mut self, number: u32) {
        self.worker.command(AudioCommand::Open(number));
        let Ok(Message::Sound(Sound {
            device,
            reader,
            controls,
        })) = self.told.try_recv()
        else {
            panic!("no sound");
        };
        assert_eq!(device, number);
        self.reader = Some(reader);
        controls.set_paused(false);
    }

    /// Begins an epoch with an empty queue.
    fn attach(&mut self, epoch: u32, from: i64) {
        self.queue = queue();
        self.heard.clear();
        self.worker.command(AudioCommand::Attach {
            epoch,
            queue: self.queue.clone(),
            from: ms(from),
        });
    }

    /// Works until it waits; returns for how long.
    fn run(&mut self) -> Duration {
        for _ in 0..10_000 {
            if let Step::Wait(time) = self.worker.step() {
                return time;
            }
        }
        panic!("the worker never waits");
    }

    /// Lets the device play for so long, while the worker does its work.
    fn play(&mut self, millis: usize) {
        for _ in 0..millis / 10 {
            self.run();
            self.heard.extend(self.device.play().unwrap());
        }
    }

    /// The media time at the end of what the device took. The limiter keeps the last 5 ms for a moment.
    fn position(&mut self) -> MediaTime {
        let at = self.device.lock().at + 5_000_000;
        let reader = self.reader.as_mut().unwrap();
        reader.position(at).unwrap().media
    }

    fn is_finished(&mut self) -> bool {
        let at = self.device.lock().at;
        self.reader.as_mut().unwrap().is_finished(at)
    }

    /// The frames heard, counted from the start of the epoch.
    fn frames(&self, range: Range<usize>) -> &[f32] {
        &self.heard[(range.start + FADE) * 2..(range.end + FADE) * 2]
    }

    /// What the worker told the core.
    fn told(&self) -> Vec<Input> {
        let input = |message| match message {
            Message::Input(input) => input,
            _ => panic!("another device"),
        };
        self.told.try_iter().map(input).collect()
    }

    fn levels(&self) -> Vec<Level> {
        let level = |input| match input {
            Input::Level {
                epoch: 1,
                lane: Lane::Audio,
                level,
            } => level,
            other => panic!("{other:?}"),
        };
        self.told().into_iter().map(level).collect()
    }
}

fn queue() -> Queue {
    Arc::new(PacketQueue::new(Wake::default(), Wake::default()))
}

/// Where the sound of a clip goes, in milliseconds.
#[derive(Clone, Copy)]
struct To {
    shift: i64,
    start: i64,
    end: Option<i64>,
}

/// The whole clip from this time on.
fn at(start: i64) -> To {
    To {
        shift: start,
        start,
        end: None,
    }
}

/// Queues the decoder of `clip`'s first sound, and the packets with these numbers.
fn fill(queue: &Queue, clip: &[u8], to: To, numbers: Range<usize>) {
    let mut file = demuxer(clip);
    let is_sound = |kind: &StreamKind| matches!(kind, StreamKind::Audio(_));
    let mut streams = file.info().streams.iter();
    let stream = streams.position(|stream| is_sound(&stream.kind)).unwrap();
    file.set_active_streams(&[stream]);
    let part = Part {
        decoder: AudioDecoder::open(&file, stream).unwrap(),
        shift: ms(to.shift).as_nanos(),
        start: ms(to.start),
        end: to.end.map(ms),
        sample_aspect: (1, 1),
    };
    queue.push_item(Item::Part(Box::new(part)));
    let mut packet = Packet::new().unwrap();
    let mut number = 0;
    while file.read_packet(&mut packet).unwrap() {
        if numbers.contains(&number) {
            queue.push(&mut packet, ms(0)).unwrap();
        }
        number += 1;
    }
}

fn end(queue: &Queue, until: i64) {
    queue.push_item(Item::End { until: ms(until) });
}

/// The FLAC clip's sound from frame `from` to `to`.
fn sines(range: Range<usize>) -> Vec<f32> {
    let samples = SINES.chunks_exact(2);
    let samples = samples.map(|two| f32::from(i16::from_le_bytes([two[0], two[1]])) / 32_768.0);
    let count = range.len() * 2;
    samples.skip(range.start * 2).take(count).collect()
}

#[track_caller]
fn same(heard: &[f32], expected: &[f32]) {
    assert_eq!(heard.len(), expected.len());
    let other = heard
        .iter()
        .zip(expected)
        .position(|(a, b)| a.to_bits() != b.to_bits());
    assert_eq!(other, None, "of {} samples", heard.len());
}

#[track_caller]
fn silent(heard: &[f32]) {
    assert!(heard.iter().all(|sample| sample.abs() < f32::MIN_POSITIVE));
}

#[test]
fn the_sound_comes_out_as_it_is() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    end(&bench.queue, 1_500);
    // The ring is full, and there is no more to do for a while.
    assert_eq!(bench.run(), FULL);
    assert_eq!(bench.levels(), [Level::Ready]);
    bench.play(1_400);
    same(bench.frames(FADE..RATE), &sines(FADE..RATE));
    // The film goes on after the sound.
    silent(bench.frames(RATE + FADE..RATE + 10_000));
    assert_eq!(bench.levels(), [Level::Ended]);
    assert!(!bench.is_finished());
    bench.play(130);
    assert!(bench.is_finished());
    assert_eq!(bench.position(), ms(1_500));
    assert_eq!(bench.run(), REST);
}

#[test]
fn the_sound_begins_exactly_at_the_place() {
    for from in [500, 333] {
        let mut bench = Bench::new();
        bench.attach(1, from);
        fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
        bench.play(400);
        let first = usize::try_from(from).unwrap() * RATE / 1_000;
        same(
            bench.frames(FADE..10_000),
            &sines(first + FADE..first + 10_000),
        );
    }
}

#[test]
fn parts_follow_without_a_gap() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    // The first one is cut at its end, and of the second one the beginning belongs to the time before it.
    let first = To {
        end: Some(500),
        ..at(0)
    };
    let second = To {
        shift: 250,
        start: 500,
        end: None,
    };
    fill(&bench.queue, AV1_FLAC_MKV, first, 0..99);
    fill(&bench.queue, AV1_FLAC_MKV, second, 0..99);
    end(&bench.queue, 1_250);
    bench.play(1_200);
    let half = RATE / 2;
    same(bench.frames(FADE..half), &sines(FADE..half));
    same(
        bench.frames(half..half + 30_000),
        &sines(half / 2..half / 2 + 30_000),
    );
}

#[test]
fn another_format_goes_on_at_its_time() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    // 5.1, then stereo.
    let first = To {
        end: Some(1_000),
        ..at(0)
    };
    fill(&bench.queue, HEVC10_FEATURES_MKV, first, 0..999);
    fill(&bench.queue, AV1_FLAC_MKV, at(1_000), 0..99);
    end(&bench.queue, 2_000);
    bench.play(2_100);
    let loud = |heard: &[f32]| heard.iter().any(|sample| sample.abs() > 0.01);
    assert!(bench.frames(RATE / 10..RATE).chunks(2_000).all(loud));
    // The 5.1 clip rounds its times, so the next sound can be off by as much as the writer lets pass.
    let start = sines(0..1_000);
    let begins = |late: &usize| *bench.frames(RATE + late..RATE + late + 1_000) == start;
    let late = (0..FADE).find(begins).unwrap();
    same(
        bench.frames(RATE + late..2 * RATE - FADE),
        &sines(0..RATE - FADE - late),
    );
    assert!(bench.is_finished());
    assert_eq!(bench.levels(), [Level::Ready, Level::Ended]);
}

#[test]
fn silence_keeps_the_clock_going() {
    let mut bench = Bench::new();
    bench.attach(1, 1_000);
    bench.queue.push_item(Item::Quiet { until: ms(3_950) });
    // One that is over already says nothing.
    bench.queue.push_item(Item::Quiet { until: ms(2_000) });
    bench.queue.push_item(Item::Quiet { until: ms(7_000) });
    fill(&bench.queue, AV1_FLAC_MKV, at(7_000), 0..99);
    assert_eq!(bench.run(), FULL);
    assert_eq!(bench.levels(), [Level::Ready]);
    bench.play(3_000);
    assert_eq!(bench.position(), ms(4_000));
    bench.play(3_500);
    silent(bench.frames(0..6 * RATE));
    same(
        bench.frames(6 * RATE + FADE..6 * RATE + 20_000),
        &sines(FADE..20_000),
    );
    assert_eq!(bench.levels(), []);
}

#[test]
fn the_clock_goes_on_after_the_sound_has_stopped() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    bench.queue.push_item(Item::Quiet { until: ms(60_000) });
    bench.play(5_000);
    assert_eq!(bench.position(), ms(5_000));
    assert_eq!(bench.levels(), [Level::Ready]);
    silent(bench.frames(RATE + FADE..4 * RATE));
}

#[test]
fn another_rate_of_the_device_leaves_no_joints() {
    let mut bench = Bench::closed(44_100, 2);
    bench.open(1);
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    bench.play(800);
    // 1000 Hz on the left. Each sample of a sine follows from the two before it.
    let left: Vec<_> = bench.heard[4_000..].chunks(2).map(|two| two[0]).collect();
    let turn = 2.0 * (std::f32::consts::TAU * 1_000.0 / 44_100.0).cos();
    let off = left.windows(3).map(|s| (s[2] - (turn * s[1] - s[0])).abs());
    let most = off.fold(0.0, f32::max);
    // The 16 bits of the clip account for half of it. A converter that began anew with each block would give four times as much.
    assert!(most < 1e-4, "{most}");
}

#[test]
fn silence_after_sound_before_the_place_begins_at_the_place() {
    let mut bench = Bench::new();
    bench.attach(1, 12_000);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..4);
    bench.queue.push_item(Item::Quiet { until: ms(14_000) });
    fill(&bench.queue, AV1_FLAC_MKV, at(14_000), 0..99);
    bench.play(2_500);
    assert_eq!(bench.position(), ms(14_500));
    silent(bench.frames(0..2 * RATE));
    same(
        bench.frames(2 * RATE + FADE..2 * RATE + 20_000),
        &sines(FADE..20_000),
    );
}

#[test]
fn a_film_without_sound_data_plays_to_its_end() {
    let mut bench = Bench::new();
    bench.attach(1, 1_000);
    end(&bench.queue, 2_000);
    bench.run();
    assert_eq!(bench.levels(), [Level::Ended]);
    bench.play(990);
    assert!(!bench.is_finished());
    bench.play(20);
    assert!(bench.is_finished());
    assert_eq!(bench.position(), ms(2_000));
}

#[test]
fn damaged_packets_leave_silence_of_their_length() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    let clip = damaged(AV1_FLAC_MKV, 1, 4..6);
    fill(&bench.queue, &clip, at(0), 0..99);
    bench.play(900);
    let length = flac_frames();
    same(bench.frames(FADE..4 * length), &sines(FADE..4 * length));
    silent(bench.frames(4 * length + FADE..6 * length));
    same(
        bench.frames(6 * length + FADE..40_000),
        &sines(6 * length + FADE..40_000),
    );
}

/// How many frames a packet of the FLAC clip has.
fn flac_frames() -> usize {
    let mut file = demuxer(AV1_FLAC_MKV);
    file.set_active_streams(&[1]);
    let mut packet = Packet::new().unwrap();
    let mut times = Vec::new();
    while file.read_packet(&mut packet).unwrap() {
        times.push(packet.pts().unwrap().as_millis());
    }
    let length = usize::try_from(times[6]).unwrap() * RATE / 6_000;
    assert_eq!(length % 64, 0, "{times:?}");
    length
}

#[test]
fn a_new_epoch_begins_at_once() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    bench.play(100);
    assert_eq!(bench.position(), ms(100));
    bench.attach(2, 700);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    bench.play(100);
    let position = bench.position();
    assert!((790..=800).contains(&position.as_millis()), "{position:?}");
    let told = bench.told();
    let ready = |epoch| Input::Level {
        epoch,
        lane: Lane::Audio,
        level: Level::Ready,
    };
    assert_eq!(told, [ready(1), ready(2)]);

    bench.worker.command(AudioCommand::Detach);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.told(), []);
}

#[test]
fn it_says_when_it_runs_dry() {
    let mut bench = Bench::new();
    assert_eq!(bench.run(), REST);
    bench.attach(1, 0);
    assert_eq!(bench.run(), REST);
    let length = flac_frames();
    let enough = (RATE / 10).div_ceil(length);
    // One packet less than 100 ms: nothing has been ready yet, so nothing can be missed.
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..enough - 1);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.levels(), []);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), enough - 1..enough);
    assert_eq!(bench.run(), LOW);
    assert_eq!(bench.levels(), [Level::Ready]);
    let left = enough * length / 480;
    bench.play(left * 10);
    assert_eq!(bench.run(), LOW);
    assert_eq!(bench.levels(), []);
    bench.play(10);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.levels(), [Level::Starved]);
    assert_eq!(bench.run(), REST);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), enough..99);
    bench.run();
    assert_eq!(bench.levels(), [Level::Ready]);

    // Exactly 100 ms are enough.
    for (millis, levels) in [(99, &[][..]), (100, &[Level::Ready][..])] {
        let mut bench = Bench::new();
        bench.attach(1, 0);
        bench.queue.push_item(Item::Quiet { until: ms(millis) });
        bench.run();
        assert_eq!(bench.levels(), levels, "{millis}");
    }
}

#[test]
fn without_a_device_nothing_waits() {
    let mut bench = Bench::closed(48_000, 2);
    bench.device.lock().info = Err(OutputError::NoDevice);
    let failed = |device, error| Input::Output {
        device,
        result: Err(error),
    };
    bench.worker.command(AudioCommand::Open(1));
    assert_eq!(bench.told(), [failed(1, OutputError::NoDevice)]);
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    assert_eq!(bench.run(), REST);
    // The demux thread need not wait for this queue.
    assert_eq!(bench.queue.load(), None);
    for command in [
        AudioCommand::Suspend,
        AudioCommand::Resume,
        AudioCommand::Detach,
        AudioCommand::Close,
    ] {
        bench.worker.command(command);
    }
    assert_eq!(bench.told(), []);

    let mut bench = Bench::closed(48_000, 2);
    bench.device.lock().open = Err(OutputError::Busy);
    bench.worker.command(AudioCommand::Open(2));
    assert_eq!(bench.told(), [failed(2, OutputError::Busy)]);
    bench.device.lock().open = Ok(());
    bench.device.lock().play = Err(OutputError::Denied);
    bench.worker.command(AudioCommand::Open(3));
    assert_eq!(bench.told(), [failed(3, OutputError::Denied)]);
    bench.device.lock().play = Ok(());
    bench.open(4);
}

#[test]
fn a_lost_device_is_told_with_its_number() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    bench.play(100);
    bench.levels();
    bench.device.lose();
    assert_eq!(bench.told(), [Input::OutputLost { device: 1 }]);
    // The next one takes its place.
    bench.open(2);
    bench.attach(2, 500);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    bench.play(300);
    let half = RATE / 2;
    same(
        bench.frames(FADE..10_000),
        &sines(half + FADE..half + 10_000),
    );
    bench.worker.command(AudioCommand::Close);
    assert_eq!(bench.device.play(), None);
    assert_eq!(bench.run(), REST);
}

#[test]
fn the_speed_reaches_the_clock() {
    let mut bench = Bench::closed(48_000, 2);
    let double = Speed::new(2_000).unwrap();
    // It also counts for a device that opens later.
    bench.worker.command(AudioCommand::Speed(double));
    bench.open(1);
    bench.attach(1, 0);
    fill(&bench.queue, H264_AAC_MP4, at(0), 0..999);
    bench.play(400);
    assert_eq!(bench.position(), ms(800));
    bench.worker.command(AudioCommand::Speed(Speed::NORMAL));
    bench.play(400);
    let position = bench.position().as_millis();
    // What the ring held still plays at the old speed.
    assert!((1_300..=1_450).contains(&position), "{position}");
}

#[test]
fn a_device_sleeps_and_wakes() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    assert_eq!(bench.run(), FULL);
    bench.levels();
    bench.worker.command(AudioCommand::Suspend);
    assert_eq!(bench.device.play(), None);
    // Nothing takes the sound, so there is nothing to look for.
    assert_eq!(bench.run(), REST);
    bench.worker.command(AudioCommand::Resume);
    let answer = |result| Input::Output { device: 1, result };
    assert_eq!(bench.told(), [answer(Ok(()))]);
    assert_eq!(bench.run(), FULL);
    bench.play(300);
    same(bench.frames(FADE..10_000), &sines(FADE..10_000));

    // Nor does anything run out while it sleeps.
    bench.attach(2, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..2);
    bench.play(10);
    assert_eq!(bench.run(), LOW);
    bench.told();
    bench.worker.command(AudioCommand::Suspend);
    assert_eq!(bench.run(), REST);
    bench.device.lock().play = Err(OutputError::NoDevice);
    bench.worker.command(AudioCommand::Resume);
    assert_eq!(bench.told(), [answer(Err(OutputError::NoDevice))]);
}

#[test]
fn a_device_that_does_not_wake_takes_no_more_packets() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    bench.run();
    bench.levels();
    bench.worker.command(AudioCommand::Suspend);
    bench.device.lock().play = Err(OutputError::NoDevice);
    bench.worker.command(AudioCommand::Resume);
    bench.told();
    // The demux thread need not wait for the queue of this epoch, nor for those of the next ones.
    assert_eq!(bench.queue.load(), None);
    bench.attach(2, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..9);
    assert_eq!(bench.queue.load(), None);
    // Nor does the thread look at the dead device.
    assert_eq!(bench.run(), REST);
}

#[test]
fn an_epoch_that_is_dropped_lets_its_queue_go() {
    let mut bench = Bench::new();
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..9);
    bench.worker.command(AudioCommand::Detach);
    assert_eq!(bench.queue.load(), None);
}

#[test]
fn a_track_that_cannot_be_played_is_broken() {
    // No sound can be converted to this rate.
    let mut bench = Bench::closed(500, 2);
    bench.open(1);
    bench.attach(1, 0);
    fill(&bench.queue, AV1_FLAC_MKV, at(0), 0..99);
    assert_eq!(bench.run(), REST);
    assert_eq!(
        bench.levels(),
        [Level::Broken(PlaybackError::UnsupportedCodec)]
    );
    assert_eq!(bench.queue.load(), None);

    // Nor can one whose data is nothing but noise.
    let mut bench = Bench::new();
    bench.attach(1, 0);
    let noise = damaged(AV1_FLAC_MKV, 1, 0..99);
    fill(&bench.queue, &noise, at(0), 0..0);
    let mut file = demuxer(&noise);
    file.set_active_streams(&[1]);
    let mut packet = Packet::new().unwrap();
    for second in 0..50 {
        file.seek(ms(0)).unwrap();
        assert!(file.read_packet(&mut packet).unwrap());
        let now = packet.pts().unwrap().as_nanos();
        packet.shift(MediaTime::from_nanos(ms(second * 1_000).as_nanos() - now));
        bench.queue.push(&mut packet, ms(0)).unwrap();
    }
    assert_eq!(bench.run(), REST);
    let broken = Level::Broken(PlaybackError::InvalidData);
    assert_eq!(bench.levels(), [broken]);
}
