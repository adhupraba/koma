//! The scenes, played through the callbacks that the interface uses, so that the application hears of every step.

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, bail, ensure};
use koma_app::observe::Observer;
use koma_ui::ui::{
    AppWindow, FilesBridge, PageBridge, PageKind, PagePlace, Place, TabName, TitleKindUi,
    TitlesBridge,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, Global as _, LogicalPosition, Model as _, Timer, TimerMode};

use crate::record::Record;
use crate::seed::TITLES;

/// How long each scene runs, the idle one, and how long the window has to come to rest before each.
const SCENE: Duration = Duration::from_secs(4);
const IDLE: Duration = Duration::from_secs(5);
const REST: Duration = Duration::from_secs(1);
/// Set to measure in a full-screen window, on the screen and in the mode that it has.
const FULL_SCREEN: &str = "KOMA_PERF_FULLSCREEN";
/// Between two turns of the wheel or moves of the pointer: every refresh of a display up to 240 Hz has something new.
const TURN: Duration = Duration::from_millis(2);
/// The wheel's speed in logical px a millisecond, a quarter of the gallery's step every 8 ms. The distance comes from the
/// time, not from the number of turns: a slow frame loses turns of the timer and would scroll less.
const WHEEL_SPEED: f32 = 3.0;
/// The wheel goes down for the first part of each cycle and back up for the rest, in milliseconds.
const DOWN_MS: f32 = 1600.0;
const CYCLE_MS: f32 = 2000.0;

/// The hooks that record, and the script once the window is wired. `data` is the folder of the databases.
pub fn observer(record: &Rc<Record>, data: PathBuf) -> Observer {
    let (before, after, ready) = (Rc::clone(record), Rc::clone(record), Rc::clone(record));
    let textures = Rc::clone(record);
    let started = SystemTime::now();
    Observer {
        before: Box::new(move |phase| before.before(phase)),
        after: Box::new(move |phase| after.after(phase)),
        textures: Box::new(move |change| textures.textures(change)),
        ready: Box::new(move |window, _, device| {
            let adapter = device.adapter_info();
            let gpu = format!("{} ({:?})", adapter.name, adapter.backend);
            ready.window(window, gpu.replace('\t', " "));
            if std::env::var_os(FULL_SCREEN).is_some() {
                window.window().set_fullscreen(true);
            }
            #[cfg(target_os = "linux")]
            watch_presentations(window, &ready);
            play(window, &ready, data, started);
        }),
    }
}

/// Asks when frames are shown, once winit has made its window. The scenes start much later.
#[cfg(target_os = "linux")]
fn watch_presentations(window: &AppWindow, record: &Rc<Record>) {
    use koma_platform::Presentations;
    use slint::winit_030::WinitWindowAccessor as _;

    let (window, record) = (window.as_weak(), Rc::clone(record));
    let spawned = slint::spawn_local(async move {
        let Some(window) = window.upgrade() else {
            return;
        };
        if let Ok(shown) = window.window().winit_window().await {
            record.presentations(Presentations::new(shown));
        }
    });
    // Without it the sample holds no presentation, and the table says "not measured", on Wayland too.
    drop(spawned);
}

/// Starts the script, which quits the event loop at its end.
fn play(window: &AppWindow, record: &Rc<Record>, data: PathBuf, started: SystemTime) {
    let window = window.as_weak();
    let record = Rc::clone(record);
    let played = Rc::clone(&record);
    let spawned = slint::spawn_local(async move {
        let outcome = match window.upgrade() {
            Some(window) => scenes(&window, &played, &data, started).await,
            None => Err(anyhow::anyhow!("the window is gone")),
        };
        played.finish(outcome);
        // The event loop runs, so this cannot fail.
        let _ = slint::quit_event_loop();
    });
    if let Err(error) = spawned {
        record.finish(Err(error).context("cannot start the script"));
    }
}

async fn scenes(
    window: &AppWindow,
    record: &Rc<Record>,
    data: &Path,
    started: SystemTime,
) -> anyhow::Result<()> {
    load(window, &|| record.quiet()).await?;
    unchanged(data, started)?;
    // A request that was not followed would give a table of the normal window.
    ensure!(
        std::env::var_os(FULL_SCREEN).is_none() || window.window().is_fullscreen(),
        "the window is not full screen"
    );

    let films = tab(window, TabName::Films, PageKind::Films).await?;
    let titles = TitlesBridge::get(window);
    let view = |node: &str| titles.invoke_chosen(films, TitleKindUi::Films, node.into());

    to_top(window).await;
    wheel(window, record, "grid-wheel").await;

    view("list-view");
    ensure!(!titles.get_films().grid, "the list did not open");
    to_top(window).await;
    wheel(window, record, "list-wheel").await;

    view("grid-view");
    to_top(window).await;
    arrow(window, record).await;

    to_top(window).await;
    bar(window, record).await;

    folder_push(window, record).await?;

    record.scene("tabs");
    for step in 0..8 {
        let next = if step % 2 == 0 {
            TabName::Films
        } else {
            TabName::Shows
        };
        PageBridge::get(window).invoke_open_tab(next);
        sleep(Duration::from_millis(500)).await;
    }
    record.rest();

    let films = tab(window, TabName::Films, PageKind::Films).await?;
    sleep(REST).await;
    record.scene("sort-menu");
    for step in 0..10 {
        if step % 2 == 0 {
            let size = logical(window);
            let button = Place {
                x: size.0 - 200.0,
                y: 100.0,
                width: 120.0,
                height: 40.0,
            };
            titles.invoke_open_sort(films, TitleKindUi::Films, button);
            sleep(Duration::from_millis(400)).await;
            ensure!(
                PageBridge::get(window).get_covered(),
                "the sort menu did not open"
            );
        } else {
            PageBridge::get(window).invoke_back();
            sleep(Duration::from_millis(400)).await;
            ensure!(
                !PageBridge::get(window).get_covered(),
                "the sort menu did not close"
            );
        }
    }
    record.rest();

    sleep(REST).await;
    record.scene("add-sheet");
    for step in 0..8 {
        if step % 2 == 0 {
            // Never a button of the sheet, which would open a dialog of the system.
            titles.invoke_chosen(films, TitleKindUi::Films, "add-files".into());
            sleep(Duration::from_millis(500)).await;
            ensure!(
                PageBridge::get(window).get_covered(),
                "the sheet did not open"
            );
        } else {
            PageBridge::get(window).invoke_back();
            sleep(Duration::from_millis(500)).await;
            ensure!(
                !PageBridge::get(window).get_covered(),
                "the sheet did not close"
            );
        }
    }
    record.rest();

    sleep(REST).await;
    record.scene("idle");
    sleep(IDLE).await;
    record.rest();

    ensure!(
        titles.get_films().total == i32::try_from(TITLES)?,
        "the library changed during the scenes"
    );
    // For the answers about the last frames.
    sleep(REST).await;
    Ok(())
}

/// Waits for the films of the seeded library and for the first scan and its effects to be over.
pub async fn load(window: &AppWindow, quiet: &dyn Fn() -> Duration) -> anyhow::Result<()> {
    let begun = Instant::now();
    let limit = Duration::from_secs(70);
    let waiting = || -> anyhow::Result<()> {
        ensure!(
            begun.elapsed() < limit,
            "the window did not come to rest with the library"
        );
        Ok(())
    };
    while PageBridge::get(window).get_splash() {
        waiting()?;
        sleep(Duration::from_millis(100)).await;
    }
    PageBridge::get(window).invoke_open_tab(TabName::Films);
    let total = i32::try_from(TITLES)?;
    while TitlesBridge::get(window).get_films().total != total || quiet() < Duration::from_secs(2) {
        waiting()?;
        sleep(Duration::from_millis(100)).await;
    }
    // The files and pictures of the seed are still being written to the disk.
    sleep(Duration::from_secs(10)).await;
    Ok(())
}

/// Fails unless the first scan has run and found the library as it was seeded, with no work left.
fn unchanged(data: &Path, started: SystemTime) -> anyhow::Result<()> {
    let library = rusqlite::Connection::open_with_flags(
        data.join("library.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let sql = "SELECT (SELECT count(*) FROM jobs), (SELECT count(*) FROM items), (SELECT count(*) FROM files),
        (SELECT count(*) FROM files WHERE gone IS NOT NULL), (SELECT ifnull(max(started), 0) FROM listings)";
    let (jobs, items, files, gone, listed): (i64, i64, i64, i64, i64) =
        library.query_row(sql, [], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?;
    let since = i64::try_from(started.duration_since(UNIX_EPOCH)?.as_millis())?;
    ensure!(listed >= since, "the first scan has not ended");
    // A film is an item, a show is one and its episode another.
    let titles = i64::try_from(TITLES)?;
    ensure!(
        (jobs, items, files, gone) == (0, 3 * titles, 2 * titles, 0),
        "the first scan changed the library: {jobs} jobs, {items} items, {files} files, {gone} gone"
    );
    Ok(())
}

/// Opens a tab and gives the scope of its page.
pub async fn tab(window: &AppWindow, tab: TabName, kind: PageKind) -> anyhow::Result<i32> {
    PageBridge::get(window).invoke_open_tab(tab);
    sleep(REST).await;
    current(window, kind)
}

/// The scope of the page that is shown.
pub fn current(window: &AppWindow, kind: PageKind) -> anyhow::Result<i32> {
    let pages = PageBridge::get(window).get_pages();
    let Some(page) = pages
        .iter()
        .find(|page| page.visible && page.kind == kind && page.place == PagePlace::Here)
    else {
        bail!("the {kind:?} page is not shown");
    };
    Ok(page.scope)
}

pub fn logical(window: &AppWindow) -> (f32, f32) {
    let window = window.window();
    let size = window.size().to_logical(window.scale_factor());
    (size.width, size.height)
}

/// Turns the wheel over the middle of the window.
pub fn turn(window: &AppWindow, delta_y: f32) {
    let (width, height) = logical(window);
    window
        .window()
        .dispatch_event(WindowEvent::PointerScrolled {
            position: LogicalPosition::new(width / 2.0, height * 0.6),
            delta_x: 0.0,
            delta_y,
        });
}

/// Scrolls the page back to its start and lets it rest.
async fn to_top(window: &AppWindow) {
    sleep(REST).await;
    turn(window, 1.0e7);
    window.window().dispatch_event(WindowEvent::PointerExited);
    sleep(REST).await;
}

/// Calls `act` with the time since the start, each `every`, for the length of a scene.
async fn repeat(every: Duration, mut act: impl FnMut(Duration) + 'static) {
    let timer = Timer::default();
    let begun = Instant::now();
    timer.start(TimerMode::Repeated, every, move || act(begun.elapsed()));
    sleep(SCENE).await;
}

/// How far down the wheel has brought the page `time` after the start of a scene, in logical px.
fn travelled(time: Duration) -> f32 {
    let time = time.as_secs_f32() * 1000.0;
    let (cycles, part) = ((time / CYCLE_MS).floor(), time % CYCLE_MS);
    let gained = cycles * (2.0 * DOWN_MS - CYCLE_MS);
    WHEEL_SPEED * (gained + part.min(DOWN_MS) - (part - DOWN_MS).max(0.0))
}

/// The wheel down for a while, then back up, and so on.
async fn wheel(window: &AppWindow, record: &Record, name: &'static str) {
    record.scene(name);
    record.drive();
    let weak = window.as_weak();
    let mut turned = 0.0;
    repeat(TURN, move |time| {
        if let Some(window) = weak.upgrade() {
            let way = travelled(time);
            turn(&window, turned - way);
            turned = way;
        }
    })
    .await;
    record.rest();
    window.window().dispatch_event(WindowEvent::PointerExited);
}

/// The Down key held.
async fn arrow(window: &AppWindow, record: &Record) {
    let text = slint::SharedString::from(Key::DownArrow);
    record.scene("grid-arrow");
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    let (weak, held) = (window.as_weak(), text.clone());
    repeat(Duration::from_millis(33), move |_| {
        if let Some(window) = weak.upgrade() {
            let text = held.clone();
            window
                .window()
                .dispatch_event(WindowEvent::KeyPressRepeated { text });
        }
    })
    .await;
    record.rest();
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

/// The thumb of the scroll bar pulled down and back up, as the gallery does: a pixel in 8 ms.
async fn bar(window: &AppWindow, record: &Record) {
    // In the bar's area and on the thumb, which starts below the top bar.
    let at =
        |window: &AppWindow, way: f32| LogicalPosition::new(logical(window).0 - 8.0, 80.0 + way);
    let button = PointerEventButton::Left;
    let position = at(window, 0.0);
    record.scene("grid-bar");
    record.drive();
    window
        .window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    window
        .window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    let weak = window.as_weak();
    repeat(TURN, move |time| {
        if let Some(window) = weak.upgrade() {
            let half = SCENE.as_secs_f32() / 2.0;
            let from_end = (half - (time.as_secs_f32() - half).abs()).max(0.0);
            let position = at(&window, from_end * 125.0);
            window
                .window()
                .dispatch_event(WindowEvent::PointerMoved { position });
        }
    })
    .await;
    record.rest();
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    window.window().dispatch_event(WindowEvent::PointerExited);
}

/// The folder `Films` pushed over the root of the source and taken away again.
async fn folder_push(window: &AppWindow, record: &Record) -> anyhow::Result<()> {
    let files = tab(window, TabName::Files, PageKind::Files).await?;
    let bridge = FilesBridge::get(window);
    // The only source, and of its folders `Films` comes first.
    bridge.invoke_chosen(files, "sources/0".into());
    sleep(REST).await;
    sleep(REST).await;
    let root = current(window, PageKind::Folder)?;
    record.scene("folder-push");
    for step in 0..8 {
        if step % 2 == 0 {
            bridge.invoke_chosen(root, "folders/0".into());
            sleep(Duration::from_millis(500)).await;
            ensure!(
                current(window, PageKind::Folder)? != root,
                "the folder did not open"
            );
        } else {
            PageBridge::get(window).invoke_back();
            sleep(Duration::from_millis(500)).await;
        }
    }
    record.rest();
    PageBridge::get(window).invoke_back();
    Ok(())
}

/// A wait on the event loop.
pub struct Sleep(Rc<RefCell<(bool, Option<Waker>)>>);

pub fn sleep(time: Duration) -> Sleep {
    let state = Rc::new(RefCell::new((false, None::<Waker>)));
    let done = Rc::clone(&state);
    Timer::single_shot(time, move || {
        let waker = {
            let mut done = done.borrow_mut();
            done.0 = true;
            done.1.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    });
    Sleep(state)
}

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let mut state = self.0.borrow_mut();
        if state.0 {
            return Poll::Ready(());
        }
        state.1 = Some(context.waker().clone());
        Poll::Pending
    }
}
