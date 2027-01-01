//! What each frame of a scene took and when it was shown. Nothing of a frame is written or computed until the end.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow};
use koma_app::notifier::RenderPhase;
use koma_app::observe::TextureChange;
use koma_ui::ui::AppWindow;
use slint::ComponentHandle as _;

/// Frames of a scene that are reserved before it, so that recording does not allocate in a frame: more than 5 s draw at
/// 240 Hz.
const RESERVED: usize = 2048;

/// The scenes that must have shown a picture: with placeholders only, their frames are faster than real ones.
const PICTURED: [&str; 4] = ["grid-wheel", "list-wheel", "grid-arrow", "grid-bar"];

struct Frame {
    begin: Duration,
    drawing: Duration,
    thread: Duration,
    pictures: Duration,
    moving: bool,
}

/// The answer about one frame: when it was shown and the refresh time then, or `None` for a discarded one.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // only Linux tells when frames are shown
struct Answer {
    frame: usize,
    shown: Option<(u64, u64)>,
}

struct Scene {
    name: &'static str,
    frames: Vec<Frame>,
    answers: Vec<Answer>,
    /// The textures that were handed to Slint during the scene.
    textures: u64,
}

struct State {
    window: slint::Weak<AppWindow>,
    gpu: String,
    /// The window's size in physical pixels and its scale, as they were at the end of the script.
    size: (u32, u32, f32),
    scenes: Vec<Scene>,
    /// The textures that were handed to Slint before the first scene.
    loaded: u64,
    /// Whether frames belong to the last scene; between scenes they are not written.
    recording: bool,
    /// Whether the script keeps something moving, beside the animations.
    driving: bool,
    /// When the drawing of the current frame and of its pictures began.
    begin: Instant,
    mark: Instant,
    pictures: Duration,
    /// The processor time of the thread at the end of the frame before.
    busy: Duration,
    /// When the last frame ended, in a scene or not.
    drawn: Instant,
    memory_kib: u64,
    /// How the script ended.
    outcome: Option<anyhow::Result<()>>,
}

/// The record of one run, filled by the hooks of the renderer and the script.
pub struct Record {
    start: Instant,
    state: RefCell<State>,
    #[cfg(target_os = "linux")]
    presentations: RefCell<Option<koma_platform::Presentations>>,
}

impl Record {
    pub fn new() -> Rc<Self> {
        let now = Instant::now();
        Rc::new(Self {
            start: now,
            state: RefCell::new(State {
                window: slint::Weak::default(),
                gpu: String::new(),
                size: (0, 0, 0.0),
                scenes: Vec::new(),
                loaded: 0,
                recording: false,
                driving: false,
                begin: now,
                mark: now,
                pictures: Duration::ZERO,
                busy: Duration::ZERO,
                drawn: now,
                memory_kib: 0,
                outcome: None,
            }),
            #[cfg(target_os = "linux")]
            presentations: RefCell::new(None),
        })
    }

    /// Takes the window that is measured and the name of its adapter.
    pub fn window(&self, window: &AppWindow, gpu: String) {
        let mut state = self.state.borrow_mut();
        state.window = window.as_weak();
        state.gpu = gpu;
    }

    #[cfg(target_os = "linux")]
    pub fn presentations(&self, presentations: Option<koma_platform::Presentations>) {
        *self.presentations.borrow_mut() = presentations;
    }

    /// Counts the pictures that reach the window, by scene.
    pub fn textures(&self, change: TextureChange) {
        if !matches!(change, TextureChange::Shown { .. }) {
            return;
        }
        let mut state = self.state.borrow_mut();
        if state.scenes.is_empty() {
            state.loaded += 1;
        } else if state.recording
            && let Some(scene) = state.scenes.last_mut()
        {
            scene.textures += 1;
        }
    }

    /// The hook before the pictures.
    pub fn before(&self, phase: RenderPhase) {
        match phase {
            RenderPhase::BeforeRendering => {
                self.take_answers();
                let mut state = self.state.borrow_mut();
                state.begin = Instant::now();
                state.mark = Instant::now();
            }
            // Called after the other hooks: the window is about to go.
            #[cfg(target_os = "linux")]
            RenderPhase::Teardown => drop(self.presentations.borrow_mut().take()),
            _ => {}
        }
    }

    /// The hook after the pictures.
    pub fn after(&self, phase: RenderPhase) {
        match phase {
            RenderPhase::BeforeRendering => {
                let mut state = self.state.borrow_mut();
                state.pictures = state.mark.elapsed();
            }
            RenderPhase::AfterRendering => self.frame(),
            _ => {}
        }
    }

    /// Notes the frame that was drawn and asks when it is shown, before Slint presents it.
    fn frame(&self) {
        let busy = thread_time();
        let mut state = self.state.borrow_mut();
        state.drawn = Instant::now();
        if !state.recording {
            return;
        }
        let moving = state.driving
            || state
                .window
                .upgrade()
                .is_some_and(|window| window.window().has_active_animations());
        let frame = Frame {
            begin: state.begin.saturating_duration_since(self.start),
            drawing: state.begin.elapsed(),
            thread: busy.saturating_sub(state.busy),
            pictures: state.pictures,
            moving,
        };
        let number = state.scenes.len();
        let Some(scene) = state.scenes.last_mut() else {
            return;
        };
        let id = ((number as u64 - 1) << 32) | scene.frames.len() as u64;
        scene.frames.push(frame);
        #[cfg(target_os = "linux")]
        if let Some(presentations) = self.presentations.borrow().as_ref() {
            presentations.request(id);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = id;
        state.busy = thread_time();
    }

    /// Files the answers that have arrived under the frames they are about.
    #[cfg(target_os = "linux")]
    fn take_answers(&self) {
        use koma_platform::Presented;

        let Some(answers) = self
            .presentations
            .borrow_mut()
            .as_mut()
            .map(koma_platform::Presentations::take)
        else {
            return;
        };
        let mut state = self.state.borrow_mut();
        for answer in answers {
            let (id, shown) = match answer {
                Presented::Shown {
                    frame,
                    time_ns,
                    refresh_ns,
                } => (frame, Some((time_ns, refresh_ns))),
                Presented::Discarded { frame } => (frame, None),
            };
            let scene = usize::try_from(id >> 32).unwrap_or(usize::MAX);
            let frame = usize::try_from(id & u64::from(u32::MAX)).unwrap_or(usize::MAX);
            if let Some(scene) = state.scenes.get_mut(scene) {
                scene.answers.push(Answer { frame, shown });
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[allow(clippy::unused_self)] // there is nothing to ask on this system
    fn take_answers(&self) {}

    /// Frames from now on belong to the scene `name`.
    pub fn scene(&self, name: &'static str) {
        let mut state = self.state.borrow_mut();
        state.scenes.push(Scene {
            name,
            frames: Vec::with_capacity(RESERVED),
            answers: Vec::with_capacity(RESERVED),
            textures: 0,
        });
        state.recording = true;
        state.busy = thread_time();
    }

    /// Ends the scene: frames are not written until the next one. Late answers still reach their frames.
    pub fn rest(&self) {
        self.take_answers();
        let mut state = self.state.borrow_mut();
        state.recording = false;
        state.driving = false;
        state.memory_kib = state.memory_kib.max(resident_kib());
    }

    /// The script keeps something moving from now until the scene ends.
    pub fn drive(&self) {
        self.state.borrow_mut().driving = true;
    }

    /// How long nothing has been drawn.
    pub fn quiet(&self) -> Duration {
        self.state.borrow().drawn.elapsed()
    }

    /// The script has ended, well or not.
    pub fn finish(&self, outcome: anyhow::Result<()>) {
        self.rest();
        #[cfg(target_os = "linux")]
        drop(self.presentations.borrow_mut().take());
        let mut state = self.state.borrow_mut();
        // Read now: the window is gone when the sample is written.
        if let Some(window) = state.window.upgrade() {
            let window = window.window();
            state.size = (
                window.size().width,
                window.size().height,
                window.scale_factor(),
            );
        }
        state.outcome = Some(outcome);
    }

    /// Writes the sample of a run whose script ended well.
    pub fn write(&self, to: &Path) -> anyhow::Result<()> {
        let mut state = self.state.borrow_mut();
        state
            .outcome
            .take()
            .unwrap_or_else(|| Err(anyhow!("the window closed before the end")))?;
        let (width, height, scale) = state.size;
        let mut text = format!(
            "koma-perf\t1\ngpu\t{}\nwindow\t{width}\t{height}\t{scale:.2}\n",
            state.gpu
        );
        crate::say(&format!(
            "perf: {} textures shown before the first scene",
            state.loaded
        ));
        let mut blank = (state.loaded == 0).then(|| "before the first scene".to_owned());
        for scene in &state.scenes {
            if scene.textures == 0 && PICTURED.contains(&scene.name) {
                blank = blank.or_else(|| Some(format!("in {}", scene.name)));
            }
            let _ = writeln!(text, "scene\t{}", scene.name);
            for frame in &scene.frames {
                let _ = writeln!(
                    text,
                    "frame\t{}\t{}\t{}\t{}\t{}",
                    frame.begin.as_micros(),
                    frame.drawing.as_micros(),
                    frame.thread.as_micros(),
                    frame.pictures.as_micros(),
                    u8::from(frame.moving)
                );
            }
            for answer in &scene.answers {
                let _ = match answer.shown {
                    Some((time, refresh)) => {
                        writeln!(text, "present\t{}\t{time}\t{refresh}", answer.frame)
                    }
                    None => writeln!(text, "discard\t{}", answer.frame),
                };
            }
            let discarded = scene.answers.iter().filter(|a| a.shown.is_none()).count();
            crate::say(&format!(
                "perf: {}: {} frames, {} shown, {discarded} discarded, {} textures shown",
                scene.name,
                scene.frames.len(),
                scene.answers.len() - discarded,
                scene.textures
            ));
        }
        if let Some(blank) = blank {
            return Err(anyhow!("no picture was shown {blank}"));
        }
        let _ = writeln!(text, "memory\t{}\nend", state.memory_kib);
        std::fs::write(to, text).context("cannot write the sample")
    }
}

/// The processor time that this thread has used.
#[cfg(target_os = "linux")]
fn thread_time() -> Duration {
    // Not `/proc/thread-self/schedstat`: it is brought up to date only at the scheduler's tick, each millisecond.
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(
        u64::try_from(time.tv_sec).unwrap_or(0),
        u32::try_from(time.tv_nsec).unwrap_or(0),
    )
}

/// Zero where the system does not say it; `cargo xtask perf` runs on Linux only.
#[cfg(not(target_os = "linux"))]
fn thread_time() -> Duration {
    Duration::ZERO
}

/// The resident memory of the program, zero where the system does not say it.
pub fn resident_kib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            let line = status
                .lines()
                .find_map(|line| line.strip_prefix("VmRSS:"))?;
            line.split_whitespace().next()?.parse().ok()
        })
        .unwrap_or(0)
}
