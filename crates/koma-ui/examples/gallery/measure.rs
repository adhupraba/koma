//! Plays what an interface does most over the gallery and says how long its frames take
//! (docs/testing/performance.md). It drives the window by events of its own; leave the pointer outside.

use crate::bind::Bridge;
use crate::items;
use koma_ui::focus::Rect;
use koma_ui::input::Command;
use koma_ui::nav::{Route, Tab};
use koma_ui::shell::Anchor;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, RenderingState, SharedString, Timer, TimerMode};
use std::cell::{Cell, RefCell};
use std::io::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// How long each part runs, and how long the window has to come to rest before it.
const PART: Duration = Duration::from_secs(4);
const REST: Duration = Duration::from_secs(1);

/// One frame: when it began, how long drawing it took, the processor time of the interface's thread until its end, and
/// whether something was still moving after it.
struct Frame {
    begin: Instant,
    drawing: Duration,
    busy: Duration,
    moving: bool,
}

/// What a part does: its name, the tab it needs, how often it acts, and the action with its number. The action number is
/// even at the end, so what opens and closes something leaves it closed.
struct Part {
    name: &'static str,
    tab: Tab,
    every: Duration,
    /// Something moves all the time, also where Slint reports no animation, as while a page scrolls.
    steady: bool,
    act: Box<dyn Fn(u32)>,
}

#[derive(Default)]
struct Record {
    frames: RefCell<Vec<Frame>>,
    begun: Cell<Option<Instant>>,
}

/// Starts the measurement; the window closes at its end.
pub fn start(window: &crate::ui::AppWindow, bridge: &Bridge) -> Result<(), slint::PlatformError> {
    let record = Rc::new(Record::default());
    let frames = record.clone();
    let weak = window.as_weak();
    window
        .window()
        .set_rendering_notifier(move |state, _| match state {
            RenderingState::BeforeRendering => frames.begun.set(Some(Instant::now())),
            RenderingState::AfterRendering => {
                if let Some(begin) = frames.begun.take() {
                    frames.frames.borrow_mut().push(Frame {
                        begin,
                        drawing: begin.elapsed(),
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
        "{:<28} {:>6} {:>17} {:>17} {:>17} {:>6}",
        "ms, p50 / p99 / max", "frames", "interval", "drawing", "thread", "late"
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
        let (name, steady) = (part.name, part.steady);
        let timer = Timer::default();
        let count = Cell::new(0);
        // One action less than fits, and an even number.
        let fits = u32::try_from(PART.as_millis() / part.every.as_millis()).unwrap_or(u32::MAX);
        let last = fits.saturating_sub(1) / 2 * 2;
        timer.start(TimerMode::Repeated, part.every, move || {
            if count.get() < last {
                (part.act)(count.get());
                count.set(count.get() + 1);
            }
        });
        Timer::single_shot(PART, move || {
            drop(timer);
            report(name, steady, &record.frames.borrow());
            next(bridge, record, parts);
        });
    });
}

fn parts(window: &crate::ui::AppWindow, bridge: &Bridge) -> Vec<Part> {
    let part = |name, tab, every, act: Box<dyn Fn(u32)>| Part {
        name,
        tab,
        every: Duration::from_millis(every),
        steady: every < 100,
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
        part("shelf, wheel", Tab::Home, 8, wheel(true)),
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
        part("grid, wheel", Tab::Films, 8, wheel(false)),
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

/// The processor time that this thread has used, zero where the system does not say it.
fn thread_time() -> Duration {
    std::fs::read_to_string("/proc/thread-self/schedstat")
        .ok()
        .and_then(|text| text.split(' ').next()?.parse().ok())
        .map_or(Duration::ZERO, Duration::from_nanos)
}

fn report(name: &str, steady: bool, frames: &[Frame]) {
    // The time to the next frame counts only while something moves: after that, none is due.
    let pairs = || frames.windows(2).filter(|pair| steady || pair[0].moving);
    let mut intervals: Vec<_> = pairs().map(|pair| pair[1].begin - pair[0].begin).collect();
    let mut busy: Vec<_> = pairs()
        .map(|pair| pair[1].busy.saturating_sub(pair[0].busy))
        .collect();
    let mut drawing: Vec<_> = frames.iter().map(|frame| frame.drawing).collect();
    for times in [&mut intervals, &mut busy, &mut drawing] {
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
        "{name:<28} {:>6} {:>17} {:>17} {:>17} {late:>6}",
        frames.len(),
        row(&intervals),
        row(&drawing),
        row(&busy)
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
