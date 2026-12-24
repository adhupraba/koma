//! The engine thread: tells the core what happens, and does what it says.

use std::mem;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use koma_audio::device::{DeviceInfo, Ended, StreamPlan};
use koma_audio::{Backend, ClockReader, Controls, OutputError, Renderer, Stream};
use koma_core::{Command, Interrupt, Playable, PlayerEvent};
use koma_ffmpeg::HardwareDevice;
use koma_render::wgpu;

use crate::audio::{AudioCommand, AudioWorker};
use crate::clock::{Clock, LocalClock, SharedClock};
use crate::core::{Action, Core, Go, Input, Now};
use crate::demux::{DemuxWorker, Feed, Limits, Opener};
use crate::frames::FrameQueue;
use crate::packets::PacketQueue;
use crate::subtitles::{
    CanvasQueue, STORE_LIMIT, SubtitleCommand, SubtitleNote, SubtitleStore, SubtitleWorker,
};
use crate::video::{TimeSource, VideoCommand, VideoWorker};
use crate::worker::{Address, Handle, Step, Threads, Wake, Worker, lock, spawn};

/// How long the thread sleeps without a deadline. Messages wake it.
const REST: Duration = Duration::from_hours(1);

/// What the engine hears from the player and from the threads.
pub(crate) enum Message {
    /// Something for the core.
    Input(Input),
    /// A device has opened.
    Sound(Sound),
    /// The size of the surface the picture is shown in.
    SubtitleOutput((u32, u32)),
    /// What the subtitle thread tells.
    Subtitles(SubtitleNote),
    /// A thread has ended by a panic, or could not start.
    Crashed(Thread),
}

/// An open device.
pub(crate) struct Sound {
    /// The number of the request for it.
    pub(crate) device: u32,
    pub(crate) reader: ClockReader,
    pub(crate) controls: Controls,
}

#[derive(Clone, Copy)]
pub(crate) enum Thread {
    /// With its number, because one that hangs is replaced.
    Demux(u32),
    Video,
    Audio,
    Subtitles,
}

impl Thread {
    fn name(self) -> &'static str {
        match self {
            Thread::Demux(_) => "koma-demux",
            Thread::Video => "koma-video",
            Thread::Audio => "koma-audio",
            Thread::Subtitles => "koma-subtitles",
        }
    }
}

/// Tracks the worker threads that hold GPU resources (`Staging` and `SubtitleStaging` buffers, `wgpu::Device`,
/// hardware decoders), so `Player::drop` waits for them to finish dropping without blocking on a hung demux source.
#[derive(Clone, Default)]
pub(crate) struct GpuExit(Arc<(Mutex<usize>, Condvar)>);

impl GpuExit {
    pub(crate) fn enter(&self) {
        *lock(&self.0.0) += 1;
    }

    pub(crate) fn leave(&self) {
        let mut count = lock(&self.0.0);
        *count = count.saturating_sub(1);
        self.0.1.notify_all();
    }

    pub(crate) fn wait(&self, timeout: Duration) {
        let guard = lock(&self.0.0);
        let _ = self
            .0
            .1
            .wait_timeout_while(guard, timeout, |count| *count > 0);
    }

    /// How many threads are tracked.
    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        *lock(&self.0.0)
    }
}

/// Tracks the lifetime of the video thread, and of the subtitle thread when it `stages` on a GPU device; other worker
/// kinds track nothing.
fn track_gpu_thread(thread: Thread, stages: bool, gpu_exit: &GpuExit) -> Option<GpuExit> {
    let tracked = match thread {
        Thread::Video => true,
        Thread::Subtitles => stages,
        Thread::Demux(_) | Thread::Audio => false,
    };
    if tracked {
        let exit = gpu_exit.clone();
        exit.enter();
        Some(exit)
    } else {
        None
    }
}

/// Releases a tracked worker thread, if this worker was one.
fn finish_gpu_thread(gpu_exit: Option<&GpuExit>) {
    if let Some(exit) = gpu_exit {
        exit.leave();
    }
}

/// What the engine works with.
pub(crate) struct Tools {
    pub(crate) threads: Arc<dyn Threads>,
    pub(crate) opener: Opener,
    pub(crate) backend: SharedBackend,
    pub(crate) frames: Arc<FrameQueue>,
    /// Takes the subtitles that are drawn.
    pub(crate) canvases: Arc<CanvasQueue>,
    pub(crate) hardware: Option<HardwareDevice>,
    pub(crate) staging_device: Option<wgpu::Device>,
    pub(crate) clock: Arc<SharedClock>,
    /// The time since `origin`.
    pub(crate) now: TimeSource,
    pub(crate) origin: Instant,
    pub(crate) on_event: Events,
    /// Each thread holds one until it has ended.
    pub(crate) alive: Sender<()>,
    /// Counts the running threads that hold GPU resources, for a safe teardown.
    pub(crate) gpu_exit: GpuExit,
}

/// Takes the events. The player shares it with the engine, to tell the engine's own crash.
pub(crate) type Events = Arc<Mutex<Box<dyn FnMut(PlayerEvent) + Send>>>;

/// The sound system. It outlives a sound thread that crashes.
#[derive(Clone)]
pub(crate) struct SharedBackend(Arc<Mutex<Box<dyn Backend>>>);

impl SharedBackend {
    pub(crate) fn new(backend: Box<dyn Backend>) -> Self {
        Self(Arc::new(Mutex::new(backend)))
    }
}

impl Backend for SharedBackend {
    fn device(&mut self) -> Result<DeviceInfo, OutputError> {
        lock(&self.0).device()
    }

    fn open(
        &mut self,
        plan: &StreamPlan,
        renderer: Renderer,
        origin: Instant,
        ended: Ended,
    ) -> Result<Box<dyn Stream>, OutputError> {
        lock(&self.0).open(plan, renderer, origin, ended)
    }
}

/// The engine thread's work.
pub(crate) struct Engine {
    tools: Tools,
    address: Address<Message>,
    core: Core,
    /// Empty between two inputs.
    actions: Vec<Action>,
    /// The last epoch begun.
    epoch: u32,
    demux: Option<Handle<Feed>>,
    /// The number of the last demux thread.
    number: u32,
    video: Option<Handle<VideoCommand>>,
    audio: Option<Handle<AudioCommand>>,
    subtitles: Option<Handle<SubtitleCommand>>,
    /// The device opened last.
    sound: Option<Sound>,
    /// The size of the surface asked for last, for a subtitle thread that starts later.
    surface: Option<(u32, u32)>,
}

impl Worker for Engine {
    type Command = Message;

    fn command(&mut self, message: Message) {
        let input = match message {
            Message::Input(input) => input,
            Message::Sound(sound) => {
                let device = sound.device;
                self.sound = Some(sound);
                let result = Ok(());
                Input::Output { device, result }
            }
            Message::SubtitleOutput(size) => {
                // A viewer can give it with every draw, and each new one is drawn for and told.
                if self.surface.replace(size) == Some(size) {
                    return;
                }
                self.subtitle_thread(SubtitleCommand::Output(size));
                return;
            }
            // Not `Picture`, which ends a drag.
            Message::Subtitles(SubtitleNote::Changed) => {
                (*lock(&self.tools.on_event))(PlayerEvent::Subtitles);
                return;
            }
            Message::Subtitles(SubtitleNote::Failed {
                number,
                track,
                error,
            }) => {
                // The film has another number since each new demux thread, and the thread got it again.
                if number != self.number {
                    return;
                }
                Input::SubtitleFailed { id: track, error }
            }
            Message::Crashed(thread) => {
                match thread {
                    // It hung, and another one has its work.
                    Thread::Demux(number) if number != self.number => return,
                    Thread::Demux(_) => self.demux = None,
                    Thread::Video => self.video = None,
                    Thread::Audio => self.audio = None,
                    Thread::Subtitles => {
                        self.subtitles = None;
                        // Nobody else would take its canvas off the screen.
                        self.tools.canvases.clear();
                        (*lock(&self.tools.on_event))(PlayerEvent::Subtitles);
                    }
                }
                Input::Crashed
            }
        };
        self.handle(input);
    }

    fn step(&mut self) -> Step {
        let failed = self
            .sound
            .as_ref()
            .filter(|sound| sound.controls.has_failed());
        if let Some(device) = failed.map(|sound| sound.device) {
            self.handle(Input::OutputLost { device });
            self.sound = None;
            return Step::Busy;
        }
        let Some(deadline) = self.core.deadline() else {
            return Step::Wait(REST);
        };
        let left = deadline.saturating_sub((self.tools.now)());
        if left > 0 {
            return Step::Wait(Duration::from_nanos(left.unsigned_abs()));
        }
        self.handle(Input::Tick);
        Step::Busy
    }
}

impl Engine {
    pub(crate) fn new(tools: Tools, address: Address<Message>) -> Self {
        Self {
            tools,
            address,
            core: Core::new(),
            actions: Vec::new(),
            epoch: 0,
            demux: None,
            number: 0,
            video: None,
            audio: None,
            subtitles: None,
            sound: None,
            surface: None,
        }
    }

    /// Tells the core what happened, and does what it says.
    fn handle(&mut self, input: Input) {
        if let Input::Command(Command::Open { .. } | Command::Stop) = input {
            self.tools.frames.forget(self.epoch);
        }
        let at = (self.tools.now)();
        let reader = self.sound.as_mut().map(|sound| &mut sound.reader);
        let (heard, finished) = reader.map_or((None, false), |reader| {
            (reader.position(at), reader.is_finished(at))
        });
        let now = Now {
            at,
            heard,
            finished,
        };
        let mut actions = mem::take(&mut self.actions);
        self.core.handle(&now, input, &mut actions);
        for action in actions.drain(..) {
            self.perform(action);
        }
        self.actions = actions;
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Replace(playable) => self.replace(playable),
            Action::Go(go) => self.go(go),
            Action::Halt => {
                self.demux = None;
                send(self.video.as_ref(), VideoCommand::Detach);
                self.sound_thread(AudioCommand::Close);
                self.subtitle_thread(SubtitleCommand::Close);
            }
            Action::OpenOutput(device) => self.sound_thread(AudioCommand::Open(device)),
            Action::Suspend => self.sound_thread(AudioCommand::Suspend),
            Action::Resume => self.sound_thread(AudioCommand::Resume),
            Action::Speed(speed) => self.sound_thread(AudioCommand::Speed(speed)),
            Action::Run(running) => self.with_sound(|sound| sound.controls.set_paused(!running)),
            Action::Gain(gain) => self.with_sound(|sound| sound.controls.set_gain(gain)),
            Action::Delay(delay) => self.with_sound(|sound| sound.controls.set_delay(delay)),
            Action::Clock(Some(clock)) => self.tools.clock.set(Clock::System(clock)),
            Action::Clock(None) => self.with_sound(|sound| {
                self.tools.clock.set(Clock::Sound(sound.reader.clone()));
            }),
            Action::Tell(event) => (*lock(&self.tools.on_event))(event),
            Action::Subtitle(track) => self.subtitle_thread(SubtitleCommand::Select(track)),
            Action::SubtitleDelay(delay) => self.subtitle_thread(SubtitleCommand::Delay(delay)),
            Action::SubtitleStyle(style) => self.subtitle_thread(SubtitleCommand::Style(style)),
        }
    }

    fn sound_thread(&self, command: AudioCommand) {
        send(self.audio.as_ref(), command);
    }

    fn subtitle_thread(&self, command: SubtitleCommand) {
        send(self.subtitles.as_ref(), command);
    }

    /// Does something with the open device, if there is one.
    fn with_sound(&self, act: impl FnOnce(&Sound)) {
        if let Some(sound) = &self.sound {
            act(sound);
        }
    }

    /// Starts a new demux thread, and the others when they do not run. The old one ends by itself.
    fn replace(&mut self, playable: Arc<Playable>) {
        self.number += 1;
        if self.subtitles.is_none() {
            self.start_subtitles();
        }
        // Each demux thread has a store of its own: a hung one keeps only the old store.
        let store = Arc::new(SubtitleStore::new(STORE_LIMIT));
        store.set_wake(wake(self.subtitles.as_ref()));
        self.subtitle_thread(SubtitleCommand::Film {
            number: self.number,
            playable: playable.clone(),
            store: store.clone(),
        });
        let interrupt = Interrupt::new();
        let build = {
            let (opener, interrupt) = (self.tools.opener.clone(), interrupt.clone());
            let hardware = self.tools.hardware.clone();
            let tell = self.tell();
            move |_| {
                let limits = Limits::NORMAL;
                DemuxWorker::new(playable, opener, interrupt, limits, hardware, store, tell)
            }
        };
        let thread = Thread::Demux(self.number);
        self.demux = self.start(thread, interrupt, build);
        if self.video.is_none() {
            let build = {
                let (frames, now) = (self.tools.frames.clone(), self.tools.now.clone());
                let clock = LocalClock::new(self.tools.clock.clone());
                let staging_device = self.tools.staging_device.clone();
                let tell = self.tell();
                move |_| VideoWorker::new(frames, clock, now, staging_device, tell)
            };
            self.video = self.start(Thread::Video, Interrupt::new(), build);
            let wake = wake(self.video.as_ref());
            self.tools.frames.set_producer(wake);
        }
        if self.audio.is_none() {
            let build = {
                let (backend, origin) = (self.tools.backend.clone(), self.tools.origin);
                let address = self.address.clone();
                let tell = move |message| address.send(message);
                move |_| AudioWorker::new(Box::new(backend), origin, tell)
            };
            self.audio = self.start(Thread::Audio, Interrupt::new(), build);
        }
    }

    /// Starts the subtitle thread, which the pictures and the canvases coming back wake.
    fn start_subtitles(&mut self) {
        // Its reads and its mailbox share it, so a command ends a read.
        let interrupt = Interrupt::new();
        let build = {
            let (frames, canvases) = (self.tools.frames.clone(), self.tools.canvases.clone());
            let (opener, interrupt) = (self.tools.opener.clone(), interrupt.clone());
            let address = self.address.clone();
            let device = self.tools.staging_device.clone();
            let tell = move |note| address.send(Message::Subtitles(note));
            move |_| SubtitleWorker::new(frames, canvases, opener, interrupt, device, tell)
        };
        self.subtitles = self.start(Thread::Subtitles, interrupt, build);
        let wake = wake(self.subtitles.as_ref());
        self.tools.frames.set_follower(wake.clone());
        self.tools.canvases.set_wake(wake);
        if let Some(size) = self.surface {
            self.subtitle_thread(SubtitleCommand::Output(size));
        }
    }

    /// Starts a thread that tells its crash. One that cannot start tells that at once.
    fn start<W: Worker + 'static>(
        &self,
        thread: Thread,
        interrupt: Interrupt,
        build: impl FnOnce(Address<W::Command>) -> W + Send + 'static,
    ) -> Option<Handle<W::Command>> {
        let (address, alive) = (self.address.clone(), self.tools.alive.clone());
        let stages = self.tools.staging_device.is_some();
        let gpu_exit = track_gpu_thread(thread, stages, &self.tools.gpu_exit);
        let gone = move |crashed| {
            finish_gpu_thread(gpu_exit.as_ref());
            // The thread keeps it until here.
            let _alive = &alive;
            if crashed {
                address.send(Message::Crashed(thread));
            }
        };
        spawn(&*self.tools.threads, thread.name(), interrupt, build, gone).ok()
    }

    /// What the demux and video threads tell goes to the core.
    fn tell(&self) -> impl Fn(Input) + Send + 'static {
        let address = self.address.clone();
        move |input| address.send(Message::Input(input))
    }

    /// Sends the threads to a new place, with new queues, so nothing of the old one is left in them.
    fn go(&mut self, go: Go) {
        self.epoch = go.epoch;
        let demux = || wake(self.demux.as_ref());
        let video = Arc::new(PacketQueue::new(demux(), wake(self.video.as_ref())));
        let audio = Arc::new(PacketQueue::new(demux(), wake(self.audio.as_ref())));
        let feed = Feed {
            go,
            video: video.clone(),
            audio: audio.clone(),
        };
        send(self.demux.as_ref(), feed);
        let (epoch, to) = (go.epoch, go.to);
        let attach = VideoCommand::Attach {
            epoch,
            queue: video,
            from: go.exact.then_some(to),
        };
        let command = go.video.map_or(VideoCommand::Detach, |_| attach);
        send(self.video.as_ref(), command);
        let attach = AudioCommand::Attach {
            epoch,
            queue: audio,
            from: to,
        };
        self.sound_thread(go.audio.map_or(AudioCommand::Detach, |_| attach));
    }
}

/// Sends `command` to a thread, if there is one. Without it the film has ended with an error.
fn send<C>(thread: Option<&Handle<C>>, command: C) {
    if let Some(thread) = thread {
        thread.send(command);
    }
}

fn wake<C>(thread: Option<&Handle<C>>) -> Wake {
    thread.map(Handle::wake).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_threads_with_gpu_resources_are_tracked() {
        let exit = GpuExit::default();
        for (thread, stages) in [
            (Thread::Demux(1), true),
            (Thread::Audio, true),
            (Thread::Subtitles, false),
        ] {
            assert!(track_gpu_thread(thread, stages, &exit).is_none());
        }
        assert_eq!(exit.count(), 0);

        for (thread, stages) in [(Thread::Video, false), (Thread::Subtitles, true)] {
            let tracked = track_gpu_thread(thread, stages, &exit).expect("the thread is tracked");
            assert_eq!(exit.count(), 1);
            finish_gpu_thread(None);
            assert_eq!(exit.count(), 1);
            finish_gpu_thread(Some(&tracked));
            assert_eq!(exit.count(), 0);
        }
    }
}
