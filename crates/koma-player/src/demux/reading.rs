//! Reading one part into the queues of the tracks that play.

use std::collections::VecDeque;
use std::sync::Arc;

use koma_core::{MediaTime, Playable, TrackKind};
use koma_ffmpeg::{
    AudioDecoder, Demuxer, FfmpegError, HardwareDevice, Packet, StreamKind, VideoDecoder,
};

use super::file::{File, Streams, time};
use super::{Feed, Limits};
use crate::core::{Input, Lane, Level, Then};
use crate::packets::{Item, Load, PacketQueue, Part};
use crate::subtitles::{StoredPacket, SubtitleStore};

/// Extra hardware surfaces beyond FFmpeg's DPB size: `FrameQueue::ROOM` 6 waiting + 1 shown + 3 in-flight GPU
/// submissions + the video thread's `frame` and `kept` + a margin of 2. A spare frame keeps its last surface until it
/// is used again, so the pool must cover every frame in use at the same time.
const EXTRA_HW_FRAMES: u32 = 14;

/// A larger step from one packet to the next is a jump of the times, where the format allows it.
const JUMP: i64 = 10_000_000_000;

/// When one stream is this far past the end of the part, the others have nothing left either.
const FAR: i64 = 10_000_000_000;

/// How much silence to send at a time where there is no sound.
const QUIET: i64 = 1_000_000_000;

/// Where the times of a file lie in the Playable.
#[derive(Clone, Copy, Debug)]
pub(super) struct Span {
    /// Nanoseconds to add to a time in the file.
    pub(super) shift: i64,
    /// Playable time.
    pub(super) start: MediaTime,
    /// Playable time; `None` for the end of the data.
    pub(super) end: Option<MediaTime>,
}

/// Where the subtitle packets of a film go.
#[derive(Clone)]
pub(super) struct Sink {
    pub(super) playable: Arc<Playable>,
    pub(super) store: Arc<SubtitleStore>,
}

/// A part while it is read.
pub(super) struct Reading {
    pub(super) file: File,
    pub(super) feed: Feed,
    video: Option<Side<VideoDecoder>>,
    audio: Option<Side<AudioDecoder>>,
    /// Packets that come before those still in the file.
    held: VecDeque<Packet>,
    sink: Sink,
    times: Times,
    /// Up to where silence was sent.
    quiet: MediaTime,
    /// Playback goes on without the picture.
    blind: bool,
}

/// The way of one track into its queue.
struct Side<D> {
    queue: Arc<PacketQueue<D>>,
    /// The index of the stream in the file; `None` when the part lacks the track.
    stream: Option<usize>,
    /// What the decoder gets first.
    part: Option<Box<Part<D>>>,
    /// The end of the last packet in the file's times, with jumps closed.
    next: Option<i64>,
    /// The last time known, in the Playable.
    last: MediaTime,
    /// The end of the data read, in the Playable.
    until: MediaTime,
    /// The stream has reached the end of the part.
    over: bool,
}

/// What the packets of both streams share.
#[derive(Clone, Copy)]
struct Times {
    span: Span,
    /// The format lets times jump.
    can_jump: bool,
    /// What closes the jumps so far, for both streams together.
    closed: i64,
    /// The end of the last packet of any stream, in the file's times with jumps closed.
    next: Option<i64>,
    /// The place asked for, in the file's times.
    place: i64,
    /// A stream is far past the end of the part.
    far: bool,
}

impl Reading {
    /// Opens the decoders for `file`, which stands at the place of the feed's `Go`. A track whose decoder does not open is left out and
    /// returned with the error.
    pub(super) fn new(
        feed: Feed,
        file: File,
        streams: Streams,
        span: Span,
        held: VecDeque<Packet>,
        hardware: Option<&HardwareDevice>,
        sink: Sink,
    ) -> (Self, Vec<(Lane, FfmpegError)>) {
        let go = feed.go;
        let demuxer = &file.demuxer;
        let mut broken = Vec::new();
        let video = go.video.and_then(|_| {
            let open = |stream| {
                let sar = video_sample_aspect(demuxer, stream);
                VideoDecoder::open_with_hardware(demuxer, stream, None, hardware, EXTRA_HW_FRAMES)
                    .map(|decoder| (decoder, sar))
            };
            Side::new(&feed.video, streams.video, span, go.to, open)
                .map_err(|error| broken.push((Lane::Video, error)))
                .ok()
        });
        let audio = go.audio.and_then(|_| {
            let open =
                |stream| AudioDecoder::open(demuxer, stream).map(|decoder| (decoder, (1, 1)));
            Side::new(&feed.audio, streams.audio, span, go.to, open)
                .map_err(|error| broken.push((Lane::Audio, error)))
                .ok()
        });
        let times = Times {
            span,
            can_jump: demuxer.times_can_jump(),
            closed: 0,
            next: None,
            place: go.to.as_nanos().saturating_sub(span.shift),
            far: false,
        };
        let reading = Self {
            file,
            feed,
            video,
            audio,
            held,
            sink,
            times,
            quiet: go.to,
            blind: false,
        };
        (reading, broken)
    }

    /// The end of the data read, in the Playable.
    pub(super) fn until(&self) -> MediaTime {
        let video = self.video.as_ref().map(|side| side.until);
        let audio = self.audio.as_ref().map(|side| side.until);
        // Where nothing is left, the place itself.
        video
            .max(audio)
            .max(Some(self.feed.go.to))
            .unwrap_or_default()
    }

    /// Whether the part has all tracks that play.
    pub(super) fn is_complete(&self) -> bool {
        let has_video = self
            .video
            .as_ref()
            .is_some_and(|side| side.stream.is_some());
        let has_audio = self
            .audio
            .as_ref()
            .is_some_and(|side| side.stream.is_some());
        let go = self.feed.go;
        (has_video || go.video.is_none()) && (has_audio || go.audio.is_none())
    }

    /// Whether every stream has reached the end of the part.
    pub(super) fn is_over(&self) -> bool {
        let video = self.video.as_ref().is_none_or(|side| side.over);
        let audio = self.audio.as_ref().is_none_or(|side| side.over);
        self.times.far || video && audio
    }

    /// Hands the decoders over, and stores the subtitles found on the way here.
    pub(super) fn begin(&mut self) {
        // Before anything else is read, while no time is known that would look like a jump from theirs.
        self.keep_subtitles();
        let until = self.until();
        if let Some(side) = &mut self.video {
            side.begin();
            if side.stream.is_none() {
                // The picture before stays, and the sound goes on.
                side.end(until);
            }
        }
        if let Some(side) = &mut self.audio {
            side.begin();
        }
    }

    /// Hands over the keyframe alone, so that its picture comes at once.
    pub(super) fn show(mut self) -> File {
        self.begin();
        while let Some(packet) = self.held.pop_front() {
            self.file.packet = packet;
            self.take();
        }
        self.end();
        self.file
    }

    /// Reads a packet into its queue. `false` at the end of the file.
    pub(super) fn read(&mut self) -> Result<bool, FfmpegError> {
        let more = if let Some(packet) = self.held.pop_front() {
            self.file.packet = packet;
            Ok(true)
        } else {
            self.file.demuxer.read_packet(&mut self.file.packet)
        };
        if more == Ok(true) {
            self.take();
        }
        more
    }

    /// Stores the subtitle packets set aside.
    fn keep_subtitles(&mut self) {
        while let Some(packet) = self.file.subtitles.pop_front() {
            self.sink.keep(self.file.segment, self.times, packet);
        }
    }

    /// Puts the packet into its queue, or into the store. Only the streams that play and the subtitles are read.
    fn take(&mut self) {
        // A subtitle adds nothing to the picture or the sound.
        if self.file.is_subtitle(self.file.packet.stream_index()) {
            self.file.set_aside();
            self.keep_subtitles();
            return;
        }
        let packet = &mut self.file.packet;
        let stream = Some(packet.stream_index());
        if let Some(side) = self.video.as_mut().filter(|side| side.stream == stream) {
            side.take(packet, &mut self.times);
            self.blind = false;
        } else if let Some(side) = self.audio.as_mut().filter(|side| side.stream == stream) {
            side.take(packet, &mut self.times);
        }
        if self.has_no_sound() {
            self.send_quiet(QUIET);
        }
    }

    /// Whether the part lacks the sound track that plays.
    fn has_no_sound(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|side| side.stream.is_none())
    }

    /// Whether the queues have enough. While one is empty the other may grow, up to a limit. After that playback goes on without the empty one.
    pub(super) fn must_wait(&mut self, limits: Limits, tell: &dyn Fn(Input)) -> bool {
        let video = self.video.as_ref().and_then(Side::load);
        let audio = self.audio.as_ref().and_then(Side::load);
        let is_full = |load: Load| load.bytes >= limits.bytes || load.length >= limits.length;
        if !video.is_some_and(is_full) && !audio.is_some_and(is_full) {
            return false;
        }
        let is_empty = |load: Load| load.packets == 0;
        let (no_video, no_audio) = (video.is_some_and(is_empty), audio.is_some_and(is_empty));
        let bytes = |load: Option<Load>| load.map_or(0, |load| load.bytes);
        if (no_video || no_audio) && bytes(video).max(bytes(audio)) < limits.most {
            return false;
        }
        if no_audio {
            self.send_quiet(QUIET);
        }
        if self.has_no_sound() {
            // However little it is: playback waits for it, and reading for playback.
            self.send_quiet(1);
        }
        if no_video && !self.blind {
            self.blind = true;
            tell(Input::Level {
                epoch: self.feed.go.epoch,
                lane: Lane::Video,
                level: Level::Absent,
            });
        }
        true
    }

    /// Fills the time read so far with silence, where there was no sound for at least so many nanoseconds.
    fn send_quiet(&mut self, least: i64) {
        let (until, quiet) = (self.until(), self.quiet);
        let is_due = |side: &&Side<AudioDecoder>| {
            let from = quiet.max(side.last);
            until.as_nanos().saturating_sub(from.as_nanos()) >= least
        };
        if let Some(side) = self.audio.as_ref().filter(is_due) {
            self.quiet = until;
            side.queue.push_item(Item::Quiet { until });
        }
    }

    /// Ends the queues at what was read, and tells what follows.
    pub(super) fn finish(self, then: Then, tell: &dyn Fn(Input)) -> File {
        self.end();
        tell(Input::Read {
            epoch: self.feed.go.epoch,
            until: self.until(),
            then,
        });
        self.file
    }

    fn end(&self) {
        let until = self.until();
        if let Some(side) = self.video.as_ref().filter(|side| side.stream.is_some()) {
            side.end(until);
        }
        if let Some(side) = &self.audio {
            side.end(until);
        }
    }
}

impl<D> Side<D> {
    /// The way of `stream`, from the time `to` on, with the decoder and sample aspect ratio that `open` gives.
    fn new(
        queue: &Arc<PacketQueue<D>>,
        stream: Option<usize>,
        span: Span,
        to: MediaTime,
        open: impl FnOnce(usize) -> Result<(D, (u32, u32)), FfmpegError>,
    ) -> Result<Self, FfmpegError> {
        stream.map(open).transpose().map(|opened| Self {
            queue: queue.clone(),
            stream,
            part: opened.map(|(decoder, sample_aspect)| {
                Box::new(Part {
                    decoder,
                    shift: span.shift,
                    start: span.start,
                    end: span.end,
                    sample_aspect,
                })
            }),
            next: None,
            last: to,
            until: to,
            over: stream.is_none(),
        })
    }

    /// Hands the decoder over.
    fn begin(&mut self) {
        if let Some(part) = self.part.take() {
            self.queue.push_item(Item::Part(part));
        }
    }

    fn end(&self, until: MediaTime) {
        self.queue.push_item(Item::End { until });
    }

    /// How much waits, unless nothing more comes.
    fn load(&self) -> Option<Load> {
        self.queue.load().filter(|_| !self.over)
    }

    /// Puts a packet into the queue, unless it lies behind the part.
    fn take(&mut self, packet: &mut Packet, times: &mut Times) {
        let length = packet.duration().unwrap_or_default().as_nanos();
        if let Some(at) = time(packet) {
            let at = times.close(at, self.next);
            self.next = Some(at.saturating_add(length));
            times.next = self.next;
            let at = times.playable(at);
            if let Some(end) = times.span.end.filter(|end| at >= *end) {
                // A single time can be wrong.
                let is_far = at.as_nanos().saturating_sub(end.as_nanos()) >= FAR;
                times.far |= self.over && is_far;
                self.over = true;
                return;
            }
            self.over = false;
            self.last = at;
        }
        packet.shift(MediaTime::from_nanos(times.closed));
        if let Some(shown) = packet.pts().or(packet.dts()) {
            let (from, to) = (times.playable(shown.as_nanos()), shown.as_nanos());
            self.reach(
                from,
                times.playable(to.saturating_add(length)),
                times.span.end,
            );
        }
        // Without memory for another packet this one is lost, like a damaged one.
        let _ = self.queue.push(packet, self.last);
    }

    /// The data goes on from `from` to `to`, and nothing goes past `end`. Where the times come back from far ahead, those ahead were wrong.
    fn reach(&mut self, from: MediaTime, to: MediaTime, end: Option<MediaTime>) {
        let to = end.map_or(to, |end| end.min(to));
        let is_back = self.until.as_nanos().saturating_sub(from.as_nanos()) > JUMP;
        self.until = if is_back { to } else { self.until.max(to) };
    }
}

impl Times {
    /// The time of a packet with the jumps closed, in nanoseconds of the file. `own` is where the last packet of its stream ended.
    ///
    /// Around a jump, packets from before and after it can alternate between the streams. Each then finds the correction anew, which its own
    /// stream makes exact. A stream that comes back after a pause is not near the others' times, and does not count.
    ///
    /// The place asked for can lie inside a jump, because the length that FFmpeg gives includes it. What follows the jump belongs there then.
    fn close(&mut self, at: MediaTime, own: Option<i64>) -> i64 {
        let at = at.as_nanos();
        let far = |a: i64, b: i64| a.saturating_sub(b).saturating_abs() > JUMP;
        let time = at.saturating_add(self.closed);
        // Reading begins before the place, so a first packet far behind it comes after a jump.
        let next = self.next.unwrap_or(self.place.min(time));
        if !self.can_jump || !far(time, next) {
            return time;
        }
        let skips = next <= self.place && self.place < time;
        let expected = if skips {
            self.place
        } else {
            own.filter(|own| !far(*own, next)).unwrap_or(next)
        };
        self.closed = expected.saturating_sub(at);
        expected
    }

    /// The Playable time of a time in the file.
    fn playable(&self, at: i64) -> MediaTime {
        MediaTime::from_nanos(at.saturating_add(self.span.shift))
    }

    /// Where a subtitle packet of the file time `at` starts in the Playable, and what that adds to its file time; `None` at
    /// or after the end of the part. It takes a copy, so that a subtitle never moves what closes the jumps.
    fn subtitle(mut self, at: MediaTime) -> Option<(MediaTime, i64)> {
        let closed = self.close(at, None);
        let start = self.playable(closed);
        let is_inside = self.span.end.is_none_or(|end| start < end);
        is_inside.then(|| (start, start.as_nanos().saturating_sub(at.as_nanos())))
    }
}

impl Sink {
    /// Stores a subtitle packet of the file of `segment`. One without a time, past the part or of no track is dropped.
    fn keep(&self, segment: usize, times: Times, packet: Packet) {
        let is_its = |stream| usize::try_from(stream) == Ok(packet.stream_index());
        let track = self.playable.tracks().iter().find(|track| {
            track.kind == TrackKind::Subtitle && track.stream(segment).is_some_and(is_its)
        });
        let placed = time(&packet).and_then(|at| times.subtitle(at));
        if let Some((track, (start, shift))) = track.zip(placed) {
            let stored = StoredPacket {
                start,
                shift,
                duration: packet.duration(),
                segment,
                packet,
                number: 0,
                hash: 0,
            };
            // One read again is there already.
            self.store.push(track.id, stored);
        }
    }
}

pub(super) fn video_sample_aspect(demuxer: &Demuxer, stream: usize) -> (u32, u32) {
    demuxer
        .info()
        .streams
        .get(stream)
        .and_then(|info| match &info.kind {
            StreamKind::Video(video) => video.sample_aspect_ratio,
            _ => None,
        })
        .map_or((0, 1), |ratio| (ratio.num, ratio.den))
}

#[cfg(test)]
mod tests {
    use koma_core::fakes::MemoryRandomAccess;
    use koma_core::{Interrupt, TrackId, TrackSource};

    use super::*;
    use crate::core::Go;
    use crate::resolve::playable;
    use crate::subtitles::STORE_LIMIT;
    use crate::test_media::{H264_AAC_MP4, SUBS_ASS_FONT_MKV, demuxer, info, path};

    const SECOND: i64 = 1_000_000_000;

    /// Those of a file that nothing has been read from.
    fn times(can_jump: bool) -> Times {
        Times {
            span: Span {
                shift: 0,
                start: MediaTime::ZERO,
                end: None,
            },
            can_jump,
            closed: 0,
            next: None,
            place: i64::MAX,
            far: false,
        }
    }

    /// Takes packets of 1 s: the stream, the second in the file, and the one expected in the Playable.
    fn closes(can_jump: bool, packets: &[(usize, i64, i64)]) {
        let mut times = times(can_jump);
        let mut own = [None; 2];
        for (stream, at, expected) in packets {
            let time = times.close(MediaTime::from_nanos(at * SECOND), own[*stream]);
            assert_eq!(time, expected * SECOND, "{stream}: {at}");
            own[*stream] = Some(time + SECOND);
            times.next = own[*stream];
        }
    }

    #[test]
    fn a_jump_is_closed_for_both_streams() {
        // Around it they alternate, and each stream goes on where it was.
        let around = [
            (0, 100, 100),
            (1, 99, 99),
            (0, 501, 101),
            (1, 100, 100),
            (0, 502, 102),
            (1, 501, 101),
            (0, 503, 103),
            (1, 503, 103),
        ];
        closes(true, &around);
        // Back to an earlier time, and one that is no jump.
        closes(
            true,
            &[(0, 100, 100), (0, 20, 101), (0, 31, 112), (0, 42, 123)],
        );
        // In other formats it is a gap.
        closes(false, &[(0, 100, 100), (0, 501, 501), (0, 20, 20)]);
    }

    #[test]
    fn what_follows_a_jump_over_the_place_belongs_there() {
        let around = |place: i64, packets: &[(i64, i64)]| {
            let mut times = times(true);
            times.place = place * SECOND;
            let mut own = None;
            for (at, expected) in packets {
                let time = times.close(MediaTime::from_nanos(at * SECOND), own);
                assert_eq!(time, expected * SECOND, "{place}: {at}");
                own = Some(time + SECOND);
                times.next = own;
            }
        };
        // Reading begins before the jump, or right behind it.
        around(
            300,
            &[(98, 98), (99, 99), (500, 300), (501, 301), (502, 302)],
        );
        around(300, &[(500, 300), (501, 301)]);
        around(100, &[(99, 99), (500, 100), (501, 101)]);
        // The place is not in the jump.
        around(99, &[(99, 99), (500, 100), (501, 101)]);
        around(500, &[(99, 99), (500, 100), (501, 101)]);
        around(300, &[(99, 99), (20, 100), (500, 300)]);
        // Up to 10 s are no jump, and neither is a keyframe long before the place.
        around(300, &[(310, 310), (311, 311)]);
        around(300, &[(311, 300), (312, 301)]);
        around(300, &[(200, 200), (201, 201)]);
    }

    #[test]
    fn a_stream_that_comes_back_after_a_pause_is_no_jump() {
        let mut packets = vec![(0, 0, 0), (1, 0, 0)];
        packets.extend((1..30).map(|at| (0, at, at)));
        packets.extend([(1, 30, 30), (0, 30, 30)]);
        closes(true, &packets);
        // Nor does it count when there is a jump meanwhile.
        packets.truncate(31);
        packets.extend([(1, 800, 30), (0, 800, 30)]);
        closes(true, &packets);
    }

    /// The way of a sound stream that has come to 3 s.
    fn side() -> Side<AudioDecoder> {
        let wake = crate::worker::Wake::default;
        Side {
            queue: Arc::new(PacketQueue::new(wake(), wake())),
            stream: Some(0),
            part: None,
            next: None,
            last: MediaTime::from_nanos(3 * SECOND),
            until: MediaTime::ZERO,
            over: false,
        }
    }

    /// The sound packets of the MP4 clip, which lasts 2 s, with some of them moved by an hour.
    fn damaged(moved: std::ops::Range<usize>) -> Vec<Packet> {
        let mut file = demuxer(H264_AAC_MP4);
        file.set_active_streams(&[1]);
        let mut packets = Vec::new();
        loop {
            let mut packet = Packet::new().unwrap();
            if !file.read_packet(&mut packet).unwrap() {
                return packets;
            }
            if moved.contains(&packets.len()) {
                packet.shift(MediaTime::from_nanos(3_600 * SECOND));
            }
            packets.push(packet);
        }
    }

    #[test]
    fn a_wrong_time_does_not_move_the_end() {
        for moved in [0..0, 20..21, 20..30, 0..1] {
            let (mut side, mut times) = (side(), times(false));
            for mut packet in damaged(moved.clone()) {
                side.take(&mut packet, &mut times);
            }
            let until = side.until.as_millis();
            assert!((2_000..2_050).contains(&until), "{moved:?}: {until}");
        }
    }

    #[test]
    fn the_end_goes_back_only_from_far_ahead() {
        let at = MediaTime::from_nanos;
        let mut side = side();
        for (from, to, end, until) in [
            (0, 1, None, 1),
            // Pictures do not come in order.
            (30, 31, None, 31),
            (21, 22, None, 31),
            (20, 21, None, 21),
            // Nothing goes past the end of the part.
            (22, 25, Some(24), 24),
            (5, 6, Some(4), 4),
        ] {
            side.reach(
                at(from * SECOND),
                at(to * SECOND),
                end.map(|end| at(end * SECOND)),
            );
            assert_eq!(side.until, at(until * SECOND), "{from}");
        }
    }

    #[test]
    fn a_wrong_time_does_not_end_a_part() {
        for (moved, is_over) in [(20..21, false), (20..30, true), (0..0, false)] {
            let (mut side, mut times) = (side(), times(false));
            times.span.end = Some(MediaTime::from_nanos(60 * SECOND));
            for mut packet in damaged(moved.clone()) {
                side.take(&mut packet, &mut times);
            }
            assert_eq!((times.far, side.over), (is_over, false), "{moved:?}");
        }
    }

    #[test]
    fn a_packet_without_a_time_follows_the_one_before() {
        let (mut side, last) = (side(), MediaTime::from_nanos(3 * SECOND));
        let queue = side.queue.clone();
        let mut times = times(false);
        let mut packet = Packet::new().unwrap();
        side.take(&mut packet, &mut times);
        assert_eq!(queue.load().unwrap().packets, 1);
        assert_eq!((side.last, side.next, side.over), (last, None, false));
        assert_eq!((times.next, side.until), (None, MediaTime::ZERO));
    }

    #[test]
    fn a_subtitle_time_is_closed_and_shifted_like_the_others() {
        let seconds = |at| MediaTime::from_nanos(at * SECOND);
        let mut times = times(true);
        times.span.shift = 10 * SECOND;
        times.span.end = Some(seconds(200));
        times.next = Some(100 * SECOND);
        let placed = |times: Times, at| {
            let placed = times.subtitle(seconds(at));
            placed.map(|(start, shift)| (start.as_nanos() / SECOND, shift / SECOND))
        };
        assert_eq!(placed(times, 105), Some((115, 10)));
        // After a jump, where the other streams are.
        assert_eq!(placed(times, 501), Some((110, -391)));
        assert_eq!((times.closed, times.next), (0, Some(100 * SECOND)));
        // Nothing at or after the end of the part.
        times.next = Some(189 * SECOND);
        assert_eq!(placed(times, 189), Some((199, 10)));
        assert_eq!(placed(times, 190), None);
        assert_eq!(placed(times, 191), None);
        times.span.end = None;
        assert_eq!(placed(times, 191), Some((201, 10)));
    }

    /// A film with one subtitle track, which is the stream `stream` of its one file.
    fn sink(stream: u32) -> Sink {
        let part = (path("part 0"), info(SUBS_ASS_FONT_MKV));
        let film = playable(&[part], &[]).unwrap();
        let mut tracks = film.tracks().to_vec();
        tracks[1].source = TrackSource::Embedded(vec![Some(stream)]);
        let segments = film.segments().to_vec();
        Sink {
            playable: Arc::new(Playable::new(segments, Vec::new(), tracks).unwrap()),
            store: Arc::new(SubtitleStore::new(STORE_LIMIT)),
        }
    }

    /// The first subtitle packet of the clip.
    fn line() -> Packet {
        let mut file = demuxer(SUBS_ASS_FONT_MKV);
        file.set_active_streams(&[1]);
        let mut packet = Packet::new().unwrap();
        assert!(file.read_packet(&mut packet).unwrap());
        packet
    }

    fn stored(sink: &Sink) -> Vec<Arc<StoredPacket>> {
        let mut out = Vec::new();
        sink.store.arrived(TrackId(1), 0, &mut out);
        out
    }

    #[test]
    fn only_a_subtitle_with_a_time_and_a_track_is_kept() {
        let kept = sink(1);
        kept.keep(0, times(false), line());
        let out = stored(&kept);
        let millis = |time: MediaTime| time.as_millis();
        let got = (millis(out[0].start), out[0].duration.map(millis));
        assert_eq!(
            (got, out[0].shift, out[0].segment),
            ((200, Some(600)), 0, 0)
        );
        // No time, and a stream that no track has. A packet made here is of stream 0, as the video is.
        let other = sink(0);
        other.keep(0, times(false), Packet::from_data(b"line").unwrap());
        other.keep(0, times(false), line());
        assert!(stored(&other).is_empty());
    }

    #[test]
    fn what_was_set_aside_is_stored_before_anything_else() {
        koma_ffmpeg::init().unwrap();
        let interrupt = Interrupt::new();
        let source = MemoryRandomAccess::new(SUBS_ASS_FONT_MKV.to_vec(), interrupt.clone());
        let mut file = File::open(0, Box::new(source), interrupt).unwrap();
        file.packet = line();
        file.set_aside();
        let wake = crate::worker::Wake::default;
        let feed = Feed {
            go: Go {
                epoch: 1,
                to: MediaTime::ZERO,
                exact: true,
                video: None,
                audio: None,
            },
            video: Arc::new(PacketQueue::new(wake(), wake())),
            audio: Arc::new(PacketQueue::new(wake(), wake())),
        };
        let streams = Streams {
            video: None,
            audio: None,
        };
        let span = times(false).span;
        let sink = sink(1);
        let held = VecDeque::new();
        let (mut reading, _) = Reading::new(feed, file, streams, span, held, None, sink.clone());
        assert!(stored(&sink).is_empty());
        reading.begin();
        assert_eq!(stored(&sink).len(), 1);
        assert!(reading.file.subtitles.is_empty());
    }

    #[test]
    fn video_sample_aspect_reads_the_video_stream_and_defaults_for_others() {
        let file = demuxer(H264_AAC_MP4);
        assert_eq!(video_sample_aspect(&file, 0), (1, 1));
        assert_eq!(video_sample_aspect(&file, 1), (0, 1));
        assert_eq!(video_sample_aspect(&file, 99), (0, 1));
    }
}
