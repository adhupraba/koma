//! The video thread: decodes the packets of one epoch into the picture queue.

#[cfg(test)]
mod tests;

use std::mem;
use std::sync::Arc;
use std::time::Duration;

use koma_audio::Position;
use koma_core::{MediaTime, PixelFormat, PlaybackError};
use koma_ffmpeg::{FfmpegError, VideoDecoder, VideoFrame};
use koma_render::{Slot, Staging, wgpu};

use crate::clock::LocalClock;
use crate::core::{Input, Lane, Level};
use crate::decode::{Decoded, Decoding, Place, plus};
use crate::frames::{FrameQueue, ROOM};
use crate::packets::PacketQueue;
use crate::picture::source_frame;
use crate::worker::{Step, Worker};

/// Gives the instant: nanoseconds of the player's clock.
pub(crate) type TimeSource = Arc<dyn Fn() -> i64 + Send + Sync>;

/// How long the thread sleeps without work. Commands, packets and free room wake it.
const REST: Duration = Duration::from_hours(1);

/// How long to wait at most for a clock that stands or is unknown. Nobody says when it starts.
const LOOK: Duration = Duration::from_secs(1);

/// Files round times, some to a millisecond, so a picture can seem to reach this much into the next one.
const ROUNDING: i64 = 2_000_000;

/// The length of a picture that claims none.
const LENGTH: MediaTime = MediaTime::from_nanos(40_000_000);

/// After so many pictures playback can begin.
const READY: u64 = 2;

/// Accurate seeks skip non-reference frames while more than this far ahead of the target.
const SKIP_NON_REF_LEAD: i64 = 1_000_000_000;

/// Staging slots in the software upload ring (`ROOM` waiting + 1 shown + 1 being written).
const STAGING_SLOTS: usize = ROOM + 2;

/// Whether an accurate seek is still far enough before its target to skip non-reference frames.
pub(crate) fn should_skip_non_ref(from: Option<MediaTime>, current: Option<MediaTime>) -> bool {
    from.zip(current).is_some_and(|(target, at)| {
        target.as_nanos().saturating_sub(at.as_nanos()) > SKIP_NON_REF_LEAD
    })
}

/// Copies a software picture into a pre-mapped staging buffer, rebuilding the ring only when the
/// picture's format or size changes. Returns `None` for hardware or unsupported formats and when
/// every staging slot is momentarily in use.
fn stage_frame(
    device: &wgpu::Device,
    staging: &mut Option<Staging>,
    frame: &VideoFrame,
    sample_aspect: (u32, u32),
) -> Option<Slot> {
    if frame.hw_surface().is_some() {
        return None;
    }
    let src = source_frame(frame, sample_aspect);
    if src.format == PixelFormat::Other {
        return None;
    }
    let needs_rebuild = staging
        .as_ref()
        .is_none_or(|ring| ring.format() != src.format || ring.size() != (src.width, src.height));
    if needs_rebuild {
        *staging = Staging::new(device, src.format, src.width, src.height, STAGING_SLOTS).ok();
    }
    staging.as_ref().and_then(|ring| ring.write(&src).ok())
}

/// What the engine asks for.
pub(crate) enum VideoCommand {
    /// Drops everything, and plays `queue` as `epoch`.
    Attach {
        epoch: u32,
        queue: Arc<PacketQueue<VideoDecoder>>,
        /// The first picture is the one to be seen at this time. Without it, it is the first one of the data.
        from: Option<MediaTime>,
    },
    /// Drops everything.
    Detach,
}

/// The video thread's work.
pub(crate) struct VideoWorker {
    frames: Arc<FrameQueue>,
    clock: LocalClock,
    now: TimeSource,
    tell: Box<dyn Fn(Input) + Send>,
    staging_device: Option<wgpu::Device>,
    staging: Option<Staging>,
    playing: Option<Playing>,
    /// Where the clock was at the last wait, to see whether it stands.
    heard: Option<MediaTime>,
}

/// One epoch. Times are Playable time.
struct Playing {
    epoch: u32,
    decoding: Decoding<VideoDecoder>,
    /// Everything is decoded.
    over: bool,
    /// The time to begin at, until the picture for it is found.
    from: Option<MediaTime>,
    /// The picture decoded last, its sample aspect ratio, any staged slot, and its time while it waits for room.
    frame: VideoFrame,
    frame_at: Option<MediaTime>,
    frame_sar: (u32, u32),
    frame_staged: Option<Slot>,
    /// The last picture before `from`. It is shown unless the next one begins in time.
    kept: VideoFrame,
    kept_at: Option<MediaTime>,
    kept_sar: (u32, u32),
    kept_staged: Option<Slot>,
    /// Where the last picture ends.
    end: MediaTime,
    /// How many pictures have gone to the queue since the beginning, or since it ran dry.
    sent: u64,
    /// The first picture has gone to the queue.
    has_arrived: bool,
}

/// What a step came to.
enum Outcome {
    /// There is more to do.
    Go,
    /// There is more to do, and something to tell.
    Tell(Level),
    /// The queue has no room for the picture of this time.
    Full(MediaTime),
    /// The decoder needs a packet, and there is none.
    Dry,
    /// All pictures are in the queue.
    Ended,
    /// The track cannot be played.
    Broken(PlaybackError),
}

impl Worker for VideoWorker {
    type Command = VideoCommand;

    fn command(&mut self, command: VideoCommand) {
        self.heard = None;
        match command {
            VideoCommand::Attach { epoch, queue, from } => {
                self.frames.restart(epoch);
                // Without memory for these few empty shells nothing else works either.
                self.playing = Playing::new(epoch, queue, from).ok();
            }
            VideoCommand::Detach => {
                // No epoch has this number.
                self.frames.restart(0);
                self.playing = None;
                self.staging = None;
            }
        }
    }

    fn step(&mut self) -> Step {
        let Some(playing) = &mut self.playing else {
            return Step::Wait(REST);
        };
        let epoch = playing.epoch;
        let outcome = match playing.waiting() {
            Some((is_kept, at)) => playing.send(
                &self.frames,
                self.staging_device.as_ref(),
                &mut self.staging,
                is_kept,
                at,
            ),
            None => playing.decode(),
        };
        let level = match outcome {
            Outcome::Go => return Step::Busy,
            Outcome::Tell(level) => level,
            Outcome::Full(at) => return self.make_room(epoch, at),
            Outcome::Dry if playing.sent < READY => return Step::Wait(REST),
            Outcome::Dry => {
                let end = playing.end;
                match self.heard(epoch) {
                    // The last picture is still on.
                    heard if heard < Some(end) => return self.wait(heard, Some(end)),
                    _ => {
                        self.playing.iter_mut().for_each(|playing| playing.sent = 0);
                        Level::Starved
                    }
                }
            }
            Outcome::Ended => {
                self.playing = None;
                Level::Ended
            }
            Outcome::Broken(error) => {
                self.playing = None;
                Level::Broken(error)
            }
        };
        let lane = Lane::Video;
        (self.tell)(Input::Level { epoch, lane, level });
        Step::Busy
    }
}

impl VideoWorker {
    pub(crate) fn new(
        frames: Arc<FrameQueue>,
        clock: LocalClock,
        now: TimeSource,
        staging_device: Option<wgpu::Device>,
        tell: impl Fn(Input) + Send + 'static,
    ) -> Self {
        Self {
            frames,
            clock,
            now,
            tell: Box::new(tell),
            staging_device,
            staging: None,
            playing: None,
            heard: None,
        }
    }

    /// Where the clock is in this epoch.
    fn heard(&mut self, epoch: u32) -> Option<MediaTime> {
        let heard = self.clock.position((self.now)());
        heard
            .filter(|heard| heard.epoch == epoch)
            .map(|heard| heard.media)
    }

    /// Drops pictures that are over from the full queue, for one of the time `at`, or waits until there are some.
    fn make_room(&mut self, epoch: u32, at: MediaTime) -> Step {
        let heard = self.heard(epoch);
        let next = heard.and_then(|media| self.frames.trim(Position { epoch, media }));
        if self.frames.len() < ROOM {
            return Step::Busy;
        }
        if heard >= Some(at) {
            // This one is due and those before it are not, so their times are wrong.
            self.frames.clear();
            return Step::Busy;
        }
        self.wait(heard, next)
    }

    /// Waits until the clock, which is at `heard`, has reached `until`.
    fn wait(&mut self, heard: Option<MediaTime>, until: Option<MediaTime>) -> Step {
        let stands = mem::replace(&mut self.heard, heard) == heard;
        let left = until.zip(heard).filter(|_| !stands).map(|(until, heard)| {
            let left = until.as_nanos().saturating_sub(heard.as_nanos());
            Duration::from_nanos(u64::try_from(left).unwrap_or(0))
        });
        Step::Wait(left.map_or(LOOK, |left| left.min(LOOK)))
    }
}

impl Playing {
    fn new(
        epoch: u32,
        queue: Arc<PacketQueue<VideoDecoder>>,
        from: Option<MediaTime>,
    ) -> Result<Self, FfmpegError> {
        Decoding::new(queue).and_then(|decoding| {
            let frames =
                VideoFrame::new().and_then(|frame| VideoFrame::new().map(|kept| (frame, kept)));
            frames.map(|(frame, kept)| Self {
                epoch,
                decoding,
                over: false,
                from,
                frame,
                frame_at: None,
                frame_sar: (0, 1),
                frame_staged: None,
                kept,
                kept_at: None,
                kept_sar: (0, 1),
                kept_staged: None,
                end: from.unwrap_or_default(),
                sent: 0,
                has_arrived: false,
            })
        })
    }

    /// The time of the next picture for the queue, and whether it is the one kept.
    fn waiting(&self) -> Option<(bool, MediaTime)> {
        let is_found = self.from.is_none() || self.over;
        let kept = self.kept_at.filter(|_| is_found).map(|at| (true, at));
        kept.or(self.frame_at.map(|at| (false, at)))
    }

    /// Puts the picture that waits into the queue.
    fn send(
        &mut self,
        frames: &FrameQueue,
        staging_device: Option<&wgpu::Device>,
        staging: &mut Option<Staging>,
        is_kept: bool,
        at: MediaTime,
    ) -> Outcome {
        let (frame, frame_at, sar, staged) = if is_kept {
            (
                &mut self.kept,
                &mut self.kept_at,
                self.kept_sar,
                &mut self.kept_staged,
            )
        } else {
            (
                &mut self.frame,
                &mut self.frame_at,
                self.frame_sar,
                &mut self.frame_staged,
            )
        };
        if staged.is_none()
            && let Some(device) = staging_device
        {
            *staged = stage_frame(device, staging, frame, sar);
        }
        // Without memory the picture is skipped.
        if frames.push(frame, staged, at) == Ok(false) {
            return Outcome::Full(at);
        }
        *frame_at = None;
        self.sent += 1;
        if !mem::replace(&mut self.has_arrived, true) {
            Outcome::Tell(Level::Arrived)
        } else if self.sent == READY {
            Outcome::Tell(Level::Ready)
        } else {
            Outcome::Go
        }
    }

    /// Takes the next picture from the decoder, or gives it a packet.
    fn decode(&mut self) -> Outcome {
        if self.over {
            return Outcome::Ended;
        }
        let cursor = self.kept_at.max(self.decoding.last_packet_time());
        self.decoding
            .set_skip_non_ref(should_skip_non_ref(self.from, cursor));
        match self.decoding.next(&mut self.frame) {
            Decoded::Frame(place) => self.sort(place),
            Decoded::End(_) => self.over = true,
            Decoded::Nothing | Decoded::Quiet(_) => {}
            Decoded::Dry => return Outcome::Dry,
            Decoded::Broken(error) => return Outcome::Broken(error),
        }
        Outcome::Go
    }

    /// Decides what becomes of the new picture.
    fn sort(&mut self, place: Place) {
        let at = self.frame.pts().map_or(self.end, |pts| place.time(pts));
        let length = self.frame.duration().unwrap_or(LENGTH);
        self.end = plus(at, length.as_nanos());
        let nearly = plus(self.end, -ROUNDING);
        if nearly <= place.start || place.end.is_some_and(|end| at >= end) {
            return;
        }
        if self.from.is_some_and(|from| nearly <= from) {
            mem::swap(&mut self.frame, &mut self.kept);
            self.kept_at = Some(at);
            self.kept_sar = place.sample_aspect;
            self.kept_staged = None;
            return;
        }
        // A picture that begins behind the place leaves it to the one before.
        self.kept_at = self.kept_at.filter(|_| self.from < Some(at));
        self.from = None;
        self.frame_at = Some(at);
        self.frame_sar = place.sample_aspect;
        self.frame_staged = None;
    }
}
