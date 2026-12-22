use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::{iter, slice};

use koma_core::fakes::MemoryRandomAccess;
use koma_core::{PlaybackError, TrackKind, TrackSource};
use koma_ffmpeg::{ReceiveOutcome, VideoFrame};
use koma_subs::{VideoColour, VideoMatrix};

use super::*;
use crate::core::Lane;
use crate::packets::Load;
use crate::resolve::playable;
use crate::subtitles::{
    FONT_LIMIT, STORE_LIMIT, StoredPacket, SubtitleSource, VideoGeometry, fonts,
};
use crate::test_media::{
    H264_AAC_MP4, H264_AAC_TS, HEVC10_FEATURES_MKV, SUBS_ASS_FONT_MKV, SUBS_BITMAP_MKV,
    SUBS_MOVTEXT_MP4, demuxer, info, path, ts,
};
use crate::worker::{OwnThreads, Wake, spawn};

const VIDEO: Option<TrackId> = Some(TrackId(0));
const AUDIO: Option<TrackId> = Some(TrackId(1));
const LOST: SourceError = SourceError::Unavailable;

fn ms(millis: i64) -> MediaTime {
    MediaTime::from_millis(millis).unwrap()
}

/// What a queue gave, with Playable times in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Got {
    Part { start: i64, end: Option<i64> },
    Packet { at: i64, key: bool },
    Quiet(i64),
    End(i64),
}
use Got::{End, Packet as Data, Quiet};

/// Takes everything out of a queue. `shift` is that of the current part.
fn drain<D>(queue: &PacketQueue<D>, shift: &mut i64) -> Vec<Got> {
    let mut packet = Packet::new().unwrap();
    let mut got = Vec::new();
    while let Some(item) = queue.pop(&mut packet) {
        got.push(match item {
            Item::Part(part) => {
                *shift = part.shift;
                Got::Part {
                    start: part.start.as_millis(),
                    end: part.end.map(MediaTime::as_millis),
                }
            }
            Item::Packet => {
                let at = packet.pts().or(packet.dts()).unwrap().as_nanos() + *shift;
                Data {
                    at: MediaTime::from_nanos(at).as_millis(),
                    key: packet.is_keyframe(),
                }
            }
            Item::Quiet { until } => Quiet(until.as_millis()),
            Item::End { until } => End(until.as_millis()),
        });
    }
    got
}

/// The times of the packets.
fn times(got: &[Got]) -> Vec<i64> {
    let time = |got: &Got| match got {
        Data { at, .. } => Some(*at),
        _ => None,
    };
    got.iter().filter_map(time).collect()
}

/// What each read of a file does first; it gets the offset.
type Hook = Arc<dyn Fn(&Interrupt, u64) -> Result<(), SourceError> + Send + Sync>;

/// Reads that nothing hinders.
fn free() -> Hook {
    Arc::new(|_, _| Ok(()))
}

struct Hooked {
    inner: MemoryRandomAccess,
    interrupt: Interrupt,
    hook: Hook,
}

impl RandomAccess for Hooked {
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> Result<usize, SourceError> {
        (self.hook)(&self.interrupt, offset)?;
        // Short reads, as over a network.
        let size = buf.len().min(4_096);
        self.inner.read_at(offset, &mut buf[..size])
    }

    fn size(&self) -> Option<u64> {
        self.inner.size()
    }
}

/// Opens the clips by their number. A file without a clip is missing.
fn opener(clips: Vec<Vec<u8>>, opened: Arc<AtomicUsize>, hook: Hook) -> Opener {
    koma_ffmpeg::init().unwrap();
    Arc::new(move |location, interrupt| {
        opened.fetch_add(1, Ordering::Relaxed);
        let clip = (0..).zip(&clips).find(|(n, _)| *location == name(*n));
        let (_, clip) = clip.ok_or(SourceError::NotFound)?;
        Ok(Box::new(Hooked {
            inner: MemoryRandomAccess::new(clip.clone(), interrupt.clone()),
            interrupt,
            hook: hook.clone(),
        }))
    })
}

fn name(n: usize) -> VPath {
    path(&format!("part {n}"))
}

/// The film of these clips.
fn film(clips: &[Vec<u8>]) -> Playable {
    let parts: Vec<_> = (0..)
        .zip(clips)
        .map(|(n, clip)| (name(n), info(clip)))
        .collect();
    playable(&parts, &[]).unwrap()
}

/// `film` with the end of a segment moved.
fn with_end(film: &Playable, segment: usize, end: MediaTime) -> Playable {
    let mut segments = film.segments().to_vec();
    segments[segment].end = end;
    Playable::new(segments, Vec::new(), film.tracks().to_vec()).unwrap()
}

/// `film` with other streams for a track.
fn with_streams(film: &Playable, track: usize, streams: &[Option<u32>]) -> Playable {
    let mut tracks = film.tracks().to_vec();
    tracks[track].source = TrackSource::Embedded(streams.to_vec());
    Playable::new(film.segments().to_vec(), Vec::new(), tracks).unwrap()
}

/// A demux worker without its thread.
struct Bench {
    worker: DemuxWorker,
    interrupt: Interrupt,
    told: mpsc::Receiver<Input>,
    opened: Arc<AtomicUsize>,
    epoch: u32,
    video: Arc<PacketQueue<VideoDecoder>>,
    audio: Arc<PacketQueue<AudioDecoder>>,
    shifts: (i64, i64),
    store: Arc<SubtitleStore>,
}

impl Bench {
    fn new(clips: &[&[u8]]) -> Self {
        let clips: Vec<_> = clips.iter().map(|clip| clip.to_vec()).collect();
        Self::with(film(&clips), clips, Limits::NORMAL, free())
    }

    /// Reads its clips to the end, however long they are.
    fn long(clip: Vec<u8>) -> Self {
        let limits = Limits {
            bytes: 1 << 30,
            length: Duration::from_hours(1),
            most: 1 << 30,
        };
        Self::with(film(slice::from_ref(&clip)), vec![clip], limits, free())
    }

    fn with(film: Playable, clips: Vec<Vec<u8>>, limits: Limits, hook: Hook) -> Self {
        let (tell, told) = mpsc::channel();
        let (interrupt, opened) = (Interrupt::new(), Arc::default());
        let tell = move |input| tell.send(input).unwrap();
        let open = opener(clips, Arc::clone(&opened), hook);
        let store = Arc::new(SubtitleStore::new(STORE_LIMIT));
        let worker = DemuxWorker::new(
            Arc::new(film),
            open,
            interrupt.clone(),
            limits,
            None,
            store.clone(),
            tell,
        );
        Self {
            worker,
            store,
            interrupt,
            told,
            opened,
            epoch: 0,
            video: queue(),
            audio: queue(),
            shifts: (0, 0),
        }
    }

    /// Gives the next command.
    fn go(&mut self, to: i64, exact: bool, video: Option<TrackId>, audio: Option<TrackId>) {
        self.epoch += 1;
        (self.video, self.audio) = (queue(), queue());
        let go = Go {
            epoch: self.epoch,
            to: ms(to),
            exact,
            video,
            audio,
        };
        self.worker.command(Feed {
            go,
            video: self.video.clone(),
            audio: self.audio.clone(),
        });
    }

    /// Works until there is nothing to do.
    fn run(&mut self) {
        for _ in 0..10_000 {
            if self.worker.step() == Step::Wait(REST) {
                return;
            }
        }
        panic!("the worker never rests");
    }

    /// Plays both tracks from `to` on, and takes what comes.
    fn play(&mut self, to: i64) -> (Vec<Got>, Vec<Got>) {
        self.go(to, true, VIDEO, AUDIO);
        self.run();
        self.take()
    }

    fn take(&mut self) -> (Vec<Got>, Vec<Got>) {
        let video = drain(&self.video, &mut self.shifts.0);
        (video, drain(&self.audio, &mut self.shifts.1))
    }

    fn told(&self) -> Vec<Input> {
        self.told.try_iter().collect()
    }

    fn opened(&self) -> usize {
        self.opened.load(Ordering::Relaxed)
    }

    fn taken(&self) -> Input {
        Input::Taken { epoch: self.epoch }
    }

    fn read(&self, until: MediaTime, then: Then) -> Input {
        Input::Read {
            epoch: self.epoch,
            until,
            then,
        }
    }
}

fn queue<D>() -> Arc<PacketQueue<D>> {
    Arc::new(PacketQueue::new(Wake::default(), Wake::default()))
}

/// The time in an [`End`] at the end.
fn end(got: &[Got]) -> i64 {
    match got.last() {
        Some(End(until)) => *until,
        other => panic!("no end: {other:?}"),
    }
}

/// The last thing told, which has to be that everything was read.
fn read_until(told: &[Input]) -> (MediaTime, Then) {
    match told.last() {
        Some(Input::Read { until, then, .. }) => (*until, *then),
        other => panic!("not read: {other:?}"),
    }
}

#[test]
fn a_file_gives_each_track_its_part_its_packets_and_the_end() {
    let mut bench = Bench::new(&[H264_AAC_MP4]);
    let (video, audio) = bench.play(0);
    for lane in [&video, &audio] {
        assert_eq!(
            lane[0],
            Got::Part {
                start: 0,
                end: None
            }
        );
        assert_eq!(lane.iter().filter(|got| matches!(got, End(_))).count(), 1);
    }
    assert_eq!(video[1], Data { at: 0, key: true });
    assert_eq!(times(&video).len(), 50);
    let sound = times(&audio);
    assert!(sound.is_sorted() && sound.len() > 90, "{sound:?}");
    let (until, then) = read_until(&bench.told());
    assert_eq!(then, Then::Finish);
    assert_eq!(
        (end(&video), end(&audio)),
        (until.as_millis(), until.as_millis())
    );
    assert!((2_000..2_050).contains(&end(&video)), "{until:?}");
    // It rests until the next command.
    assert_eq!(bench.worker.step(), Step::Wait(REST));
}

#[test]
fn a_seek_begins_at_the_keyframe_before() {
    let mut bench = Bench::new(&[H264_AAC_MP4]);
    let (video, audio) = bench.play(1_500);
    assert_eq!(
        video[1],
        Data {
            at: 1_000,
            key: true
        }
    );
    assert_eq!(times(&video).len(), 25);
    assert!((850..=1_000).contains(&times(&audio)[0]), "{audio:?}");
    // Without a picture the sound begins shortly before the place, from where its decoder gets going.
    bench.go(1_500, true, None, AUDIO);
    bench.run();
    let (video, audio) = bench.take();
    assert_eq!(video, []);
    assert!((1_350..=1_400).contains(&times(&audio)[0]), "{audio:?}");
    assert_eq!(bench.opened(), 1);
}

#[test]
fn back_at_the_start_everything_comes_again() {
    for clip in [H264_AAC_MP4, H264_AAC_TS, HEVC10_FEATURES_MKV] {
        let mut bench = Bench::new(&[clip]);
        let first = bench.play(0);
        assert_eq!(times(&first.0).len(), 50);
        assert_eq!(bench.play(0), first);
        assert_eq!(bench.opened(), 1);
    }
}

#[test]
fn a_seek_without_an_index_finds_the_keyframe_too() {
    let mut bench = Bench::new(&[H264_AAC_TS]);
    for (to, from) in [(1_500, 1_000), (900, 0), (945, 0), (1_030, 1_000), (990, 0)] {
        bench.go(to, true, VIDEO, AUDIO);
        bench.run();
        let mut packet = Packet::new().unwrap();
        let Some(Item::Part(mut part)) = bench.video.pop(&mut packet) else {
            panic!("no part");
        };
        bench.video.pop(&mut packet);
        assert!(packet.is_keyframe());
        let at = |time: MediaTime| time.as_nanos() + part.shift;
        // The film starts with the sound, a moment before the picture.
        let first = at(packet.pts().unwrap());
        let late = first - ms(from).as_nanos();
        assert!((0..60_000_000).contains(&late), "{to}: {late}");
        // It decodes without a fault up to the picture at the place.
        let mut frame = VideoFrame::new().unwrap();
        let mut shown = Vec::new();
        let mut more = true;
        while more {
            part.decoder.send_packet(&packet).unwrap();
            more = matches!(bench.video.pop(&mut packet), Some(Item::Packet));
            if !more {
                part.decoder.send_end_of_stream().unwrap();
            }
            while part.decoder.receive_frame(&mut frame).unwrap() == ReceiveOutcome::Frame {
                shown.push(at(frame.pts().unwrap()));
            }
        }
        assert_eq!(shown[0], first);
        assert!(
            shown
                .iter()
                .any(|at| (0..40_000_000).contains(&(ms(to).as_nanos() - at)))
        );
        let sound = times(&drain(&bench.audio, &mut part.shift));
        assert!(sound[0] <= to, "{sound:?}");
    }
}

#[test]
fn behind_the_last_picture_the_last_one_comes() {
    for (clip, to) in [
        (H264_AAC_MP4, 3_000),
        (H264_AAC_TS, 2_010),
        (H264_AAC_TS, 3_000),
    ] {
        let mut bench = Bench::new(&[clip]);
        let (video, audio) = bench.play(to);
        let times = times(&video);
        assert!((1_000..1_060).contains(&times[0]), "{to}: {times:?}");
        assert_eq!(times.len(), 25, "{to}");
        assert_eq!(end(&audio), end(&video));
    }
}

#[test]
fn without_a_keyframe_before_it_reading_begins_at_the_place() {
    // The first second has lost its keyframe.
    let clip = ts::without(H264_AAC_TS, ts::VIDEO, ..20_000);
    let mut bench = Bench::new(&[&clip]);
    let (video, _) = bench.play(700);
    let Data { at, key: false } = video[1] else {
        panic!("{video:?}");
    };
    assert!((600..800).contains(&at), "{at}");
    // Once opened, a recording of a broadcast plays from its first sound, although its first picture is none to begin with.
    let (_, audio) = Bench::new(&[&clip]).play(0);
    assert!(audio == Bench::new(&[H264_AAC_TS]).play(0).1);
}

#[test]
fn nobody_looks_far_ahead_for_a_picture() {
    // From the middle on the times are 20 s later, and the keyframe there is missing, or every picture.
    let late = ts::shifted(H264_AAC_TS, 0, 20);
    let no_key = ts::without(&late, ts::VIDEO, 35_000..43_804);
    let no_picture = ts::without(&late, ts::VIDEO, 35_000..);
    for clip in [&no_key, &no_picture] {
        let mut bench = Bench::new(&[clip]);
        bench.go(1_500, false, VIDEO, AUDIO);
        bench.run();
        let (video, _) = bench.take();
        assert!(
            matches!(video[..], [Got::Part { .. }, End(1_500)]),
            "{video:?}"
        );
    }
    // The picture that is still on comes, and all sound from there. The place lies in the jump, so what follows it belongs there.
    let mut bench = Bench::new(&[&no_picture]);
    let (pictures, sound) = bench.play(0);
    let (video, audio) = bench.play(1_500);
    assert_eq!(times(&video), times(&pictures));
    let (sound, audio) = (times(&sound), times(&audio));
    let same = sound.iter().zip(&audio).take_while(|(a, b)| a == b).count();
    assert!((800..1_100).contains(&sound[same - 1]), "{audio:?}");
    assert!((1_480..1_520).contains(&audio[same]), "{audio:?}");
    assert_eq!(audio.len(), sound.len());
}

#[test]
fn scrubbing_gives_one_keyframe_and_the_end() {
    for (clip, to, keyframe) in [
        (H264_AAC_MP4, 1_500, 1_000..1_001),
        (H264_AAC_MP4, 900, 0..1),
        (H264_AAC_MP4, 0, 0..1),
        (H264_AAC_TS, 900, 1_000..1_060),
    ] {
        let mut bench = Bench::new(&[clip]);
        bench.go(to, false, VIDEO, AUDIO);
        bench.run();
        let (video, _) = bench.take();
        let [Got::Part { .. }, Data { at, key: true }, End(_)] = video[..] else {
            panic!("{video:?}");
        };
        assert!(keyframe.contains(&at), "{to}: {at}");
        // Nothing follows, so nothing is said about it.
        assert_eq!(bench.told(), [bench.taken()]);
        bench.play(0);
        assert_eq!(bench.opened(), 1);
    }
    // Behind the last keyframe of a file without an index there is none.
    let mut bench = Bench::new(&[H264_AAC_TS]);
    bench.go(1_900, false, VIDEO, None);
    bench.run();
    let (video, audio) = bench.take();
    assert!(
        matches!(video[..], [Got::Part { .. }, End(1_900)]),
        "{video:?}"
    );
    assert_eq!(audio, []);
}

#[test]
fn parts_follow_each_other_without_a_break() {
    let mut bench = Bench::new(&[H264_AAC_MP4, H264_AAC_TS, H264_AAC_MP4]);
    let film = bench.worker.playable.clone();
    let starts = [1, 2].map(|n| film.segment_start(n).unwrap().as_millis());
    let (video, audio) = bench.play(0);
    for lane in [&video, &audio] {
        let parts = |got: &&Got| matches!(got, Got::Part { .. });
        let parts: Vec<_> = lane.iter().filter(parts).copied().collect();
        let part = |start, end| Got::Part { start, end };
        assert_eq!(parts[0], part(0, Some(starts[0])));
        assert_eq!(parts[1], part(starts[0], Some(starts[1])));
        // Only the last one may be longer than it claims.
        assert_eq!(parts[2], part(starts[1], None));
        assert_eq!(parts.len(), 3);
    }
    assert_eq!(times(&video).len(), 150);
    let sound = times(&audio);
    // Sound may begin a packet before the picture.
    let back: Vec<_> = sound
        .windows(2)
        .filter(|two| two[1] < two[0] - 22)
        .collect();
    assert!(back.is_empty(), "{back:?}");
    assert_eq!(bench.told().len(), 2);
    assert_eq!(bench.opened(), 3);
    // A place in the second part opens that one.
    let (video, _) = bench.play(starts[0] + 1_500);
    assert_eq!(bench.opened(), 5);
    assert_eq!(times(&video).len(), 75);
}

#[test]
fn a_part_stops_at_its_end() {
    let clips = vec![H264_AAC_MP4.to_vec(), H264_AAC_MP4.to_vec()];
    let film = with_end(&film(&clips), 0, ms(1_000));
    let mut bench = Bench::with(film, clips, Limits::NORMAL, free());
    let (video, audio) = bench.play(0);
    let second = Got::Part {
        start: 1_000,
        end: None,
    };
    let at = audio.iter().position(|got| *got == second).unwrap();
    let mut whole = times(&Bench::new(&[H264_AAC_MP4]).play(0).1);
    whole.retain(|at| *at < 1_000);
    assert_eq!(times(&audio[..at]), whole);
    let at = video.iter().position(|got| *got == second).unwrap();
    // A picture that is shown later can come before one that belongs to the part.
    let first = times(&video[..at]);
    assert!((25..=28).contains(&first.len()), "{first:?}");
    assert_eq!(
        video[at + 1],
        Data {
            at: 1_000,
            key: true
        }
    );
    assert_eq!(times(&video[at..]).len(), 50);
}

#[test]
fn a_part_goes_on_until_both_tracks_have_passed_its_end() {
    // The whole picture comes first, and then the sound.
    let clip = [ts::AUDIO, ts::VIDEO].map(|stream| ts::without(H264_AAC_TS, stream, ..));
    let clips = vec![clip.concat(), H264_AAC_MP4.to_vec()];
    let start = info(&clips[0]).start_time.unwrap();
    let end = MediaTime::from_nanos(start.as_nanos() + ms(1_000).as_nanos());
    let film = with_end(&film(&clips), 0, end);
    let mut bench = Bench::with(film, clips, Limits::NORMAL, free());
    let (_, audio) = bench.play(0);
    let next = Got::Part {
        start: 1_000,
        end: None,
    };
    let at = audio.iter().position(|got| *got == next).unwrap();
    let mut whole = times(&Bench::new(&[H264_AAC_TS]).play(0).1);
    whole.retain(|at| *at < 1_000);
    assert_eq!(times(&audio[..at]), whole);
}

#[test]
fn a_part_is_over_when_one_track_is_far_past_its_end() {
    // The picture goes on in steps of 9 s, which are no jumps. The sound ends before the part does, so it never passes the end.
    let steps = (0..8).flat_map(|n| ts::shifted(H264_AAC_TS, n * 9, n * 9));
    let clip = ts::without(&steps.collect::<Vec<_>>(), ts::AUDIO, 30_000..);
    let (length, clips) = (clip.len() as u64, vec![clip, H264_AAC_MP4.to_vec()]);
    let start = info(&clips[0]).start_time.unwrap();
    let end = MediaTime::from_nanos(start.as_nanos() + ms(1_000).as_nanos());
    let film = with_end(&film(&clips), 0, end);
    let last = Arc::new(AtomicU64::new(0));
    let hook: Hook = {
        let last = last.clone();
        Arc::new(move |_, offset| {
            last.fetch_max(offset, Ordering::Relaxed);
            Ok(())
        })
    };
    let limits = Limits {
        bytes: 1,
        ..Limits::NORMAL
    };
    let mut bench = Bench::with(film, clips, limits, hook);
    bench.go(0, true, VIDEO, AUDIO);
    bench.run();
    // Opening looks at the end of the file too.
    last.store(0, Ordering::Relaxed);
    bench.worker.limits = Limits::NORMAL;
    bench.take();
    bench.run();
    let (video, _) = bench.take();
    let next = Got::Part {
        start: 1_000,
        end: None,
    };
    assert!(video.contains(&next), "{video:?}");
    let last = last.load(Ordering::Relaxed);
    assert!(last < length / 2, "{last} of {length}");
}

#[test]
fn a_cut_file_ends_at_its_last_data() {
    let cut = &H264_AAC_MP4[..H264_AAC_MP4.len() / 2];
    let mut bench = Bench::new(&[cut]);
    let (video, audio) = bench.play(0);
    let (until, then) = read_until(&bench.told());
    assert_eq!(then, Then::Finish);
    assert!((500..1_500).contains(&until.as_millis()), "{until:?}");
    assert_eq!(
        (end(&video), end(&audio)),
        (until.as_millis(), until.as_millis())
    );

    // Up to 2 s are missing: playback goes on at once. With more it waits for the place.
    let clips = vec![cut.to_vec(), H264_AAC_MP4.to_vec()];
    for (missing, seamless) in [(2_000_000_000, true), (2_000_000_001, false)] {
        let end = MediaTime::from_nanos(until.as_nanos() + missing);
        let film = with_end(&film(&clips), 0, end);
        let hook = free();
        let mut bench = Bench::with(film, clips.clone(), Limits::NORMAL, hook);
        let (video, _) = bench.play(0);
        assert_eq!(times(&video).len() > 50, seamless);
        let (read, then) = read_until(&bench.told());
        if seamless {
            assert_eq!(then, Then::Finish);
        } else {
            assert_eq!((read, then), (until, Then::Continue(end)));
        }
    }
}

#[test]
fn a_track_the_part_lacks_is_filled_in() {
    let clips = vec![H264_AAC_MP4.to_vec(), H264_AAC_MP4.to_vec()];
    let whole = film(&clips);
    let start = whole.segment_start(1).unwrap();
    let hook = free();
    let film = with_streams(&whole, 1, &[Some(1), None]);
    let mut bench = Bench::with(film, clips.clone(), Limits::NORMAL, hook.clone());
    // The sound does not run on into nothing: the place is told, and the engine goes there.
    bench.play(0);
    assert_eq!(read_until(&bench.told()).1, Then::Continue(start));
    let (video, audio) = bench.play(start.as_millis());
    assert_eq!(times(&video).len(), 50);
    let (until, then) = read_until(&bench.told());
    assert_eq!(then, Then::Finish);
    let [Quiet(first), Quiet(_), End(last)] = audio[..] else {
        panic!("{audio:?}");
    };
    assert!(
        (1_000..1_100).contains(&(first - start.as_millis())),
        "{first}"
    );
    assert_eq!(last, until.as_millis());

    // Where reading waits earlier, it sends the silence there is.
    let limits = Limits {
        bytes: 10_000,
        ..Limits::NORMAL
    };
    let film = with_streams(&whole, 1, &[Some(1), None]);
    let mut bench = Bench::with(film, clips.clone(), limits, hook.clone());
    bench.go(start.as_millis(), true, VIDEO, AUDIO);
    bench.run();
    // It is sent once.
    bench.run();
    let (video, audio) = bench.take();
    let (pictures, quiet) = (times(&video), audio.last());
    assert!(pictures.len() < 20, "{video:?}");
    let latest = pictures.iter().max().unwrap() + 40;
    assert_eq!((audio.len(), quiet), (1, Some(&Quiet(latest))));

    // Without a picture the one before stays.
    let film = with_streams(&whole, 0, &[Some(0), None]);
    let mut bench = Bench::with(film, clips, Limits::NORMAL, hook);
    let (video, audio) = bench.play(start.as_millis() + 1_000);
    assert_eq!(video, [End(start.as_millis() + 1_000)]);
    assert!(times(&audio).len() > 40);
    assert!(!audio.iter().any(|got| matches!(got, Quiet(_))));
}

#[test]
fn parts_follow_each_other_with_one_track_too() {
    for (video, audio) in [(VIDEO, None), (None, AUDIO)] {
        let mut bench = Bench::new(&[H264_AAC_MP4, H264_AAC_MP4]);
        bench.go(0, true, video, audio);
        bench.run();
        let (pictures, sound) = bench.take();
        let lane = if video.is_some() { pictures } else { sound };
        let parts = lane.iter().filter(|got| matches!(got, Got::Part { .. }));
        assert_eq!(parts.count(), 2);
        assert_eq!(read_until(&bench.told()).1, Then::Finish);
    }
}

#[test]
fn a_missing_part_stops_playback_only_there() {
    let clips = vec![H264_AAC_MP4.to_vec(), H264_AAC_MP4.to_vec()];
    let film = film(&clips);
    let start = film.segment_start(1).unwrap();
    let mut bench = Bench::with(film, clips[..1].to_vec(), Limits::NORMAL, free());
    let (video, _) = bench.play(0);
    assert_eq!(times(&video).len(), 50);
    assert_eq!(read_until(&bench.told()).1, Then::Continue(start));
    bench.play(start.as_millis());
    let missing = Then::Fail(PlaybackError::Source(SourceError::NotFound));
    assert_eq!(bench.told(), [bench.taken(), bench.read(start, missing)]);
}

#[test]
fn a_track_that_does_not_decode_is_broken_alone() {
    let clips = vec![HEVC10_FEATURES_MKV.to_vec()];
    let whole = film(&clips);
    // A subtitle in place of the track.
    let text = whole
        .tracks()
        .iter()
        .find(|track| track.kind == TrackKind::Subtitle);
    let text = text.unwrap().stream(0);
    // And for the picture the second sound stream, whose packets are read and go nowhere.
    let cases = [
        (0, text, Lane::Video),
        (1, text, Lane::Audio),
        (0, Some(2), Lane::Video),
    ];
    for (track, stream, lane) in cases {
        let film = with_streams(&whole, track, &[stream]);
        let hook = free();
        let mut bench = Bench::with(film, clips.clone(), Limits::NORMAL, hook);
        let (video, audio) = bench.play(0);
        let told = bench.told();
        assert!(
            matches!(told[1], Input::Level { epoch: 1, lane: broken, level: Level::Broken(_) } if broken == lane),
            "{told:?}"
        );
        assert_eq!(read_until(&told).1, Then::Finish);
        let (broken, good) = if track == 0 {
            (video, audio)
        } else {
            (audio, video)
        };
        assert_eq!(broken, []);
        assert!(times(&good).len() >= 50);
    }
}

#[test]
fn a_file_that_does_not_open_ends_everything() {
    let clips = vec![H264_AAC_MP4.to_vec()];
    let hook = free();
    let mut bench = Bench::with(film(&clips), Vec::new(), Limits::NORMAL, hook);
    let lanes = (vec![End(500)], vec![End(500)]);
    assert_eq!(bench.play(500), lanes);
    let missing = Then::Fail(PlaybackError::Source(SourceError::NotFound));
    assert_eq!(bench.told(), [bench.taken(), bench.read(ms(500), missing)]);
}

#[test]
fn a_read_error_ends_the_tracks_and_closes_the_file() {
    let clips = vec![H264_AAC_MP4.to_vec()];
    let fails = Arc::new(AtomicUsize::new(0));
    let hook: Hook = {
        let fails = fails.clone();
        Arc::new(move |_, _| {
            let fails = fails.load(Ordering::Relaxed) > 0;
            if fails { Err(LOST) } else { Ok(()) }
        })
    };
    let limits = Limits {
        bytes: 1,
        ..Limits::NORMAL
    };
    let mut bench = Bench::with(film(&clips), clips, limits, hook);
    // Some packets have been read when the connection fails.
    bench.go(0, true, VIDEO, AUDIO);
    bench.run();
    fails.store(1, Ordering::Relaxed);
    let (mut video, mut audio) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        let more = bench.take();
        video.extend(more.0);
        audio.extend(more.1);
        bench.run();
    }
    let told = bench.told();
    let (until, then) = read_until(&told);
    assert_eq!(then, Then::Fail(PlaybackError::Source(LOST)));
    assert_eq!(
        (end(&video), end(&audio)),
        (until.as_millis(), until.as_millis())
    );
    assert_eq!(told.len(), 2);
    // A seek fails too while the connection is gone, and works when it is back.
    let (video, _) = bench.play(1_500);
    assert_eq!(video, [End(1_500)]);
    assert_eq!(bench.opened(), 2);
    fails.store(0, Ordering::Relaxed);
    bench.go(1_500, true, VIDEO, AUDIO);
    bench.run();
    assert_eq!(times(&bench.take().0)[0], 1_000);
    assert_eq!(bench.opened(), 3);
}

#[test]
fn a_seek_tells_of_every_read_error() {
    for exact in [true, false] {
        let clips = vec![H264_AAC_TS.to_vec()];
        // The connection fails after so many reads.
        let left = Arc::new(AtomicUsize::new(usize::MAX));
        let hook: Hook = {
            let left = left.clone();
            Arc::new(move |_, _| {
                let works = |left: usize| left.checked_sub(1);
                let left = left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, works);
                left.map(drop).map_err(|_| LOST)
            })
        };
        let mut bench = Bench::with(film(&clips), clips, Limits::NORMAL, hook);
        let mut fails_after = |reads| {
            left.store(usize::MAX, Ordering::Relaxed);
            bench.play(0);
            bench.told();
            left.store(reads, Ordering::Relaxed);
            bench.go(900, exact, VIDEO, AUDIO);
            bench.run();
            let failed = Then::Fail(PlaybackError::Source(LOST));
            let told = bench.told();
            let video = bench.take().0;
            let fails = told
                .iter()
                .any(|input| matches!(input, Input::Read { then, .. } if *then == failed));
            // Either it says so, or the pictures are there.
            assert!(fails || !times(&video).is_empty(), "{reads}: {told:?}");
            fails
        };
        let errors = (0..100).take_while(|reads| fails_after(*reads)).count();
        assert!((4..100).contains(&errors), "{errors}");
    }
}

#[test]
fn a_file_that_opens_too_late_is_no_error() {
    let mut bench = Bench::new(&[H264_AAC_MP4]);
    bench.worker.opener = Arc::new(|_, _| Err(SourceError::Interrupted));
    assert_eq!(bench.play(0), (Vec::new(), Vec::new()));
    assert_eq!(bench.told(), []);
}

#[test]
fn an_interrupt_is_no_error_and_keeps_the_file() {
    let clips = vec![H264_AAC_MP4.to_vec()];
    // The read after so many more is interrupted, as by a new command.
    let left = Arc::new(AtomicUsize::new(0));
    let hook: Hook = {
        let left = left.clone();
        Arc::new(move |interrupt, _| {
            if left.fetch_sub(1, Ordering::Relaxed) == 0 {
                interrupt.trigger();
            }
            Ok(())
        })
    };
    let mut bench = Bench::with(film(&clips), clips, Limits::NORMAL, hook);
    // While it opens: the thread has not answered yet.
    bench.go(0, true, VIDEO, AUDIO);
    bench.run();
    assert_eq!(bench.told(), []);
    bench.interrupt.clear();
    bench.play(0);
    assert_eq!(read_until(&bench.told()).1, Then::Finish);
    assert_eq!(bench.opened(), 2);
    // While it seeks.
    left.store(0, Ordering::Relaxed);
    bench.go(1_500, true, VIDEO, AUDIO);
    bench.run();
    assert_eq!(bench.told(), [bench.taken()]);
    bench.interrupt.clear();
    // While it reads.
    bench.worker.limits.bytes = 1;
    bench.go(0, true, VIDEO, AUDIO);
    bench.run();
    bench.take();
    bench.interrupt.trigger();
    bench.run();
    assert_eq!(bench.take(), (Vec::new(), Vec::new()));
    assert_eq!(bench.told(), [bench.taken()]);
    bench.interrupt.clear();
    bench.worker.limits = Limits::NORMAL;
    let (video, _) = bench.play(1_500);
    assert_eq!(times(&video).len(), 25);
    assert_eq!(bench.opened(), 2);
}

#[test]
fn a_command_in_the_middle_keeps_the_file() {
    let clips = vec![H264_AAC_MP4.to_vec()];
    let limits = Limits {
        bytes: 1,
        ..Limits::NORMAL
    };
    let mut bench = Bench::with(film(&clips), clips, limits, free());
    bench.go(0, true, VIDEO, AUDIO);
    bench.run();
    bench.told();
    // Two at once: the first one is never begun.
    bench.go(0, true, VIDEO, AUDIO);
    let skipped = bench.video.clone();
    let first = bench.taken();
    bench.go(1_500, true, VIDEO, AUDIO);
    bench.run();
    assert_eq!(bench.told(), [first, bench.taken()]);
    assert_eq!(skipped.load().unwrap().packets, 0);
    assert_eq!(times(&bench.take().0)[0], 1_000);
    assert_eq!(bench.opened(), 1);
}

#[test]
fn reading_waits_while_there_is_enough() {
    let clips = vec![H264_AAC_MP4.to_vec()];
    let long = Duration::from_mins(1);
    let by_bytes = Limits {
        bytes: 10_000,
        length: long,
        most: 1 << 20,
    };
    let by_length = Limits {
        bytes: 1 << 20,
        length: Duration::from_millis(400),
        most: 1 << 20,
    };
    for limits in [by_bytes, by_length] {
        let hook = free();
        let mut bench = Bench::with(film(&clips), clips.clone(), limits, hook);
        bench.go(0, true, VIDEO, AUDIO);
        bench.run();
        let is_full = |load: Load| load.bytes >= limits.bytes || load.length >= limits.length;
        let loads = [bench.video.load().unwrap(), bench.audio.load().unwrap()];
        assert_eq!(
            loads.iter().filter(|load| is_full(**load)).count(),
            1,
            "{loads:?}"
        );
        assert!(
            loads
                .iter()
                .all(|load| load.packets > 0 && load.bytes < 40_000),
            "{loads:?}"
        );
        assert!(
            loads
                .iter()
                .all(|load| load.length < Duration::from_millis(800))
        );
        // With room it goes on, to the end.
        let mut count = 0;
        for _ in 0..200 {
            count += times(&bench.take().0).len();
            bench.run();
        }
        assert_eq!(count, 50);
        assert_eq!(read_until(&bench.told()).1, Then::Finish);
    }
}

#[test]
fn playback_goes_on_without_a_track_that_gives_nothing() {
    let limits = Limits {
        bytes: 1,
        length: Duration::from_mins(1),
        most: 8_000,
    };
    let hook = free();
    // The sound stops after a while.
    let clip = ts::without(H264_AAC_TS, ts::AUDIO, 20_000..);
    let mut bench = Bench::with(
        film(slice::from_ref(&clip)),
        vec![clip.clone()],
        limits,
        hook.clone(),
    );
    let (mut video, mut audio) = (Vec::new(), Vec::new());
    bench.go(0, true, VIDEO, AUDIO);
    let mut most = 0;
    for _ in 0..200 {
        bench.run();
        most = most.max(bench.video.load().unwrap().bytes);
        let more = bench.take();
        video.extend(more.0);
        audio.extend(more.1);
    }
    assert_eq!(times(&video).len(), 50);
    assert!((8_000..20_000).contains(&most), "{most}");
    let quiet = audio
        .iter()
        .position(|got| matches!(got, Quiet(_)))
        .unwrap();
    assert!(times(&audio[quiet..]).is_empty());
    let last = *times(&audio).last().unwrap();
    let Quiet(until) = audio[quiet] else {
        unreachable!()
    };
    assert!((1_000..1_400).contains(&(until - last)), "{last} {until}");
    assert_eq!(bench.told().len(), 2);
    // The limit itself is enough.
    let fill = |most| {
        let clips = vec![clip.clone()];
        let limits = Limits { most, ..limits };
        let mut bench = Bench::with(film(&clips), clips, limits, hook.clone());
        bench.go(0, true, VIDEO, AUDIO);
        let mut fills = (0..200).map(|_| {
            bench.run();
            let bytes = bench.video.load().unwrap().bytes;
            bench.take();
            bytes
        });
        fills.find(|bytes| *bytes >= most)
    };
    let first = fill(8_000).unwrap();
    assert_eq!(fill(first), Some(first));

    // The picture stops after a while. It is told once.
    let clip = ts::without(H264_AAC_TS, ts::VIDEO, 20_000..);
    let mut bench = Bench::with(film(slice::from_ref(&clip)), vec![clip], limits, hook);
    bench.go(0, true, VIDEO, AUDIO);
    for _ in 0..200 {
        bench.run();
        bench.take();
    }
    let told = bench.told();
    let absent = || Input::Level {
        epoch: 1,
        lane: Lane::Video,
        level: Level::Absent,
    };
    assert_eq!(told[..2], [bench.taken(), absent()]);
    assert_eq!(told.len(), 3);

    // It can stop again after it has come back.
    let clip = ts::without(H264_AAC_TS, ts::VIDEO, 50_000..);
    let clip = ts::without(&clip, ts::VIDEO, 10_000..40_000);
    let mut bench = Bench::with(film(slice::from_ref(&clip)), vec![clip], limits, free());
    bench.go(0, true, VIDEO, AUDIO);
    for _ in 0..200 {
        bench.run();
        bench.take();
    }
    let told = bench.told();
    assert_eq!(told[..3], [bench.taken(), absent(), absent()]);
    assert_eq!(told.len(), 4);
}

#[test]
fn jumping_times_are_closed() {
    let (plain_video, plain_audio) = Bench::new(&[H264_AAC_TS]).play(0);
    // Forwards by 1,000 s, and backwards by 50 s.
    for (first, second) in [(0, 1_000), (100, 50)] {
        let clip = ts::shifted(H264_AAC_TS, first, second);
        let mut bench = Bench::new(&[&clip]);
        let (video, audio) = bench.play(0);
        let close = |a: &[Got], b: &[Got]| {
            let (a, b) = (times(a), times(b));
            assert_eq!(a.len(), b.len());
            let near = |(a, b): (&i64, &i64)| (a - b).abs() <= 25;
            assert!(a.iter().zip(&b).all(near), "{a:?} {b:?}");
        };
        close(&video, &plain_video);
        close(&audio, &plain_audio);
        assert!((end(&video) - end(&plain_video)).abs() <= 25);
    }
}

#[test]
fn a_film_longer_than_it_claims_is_read_where_it_is_asked() {
    // It claims 1 s.
    let clips = vec![H264_AAC_MP4.to_vec()];
    let film = with_end(&film(&clips), 0, ms(1_000));
    let mut bench = Bench::with(film, clips, Limits::NORMAL, free());
    bench.go(1_500, true, None, AUDIO);
    bench.run();
    let (until, then) = read_until(&bench.told());
    assert_eq!((until, then), (ms(1_500), Then::Finish));
    // Behind all data.
    let mut bench = Bench::new(&[H264_AAC_MP4]);
    let (video, audio) = bench.play(3_000);
    assert_eq!((end(&video), end(&audio)), (3_000, 3_000));
    assert_eq!(times(&video)[0], 1_000);
}

#[test]
fn a_blocked_read_ends_when_a_command_comes() {
    let clips = vec![H264_AAC_MP4.to_vec()];
    let playable = Arc::new(film(&clips));
    let (blocked, is_blocked) = mpsc::channel();
    let hook: Hook = {
        // Only the first read blocks, as on a source that hangs: nothing but the interrupt ends it.
        let blocked = Mutex::new(Some(blocked));
        Arc::new(move |interrupt, _| {
            let Some(blocked) = blocked.lock().unwrap().take() else {
                return Ok(());
            };
            blocked.send(()).unwrap();
            for _ in 0..5_000 {
                if interrupt.is_triggered() {
                    return Err(SourceError::Interrupted);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("no interrupt came");
        })
    };
    let opener = opener(clips, Arc::default(), hook);
    let (tell, told) = mpsc::channel();
    let interrupt = Interrupt::new();
    let build = {
        let interrupt = interrupt.clone();
        move |_| {
            let tell = move |input| drop(tell.send(input));
            let store = Arc::new(SubtitleStore::new(STORE_LIMIT));
            let limits = Limits::NORMAL;
            DemuxWorker::new(playable, opener, interrupt, limits, None, store, tell)
        }
    };
    let handle = spawn(&OwnThreads, "demux", interrupt, build, |_| ()).unwrap();
    let feed = |epoch| Feed {
        go: Go {
            epoch,
            to: ms(0),
            exact: true,
            video: VIDEO,
            audio: AUDIO,
        },
        video: queue(),
        audio: queue(),
    };
    handle.send(feed(1));
    is_blocked.recv_timeout(Duration::from_secs(5)).unwrap();
    handle.send(feed(2));
    let next = || told.recv_timeout(Duration::from_secs(5)).ok();
    let last = iter::from_fn(next).find(|input| matches!(input, Input::Read { .. }));
    assert!(
        matches!(
            last,
            Some(Input::Read {
                epoch: 2,
                then: Then::Finish,
                ..
            })
        ),
        "{last:?}"
    );
}

/// `count` copies of the MPEG-TS clip, one after the other; from number `jump` on the times are `by` seconds later.
fn recording(count: u64, jump: u64, by: u64) -> Vec<u8> {
    let at = |n| n * 2 + if n < jump { 0 } else { by };
    (0..count)
        .flat_map(|n| ts::shifted(H264_AAC_TS, at(n), at(n)))
        .collect()
}

#[test]
fn a_hole_in_a_recording_is_skipped() {
    let mut clip = recording(8, 8, 0);
    clip[200_000..450_000].fill(0);
    let mut bench = Bench::long(clip);
    let (video, _) = bench.play(0);
    assert_eq!(read_until(&bench.told()).1, Then::Finish);
    assert!((15_900..16_100).contains(&end(&video)), "{}", end(&video));
    // Its places can be reached, before and behind the hole.
    for to in (0..16).map(|n| n * 1_000 + 500) {
        let (video, _) = bench.play(to);
        assert_eq!(read_until(&bench.told()).1, Then::Finish, "{to}");
        assert!(times(&video)[0] <= to.max(11_500), "{to}: {video:?}");
    }
}

#[test]
fn a_place_inside_a_jump_plays_what_follows_the_jump() {
    for (count, jump) in [(2, 1), (10, 5), (10, 1), (10, 9)] {
        let mut bench = Bench::long(recording(count, jump, 1_000));
        let rest = i64::try_from(count - jump).unwrap() * 2_000;
        for to in [100_000, 300_000, 700_000, 980_000] {
            let (video, audio) = bench.play(to);
            let is_new = |got: &&Got| matches!(got, Data { at, .. } if *at >= to);
            let news = video.iter().filter(is_new).count();
            assert_eq!(news, usize::try_from(rest / 40).unwrap(), "{jump} {to}");
            for lane in [&video, &audio] {
                let first = times(lane).into_iter().find(|at| *at >= to).unwrap();
                assert!(first < to + 100, "{jump} {to}: {first}");
                let late = end(lane) - to - rest;
                assert!((-100..100).contains(&late), "{jump} {to}: {late}");
            }
        }
    }
}

/// An MP4 clip without the index of its pictures. FFmpeg reads its other streams, and refuses every seek.
fn without_index(clip: &[u8]) -> Vec<u8> {
    let mut clip = clip.to_vec();
    let at = clip.windows(4).position(|name| name == b"stsz").unwrap();
    clip[at + 4..at + 16].fill(0);
    assert!((0..4).all(|n| demuxer(&clip).seek(ms(n * 500)).is_err()));
    clip
}

#[test]
fn a_file_that_cannot_seek_is_read_from_its_start() {
    let clip = without_index(H264_AAC_MP4);
    let mut bench = Bench::new(&[&clip]);
    let (_, whole) = bench.play(0);
    assert_eq!(times(&whole).len(), 95);
    for to in [1_500, 0, 3_000] {
        bench.go(to, true, VIDEO, AUDIO);
        bench.run();
        let (_, audio) = bench.take();
        assert_eq!(times(&audio), times(&whole), "{to}");
        assert_eq!(read_until(&bench.told()).1, Then::Finish, "{to}");
    }
    // While the viewer drags, the picture before stays.
    bench.go(1_500, false, VIDEO, AUDIO);
    bench.run();
    let (video, _) = bench.take();
    assert!(
        matches!(video[..], [Got::Part { .. }, End(1_500)]),
        "{video:?}"
    );
    assert_eq!(bench.told(), [bench.taken()]);
    // The file is opened anew for that, and can be gone meanwhile.
    let opener = bench.worker.opener.clone();
    bench.worker.opener = Arc::new(|_, _| Err(SourceError::NotFound));
    bench.play(1_500);
    let gone = playback_error(FfmpegError::Source(SourceError::NotFound));
    assert_eq!(read_until(&bench.told()), (ms(1_500), Then::Fail(gone)));
    bench.worker.opener = opener;
    bench.play(1_500);
    assert_eq!(read_until(&bench.told()).1, Then::Finish);
}

/// The packets of a subtitle track in the store: where each starts in milliseconds, and its segment.
fn subtitles(bench: &Bench, track: u32) -> Vec<(i64, usize)> {
    let (mut all, mut batch, mut after) = (Vec::new(), Vec::new(), 0);
    loop {
        after = bench.store.arrived(TrackId(track), after, &mut batch);
        if batch.is_empty() {
            all.sort_unstable();
            return all;
        }
        let at = batch.iter().map(|packet| {
            // The packet keeps the times of its file.
            let file = packet.packet.pts().unwrap().as_nanos();
            assert_eq!(packet.start.as_nanos() - packet.shift, file);
            (packet.start.as_millis(), packet.segment)
        });
        all.extend(at);
    }
}

#[test]
fn every_subtitle_track_is_read() {
    let mut bench = Bench::new(&[SUBS_BITMAP_MKV]);
    bench.go(0, true, VIDEO, None);
    bench.run();
    let in_first = |times: &[i64]| times.iter().map(|at| (*at, 0)).collect::<Vec<_>>();
    assert_eq!(subtitles(&bench, 1), in_first(&[200, 800, 1_000, 1_800]));
    assert_eq!(subtitles(&bench, 2), in_first(&[200, 1_000]));
    assert_eq!(subtitles(&bench, 3), in_first(&[200, 800, 1_000, 1_800]));
    let mut batch = Vec::new();
    bench.store.arrived(TrackId(2), 0, &mut batch);
    assert_eq!(batch[0].duration, Some(ms(600)));
    // Nothing of them is in a queue of picture or sound.
    assert_eq!(times(&bench.take().0).len(), 50);
}

#[test]
fn fonts_video_and_sources_are_described() {
    let mut bench = Bench::new(&[SUBS_ASS_FONT_MKV]);
    bench.go(0, true, VIDEO, None);
    bench.run();
    let fonts = bench.store.fonts();
    let [font] = &fonts[..] else {
        panic!("{fonts:?}");
    };
    assert_eq!(font.name, "InstrumentSans-Medium.ttf");
    assert_eq!(font.data.len(), 86_924);
    let video = VideoGeometry {
        width: 320,
        height: 240,
        sample_aspect: (1, 1),
        colour: VideoColour {
            matrix: VideoMatrix::Bt709,
            full_range: false,
        },
        frame_rate: Some(25.0),
    };
    assert_eq!(bench.store.video_at(ms(0)), Some(video));
    let source = bench.store.take_source(TrackId(1), 0);
    assert!(
        matches!(source, Some(SubtitleSource::Ass(header)) if header.starts_with(b"[Script Info]"))
    );
    assert_eq!(subtitles(&bench, 1), [(200, 0), (1_000, 0)]);
}

#[test]
fn fonts_over_the_total_limit_are_left_out() {
    let file = demuxer(SUBS_ASS_FONT_MKV);
    assert!(fonts(file.attachments(), 1).is_empty());
    assert_eq!(fonts(file.attachments(), FONT_LIMIT).len(), 1);
    assert_eq!((STORE_LIMIT, FONT_LIMIT), (32 << 20, 64 << 20));
}

#[test]
fn geometry_is_set_again_for_a_reused_file() {
    let mut bench = Bench::new(&[SUBS_ASS_FONT_MKV]);
    bench.go(0, true, VIDEO, None);
    bench.run();
    let video = bench.store.video_at(ms(0)).unwrap();
    let other = VideoGeometry { width: 1, ..video };
    bench.store.set_video(0, ms(0), other);
    bench.go(1_000, true, VIDEO, None);
    bench.run();
    assert_eq!(bench.opened(), 1);
    assert_eq!(bench.store.video_at(ms(0)), Some(video));
    // Without a picture there is nothing to tell.
    bench.store.set_video(0, ms(0), other);
    bench.go(0, true, None, None);
    bench.run();
    assert_eq!(bench.store.video_at(ms(0)), Some(other));
}

#[test]
fn each_part_brings_its_geometry_sources_and_times() {
    let mut bench = Bench::new(&[SUBS_ASS_FONT_MKV, HEVC10_FEATURES_MKV]);
    let start = bench.worker.playable.segment_start(1).unwrap();
    bench.go(0, true, VIDEO, None);
    bench.run();
    bench.take();
    assert_eq!(start, ms(2_000));
    let matrix = |time| bench.store.video_at(time).unwrap().colour.matrix;
    assert_eq!(matrix(ms(1_999)), VideoMatrix::Bt709);
    assert_eq!(matrix(start), VideoMatrix::Bt2020);
    let source = |segment| bench.store.take_source(TrackId(1), segment);
    assert!(matches!(source(0), Some(SubtitleSource::Ass(_))));
    assert!(matches!(source(1), Some(SubtitleSource::Text(_))));
    assert_eq!(
        subtitles(&bench, 1),
        [(200, 0), (1_000, 0), (2_200, 1), (3_000, 1)]
    );
}

#[test]
fn a_track_without_a_stream_gets_nothing() {
    let clips = vec![SUBS_BITMAP_MKV.to_vec()];
    let film = with_streams(&film(&clips), 1, &[None]);
    let mut bench = Bench::with(film, clips, Limits::NORMAL, free());
    bench.go(0, true, VIDEO, None);
    bench.run();
    assert!(bench.store.take_source(TrackId(1), 0).is_none());
    assert!(subtitles(&bench, 1).is_empty());
    let source = bench.store.take_source(TrackId(2), 0);
    assert!(matches!(source, Some(SubtitleSource::Bitmap(_))));
    assert_eq!(subtitles(&bench, 2).len(), 2);
}

#[test]
fn a_subtitle_track_that_does_not_decode_says_so() {
    let clips = vec![SUBS_ASS_FONT_MKV.to_vec()];
    // The picture in place of the subtitles.
    let film = with_streams(&film(&clips), 1, &[Some(0)]);
    let mut bench = Bench::with(film, clips, Limits::NORMAL, free());
    bench.play(0);
    let source = bench.store.take_source(TrackId(1), 0);
    assert!(matches!(
        source,
        Some(SubtitleSource::Unsupported(PlaybackError::Failed))
    ));
    assert_eq!(read_until(&bench.told()).1, Then::Finish);
}

#[test]
fn subtitle_packets_found_while_seeking_are_stored() {
    // FFmpeg cannot seek in it, so the place is searched from the start, and all lines are passed on the way.
    let clip = without_index(SUBS_MOVTEXT_MP4);
    let mut bench = Bench::new(&[&clip]);
    bench.go(1_500, true, VIDEO, None);
    bench.run();
    let stored = subtitles(&bench, 1);
    assert!(stored.contains(&(200, 0)), "{stored:?}");
    assert!(stored.contains(&(800, 0)), "{stored:?}");
}

#[test]
fn what_an_interrupted_seek_set_aside_is_not_stored() {
    let mut bench = Bench::new(&[SUBS_ASS_FONT_MKV]);
    bench.go(0, false, VIDEO, None);
    bench.run();
    // As a search far ahead leaves the file when a command interrupts it.
    let mut lines = demuxer(SUBS_ASS_FONT_MKV);
    lines.set_active_streams(&[1]);
    let file = bench.worker.file.as_mut().unwrap();
    assert!(lines.read_packet(&mut file.packet).unwrap());
    file.packet.shift(ms(100_000));
    file.set_aside();
    bench.go(0, true, VIDEO, None);
    bench.run();
    assert_eq!(subtitles(&bench, 1), [(200, 0), (1_000, 0)]);
}

#[test]
fn a_far_seek_keeps_its_lines_in_a_full_store() {
    let mut bench = Bench::new(&[SUBS_ASS_FONT_MKV]);
    // Room for two lines, filled with some from the start of the film.
    let store = Arc::new(SubtitleStore::new(1_100));
    bench.worker.store = Arc::clone(&store);
    bench.store = store;
    for data in [b"one", b"two"] {
        let line = StoredPacket {
            start: MediaTime::ZERO,
            shift: 0,
            duration: None,
            segment: 0,
            packet: Packet::from_data(data).unwrap(),
            number: 0,
            hash: 0,
        };
        bench.store.push(TrackId(7), line);
    }
    bench.go(1_000, true, VIDEO, None);
    bench.run();
    assert_eq!(subtitles(&bench, 1), [(1_000, 0)]);
}

#[test]
fn a_sparse_subtitle_track_never_makes_reading_wait() {
    let clips = vec![SUBS_ASS_FONT_MKV.to_vec()];
    let limits = Limits {
        bytes: 1,
        length: Duration::from_mins(1),
        most: 1 << 20,
    };
    let mut bench = Bench::with(film(&clips), clips, limits, free());
    bench.go(0, true, VIDEO, None);
    bench.run();
    // The picture is full before the first line, and that is enough to wait.
    assert_eq!(bench.video.load().unwrap().packets, 1);
    assert!(subtitles(&bench, 1).is_empty());
    for _ in 0..200 {
        bench.take();
        bench.run();
    }
    assert_eq!(subtitles(&bench, 1).len(), 2);
    assert_eq!(read_until(&bench.told()).1, Then::Finish);
}
