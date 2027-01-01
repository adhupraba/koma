//! `--check <log file>`: pictures are freed while a page is covered and the window changes its scale (V-124, V-139, and
//! the teardown of V-140). Run it with Vulkan's validation layer, which writes its own log. Every step and every change
//! of a texture is written as it happens, so that an abort leaves the log.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write as _;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, ensure};
use koma_app::notifier::RenderPhase;
use koma_app::observe::{Observer, TextureChange};
use koma_render::wgpu;
use koma_ui::ui::{
    AppWindow, FilesBridge, PageBridge, PageKind, Place, TabName, TitleKindUi, TitlesBridge,
};
use slint::platform::WindowEvent;
use slint::{ComponentHandle as _, Global as _, LogicalSize};

use crate::script::{current, load, logical, sleep, tab, turn};

/// The artwork service's cache holds 256 MiB; twice as much at the new size pushes everything older out.
const FLOOD: u64 = 2 * 256 * 1024 * 1024;
/// A scroll turns round after this long, as it reaches an end of the page when pictures load slowly.
const ONE_WAY: Duration = Duration::from_secs(90);
/// The scale that the window changes to, and the one if it has that already.
const SCALE: f32 = 1.5;
const OTHER_SCALE: f32 = 1.25;

#[derive(Default)]
struct Counts {
    /// Textures shown and let go of, by width.
    widths: BTreeMap<u32, (u64, u64)>,
}

impl Counts {
    fn total(&self, of: impl Fn(u32) -> bool) -> (u64, u64) {
        self.widths
            .iter()
            .filter(|&(&width, _)| of(width))
            .fold((0, 0), |sum, (_, &(shown, retired))| {
                (sum.0 + shown, sum.1 + retired)
            })
    }
}

/// The log of one check.
pub struct Log {
    start: Instant,
    file: RefCell<File>,
    counts: RefCell<Counts>,
    drawn: RefCell<Instant>,
    /// How the check ended.
    outcome: RefCell<Option<anyhow::Result<()>>>,
}

impl Log {
    pub fn create(path: &Path) -> anyhow::Result<Rc<Self>> {
        let file = File::create(path).context("cannot create the log of the check")?;
        Ok(Rc::new(Self {
            start: Instant::now(),
            file: RefCell::new(file),
            counts: RefCell::default(),
            drawn: RefCell::new(Instant::now()),
            outcome: RefCell::new(None),
        }))
    }

    fn line(&self, text: &str) {
        let ms = self.start.elapsed().as_millis();
        // A line that cannot be written is missed when the log is read.
        let _ = writeln!(self.file.borrow_mut(), "{ms} {text}");
    }

    /// A line that whoever runs the check sees too.
    fn step(&self, text: &str) {
        self.line(text);
        crate::say(&format!("check: {text}"));
    }

    fn texture(&self, change: TextureChange) {
        let mut counts = self.counts.borrow_mut();
        match change {
            TextureChange::Shown { width } => {
                counts.widths.entry(width).or_default().0 += 1;
                self.line(&format!("shown {width}"));
            }
            TextureChange::Retired { width } => {
                counts.widths.entry(width).or_default().1 += 1;
                self.line(&format!("retired {width}"));
            }
        }
    }

    fn memory(&self, device: &wgpu::Device) {
        match device.generate_allocator_report() {
            Some(report) => self.step(&format!(
                "allocator: {} allocations, {} bytes used, {} bytes reserved",
                report.allocations.len(),
                report.total_allocated_bytes,
                report.total_reserved_bytes
            )),
            None => self.step("allocator: no report from this device"),
        }
    }

    /// How the check ended.
    pub fn outcome(&self) -> anyhow::Result<()> {
        self.outcome
            .borrow_mut()
            .take()
            .unwrap_or_else(|| Err(anyhow!("the window closed before the end")))
    }
}

/// The hooks that log, and the check once the window is wired.
pub fn observer(log: &Rc<Log>) -> Observer {
    let (before, after, textures, ready) = (
        Rc::clone(log),
        Rc::clone(log),
        Rc::clone(log),
        Rc::clone(log),
    );
    Observer {
        before: Box::new(move |phase| {
            if phase == RenderPhase::BeforeRendering {
                *before.drawn.borrow_mut() = Instant::now();
            }
        }),
        after: Box::new(move |phase| {
            if phase == RenderPhase::Teardown {
                after.step("teardown");
            }
        }),
        textures: Box::new(move |change| textures.texture(change)),
        ready: Box::new(move |window, _, device| {
            let adapter = device.adapter_info();
            ready.step(&format!("gpu: {} ({:?})", adapter.name, adapter.backend));
            play(window, &ready, device.clone());
        }),
    }
}

fn play(window: &AppWindow, log: &Rc<Log>, device: wgpu::Device) {
    let weak = window.as_weak();
    let played = Rc::clone(log);
    let spawned = slint::spawn_local(async move {
        let outcome = match weak.upgrade() {
            Some(window) => steps(&window, &played, &device).await,
            None => Err(anyhow!("the window is gone")),
        };
        match &outcome {
            Ok(()) => played.step("result: passed"),
            Err(error) => played.step(&format!("result: failed: {error:#}")),
        }
        *played.outcome.borrow_mut() = Some(outcome);
        // The normal way out, as the close button takes it.
        match weak.upgrade() {
            Some(window) => {
                played.step("close requested");
                window.window().dispatch_event(WindowEvent::CloseRequested);
            }
            None => {
                let _ = slint::quit_event_loop();
            }
        }
    });
    if let Err(error) = spawned {
        log.step(&format!("result: cannot start the check: {error}"));
        let _ = slint::quit_event_loop();
    }
}

/// Turns the wheel by `step` logical px every 16 ms, down and after a while up again, until `done` or for `limit`.
async fn scroll(window: &AppWindow, step: f32, limit: Duration, done: impl Fn() -> bool) {
    let begun = Instant::now();
    while begun.elapsed() < limit && !done() {
        let down = (begun.elapsed().as_secs() / ONE_WAY.as_secs()).is_multiple_of(2);
        turn(window, if down { -step } else { step });
        sleep(Duration::from_millis(16)).await;
    }
    window.window().dispatch_event(WindowEvent::PointerExited);
    sleep(Duration::from_secs(1)).await;
}

/// Gives the window another scale, as a move to another screen does.
fn rescale(window: &AppWindow, scale_factor: f32) {
    let physical = window.window().size();
    window
        .window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
    let size: LogicalSize = physical.to_logical(scale_factor);
    window
        .window()
        .dispatch_event(WindowEvent::Resized { size });
}

async fn steps(window: &AppWindow, log: &Log, device: &wgpu::Device) -> anyhow::Result<()> {
    load(window, &|| log.drawn.borrow().elapsed()).await?;
    let first_scale = window.window().scale_factor();
    let (width, height) = logical(window);
    log.step(&format!(
        "window {width:.0} x {height:.0} logical at scale {first_scale:.2}"
    ));

    let files = tab(window, TabName::Files, PageKind::Files).await?;
    let bridge = FilesBridge::get(window);
    bridge.invoke_chosen(files, "sources/0".into());
    sleep(Duration::from_secs(2)).await;
    let root = current(window, PageKind::Folder)?;
    log.step("opened the root of the source; scrolling its films by");
    scroll(window, 150.0, Duration::from_secs(4), || false).await;
    bridge.invoke_chosen(root, "folders/0".into());
    sleep(Duration::from_secs(2)).await;
    ensure!(
        current(window, PageKind::Folder)? != root,
        "the folder did not open"
    );
    log.step("opened Films over it");

    // Every width seen so far is of the first scale.
    let old: Vec<u32> = log.counts.borrow().widths.keys().copied().collect();
    ensure!(
        !old.is_empty(),
        "no picture was shown before the change of scale"
    );
    let of_old = |width| old.contains(&width);
    let (shown, retired) = log.counts.borrow().total(of_old);
    log.step(&format!(
        "widths at the first scale {old:?}: {shown} textures shown, {retired} retired"
    ));
    log.memory(device);
    let scale = if (first_scale - SCALE).abs() < 0.01 {
        OTHER_SCALE
    } else {
        SCALE
    };
    rescale(window, scale);
    sleep(Duration::from_secs(2)).await;
    log.step(&format!("scale changed to {scale:.2}; scrolling Films"));
    // A poster is two wide and three high, four bytes a pixel.
    let flooded = || {
        let counts = log.counts.borrow();
        let bytes: u64 = counts
            .widths
            .iter()
            .filter(|&(width, _)| !old.contains(width))
            .map(|(&width, &(shown, _))| shown * u64::from(width) * u64::from(width * 3 / 2) * 4)
            .sum();
        bytes >= FLOOD
    };
    scroll(window, 60.0, Duration::from_mins(8), &flooded).await;
    ensure!(flooded(), "too few pictures were shown at the new scale");
    sleep(Duration::from_secs(2)).await;
    let (new_shown, new_retired) = log.counts.borrow().total(|width| !old.contains(&width));
    let (shown, retired) = log.counts.borrow().total(of_old);
    log.step(&format!(
        "at the new scale: {new_shown} shown, {new_retired} retired; of the first scale: {shown} shown, {retired} retired"
    ));
    log.memory(device);
    // Only then were the covered page's textures among the freed ones.
    ensure!(
        retired == shown,
        "not every texture of the first scale was retired before going back"
    );

    PageBridge::get(window).invoke_back();
    sleep(Duration::from_secs(2)).await;
    ensure!(
        current(window, PageKind::Folder)? == root,
        "the covered page did not come back"
    );
    log.step("went back to the root of the source; scrolling it");
    let (before_back, _) = log.counts.borrow().total(|width| !old.contains(&width));
    scroll(window, 150.0, Duration::from_secs(4), || false).await;
    turn(window, 1.0e7);
    sleep(Duration::from_secs(2)).await;
    let (after_back, _) = log.counts.borrow().total(|width| !old.contains(&width));
    log.step(&format!(
        "{} textures shown on the uncovered page",
        after_back - before_back
    ));
    ensure!(
        after_back > before_back,
        "the uncovered page showed no picture"
    );

    rescale(window, first_scale);
    sleep(Duration::from_secs(3)).await;
    let (back_shown, _) = log.counts.borrow().total(of_old);
    log.step(&format!(
        "first scale again: {} textures shown at its widths",
        back_shown - shown
    ));

    covers(window, log).await?;
    let (shown, retired) = log.counts.borrow().total(|_| true);
    log.step(&format!(
        "in all: {shown} textures shown, {retired} retired"
    ));
    log.memory(device);
    Ok(())
}

/// Opens and closes the sort menu, the main menu and a sheet.
async fn covers(window: &AppWindow, log: &Log) -> anyhow::Result<()> {
    let films = tab(window, TabName::Films, PageKind::Films).await?;
    let titles = TitlesBridge::get(window);
    let button = Place {
        x: logical(window).0 - 200.0,
        y: 100.0,
        width: 120.0,
        height: 40.0,
    };
    for name in ["sort menu", "main menu", "sheet"] {
        match name {
            "sort menu" => titles.invoke_open_sort(films, TitleKindUi::Films, button.clone()),
            "main menu" => PageBridge::get(window).invoke_open_menu(button.clone()),
            // Never a button of the sheet, which would open a dialog of the system.
            _ => titles.invoke_chosen(films, TitleKindUi::Films, "add-files".into()),
        }
        sleep(Duration::from_secs(1)).await;
        ensure!(
            PageBridge::get(window).get_covered(),
            "the {name} did not open"
        );
        PageBridge::get(window).invoke_back();
        sleep(Duration::from_secs(1)).await;
        ensure!(
            !PageBridge::get(window).get_covered(),
            "the {name} did not close"
        );
        log.step(&format!("opened and closed the {name}"));
    }
    Ok(())
}
