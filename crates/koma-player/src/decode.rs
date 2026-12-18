//! What the two decoder threads have in common: the way from the packet queue through the decoder of each part.

#[cfg(test)]
mod tests;

use std::mem;
use std::sync::Arc;

use koma_core::{MediaTime, PlaybackError};
use koma_ffmpeg::{
    AudioDecoder, AudioFrame, FfmpegError, Packet, ReceiveOutcome, SendOutcome, VideoDecoder,
    VideoFrame,
};

use crate::packets::{Item, PacketQueue, Part};

/// After so many failures without a frame between them, and after so long a stretch of the file, the track counts as broken.
const FAILURES: u32 = 50;
const STRETCH: i64 = 30_000_000_000;

/// Accurate seeks skip non-reference frames while more than this far ahead of the target.
const SKIP_NON_REF_LEAD: i64 = 1_000_000_000;

/// Whether a packet at `at` lies far enough before the target of an accurate seek for its non-reference frame to be skipped.
pub(crate) fn should_skip_non_ref(target: Option<MediaTime>, at: Option<MediaTime>) -> bool {
    target.zip(at).is_some_and(|(target, at)| {
        target.as_nanos().saturating_sub(at.as_nanos()) > SKIP_NON_REF_LEAD
    })
}

/// A decoder of `koma-ffmpeg`.
pub(crate) trait Decoder {
    type Frame;

    fn send_packet(&mut self, packet: &Packet) -> Result<SendOutcome, FfmpegError>;
    fn send_end_of_stream(&mut self) -> Result<(), FfmpegError>;
    fn receive_frame(&mut self, frame: &mut Self::Frame) -> Result<ReceiveOutcome, FfmpegError>;
    fn set_skip_non_ref(&mut self, _skip: bool) {}
}

impl Decoder for VideoDecoder {
    type Frame = VideoFrame;

    fn send_packet(&mut self, packet: &Packet) -> Result<SendOutcome, FfmpegError> {
        self.send_packet(packet)
    }

    fn send_end_of_stream(&mut self) -> Result<(), FfmpegError> {
        self.send_end_of_stream()
    }

    fn receive_frame(&mut self, frame: &mut VideoFrame) -> Result<ReceiveOutcome, FfmpegError> {
        self.receive_frame(frame)
    }

    fn set_skip_non_ref(&mut self, skip: bool) {
        self.set_skip_non_ref(skip);
    }
}

impl Decoder for AudioDecoder {
    type Frame = AudioFrame;

    fn send_packet(&mut self, packet: &Packet) -> Result<SendOutcome, FfmpegError> {
        self.send_packet(packet)
    }

    fn send_end_of_stream(&mut self) -> Result<(), FfmpegError> {
        self.send_end_of_stream()
    }

    fn receive_frame(&mut self, frame: &mut AudioFrame) -> Result<ReceiveOutcome, FfmpegError> {
        self.receive_frame(frame)
    }
}

/// What [`Decoding::next`] came to. Times are Playable time.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decoded {
    /// A frame of this part.
    Frame(Place),
    /// The file has no sound up to this time.
    Quiet(MediaTime),
    /// Everything is decoded. The data of all streams ends at this time.
    End(MediaTime),
    /// There is more to do.
    Nothing,
    /// There is no packet.
    Dry,
    /// The track cannot be played, and nobody fills its queue any longer.
    Broken(PlaybackError),
}

/// Where the frames of a part belong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    shift: i64,
    /// Playable time.
    pub(crate) start: MediaTime,
    /// Playable time; `None` for the end of the data.
    pub(crate) end: Option<MediaTime>,
    /// Sample aspect ratio `(num, den)` of the stream.
    pub(crate) sample_aspect: (u32, u32),
}

impl Place {
    /// The Playable time of a time in the file.
    pub(crate) fn time(&self, time: MediaTime) -> MediaTime {
        plus(time, self.shift)
    }
}

/// `time` and so many nanoseconds.
pub(crate) fn plus(time: MediaTime, nanos: i64) -> MediaTime {
    MediaTime::from_nanos(time.as_nanos().saturating_add(nanos))
}

/// The decoding of one epoch.
pub(crate) struct Decoding<D: Decoder> {
    queue: Arc<PacketQueue<D>>,
    packet: Packet,
    part: Option<Box<Part<D>>>,
    /// What follows once the decoder has given its last frames.
    then: Then<D>,
    /// How many failures there were since the last frame.
    failures: u32,
    /// The time of the first of them in the file.
    since: Option<MediaTime>,
    /// Whether non-reference frames are currently skipped (accurate seeks far ahead of target).
    skip_non_ref: bool,
    /// State changes requested through [`Self::set_skip_non_ref`], for tests.
    #[cfg(test)]
    skip_log: Vec<bool>,
    /// The target of an accurate seek: packets sent while every packet so far lies more than [`SKIP_NON_REF_LEAD`] before it
    /// skip their non-reference frames.
    skip_target: Option<MediaTime>,
    /// The latest Playable time of the packets sent in this epoch, the one being sent included.
    skip_seen: Option<MediaTime>,
}

enum Then<D> {
    Part(Box<Part<D>>),
    End(MediaTime),
}

impl<D: Decoder> Decoding<D> {
    /// # Errors
    /// [`FfmpegError::OutOfMemory`] when no packet can be made.
    pub(crate) fn new(queue: Arc<PacketQueue<D>>) -> Result<Self, FfmpegError> {
        Packet::new().map(|packet| Self {
            queue,
            packet,
            part: None,
            then: Then::End(MediaTime::ZERO),
            failures: 0,
            since: None,
            skip_non_ref: false,
            #[cfg(test)]
            skip_log: Vec::new(),
            skip_target: None,
            skip_seen: None,
        })
    }

    /// Toggles non-reference frame skipping on the active decoder (and any future part in this epoch).
    pub(crate) fn set_skip_non_ref(&mut self, skip: bool) {
        if self.skip_non_ref != skip {
            self.skip_non_ref = skip;
            #[cfg(test)]
            self.skip_log.push(skip);
            if let Some(part) = &mut self.part {
                part.decoder.set_skip_non_ref(skip);
            }
        }
    }

    /// The `skip_non_ref` state changes made so far, for tests.
    #[cfg(test)]
    pub(crate) fn skip_log(&self) -> &[bool] {
        &self.skip_log
    }

    /// Skips non-reference frames while the latest packet time sent, the packet being sent included, lies far before
    /// `target`. A picture that follows the target in time and is decoded before it (a B-picture's reference) ends
    /// skipping, so the picture shown at the target is kept; `None` stops skipping at once.
    pub(crate) fn skip_until(&mut self, target: Option<MediaTime>) {
        self.skip_target = target;
        if target.is_none() {
            self.set_skip_non_ref(false);
        }
    }

    /// Takes the next frame from the decoder into `frame`, or gives it a packet.
    pub(crate) fn next(&mut self, frame: &mut D::Frame) -> Decoded {
        let Some(part) = &mut self.part else {
            return self.feed();
        };
        match part.decoder.receive_frame(frame) {
            Ok(ReceiveOutcome::Frame) => {
                (self.failures, self.since) = (0, None);
                Decoded::Frame(Place {
                    shift: part.shift,
                    start: part.start,
                    end: part.end,
                    sample_aspect: part.sample_aspect,
                })
            }
            Ok(ReceiveOutcome::NeedsInput) => self.feed(),
            Ok(ReceiveOutcome::EndOfStream) => self.follow(),
            Err(error) => self.fail(error),
        }
    }

    fn feed(&mut self) -> Decoded {
        let Some(item) = self.queue.pop(&mut self.packet) else {
            return Decoded::Dry;
        };
        match item {
            Item::Packet => self.send(),
            Item::Quiet { until } => Decoded::Quiet(until),
            Item::Part(part) => self.finish(Then::Part(part)),
            Item::End { until } => self.finish(Then::End(until)),
        }
    }

    /// Gives the decoder the packet. It takes it, because it has just asked for one.
    fn send(&mut self) -> Decoded {
        if self.skip_target.is_some() {
            let shift = self.part.as_ref().map_or(0, |part| part.shift);
            let at = self.packet.pts().or(self.packet.dts());
            self.skip_seen = self.skip_seen.max(at.map(|at| plus(at, shift)));
            self.set_skip_non_ref(should_skip_non_ref(self.skip_target, self.skip_seen));
        }
        // An empty packet would end the stream.
        let part = self
            .part
            .as_mut()
            .filter(|_| !self.packet.data().is_empty());
        let sent = part.map(|part| part.decoder.send_packet(&self.packet));
        match sent {
            Some(Err(error)) => self.fail(error),
            _ => Decoded::Nothing,
        }
    }

    /// Lets the decoder give its last frames before `then`.
    fn finish(&mut self, then: Then<D>) -> Decoded {
        self.then = then;
        let part = self.part.as_mut();
        if part.is_some_and(|part| part.decoder.send_end_of_stream().is_ok()) {
            Decoded::Nothing
        } else {
            self.follow()
        }
    }

    fn follow(&mut self) -> Decoded {
        match mem::replace(&mut self.then, Then::End(MediaTime::ZERO)) {
            Then::Part(mut part) => {
                part.decoder.set_skip_non_ref(self.skip_non_ref);
                self.part = Some(part);
                (self.failures, self.since) = (0, None);
                Decoded::Nothing
            }
            Then::End(until) => {
                self.part = None;
                Decoded::End(until)
            }
        }
    }

    fn fail(&mut self, error: FfmpegError) -> Decoded {
        self.failures += 1;
        let at = self.packet.dts().or(self.packet.pts());
        self.since = self.since.or(at);
        let stretch = at.zip(self.since).map_or(0, |(at, since)| {
            at.as_nanos().saturating_sub(since.as_nanos())
        });
        // A decoder that fails while it gives its last frames is ended by FFmpeg itself (`nb_draining_errors` in `libavcodec/decode.c`).
        if self.failures < FAILURES || stretch < STRETCH {
            return Decoded::Nothing;
        }
        self.close();
        Decoded::Broken(playback_error(error))
    }

    /// Gives the track up, so that the demux thread need not wait for its queue.
    pub(crate) fn close(&self) {
        self.queue.close();
    }
}

/// What the viewer gets to know of an error.
pub(crate) fn playback_error(error: FfmpegError) -> PlaybackError {
    match error {
        FfmpegError::Source(error) => PlaybackError::Source(error),
        FfmpegError::InvalidData => PlaybackError::InvalidData,
        FfmpegError::UnsupportedCodec => PlaybackError::UnsupportedCodec,
        FfmpegError::TooManyStreams | FfmpegError::TooManyChapters => PlaybackError::LimitExceeded,
        _ => PlaybackError::Failed,
    }
}
