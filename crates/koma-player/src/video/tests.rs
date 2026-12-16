use std::ops::Range;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc;

use koma_core::Speed;
use koma_ffmpeg::Packet;

use super::*;
use crate::clock::{Clock, SharedClock, SystemClock};
use crate::frames::Shown;
use crate::packets::{Item, Part};
use crate::test_media::{H264_AAC_MP4, HEVC10_FEATURES_MKV, damaged, demuxer};
use crate::worker::Wake;

fn ms(millis: i64) -> MediaTime {
    MediaTime::from_millis(millis).unwrap()
}

type Queue = Arc<PacketQueue<VideoDecoder>>;

/// A video worker without its thread. Its clock runs from 0 in epoch 1 when it is told to.
struct Bench {
    worker: VideoWorker,
    frames: Arc<FrameQueue>,
    clock: Arc<SharedClock>,
    at: Arc<AtomicI64>,
    told: mpsc::Receiver<Input>,
    queue: Queue,
    shown: Shown,
    epoch: u32,
}

impl Bench {
    fn new() -> Self {
        Self::with_staging(None)
    }

    fn with_staging(staging_device: Option<wgpu::Device>) -> Self {
        let frames = Arc::new(FrameQueue::new());
        let stands = Clock::System(SystemClock::new(1, ms(-1), Speed::NORMAL));
        let clock = Arc::new(SharedClock::new(stands));
        let at = Arc::new(AtomicI64::new(0));
        let now: TimeSource = {
            let at = at.clone();
            Arc::new(move || at.load(Ordering::Relaxed))
        };
        let (tell, told) = mpsc::channel();
        let tell = move |input| tell.send(input).unwrap();
        let local = LocalClock::new(clock.clone());
        Self {
            worker: VideoWorker::new(frames.clone(), local, now, staging_device, tell),
            frames,
            clock,
            at,
            told,
            queue: queue(),
            shown: Shown::default(),
            epoch: 0,
        }
    }

    /// Begins an epoch with an empty queue.
    fn attach(&mut self, epoch: u32, from: Option<i64>) {
        (self.queue, self.epoch) = (queue(), epoch);
        self.worker.command(VideoCommand::Attach {
            epoch,
            queue: self.queue.clone(),
            from: from.map(ms),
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

    /// Lets the clock run from `media`.
    fn start(&self, media: i64) {
        let mut clock = SystemClock::new(1, ms(media), Speed::NORMAL);
        clock.run(self.at.load(Ordering::Relaxed), true);
        self.clock.set(Clock::System(clock));
    }

    fn later(&self, millis: i64) {
        self.at.fetch_add(millis * 1_000_000, Ordering::Relaxed);
    }

    /// Takes every picture when its time has come, and returns their times.
    fn watch(&mut self) -> Vec<i64> {
        let mut times = Vec::new();
        let mut heard = self.shown.media.as_millis();
        for _ in 0..1_000 {
            self.run();
            let clock = Position {
                epoch: self.epoch,
                media: ms(heard),
            };
            self.frames.take(&mut self.shown, Some(clock));
            if self.shown.fresh {
                heard = self.shown.media.as_millis();
                times.push(heard);
            } else if self.frames.len() == 0 {
                return times;
            }
            heard += 40;
        }
        panic!("the pictures never end");
    }

    fn told(&self) -> Vec<Level> {
        let level = |input| match input {
            Input::Level {
                lane: Lane::Video,
                level,
                epoch: 1,
            } => level,
            other => panic!("{other:?}"),
        };
        self.told.try_iter().map(level).collect()
    }
}

fn queue() -> Queue {
    Arc::new(PacketQueue::new(Wake::default(), Wake::default()))
}

/// Queues the decoder of `clip`'s picture, and the packets with these numbers.
fn fill(queue: &Queue, clip: &[u8], shift: i64, end: Option<i64>, numbers: Range<usize>) {
    let mut file = demuxer(clip);
    file.set_active_streams(&[0]);
    let part = Part {
        decoder: VideoDecoder::open(&file, 0, None).unwrap(),
        shift: ms(shift).as_nanos(),
        start: ms(shift),
        end: end.map(ms),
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

fn end(queue: &Queue) {
    queue.push_item(Item::End { until: ms(0) });
}

/// The times of `count` pictures of 40 ms from `first` on.
fn every_40(first: i64, count: i64) -> Vec<i64> {
    (0..count).map(|n| first + n * 40).collect()
}

#[test]
fn every_picture_comes_in_order() {
    for clip in [H264_AAC_MP4, HEVC10_FEATURES_MKV] {
        let mut bench = Bench::new();
        assert_eq!(bench.run(), REST);
        bench.attach(1, None);
        fill(&bench.queue, clip, 0, None, 0..99);
        end(&bench.queue);
        bench.run();
        assert_eq!(bench.frames.len(), ROOM);
        assert_eq!(bench.told(), [Level::Arrived, Level::Ready]);
        assert_eq!(bench.watch(), every_40(0, 50));
        assert_eq!(bench.told(), [Level::Ended]);
        assert_eq!(bench.run(), REST);
        assert_eq!(bench.told(), []);
    }
}

#[test]
fn playback_begins_with_the_picture_of_the_place() {
    for (from, first) in [
        (1_500, 1_480),
        (0, 0),
        (40, 40),
        (79, 40),
        (1_960, 1_960),
        (5_000, 1_960),
    ] {
        let mut bench = Bench::new();
        bench.attach(1, Some(from));
        fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
        end(&bench.queue);
        let count = (2_000 - first) / 40;
        assert_eq!(bench.watch(), every_40(first, count), "{from}");
        let ready = [Level::Arrived, Level::Ready, Level::Ended];
        let alone = [Level::Arrived, Level::Ended];
        let expected = if count > 1 { &ready[..] } else { &alone[..] };
        assert_eq!(bench.told(), expected, "{from}");
    }
    // The picture before the place stays until the next one, where one between them is lost.
    let mut bench = Bench::new();
    bench.attach(1, Some(1_000));
    fill(&bench.queue, H264_AAC_MP4, 0, Some(900), 0..25);
    fill(&bench.queue, H264_AAC_MP4, 1_100, None, 0..3);
    end(&bench.queue);
    assert_eq!(bench.watch()[..2], [880, 1_100]);
}

#[test]
fn parts_lose_no_picture() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    // The last pictures come out of the first decoder only when nothing follows there.
    fill(&bench.queue, H264_AAC_MP4, 0, Some(2_000), 0..99);
    fill(&bench.queue, HEVC10_FEATURES_MKV, 2_000, None, 0..99);
    end(&bench.queue);
    assert_eq!(bench.watch(), every_40(0, 100));
}

#[test]
fn pictures_outside_the_part_are_dropped() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    let mut file = demuxer(H264_AAC_MP4);
    file.set_active_streams(&[0]);
    let part = Part {
        decoder: VideoDecoder::open(&file, 0, None).unwrap(),
        shift: 0,
        // A picture that reaches into the part belongs to it: where a part starts, is rounded.
        start: MediaTime::from_nanos(ms(400).as_nanos() + 1_000),
        end: Some(ms(800)),
        sample_aspect: (1, 1),
    };
    bench.queue.push_item(Item::Part(Box::new(part)));
    let mut packet = Packet::new().unwrap();
    while file.read_packet(&mut packet).unwrap() {
        bench.queue.push(&mut packet, ms(0)).unwrap();
    }
    end(&bench.queue);
    assert_eq!(bench.watch(), every_40(400, 10));
}

#[test]
fn a_new_epoch_begins_at_once() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    bench.run();
    assert_eq!(bench.frames.len(), ROOM);
    bench.told();
    // Nobody has taken a picture.
    bench.attach(2, Some(1_000));
    assert_eq!(bench.frames.len(), 0);
    assert_eq!(bench.run(), REST);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    assert_eq!(bench.watch()[0], 1_000);
    assert_eq!(bench.shown.epoch, 2);

    bench.worker.command(VideoCommand::Detach);
    assert_eq!((bench.frames.len(), bench.run()), (0, REST));
}

#[test]
fn a_hidden_window_holds_nothing_up() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    end(&bench.queue);
    bench.run();
    assert_eq!(bench.frames.len(), ROOM);
    bench.start(0);
    let mut waits = Vec::new();
    while !bench.told().contains(&Level::Ended) {
        let wait = bench.run();
        // The next pictures take the room at once.
        assert!(bench.frames.len() == ROOM || waits.len() > 40);
        waits.push(wait);
        bench.later(i64::try_from(wait.as_millis()).unwrap());
        assert!(waits.len() < 60, "{waits:?}");
    }
    // It wakes once for each picture that is over.
    assert_eq!(waits[0], Duration::from_millis(40));
    assert!((40..=50).contains(&waits.len()), "{waits:?}");
    // Late by far it catches up.
    bench.later(10_000);
    assert_eq!(bench.run(), REST);
    bench.frames.trim(Position {
        epoch: 1,
        media: ms(9_000),
    });
    assert_eq!(bench.frames.len(), 1);
}

#[test]
fn a_clock_that_stands_is_looked_at_now_and_then() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    bench
        .clock
        .set(Clock::System(SystemClock::new(1, ms(10), Speed::NORMAL)));
    assert_eq!(bench.run(), Duration::from_millis(30));
    bench.later(30);
    assert_eq!(bench.run(), LOOK);
    // Of another epoch it says nothing.
    bench
        .clock
        .set(Clock::System(SystemClock::new(2, ms(90), Speed::NORMAL)));
    assert_eq!(bench.run(), LOOK);
    assert_eq!(bench.frames.len(), ROOM);
}

#[test]
fn wrong_times_hold_nothing_up() {
    // Six pictures stamped far ahead fill the queue.
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 90_000, None, 0..7);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    bench.start(0);
    bench.run();
    let mut shown = Shown::default();
    bench.frames.take(
        &mut shown,
        Some(Position {
            epoch: 1,
            media: ms(0),
        }),
    );
    assert_eq!(shown.media, ms(90_000));
    for at in [40, 80, 120] {
        bench.later(40);
        bench.run();
        bench.frames.take(
            &mut shown,
            Some(Position {
                epoch: 1,
                media: ms(at),
            }),
        );
        assert_eq!(shown.media, ms(at));
    }
}

#[test]
fn it_says_when_it_runs_dry() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..0);
    assert_eq!(bench.run(), REST);
    // Nothing has been ready yet, so nothing can be missed.
    bench.start(0);
    bench.later(5_000);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.told(), []);

    let mut bench = Bench::new();
    bench.attach(1, None);
    let mut file = demuxer(HEVC10_FEATURES_MKV);
    file.set_active_streams(&[0]);
    let decoder = VideoDecoder::open(&file, 0, std::num::NonZeroU32::new(1)).unwrap();
    let part = Part {
        decoder,
        shift: 0,
        start: ms(0),
        end: None,
        sample_aspect: (1, 1),
    };
    bench.queue.push_item(Item::Part(Box::new(part)));
    let mut packet = Packet::new().unwrap();
    let mut feed = |queue: &Queue, count| {
        for _ in 0..count {
            file.read_packet(&mut packet).unwrap();
            queue.push(&mut packet, ms(0)).unwrap();
        }
    };
    feed(&bench.queue, 12);
    bench.start(0);
    bench.watch();
    assert_eq!(bench.told(), [Level::Arrived, Level::Ready]);
    // The last picture is still on.
    let end = bench.worker.playing.as_ref().unwrap().end;
    bench.later(end.as_millis() - 10);
    assert_eq!(bench.run(), Duration::from_millis(10));
    assert_eq!(bench.told(), []);
    bench.later(10);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.told(), [Level::Starved]);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.told(), []);
    // Two more pictures are enough again.
    feed(&bench.queue, 12);
    bench.watch();
    assert_eq!(bench.told(), [Level::Ready]);

    // Two are also enough to run dry. The next part makes the decoder give them.
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..2);
    fill(&bench.queue, H264_AAC_MP4, 900, None, 0..0);
    bench.start(0);
    bench.run();
    assert_eq!(bench.told(), [Level::Arrived, Level::Ready]);
    bench.later(900);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.told(), [Level::Starved]);
}

#[test]
fn damaged_packets_are_skipped() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(
        &bench.queue,
        &damaged(H264_AAC_MP4, 0, 3..20),
        0,
        None,
        0..99,
    );
    end(&bench.queue);
    let times = bench.watch();
    assert!(times.len() > 25 && times.is_sorted(), "{times:?}");
    assert_eq!(times.last(), Some(&1_960));
    assert_eq!(bench.told(), [Level::Arrived, Level::Ready, Level::Ended]);
    // Empty packets say nothing, not even that the stream ends.
    let mut bench = Bench::new();
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..0);
    bench
        .queue
        .push(&mut Packet::new().unwrap(), ms(0))
        .unwrap();
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    end(&bench.queue);
    assert_eq!(bench.watch().len(), 50);
}

#[test]
fn a_track_that_does_not_decode_is_broken() {
    let mut bench = Bench::new();
    bench.attach(1, None);
    // One part that claims to last 40 s.
    let mut file = demuxer(&damaged(H264_AAC_MP4, 0, 0..50));
    file.set_active_streams(&[0]);
    let decoder = VideoDecoder::open(&file, 0, None).unwrap();
    bench.queue.push_item(Item::Part(Box::new(Part {
        decoder,
        shift: 0,
        start: ms(0),
        end: None,
        sample_aspect: (1, 1),
    })));
    let mut packet = Packet::new().unwrap();
    for n in 0..100 {
        if n % 50 == 0 {
            file.seek(ms(0)).unwrap();
        }
        assert!(file.read_packet(&mut packet).unwrap());
        let now = packet.dts().unwrap().as_nanos();
        packet.shift(MediaTime::from_nanos(n * 400_000_000 - now));
        bench.queue.push(&mut packet, ms(0)).unwrap();
    }
    assert_eq!(bench.run(), REST);
    let error = PlaybackError::InvalidData;
    assert_eq!(bench.told(), [Level::Broken(error)]);
    // The demux thread need not wait for this queue any longer.
    assert_eq!(bench.queue.load(), None);
}

#[test]
fn a_track_without_data_ends_at_once() {
    let mut bench = Bench::new();
    bench.attach(1, Some(500));
    bench.queue.push_item(Item::Quiet { until: ms(700) });
    end(&bench.queue);
    assert_eq!(bench.run(), REST);
    assert_eq!(bench.told(), [Level::Ended]);
}

#[test]
fn should_skip_non_ref_only_when_more_than_one_second_before_target() {
    assert!(!should_skip_non_ref(None, None));
    assert!(!should_skip_non_ref(Some(ms(2_000)), None));
    assert!(!should_skip_non_ref(None, Some(ms(0))));
    assert!(!should_skip_non_ref(Some(ms(2_000)), Some(ms(2_000))));
    assert!(!should_skip_non_ref(Some(ms(2_000)), Some(ms(2_500))));
    assert!(!should_skip_non_ref(Some(ms(2_000)), Some(ms(1_000))));
    assert!(should_skip_non_ref(
        Some(ms(2_000)),
        Some(MediaTime::from_nanos(999_999_999))
    ));
    assert!(should_skip_non_ref(Some(ms(5_000)), Some(ms(0))));
}

/// Copies all three planes of a software `VideoFrame` for exact pixel comparison.
fn copy_planes(frame: &VideoFrame) -> [Vec<u8>; 3] {
    std::array::from_fn(|i| frame.plane(i).unwrap().data.to_vec())
}

#[test]
fn accurate_seek_skipping_non_ref_matches_unskipped_frame_and_pts() {
    // Decode H264_AAC_MP4 without skipping and capture the exact frame at 1520 ms.
    let mut file = demuxer(H264_AAC_MP4);
    file.set_active_streams(&[0]);
    let mut decoder = VideoDecoder::open(&file, 0, None).unwrap();
    let mut packet = Packet::new().unwrap();
    let mut raw = VideoFrame::new().unwrap();
    let mut expected_planes = None;
    let mut push_and_drain = |decoder: &mut VideoDecoder, raw: &mut VideoFrame| {
        while decoder.receive_frame(raw).unwrap() == koma_ffmpeg::ReceiveOutcome::Frame {
            if raw.pts() == Some(ms(1_520)) {
                expected_planes = Some(copy_planes(raw));
            }
        }
    };
    while file.read_packet(&mut packet).unwrap() {
        decoder.send_packet(&packet).unwrap();
        push_and_drain(&mut decoder, &mut raw);
    }
    decoder.send_end_of_stream().unwrap();
    push_and_drain(&mut decoder, &mut raw);
    let expected_planes = expected_planes.expect("reference 1520 ms frame present");

    // Accurate seek to 1520 ms from packet 0 crosses the > 1 s skip threshold and disables skipping within 1 s.
    let mut bench = Bench::new();
    bench.attach(1, Some(1_520));
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    end(&bench.queue);
    bench.run();
    assert_eq!(
        bench
            .worker
            .playing
            .as_ref()
            .expect("playing")
            .decoding
            .skip_log(),
        [true, false],
        "accurate seek enables skipping far ahead, then restores it for the target"
    );
    bench.frames.take(
        &mut bench.shown,
        Some(Position {
            epoch: 1,
            media: ms(1_520),
        }),
    );
    assert_eq!(bench.shown.media, ms(1_520));
    let actual = bench.shown.frame.as_ref().expect("seeked frame present");
    assert_eq!(actual.pts(), Some(ms(1_520)));
    assert_eq!(copy_planes(actual), expected_planes);
}

#[test]
fn staging_stages_software_frames_rebuilds_on_format_change_and_handles_full_ring() {
    assert_eq!(STAGING_SLOTS, 8, "ROOM waiting + shown + being written");
    let gpu = koma_render::open_device().expect("test GPU adapter");
    let mut bench = Bench::with_staging(Some(gpu.device.clone()));
    bench.attach(1, None);
    // Switch from 8-bit Yuv420p to 10-bit Yuv420p10 across two parts to exercise staging rebuild.
    fill(&bench.queue, H264_AAC_MP4, 0, Some(80), 0..10);
    fill(&bench.queue, HEVC10_FEATURES_MKV, 80, Some(160), 0..10);
    end(&bench.queue);
    bench.run();

    let mut staged_count = 0;
    for at in [0, 40, 80, 120] {
        bench.frames.take(
            &mut bench.shown,
            Some(Position {
                epoch: 1,
                media: ms(at),
            }),
        );
        assert!(bench.shown.fresh, "at {at} ms");
        assert!(
            bench.shown.staged.is_some(),
            "expected staged slot at {at} ms"
        );
        staged_count += 1;
        // Dropping the taken slot returns its buffer to the staging pool after poll.
        bench.shown.staged = None;
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        bench.run();
    }
    assert_eq!(staged_count, 4);

    // Direct `stage_frame` check: empty frame (`PixelFormat::Other`) yields `None`, and filling all
    // slots degrades cleanly to `None` (`StagingFull`) without discarding the ring.
    let mut ring = None;
    let empty = VideoFrame::new().unwrap();
    assert!(stage_frame(&gpu.device, &mut ring, &empty, (1, 1)).is_none());
    assert!(ring.is_none());

    let software = bench.shown.frame.as_ref().expect("software frame shown");
    let mut held = Vec::new();
    held.push(stage_frame(&gpu.device, &mut ring, software, (1, 1)).expect("free slot"));
    assert!(
        ring.is_some(),
        "staging ring is built for the software frame"
    );
    assert!(stage_frame(&gpu.device, &mut ring, &empty, (1, 1)).is_none());
    let mut fake_hw = VideoFrame::new().unwrap();
    fake_hw.set_fake_hw_surface();
    assert!(stage_frame(&gpu.device, &mut ring, &fake_hw, (1, 1)).is_none());
    assert!(
        ring.is_some(),
        "unsupported and hardware frames must not discard the software staging ring"
    );
    for _ in 1..STAGING_SLOTS {
        held.push(stage_frame(&gpu.device, &mut ring, software, (1, 1)).expect("free slot"));
    }
    assert!(stage_frame(&gpu.device, &mut ring, software, (1, 1)).is_none());
    assert!(ring.is_some());
    drop(held);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    assert!(stage_frame(&gpu.device, &mut ring, software, (1, 1)).is_some());
}

#[test]
fn a_full_staging_ring_still_advances_software_pictures_for_direct_upload() {
    let gpu = koma_render::open_device().expect("test GPU adapter");
    let mut bench = Bench::with_staging(Some(gpu.device.clone()));
    bench.attach(1, None);
    fill(&bench.queue, H264_AAC_MP4, 0, None, 0..99);
    end(&bench.queue);
    bench.worker.staging = Some(
        koma_render::Staging::new(&gpu.device, koma_core::PixelFormat::Yuv420p, 320, 240, 1)
            .unwrap(),
    );
    bench.run();

    bench.frames.take(
        &mut bench.shown,
        Some(Position {
            epoch: 1,
            media: ms(0),
        }),
    );
    assert!(bench.shown.fresh);
    let held = bench
        .shown
        .staged
        .take()
        .expect("first software frame staged");
    bench.frames.take(
        &mut bench.shown,
        Some(Position {
            epoch: 1,
            media: ms(40),
        }),
    );
    assert!(bench.shown.fresh);
    assert!(
        bench.shown.staged.is_none(),
        "a full staging ring degrades to direct upload"
    );
    let frame = bench
        .shown
        .frame
        .as_ref()
        .expect("software picture present");
    assert_eq!(source_frame(frame, (1, 1)).check(), Ok(()));
    drop(held);
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
}
