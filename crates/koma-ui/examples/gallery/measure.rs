//! Plays what an interface does most over the gallery and says how long its frames take
//! (docs/testing/performance.md). It drives the window by events of its own; leave the pointer outside.

use crate::bind::Bridge;
use crate::items;
use koma_ui::focus::Rect;
use koma_ui::input::Command;
use koma_ui::nav::{Route, Tab};
use koma_ui::shell::Anchor;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, RenderingState, SharedString, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::io::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long each part runs, and how long the window has to come to rest before it.
const PART: Duration = Duration::from_secs(4);
const REST: Duration = Duration::from_secs(1);
/// Milliseconds between two turns of the wheel.
const WHEEL: u64 = 8;

/// One frame: when it began, how long drawing it took, the processor time of the interface's thread until its end, and
/// whether something was still moving after it.
struct Frame {
    begin: Instant,
    drawing: Duration,
    busy: Duration,
    moving: bool,
    /// Whether it is the first after an action that creates something, which then moves.
    first: bool,
}

/// What a part does: its name, the tab it needs, how often it acts, and the action with its number. The action number is
/// even at the end, so what opens and closes something leaves it closed.
struct Part {
    name: &'static str,
    tab: Tab,
    every: Duration,
    /// The wheel turns all the time. The page then moves without an animation, and at the wheel's pace: a longer interval
    /// is not a missed refresh of the display.
    wheel: bool,
    /// Each action creates a page, sheet or menu.
    creates: bool,
    act: Box<dyn Fn(u32)>,
}

#[derive(Default)]
struct Record {
    frames: RefCell<Vec<Frame>>,
    begun: Cell<Option<Instant>>,
    /// The processor time of the thread when the part began.
    before: Cell<Duration>,
    /// Something was created since the last frame.
    created: Cell<bool>,
}

/// Starts the measurement; the window closes at its end.
pub fn start(window: &crate::ui::AppWindow, bridge: &Bridge) -> Result<(), slint::PlatformError> {
    let record = Rc::new(Record::default());
    let frames = record.clone();
    let weak = window.as_weak();
    window
        .window()
        .set_rendering_notifier(move |state, api| match state {
            RenderingState::RenderingSetup => crate::give_pictures(&weak, api),
            RenderingState::BeforeRendering => frames.begun.set(Some(Instant::now())),
            RenderingState::AfterRendering => {
                if let Some(begin) = frames.begun.take() {
                    frames.frames.borrow_mut().push(Frame {
                        begin,
                        drawing: begin.elapsed(),
                        first: frames.created.take(),
                        busy: thread_time(),
                        moving: weak
                            .upgrade()
                            .is_some_and(|window| window.window().has_active_animations()),
                    });
                }
            }
            _ => {}
        })
        .map_err(|error| slint::PlatformError::Other(error.to_string()))?;
    let mut parts = parts(window, bridge);
    parts.reverse();
    say(&format!(
        "{:<24} {:>6} {:>17} {:>17} {:>17} {:>6} {:>17} {:>4}",
        "ms, p50 / p99 / max",
        "frames",
        "interval",
        "drawing",
        "thread",
        "firsts",
        "thread, firsts",
        "late"
    ));
    next(bridge.clone(), record, Rc::new(RefCell::new(parts)));
    Ok(())
}

/// Lets the window rest, plays the last part of the list and goes on with the others.
fn next(bridge: Bridge, record: Rc<Record>, parts: Rc<RefCell<Vec<Part>>>) {
    let Some(part) = parts.borrow_mut().pop() else {
        // The event loop runs, so this cannot fail.
        let _ = slint::quit_event_loop();
        return;
    };
    bridge.update(|shell, now| shell.open_tab(part.tab, now));
    Timer::single_shot(REST, move || {
        record.frames.borrow_mut().clear();
        record.before.set(thread_time());
        let (name, wheel, creates) = (part.name, part.wheel, part.creates);
        let timer = Timer::default();
        let acts = record.clone();
        let count = Cell::new(0);
        let last = actions(part.every);
        timer.start(TimerMode::Repeated, part.every, move || {
            if count.get() < last {
                (part.act)(count.get());
                acts.created.set(creates);
                count.set(count.get() + 1);
            }
        });
        Timer::single_shot(PART, move || {
            drop(timer);
            report(name, wheel, &record);
            next(bridge, record, parts);
        });
    });
}

/// How often a part acts: one time less than fits, and an even number.
fn actions(every: Duration) -> u32 {
    let fits = u32::try_from(PART.as_millis() / every.as_millis()).unwrap_or(u32::MAX);
    fits.saturating_sub(1) / 2 * 2
}

fn parts(window: &crate::ui::AppWindow, bridge: &Bridge) -> Vec<Part> {
    let part = |name, tab, every, act: Box<dyn Fn(u32)>| Part {
        name,
        tab,
        every: Duration::from_millis(every),
        wheel: every == WHEEL,
        creates: every >= 100,
        act,
    };
    let still = PART.as_millis().try_into().unwrap_or(u64::MAX);
    // The wheel over the middle of the window, for a while in one direction and then back.
    let wheel = |sideways: bool| {
        let window = window.as_weak();
        Box::new(move |count: u32| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let size = window
                .window()
                .size()
                .to_logical(window.window().scale_factor());
            let delta = if count % 250 < 200 { -24.0 } else { 24.0 };
            let (delta_x, delta_y) = if sideways { (delta, 0.0) } else { (0.0, delta) };
            window
                .window()
                .dispatch_event(WindowEvent::PointerScrolled {
                    position: LogicalPosition::new(size.width / 2.0, size.height * 0.6),
                    delta_x,
                    delta_y,
                });
        }) as Box<dyn Fn(u32)>
    };
    // The thumb of the page's scroll bar, pulled down by a pixel at a time and back up.
    let bar = {
        let window = window.as_weak();
        let last = actions(Duration::from_millis(WHEEL)) - 1;
        Box::new(move |count: u32| {
            let Some(window) = window.upgrade() else {
                return;
            };
            let window = window.window();
            let size = window.size().to_logical(window.scale_factor());
            let way = u16::try_from(count.min(last - count)).unwrap_or(u16::MAX);
            // In the bar's area and, at first, on the thumb, which starts below the top bar.
            let position = LogicalPosition::new(size.width - 8.0, 80.0 + f32::from(way));
            let button = PointerEventButton::Left;
            window.dispatch_event(WindowEvent::PointerMoved { position });
            if count == 0 {
                window.dispatch_event(WindowEvent::PointerPressed { position, button });
            } else if count == last {
                window.dispatch_event(WindowEvent::PointerReleased { position, button });
                window.dispatch_event(WindowEvent::PointerExited);
            }
        }) as Box<dyn Fn(u32)>
    };
    let held = |key: Key| {
        let window = window.as_weak();
        let text = SharedString::from(key);
        Box::new(move |_| {
            if let Some(window) = window.upgrade() {
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                window
                    .window()
                    .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
            }
        }) as Box<dyn Fn(u32)>
    };
    let shell = |act: fn(&Bridge, u32)| {
        let bridge = bridge.clone();
        Box::new(move |count| act(&bridge, count)) as Box<dyn Fn(u32)>
    };
    vec![
        part("idle, home", Tab::Home, still, shell(|_, _| {})),
        part("shelf, wheel", Tab::Home, WHEEL, wheel(true)),
        part("push and pop", Tab::Home, 400, shell(push_and_pop)),
        part("tabs", Tab::Home, 400, shell(tabs)),
        part(
            "sheet",
            Tab::Home,
            400,
            shell(|bridge, count| sheet(bridge, count, "Plain sheet")),
        ),
        part(
            "glass sheet",
            Tab::Home,
            400,
            shell(|bridge, count| sheet(bridge, count, "Glass sheet")),
        ),
        part("menu", Tab::Home, 250, shell(menu)),
        part("grid, wheel", Tab::Films, WHEEL, wheel(false)),
        part("grid, bar dragged", Tab::Films, WHEEL, bar),
        part("grid, arrow held", Tab::Films, 33, held(Key::DownArrow)),
        part("grid, pushed page", Tab::Films, 400, shell(push_and_pop)),
        part("menu over grid", Tab::Films, 250, shell(menu)),
        part(
            "glass sheet over grid",
            Tab::Films,
            400,
            shell(|bridge, count| sheet(bridge, count, "Glass sheet")),
        ),
        part("idle, grid", Tab::Films, still, shell(|_, _| {})),
    ]
}

fn push_and_pop(bridge: &Bridge, count: u32) {
    bridge.update(|shell, now| {
        if count.is_multiple_of(2) {
            shell.open_page(Route::Film("A film".into()), now);
        } else {
            shell.command(Command::Back, now);
        }
    });
}

fn tabs(bridge: &Bridge, count: u32) {
    let tab = if count.is_multiple_of(2) {
        Tab::Films
    } else {
        Tab::Home
    };
    bridge.update(|shell, now| shell.open_tab(tab, now));
}

fn sheet(bridge: &Bridge, count: u32, name: &str) {
    bridge.update(|shell, now| {
        if count.is_multiple_of(2) {
            shell.open_sheet(name, now);
        } else {
            shell.command(Command::Back, now);
        }
    });
}

fn menu(bridge: &Bridge, count: u32) {
    let anchor = Anchor {
        rect: Rect {
            x: 600.0,
            y: 250.0,
            width: 48.0,
            height: 48.0,
        },
        at_right: false,
    };
    bridge.update(|shell, now| {
        if count.is_multiple_of(2) {
            shell.open_menu(items(), anchor, now);
        } else {
            shell.command(Command::Back, now);
        }
    });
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

/// Zero where the system does not say it.
#[cfg(not(target_os = "linux"))]
fn thread_time() -> Duration {
    Duration::ZERO
}

fn report(name: &str, wheel: bool, record: &Record) {
    let frames = record.frames.borrow();
    // The time to the next frame counts only while something moves: after that, none is due.
    let mut intervals: Vec<_> = frames
        .windows(2)
        .filter(|pair| wheel || pair[0].moving || pair[0].first)
        .map(|pair| pair[1].begin - pair[0].begin)
        .collect();
    // The processor time counts for every frame.
    let mut busy = Vec::new();
    let mut firsts = Vec::new();
    let mut before = record.before.get();
    for frame in frames.iter() {
        let time = frame.busy.saturating_sub(before);
        busy.push(time);
        if frame.first {
            firsts.push(time);
        }
        before = frame.busy;
    }
    let mut drawing: Vec<_> = frames.iter().map(|frame| frame.drawing).collect();
    for times in [&mut intervals, &mut busy, &mut firsts, &mut drawing] {
        times.sort_unstable();
    }
    let usual = share(&intervals, 50);
    let late = intervals
        .iter()
        .filter(|interval| **interval > usual.mul_f64(1.5))
        .count();
    let row = |times: &[Duration]| {
        let ms = |percent| share(times, percent).as_secs_f64() * 1000.0;
        format!("{:.2}/{:.2}/{:.2}", ms(50), ms(99), ms(100))
    };
    say(&format!(
        "{name:<24} {:>6} {:>17} {:>17} {:>17} {:>6} {:>17} {:>4}",
        frames.len(),
        row(&intervals),
        row(&drawing),
        row(&busy),
        firsts.len(),
        row(&firsts),
        if wheel {
            "-".to_owned()
        } else {
            late.to_string()
        },
    ));
}

/// The value that `percent` of the sorted times do not exceed.
fn share(times: &[Duration], percent: usize) -> Duration {
    let index = (times.len() * percent).div_ceil(100).saturating_sub(1);
    times.get(index).copied().unwrap_or_default()
}

fn say(line: &str) {
    // Nobody reads it when the pipe is closed.
    let _ = writeln!(std::io::stdout(), "{line}");
}
