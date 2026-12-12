//! Reading one part into the queues of the tracks that play.

use std::collections::VecDeque;
use std::sync::Arc;

use koma_core::MediaTime;
use koma_ffmpeg::{AudioDecoder, FfmpegError, Packet, VideoDecoder};

use super::file::{File, Streams, time};
use super::{Feed, Limits};
use crate::core::{Input, Lane, Level, Then};
use crate::packets::{Item, Load, PacketQueue, Part};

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

/// A part while it is read.
pub(super) struct Reading {
    pub(super) file: File,
    pub(super) feed: Feed,
    video: Option<Side<VideoDecoder>>,
    audio: Option<Side<AudioDecoder>>,
    /// Packets that come before those still in the file.
    held: VecDeque<Packet>,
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
    /// The stream has reached the end of the part.
    over: bool,
}

/// What the packets of both streams share.
struct Times {
    span: Span,
    /// The format lets times jump.
    can_jump: bool,
    /// What closes the jumps so far, for both streams together.
    closed: i64,
    /// The end of the last packet of any stream, in the file's times with jumps closed.
    next: Option<i64>,
    /// The end of the data read, in the Playable.
    until: MediaTime,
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
    ) -> (Self, Vec<(Lane, FfmpegError)>) {
        let go = feed.go;
        let demuxer = &file.demuxer;
        let mut broken = Vec::new();
        let video = go.video.and_then(|_| {
            let open = |stream| VideoDecoder::open(demuxer, stream, None);
            Side::new(&feed.video, streams.video, span, go.to, open)
                .map_err(|error| broken.push((Lane::Video, error)))
                .ok()
        });
        let audio = go.audio.and_then(|_| {
            let open = |stream| AudioDecoder::open(demuxer, stream);
            Side::new(&feed.audio, streams.audio, span, go.to, open)
                .map_err(|error| broken.push((Lane::Audio, error)))
                .ok()
        });
        let times = Times {
            span,
            can_jump: demuxer.times_can_jump(),
            closed: 0,
            next: None,
            until: go.to,
            far: false,
        };
        let reading = Self {
            file,
            feed,
            video,
            audio,
            held,
            times,
            quiet: go.to,
            blind: false,
        };
        (reading, broken)
    }

    /// The end of the data read, in the Playable.
    pub(super) fn until(&self) -> MediaTime {
        self.times.until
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

    /// Hands the decoders over.
    pub(super) fn begin(&mut self) {
        if let Some(side) = &mut self.video {
            side.begin();
            if side.stream.is_none() {
                // The picture before stays, and the sound goes on.
                side.end(self.times.until);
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

    /// Puts the packet into its queue. Only the streams that play are read.
    fn take(&mut self) {
        let packet = &mut self.file.packet;
        let stream = Some(packet.stream_index());
        if let Some(side) = self.video.as_mut().filter(|side| side.stream == stream) {
            side.take(packet, &mut self.times);
        } else if let Some(side) = self.audio.as_mut().filter(|side| side.stream == stream) {
            side.take(packet, &mut self.times);
        }
        if self
            .audio
            .as_ref()
            .is_some_and(|side| side.stream.is_none())
        {
            self.send_quiet();
        }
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
            self.send_quiet();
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

    /// Fills the time read so far with silence, where there was no sound.
    fn send_quiet(&mut self) {
        let (until, quiet) = (self.times.until, self.quiet);
        let is_due = |side: &&Side<AudioDecoder>| {
            let from = quiet.max(side.last);
            until.as_nanos().saturating_sub(from.as_nanos()) >= QUIET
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
            until: self.times.until,
            then,
        });
        self.file
    }

    fn end(&self) {
        let until = self.times.until;
        if let Some(side) = self.video.as_ref().filter(|side| side.stream.is_some()) {
            side.end(until);
        }
        if let Some(side) = &self.audio {
            side.end(until);
        }
    }
}

impl<D> Side<D> {
    /// The way of `stream`, from the time `to` on, with the decoder that `open` gives.
    fn new(
        queue: &Arc<PacketQueue<D>>,
        stream: Option<usize>,
        span: Span,
        to: MediaTime,
        open: impl FnOnce(usize) -> Result<D, FfmpegError>,
    ) -> Result<Self, FfmpegError> {
        stream.map(open).transpose().map(|decoder| Self {
            queue: queue.clone(),
            stream,
            part: decoder.map(|decoder| {
                Box::new(Part {
                    decoder,
                    shift: span.shift,
                    start: span.start,
                    end: span.end,
                })
            }),
            next: None,
            last: to,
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
                self.over = true;
                times.far |= at.as_nanos().saturating_sub(end.as_nanos()) >= FAR;
                return;
            }
            self.last = at;
        }
        packet.shift(MediaTime::from_nanos(times.closed));
        if let Some(shown) = packet.pts().or(packet.dts()) {
            times.reach(shown.as_nanos().saturating_add(length));
        }
        // Without memory for another packet this one is lost, like a damaged one.
        let _ = self.queue.push(packet, self.last);
    }
}

impl Times {
    /// The time of a packet with the jumps closed, in nanoseconds of the file. `own` is where the last packet of its stream ended.
    ///
    /// Around a jump, packets from before and after it can alternate between the streams. Each then finds the correction anew, which its own
    /// stream makes exact. A stream that comes back after a pause is not near the others' times, and does not count.
    fn close(&mut self, at: MediaTime, own: Option<i64>) -> i64 {
        let at = at.as_nanos();
        let far = |a: i64, b: i64| a.saturating_sub(b).saturating_abs() > JUMP;
        let time = at.saturating_add(self.closed);
        match self.next {
            Some(next) if self.can_jump && far(time, next) => {
                let expected = own.filter(|own| !far(*own, next)).unwrap_or(next);
                self.closed = expected.saturating_sub(at);
                expected
            }
            _ => time,
        }
    }

    /// The Playable time of a time in the file.
    fn playable(&self, at: i64) -> MediaTime {
        MediaTime::from_nanos(at.saturating_add(self.span.shift))
    }

    /// The data goes up to `at` in the file.
    fn reach(&mut self, at: i64) {
        let at = self.playable(at);
        self.until = self.until.max(self.span.end.map_or(at, |end| end.min(at)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            until: MediaTime::ZERO,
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

    #[test]
    fn a_packet_without_a_time_follows_the_one_before() {
        let wake = crate::worker::Wake::default;
        let queue = Arc::new(PacketQueue::<AudioDecoder>::new(wake(), wake()));
        let last = MediaTime::from_nanos(3 * SECOND);
        let mut side = Side {
            queue: queue.clone(),
            stream: Some(0),
            part: None,
            next: None,
            last,
            over: false,
        };
        let mut times = times(false);
        let mut packet = Packet::new().unwrap();
        side.take(&mut packet, &mut times);
        assert_eq!(queue.load().unwrap().packets, 1);
        assert_eq!((side.last, side.next, side.over), (last, None, false));
        assert_eq!((times.next, times.until), (None, MediaTime::ZERO));
    }
}
