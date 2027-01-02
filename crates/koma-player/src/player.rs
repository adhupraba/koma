//! The player: a handle to the engine and its threads.

#[cfg(test)]
pub(crate) mod tests;

use std::io;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use koma_audio::Backend;
use koma_core::{Command, Interrupt, MediaTime, PlaybackError, PlayerEvent, PlayerState, Speed};
use koma_ffmpeg::{HardwareDevice, VideoFrame};
use koma_render::frame::GpuFrame;
use koma_render::{Slot, SubtitleSlot, wgpu};
use koma_subs::SubtitleCanvas;

use crate::clock::{Clock, LocalClock, SharedClock, SystemClock};
use crate::core::Input;
use crate::demux::Opener;
use crate::engine::{Engine, Events, GpuExit, Message, SharedBackend, Tools};
use crate::frames::{FrameQueue, ReleaseTicket, Shown};
use crate::picture::gpu_frame;
use crate::subtitles::{CanvasQueue, Visible};
use crate::video::TimeSource;
use crate::worker::{Handle, OwnThreads, Threads, lock, spawn};

/// How long closing waits for the threads. One that hangs in a call of the system is left to the end of the process (ADR-0031).
const CLOSING: Duration = Duration::from_millis(100);

/// Extra teardown grace for the threads that hold GPU resources, which they release before `VkDevice` drops: the video
/// thread, which may also join multi-threaded 4K decoders, and the subtitle thread when it stages. The latter can hang
/// in a read of a sidecar file, and closing then takes this long.
const GPU_CLOSING: Duration = Duration::from_secs(2);

/// Plays one film at a time. Its work happens on threads of its own, so no call waits; dropping it waits up to
/// 100 ms for the threads, plus up to 2 s for the video thread to release GPU resources, and for the subtitle thread too
/// when there is a staging device.
pub struct Player {
    // Dropped first: it ends the engine, and the engine the others.
    engine: Handle<Message>,
    frames: Arc<FrameQueue>,
    clock: LocalClock,
    shown: Shown,
    canvases: Arc<CanvasQueue>,
    visible: Visible,
    /// Whether the last picture given had subtitles.
    subtitled: bool,
    /// Zero on the player's clock.
    origin: Instant,
    _closing: Closing,
}

/// Optional GPU configuration for video decoding and staged uploads of software pictures and subtitles.
#[derive(Clone, Default)]
pub struct VideoConfig {
    /// Hardware decode device (Vulkan Video or VA-API); `None` uses software decoding.
    pub hardware: Option<HardwareDevice>,
    /// Shared GPU device for staging software pictures and subtitles off the UI thread; `None` skips staging.
    pub staging_device: Option<wgpu::Device>,
}

/// What [`Player::frame_at`] gives.
#[allow(clippy::struct_excessive_bools)] // independent facts about one picture
pub struct Picture<'a> {
    /// The picture to show; `None` when no film has shown one yet.
    pub frame: Option<&'a VideoFrame>,
    /// Pre-staged GPU upload buffer for a software picture, present on the first call that sees it.
    pub staged: Option<Slot>,
    /// Whether it is another one than the last time.
    pub fresh: bool,
    /// Whether it is the first picture of another epoch than the picture before it (a new film, a seek or a restart).
    pub discontinuity: bool,
    /// The media time since the picture before, when both belong to one epoch; zero at a discontinuity, for the first
    /// picture and when it is not another one.
    pub elapsed: Duration,
    /// Whether the next picture or its subtitles could not be looked for at this moment. Ask again soon, also while
    /// paused.
    pub busy: bool,
    /// How many pictures of this film came too late to be shown.
    pub skipped: u64,
    /// The `Playable` time of the picture; `None` without one.
    pub media: Option<MediaTime>,
    /// The subtitles to draw over the picture, when something shows.
    pub subtitles: Option<&'a SubtitleCanvas>,
    /// Whether the subtitles are another thing than the last time, also when they are gone.
    pub fresh_subtitles: bool,
    /// The subtitles in an upload buffer, on the first call that sees them. Without it `subtitles` has to be uploaded:
    /// no buffer was free, or there is no staging device.
    pub staged_subtitles: Option<SubtitleSlot>,
}

impl Player {
    /// A player without a film. `opener` opens the files, on a thread that may wait for them. `on_event` is called on the engine's thread and must
    /// not wait for anything. When the engine itself fails, it gets `Error(Failed)`, and the player takes no more commands: make a new one.
    ///
    /// # Errors
    /// When the system cannot start a thread.
    pub fn new(
        opener: Opener,
        backend: Box<dyn Backend>,
        on_event: impl FnMut(PlayerEvent) + Send + 'static,
    ) -> io::Result<Player> {
        Self::with_video(opener, backend, VideoConfig::default(), on_event)
    }

    /// Like [`Player::new`], with optional hardware decode and GPU staging configuration.
    ///
    /// # Errors
    /// When the system cannot start a thread.
    pub fn with_video(
        opener: Opener,
        backend: Box<dyn Backend>,
        video: VideoConfig,
        on_event: impl FnMut(PlayerEvent) + Send + 'static,
    ) -> io::Result<Player> {
        let origin = Instant::now();
        let now = Arc::new(move || nanos(origin.elapsed()));
        let threads: Arc<dyn Threads> = Arc::new(OwnThreads);
        Self::start(
            &threads,
            opener,
            backend,
            video,
            Box::new(on_event),
            origin,
            now,
        )
    }

    /// `now` gives the time since `origin`.
    fn start(
        threads: &Arc<dyn Threads>,
        opener: Opener,
        backend: Box<dyn Backend>,
        video: VideoConfig,
        on_event: Box<dyn FnMut(PlayerEvent) + Send>,
        origin: Instant,
        now: TimeSource,
    ) -> io::Result<Player> {
        let frames = Arc::new(FrameQueue::new());
        let canvases = Arc::new(CanvasQueue::default());
        let stands = SystemClock::new(0, MediaTime::ZERO, Speed::NORMAL);
        let clock = Arc::new(SharedClock::new(Clock::System(stands)));
        let (alive, gone) = mpsc::channel();
        let gpu_exit = GpuExit::default();
        let on_event: Events = Arc::new(Mutex::new(on_event));
        // A crash of the engine is an error too (ADR-0031). It is told after the unwinding, so a panic in `on_event` cannot end the process.
        let crashed = {
            let on_event = on_event.clone();
            move |crashed| {
                if crashed {
                    (*lock(&on_event))(PlayerEvent::State(PlayerState::Error(
                        PlaybackError::Failed,
                    )));
                }
            }
        };
        let tools = Tools {
            threads: threads.clone(),
            opener,
            backend: SharedBackend::new(backend),
            frames: frames.clone(),
            canvases: canvases.clone(),
            hardware: video.hardware,
            staging_device: video.staging_device,
            clock: clock.clone(),
            now,
            origin,
            on_event,
            alive,
            gpu_exit: gpu_exit.clone(),
        };
        let build = move |address| Engine::new(tools, address);
        let engine = spawn(&**threads, "koma-engine", Interrupt::new(), build, crashed)?;
        Ok(Player {
            engine,
            frames,
            clock: LocalClock::new(clock),
            shown: Shown::default(),
            canvases,
            visible: Visible::default(),
            subtitled: false,
            origin,
            _closing: Closing {
                all: gone,
                gpu: gpu_exit,
            },
        })
    }

    /// Asks for something. The answers are events.
    pub fn command(&self, command: Command) {
        self.engine.send(Message::Input(Input::Command(command)));
    }

    /// The size of the surface the picture is shown in, in physical pixels, which subtitles are drawn for; the
    /// video's display size until called.
    pub fn set_subtitle_output(&self, size: (u32, u32)) {
        self.engine.send(Message::SubtitleOutput(size));
    }

    /// The picture for the instant `at`, when the next one of the display begins. It never waits.
    pub fn frame_at(&mut self, at: Instant) -> Picture<'_> {
        let at = nanos(at.saturating_duration_since(self.origin));
        let clock = self.clock.position(at);
        self.frames.take(&mut self.shown, clock);
        let shown = &self.shown;
        let picture = shown.frame.as_ref().map(|_| (shown.epoch, shown.media));
        let busy = self.canvases.take(&mut self.visible, picture);
        // While the queue is in use, the canvas of the place before is still there.
        let current = picture.is_some_and(|(epoch, _)| epoch == self.visible.epoch);
        let subtitles = self.visible.canvas.as_ref().filter(|_| current);
        let fresh_subtitles = if subtitles.is_some() {
            self.visible.fresh
        } else {
            self.subtitled
        };
        self.subtitled = subtitles.is_some();
        let staged_subtitles = self.visible.staged.take();
        Picture {
            frame: self.shown.frame.as_ref(),
            staged: self.shown.staged.take(),
            fresh: self.shown.fresh,
            discontinuity: self.shown.discontinuity,
            elapsed: self.shown.elapsed,
            busy: self.shown.busy || busy,
            skipped: self.shown.skipped,
            media: picture.map(|(_, media)| media),
            subtitles,
            fresh_subtitles,
            staged_subtitles,
        }
    }

    /// Lets `draw` submit the shown hardware picture, and keeps its surface until the GPU is done with the
    /// submissions made so far. `None` without a hardware picture; after an error of `draw` nothing is held.
    pub(crate) fn draw_surface<E>(
        &mut self,
        sample_aspect: (u32, u32),
        queue: &wgpu::Queue,
        draw: impl FnOnce(&GpuFrame<'_>) -> Result<(), E>,
    ) -> Option<Result<(), E>> {
        let frame = self.shown.frame.as_ref();
        let surface = frame.and_then(|frame| gpu_frame(frame, sample_aspect));
        let drawn = surface.map(|surface| draw(&surface));
        if matches!(drawn, Some(Ok(())))
            && let Some(ticket) = self.defer_release()
        {
            queue.on_submitted_work_done(move || ticket.complete());
        }
        drawn
    }

    /// Keeps the currently shown [`VideoFrame`] alive until the returned [`ReleaseTicket`] completes,
    /// so GPU work referencing its hardware surface finishes before the surface returns to the decoder pool.
    /// Returns `None` when no picture is currently shown.
    #[must_use = "dropping the ticket releases the frame at once, while the GPU may still read it"]
    pub fn defer_release(&mut self) -> Option<ReleaseTicket> {
        self.frames.defer_release(&mut self.shown)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.frames.release_shown(&mut self.shown);
    }
}

fn nanos(time: Duration) -> i64 {
    i64::try_from(time.as_nanos()).unwrap_or(i64::MAX)
}

/// Waits when it is dropped, until every thread has dropped its end of the channel.
struct Closing {
    all: Receiver<()>,
    gpu: GpuExit,
}

impl Drop for Closing {
    fn drop(&mut self) {
        // Nobody sends anything, so this ends with the last thread or with the time.
        let _ = self.all.recv_timeout(CLOSING);
        // If a thread is still dropping GPU staging buffers or a multi-threaded decoder,
        // wait for it so no background thread touches `wgpu::Device` after `Player` drops.
        self.gpu.wait(GPU_CLOSING);
    }
}
