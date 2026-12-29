use std::cell::Cell;
use std::io::{self, Cursor, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, Once, OnceLock, Weak};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use image::{ImageBuffer, ImageFormat, Rgba};
use koma_artwork::{PictureId, SizeBucket};
use koma_core::ItemId;
use tempfile::TempDir;

use super::*;
use crate::logging::{self, LogThread};

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = ImageBuffer::from_pixel(width, height, Rgba([200u8, 10, 20, 255]));
    let mut out = Cursor::new(Vec::new());
    picture.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

/// The time at which the pictures of a test are stored.
fn stored_at() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_000_000_000)
}

struct Store {
    dir: TempDir,
    cache: DiskCache,
}

impl Store {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::open(dir.path(), 1024 * 1024).unwrap();
        Self { dir, cache }
    }

    /// Stores the bytes for an hour and gives the picture of them in a list row.
    fn put(&self, bytes: &[u8]) -> Wanted {
        let name = self
            .cache
            .put_content(bytes, Duration::from_hours(1), stored_at())
            .unwrap();
        row(&name)
    }

    /// When the file was last written or read, which the store sets at each read.
    fn used(&self, wanted: &Wanted) -> SystemTime {
        let file = self.dir.path().join(format!("{}.cache", wanted.id.key()));
        std::fs::metadata(file).unwrap().modified().unwrap()
    }
}

/// A poster of a list row, 48 x 72 px.
fn row(key: &str) -> Wanted {
    Wanted {
        id: PictureId::new(key.into(), SizeBucket::Row, 1.0),
        item: ItemId(1),
    }
}

/// Upload memory that keeps the size it was given.
#[allow(clippy::unnecessary_wraps)] // the shape that `load_picture` asks for
fn keep_size(picture: &DecodedImage) -> Option<(u32, u32)> {
    Some((picture.width, picture.height))
}

fn load(store: &Store, wanted: &Wanted) -> Loaded<(u32, u32)> {
    load_picture(
        &store.cache,
        wanted,
        stored_at(),
        &Interrupt::new(),
        keep_size,
    )
}

#[test]
fn a_stored_picture_is_ready() {
    let store = Store::new();
    // Wider than the box, so cropped and scaled down to it.
    let cropped = store.put(&png(200, 100));
    assert_eq!(
        load(&store, &cropped),
        Loaded::Ready {
            staged: (48, 72),
            bytes: 48 * 72 * 4
        }
    );
    // Smaller than the box, so only cropped to its shape.
    let small = store.put(&png(20, 20));
    assert_eq!(
        load(&store, &small),
        Loaded::Ready {
            staged: (13, 20),
            bytes: 13 * 20 * 4
        }
    );
}

#[test]
fn no_file_is_missing() {
    let store = Store::new();
    let wanted = row(&DiskCache::name_of("nothing"));
    assert_eq!(load(&store, &wanted), Loaded::Missing);
}

#[test]
fn an_expired_file_is_missing() {
    let store = Store::new();
    let wanted = store.put(&png(48, 72));
    let later = stored_at() + Duration::from_hours(2);
    let loaded = load_picture(&store.cache, &wanted, later, &Interrupt::new(), keep_size);
    assert_eq!(loaded, Loaded::Missing);
}

#[test]
fn a_broken_file_is_missing() {
    let store = Store::new();
    let wanted = store.put(b"not a picture");
    assert_eq!(load(&store, &wanted), Loaded::Missing);
}

#[test]
fn a_failed_upload_is_not_missing() {
    let store = Store::new();
    let wanted = store.put(&png(48, 72));
    let loaded: Loaded<()> = load_picture(
        &store.cache,
        &wanted,
        stored_at(),
        &Interrupt::new(),
        |_| None,
    );
    assert_eq!(loaded, Loaded::Failed);
}

#[test]
fn an_interrupt_stops_between_the_steps() {
    let store = Store::new();
    let picture = store.put(&png(200, 100));
    let broken = store.put(b"not a picture");
    let later = stored_at() + Duration::from_secs(100);

    // Before the start: the file is not read.
    let interrupt = Interrupt::new();
    interrupt.trigger();
    let loaded: Loaded<()> = load_picture(&store.cache, &picture, later, &interrupt, |_| {
        unreachable!("interrupted")
    });
    assert_eq!(loaded, Loaded::Failed);
    assert_eq!(store.used(&picture), stored_at());

    // The interrupt comes before the n-th question: nothing is done after it, and nothing is asked any more.
    let stop_at = |wanted: &Wanted, n: u32| {
        let asked = Cell::new(0);
        let staged = Cell::new(false);
        let loaded = load_until(
            &store.cache,
            wanted,
            later,
            &|| {
                asked.set(asked.get() + 1);
                asked.get() == n
            },
            |_| {
                staged.set(true);
                Some(())
            },
        );
        (loaded, asked.get(), staged.get())
    };
    // Before reading, before decoding, before scaling and before staging.
    for n in 1..=4 {
        assert_eq!(stop_at(&picture, n), (Loaded::Failed, n, false), "{n}");
    }
    // Read, but not decoded: a broken file is not found out.
    assert_eq!(stop_at(&broken, 2), (Loaded::Failed, 2, false));
    // Decoded before the third question.
    assert_eq!(stop_at(&broken, 3), (Loaded::Missing, 2, false));
    // With no interrupt, the four questions are asked and the picture is staged.
    let staged = Loaded::Ready {
        staged: (),
        bytes: 48 * 72 * 4,
    };
    assert_eq!(stop_at(&picture, 0), (staged, 4, true));
    // A file that is not there is found out right after the first question.
    let gone = row("not there");
    assert_eq!(stop_at(&gone, 0), (Loaded::Missing, 1, false));
}

/// How long a test waits for what has to happen.
const LIMIT: Duration = Duration::from_secs(10);

/// A load that waits until the test ends it.
struct Call {
    wanted: Wanted,
    interrupt: Interrupt,
    thread: String,
    /// The end of the load; None makes it panic.
    end: Sender<Option<Loaded<u32>>>,
}

impl Call {
    fn key(&self) -> &str {
        self.wanted.id.key()
    }

    fn end(&self, loaded: Loaded<u32>) {
        self.end.send(Some(loaded)).unwrap();
    }

    fn ready(&self) {
        self.ready_with(4);
    }

    fn ready_with(&self, bytes: u64) {
        self.end(Loaded::Ready { staged: 0, bytes });
    }

    fn panic(&self) {
        self.end.send(None).unwrap();
    }
}

/// A load for the service that hands every call to the test.
fn gated() -> (
    impl Fn(&Wanted, &Interrupt) -> Loaded<u32> + Send + Sync + 'static,
    Receiver<Call>,
) {
    let (calls, received) = mpsc::channel();
    let load = move |wanted: &Wanted, interrupt: &Interrupt| {
        let (end, ended) = mpsc::channel();
        let _ = calls.send(Call {
            wanted: wanted.clone(),
            interrupt: interrupt.clone(),
            thread: thread::current().name().unwrap_or_default().to_owned(),
            end,
        });
        // A test that has ended drops the call, and the load ends with it.
        match ended.recv_timeout(LIMIT) {
            Ok(Some(loaded)) => loaded,
            Ok(None) => std::panic::panic_any("a load that panics"),
            Err(_) => Loaded::Failed,
        }
    };
    (load, received)
}

/// A service whose loads, wakes and missing items the test sees.
struct Harness {
    service: Artwork<u32, u32>,
    calls: Receiver<Call>,
    wakes: Receiver<()>,
    missed: Receiver<ItemId>,
}

impl Harness {
    fn new() -> Self {
        Self::with_budget(TEXTURE_BYTES)
    }

    /// A service whose textures may take `limit` bytes.
    fn with_budget(limit: u64) -> Self {
        let (load, calls) = gated();
        let (wake, wakes) = mpsc::channel();
        let (missing, missed) = mpsc::channel();
        let service = Artwork::start_with(
            limit,
            Box::new(load),
            Box::new(move || {
                let _ = wake.send(());
            }),
            Box::new(move |item| {
                let _ = missing.send(item);
            }),
            &mut |name, run| thread::Builder::new().name(name).spawn(run),
        )
        .unwrap();
        Self {
            service,
            calls,
            wakes,
            missed,
        }
    }

    fn call(&self) -> Call {
        self.calls.recv_timeout(LIMIT).expect("a load")
    }

    /// The two loads that run now, in the order of their keys.
    fn two_calls(&self) -> [Call; 2] {
        let mut calls = [self.call(), self.call()];
        calls.sort_by(|a, b| a.key().cmp(b.key()));
        calls
    }

    fn woken(&self) {
        self.wakes.recv_timeout(LIMIT).expect("a wake");
    }

    fn missed(&self) -> i64 {
        self.missed.recv_timeout(LIMIT).expect("a missing item").0
    }

    /// Waits until both workers are asleep: what they have to do is done, and only a notification wakes them.
    fn asleep(&self) {
        wait_until(|| self.service.shared.lock().asleep == [true; WORKERS]);
    }

    /// Waits until one worker is asleep, while the other one is busy.
    fn one_asleep(&self) {
        wait_until(|| resting(&self.service) == 1);
    }

    fn no_call(&self) {
        self.asleep();
        assert!(self.calls.try_recv().is_err(), "a load that must not be");
    }

    fn has_ready(&self) -> bool {
        self.service.shared.lock().queue.has_ready()
    }
}

/// How many workers rest.
fn resting<S: Send + 'static, T>(service: &Artwork<S, T>) -> usize {
    let asleep = service.shared.lock().asleep;
    asleep.iter().filter(|&&asleep| asleep).count()
}

/// Waits for what another thread does, within the limit.
fn wait_until(done: impl Fn() -> bool) {
    let began = Instant::now();
    while !done() {
        assert!(began.elapsed() < LIMIT, "it does not happen");
        thread::yield_now();
    }
}

/// Posters of list rows, one item each.
fn rows(keys: &[&str]) -> Vec<Wanted> {
    keys.iter()
        .zip(1..)
        .map(|(key, item)| of_item(key, item))
        .collect()
}

fn of_item(key: &str, item: i64) -> Wanted {
    Wanted {
        item: ItemId(item),
        ..row(key)
    }
}

fn keys(calls: &[Call]) -> Vec<&str> {
    calls.iter().map(Call::key).collect()
}

/// Sends a word when it is dropped: the name of the thread that does it.
struct Told(Sender<String>);

impl Drop for Told {
    fn drop(&mut self) {
        let _ = self
            .0
            .send(thread::current().name().unwrap_or_default().to_owned());
    }
}

#[test]
fn wanted_pictures_get_ready() {
    let mut h = Harness::new();
    h.asleep();
    h.service.want(1, rows(&["b", "a"]));
    let [a, b] = h.two_calls();
    assert_eq!([a.key(), b.key()], ["a", "b"]);
    a.ready();
    h.woken();
    b.ready();
    h.asleep();
    assert!(h.has_ready());
}

#[test]
fn two_pictures_load_at_once_and_not_three() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c"]));
    // Both are held while the rest is looked at.
    let running = h.two_calls();
    assert_eq!(keys(&running), ["a", "b"]);
    assert_eq!(h.service.handles.len(), 2);
    assert!(h.calls.try_recv().is_err());
}

#[test]
fn a_picture_scrolled_away_is_never_loaded() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "gone", "c"]));
    let [a, b] = h.two_calls();
    h.service.want(1, rows(&["a", "b", "c"]));
    a.ready();
    let c = h.call();
    assert_eq!(c.key(), "c");
    b.ready();
    c.ready();
    h.no_call();
}

#[test]
fn a_running_picture_scrolled_away_is_interrupted() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b"]));
    let [a, b] = h.two_calls();
    h.service.want(1, rows(&["b"]));
    assert!(a.interrupt.is_triggered());
    assert!(!b.interrupt.is_triggered());
}

#[test]
fn a_picture_wanted_again_after_an_interrupt_is_loaded() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a"]));
    let first = h.call();
    h.service.want(1, Vec::new());
    h.service.want(1, rows(&["a"]));
    let second = h.call();
    h.service.want(1, rows(&["a", "b"]));
    // The first load ends late, without a picture: that says nothing about the second one.
    first.end(Loaded::Failed);
    let b = h.call();
    assert_eq!(b.key(), "b");
    second.ready();
    h.woken();
    assert!(h.has_ready());
}

#[test]
fn the_newest_page_comes_first() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b"]));
    let [a, b] = h.two_calls();
    // The highest number goes first, not the one that asked last.
    h.service.want(7, rows(&["seven"]));
    h.service.want(3, rows(&["three"]));
    a.ready();
    let next = h.call();
    assert_eq!(next.key(), "seven");
    b.ready();
    assert_eq!(h.call().key(), "three");
}

#[test]
fn a_page_that_left_is_forgotten() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b"]));
    let [a, _b] = h.two_calls();
    h.service.want(7, rows(&["seven"]));
    h.service.want(7, Vec::new());
    h.service.want(3, rows(&["three"]));
    a.ready();
    assert_eq!(h.call().key(), "three");
}

#[test]
fn one_wake_for_many_pictures() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c", "d", "e"]));
    let [a, b] = h.two_calls();
    a.ready();
    let third = h.call();
    b.ready();
    let fourth = h.call();
    third.ready();
    let fifth = h.call();
    fourth.ready();
    fifth.ready();
    h.asleep();
    h.woken();
    assert!(h.wakes.try_recv().is_err(), "a second wake");
}

/// One worker is held with a load, so that the other one does the rest one after the other.
fn one_worker_held(h: &mut Harness) -> Call {
    h.service.want(9, rows(&["held"]));
    h.call()
}

#[test]
fn a_missing_picture_is_reported_once() {
    let mut h = Harness::new();
    let _held = one_worker_held(&mut h);
    let row = of_item("k", 1);
    let grid = Wanted {
        id: PictureId::new("k".into(), SizeBucket::Grid, 1.0),
        item: ItemId(1),
    };
    h.service.want(1, vec![row.clone(), grid, of_item("s1", 5)]);
    h.call().end(Loaded::Missing);
    assert_eq!(h.missed(), 1);
    h.call().end(Loaded::Missing);
    let next = h.call();
    assert_eq!(next.key(), "s1");
    assert!(h.missed.try_recv().is_err(), "the second size");
    next.ready();

    // Scrolled away and back.
    h.service.want(1, Vec::new());
    h.service.want(1, vec![row, of_item("s2", 5)]);
    h.call().end(Loaded::Missing);
    let next = h.call();
    assert_eq!(next.key(), "s2");
    assert!(h.missed.try_recv().is_err(), "after scrolling");
    next.ready();

    // The same picture of another item.
    h.service.want(1, vec![of_item("k", 2), of_item("s3", 5)]);
    h.call().end(Loaded::Missing);
    assert_eq!(h.missed(), 2);
    assert_eq!(h.call().key(), "s3");
    assert!(h.missed.try_recv().is_err());
}

#[test]
fn every_item_of_a_missing_picture_is_reported() {
    let mut h = Harness::new();
    let _held = one_worker_held(&mut h);
    h.service.want(1, vec![of_item("k", 1), of_item("k", 2)]);
    h.call().end(Loaded::Missing);
    assert_eq!([h.missed(), h.missed()], [1, 2]);
}

#[test]
fn a_picture_lost_again_is_reported_again() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["k"]));
    h.call().end(Loaded::Missing);
    assert_eq!(h.missed(), 1);
    h.service.retry(ItemId(1));
    h.call().ready();
    h.woken();
    // It leaves the list and, as a later frame would, the queue.
    h.service.want(1, Vec::new());
    h.service.want(1, rows(&["k"]));
    h.call().end(Loaded::Missing);
    assert_eq!(h.missed(), 1);
}

#[test]
fn a_failed_picture_is_not_reported() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["k"]));
    h.call().end(Loaded::Failed);
    h.asleep();
    assert!(h.missed.try_recv().is_err());
    assert!(h.wakes.try_recv().is_err());
}

#[test]
fn retry_loads_again() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["k"]));
    h.call().end(Loaded::Missing);
    h.asleep();
    h.service.retry(ItemId(1));
    assert_eq!(h.call().key(), "k");
}

#[test]
fn retry_during_a_load_is_not_lost() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["k"]));
    let first = h.call();
    h.service.retry(ItemId(1));
    first.end(Loaded::Missing);
    assert_eq!(h.call().key(), "k");
}

#[test]
fn a_panic_leaves_the_worker_alive() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c", "d", "e"]));
    let [a, b] = h.two_calls();
    a.panic();
    let third = h.call();
    b.panic();
    let fourth = h.call();
    third.panic();
    let fifth = h.call();
    assert_eq!([fourth.key(), fifth.key()], ["d", "e"]);
    fourth.ready();
    h.woken();
    assert!(h.missed.try_recv().is_err(), "a panic is a failure");
}

#[test]
fn stop_interrupts_and_starts_nothing() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c"]));
    let [a, b] = h.two_calls();
    h.service.stop();
    assert!(a.interrupt.is_triggered() && b.interrupt.is_triggered());
    a.ready();
    b.end(Loaded::Missing);
    assert!(h.service.join_within(LIMIT));
    // The threads are gone, and the sender of the calls with the load.
    assert!(h.calls.try_recv().is_err(), "a load after stop");
    assert!(
        h.missed.try_recv().is_err(),
        "an interrupted load says nothing"
    );
    assert!(h.wakes.try_recv().is_err());
}

#[test]
fn stop_wakes_workers_that_sleep() {
    let mut h = Harness::new();
    h.asleep();
    h.service.stop();
    assert!(h.service.join_within(LIMIT));
}

#[test]
fn dropping_the_service_stops_the_threads() {
    let h = Harness::new();
    h.asleep();
    drop(h.service);
    // The load goes with the last thread, and the sender of its calls with it.
    assert_eq!(
        h.calls.recv_timeout(LIMIT).map(|_| ()),
        Err(RecvTimeoutError::Disconnected)
    );
}

/// What the log of a test holds.
#[derive(Clone, Default)]
struct Text(Arc<Mutex<Vec<u8>>>);

impl Write for Text {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn join_reports_a_stuck_worker() {
    let mut h = Harness::new();
    let held = one_worker_held(&mut h);
    h.service.stop();
    // The other one has ended.
    wait_until(|| h.service.handles.iter().any(JoinHandle::is_finished));
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 16).unwrap();
    let ended = tracing::subscriber::with_default(
        logging::subscriber(log.lines(), tracing::Level::INFO),
        || h.service.join_within(Duration::from_millis(50)),
    );
    log.finish();
    assert!(!ended);
    // The stuck one is named, and only it.
    let written = String::from_utf8(text.0.lock().unwrap().clone()).unwrap();
    assert!(written.contains(&held.thread), "{written}");
    let other = if held.thread == "koma-art-1" {
        "koma-art-2"
    } else {
        "koma-art-1"
    };
    assert!(!written.contains(other), "{written}");
    held.ready();
    assert!(h.service.join_within(LIMIT));
}

#[test]
fn join_twice_is_fine() {
    let mut h = Harness::new();
    h.service.stop();
    assert!(h.service.join_within(LIMIT));
    assert!(h.service.join_within(LIMIT));
}

#[test]
fn the_threads_have_their_names() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b"]));
    let [a, b] = h.two_calls();
    let mut names = [a.thread.as_str(), b.thread.as_str()];
    names.sort_unstable();
    assert_eq!(names, ["koma-art-1", "koma-art-2"]);
}

#[test]
fn a_worker_drops_what_the_bin_gets() {
    let h = Harness::new();
    h.asleep();
    let (told, dropped) = mpsc::channel();
    h.service.bin().drop_later(Box::new(Told(told)));
    let by = dropped.recv_timeout(LIMIT).unwrap();
    assert!(by.starts_with("koma-art-"), "{by}");
}

#[test]
fn the_bin_is_emptied_while_enough_is_ready() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c"]));
    let [a, b] = h.two_calls();
    a.ready_with(koma_artwork::READY_BYTES);
    // Its worker has stopped before the other one is free: "c" would else start beside it.
    h.one_asleep();
    b.ready();
    h.no_call();
    let (told, dropped) = mpsc::channel();
    h.service.bin().drop_later(Box::new(Told(told)));
    let by = dropped.recv_timeout(LIMIT).unwrap();
    assert!(by.starts_with("koma-art-"), "{by}");
}

#[test]
fn what_is_in_the_bin_is_dropped_before_the_workers_end() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b"]));
    let [a, b] = h.two_calls();
    let (told, dropped) = mpsc::channel();
    h.service.bin().clone().drop_later(Box::new(Told(told)));
    h.service.stop();
    assert!(dropped.try_recv().is_err(), "both workers are busy");
    a.ready();
    b.ready();
    assert!(h.service.join_within(LIMIT));
    let by = dropped.try_recv().expect("dropped by now");
    assert!(by.starts_with("koma-art-"), "{by}");
}

#[test]
fn the_bin_of_ended_workers_drops_at_once() {
    let mut h = Harness::new();
    let bin = h.service.bin();
    h.service.stop();
    assert!(h.service.join_within(LIMIT));
    let (told, dropped) = mpsc::channel();
    bin.drop_later(Box::new(Told(told)));
    let by = dropped.try_recv().expect("dropped at once");
    assert_eq!(Some(by.as_str()), thread::current().name());
}

#[test]
fn the_bin_goes_before_the_next_picture() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c"]));
    let [a, _b] = h.two_calls();
    let (told, dropped) = mpsc::channel();
    h.service.bin().drop_later(Box::new(Told(told)));
    assert!(dropped.try_recv().is_err(), "both workers are busy");
    a.ready();
    assert_eq!(h.call().key(), "c");
    dropped.try_recv().expect("dropped before the load");
}

#[test]
fn what_a_new_list_drops_is_freed_by_a_worker() {
    let (told, dropped) = mpsc::channel();
    let load = move |_: &Wanted, _: &Interrupt| Loaded::Ready {
        staged: Told(told.clone()),
        bytes: 4,
    };
    let mut service: Artwork<Told, ()> = Artwork::start(load, || {}, |_| {}).unwrap();
    service.want(1, rows(&["a"]));
    wait_until(|| resting(&service) == WORKERS);
    // The picture is ready and scrolls away before a frame takes it.
    service.want(1, Vec::new());
    let by = dropped.recv_timeout(LIMIT).unwrap();
    assert!(by.starts_with("koma-art-"), "{by}");
}

#[test]
fn a_panic_in_a_message_leaves_the_worker_alive() {
    let (load, calls) = gated();
    let (missing, missed) = mpsc::channel();
    let mut service: Artwork<u32, u32> = Artwork::start(
        load,
        || std::panic::panic_any("a wake that panics"),
        move |item: ItemId| {
            let _ = missing.send(item.0);
            std::panic::panic_any("a message that panics");
        },
    )
    .unwrap();
    let two_calls = || {
        let call = || calls.recv_timeout(LIMIT).expect("a load");
        let mut two = [call(), call()];
        two.sort_by(|a, b| a.key().cmp(b.key()));
        two
    };
    service.want(1, vec![of_item("a", 1), of_item("a", 2), of_item("b", 3)]);
    let [a, b] = two_calls();
    a.end(Loaded::Missing);
    // Every item is told, although each message panics.
    let told = || missed.recv_timeout(LIMIT).expect("a missing item");
    assert_eq!([told(), told()], [1, 2]);
    b.ready_with(4);
    // Both workers still load.
    service.want(2, rows(&["c", "d"]));
    let [c, d] = two_calls();
    c.ready_with(3 * MIB);
    d.ready_with(3 * MIB);
    wait_until(|| resting(&service) == WORKERS);
    // A frame that leaves a picture ready asks for another one, on the UI thread.
    let arrived = service.before_frame(|staged| staged.into_iter().map(Some).collect(), |_| {});
    assert!(!arrived.is_empty());
}

/// Panics when it is dropped, after it has given `last` to the bin.
struct Bomb {
    last: Option<(Bin, Told)>,
}

impl Drop for Bomb {
    fn drop(&mut self) {
        if let Some((bin, told)) = self.last.take() {
            bin.drop_later(Box::new(told));
        }
        std::panic::panic_any("a value whose drop panics");
    }
}

#[test]
fn a_worker_that_dies_no_longer_counts() {
    let h = Harness::new();
    h.asleep();
    let bin = h.service.bin();
    bin.drop_later(Box::new(Bomb { last: None }));
    wait_until(|| h.service.shared.lock().alive == 1);
    // The last one takes with it what came into the bin while it died.
    let (told, dropped) = mpsc::channel();
    let last = Some((bin.clone(), Told(told)));
    bin.drop_later(Box::new(Bomb { last }));
    let by = dropped.recv_timeout(LIMIT).unwrap();
    assert!(by.starts_with("koma-art-"), "{by}");
    wait_until(|| h.service.shared.lock().alive == 0);
    // Without a worker the bin drops at once.
    let (told, dropped) = mpsc::channel();
    bin.drop_later(Box::new(Told(told)));
    let by = dropped.try_recv().expect("dropped at once");
    assert_eq!(Some(by.as_str()), thread::current().name());
}

#[test]
fn a_failure_that_repeats_is_logged_once() {
    let told = Once::new();
    let text = Text::default();
    let log = LogThread::start(Box::new(text.clone()), 16).unwrap();
    tracing::subscriber::with_default(
        logging::subscriber(log.lines(), tracing::Level::INFO),
        || {
            let step = |result| warn_first::<u32, _>(&told, "upload memory", result);
            assert_eq!(step(Ok(1)), Some(1));
            assert_eq!(step(Err(io::ErrorKind::OutOfMemory)), None);
            assert_eq!(step(Err(io::ErrorKind::NotFound)), None);
        },
    );
    log.finish();
    let written = String::from_utf8(text.0.lock().unwrap().clone()).unwrap();
    assert_eq!(written.matches("cannot be shown").count(), 1, "{written}");
    assert!(written.contains("upload memory"), "{written}");
    assert!(written.contains("OutOfMemory"), "{written}");
}

/// Says whether the lock of a service is free; None once the service is gone.
type LockState = Box<dyn Fn() -> Option<bool> + Send + Sync>;

/// Tells whether the lock of the service was free when it was called or dropped.
#[derive(Clone)]
struct Probe {
    lock: Arc<OnceLock<LockState>>,
    free: Sender<(&'static str, bool)>,
}

impl Probe {
    fn new() -> (Self, Receiver<(&'static str, bool)>) {
        let (free, looked) = mpsc::channel();
        let lock = Arc::new(OnceLock::new());
        (Self { lock, free }, looked)
    }

    fn watch<S: Send + 'static, T>(&self, service: &Artwork<S, T>) {
        let shared: Weak<Shared<S>> = Arc::downgrade(&service.shared);
        let free: LockState = Box::new(move || {
            shared
                .upgrade()
                .map(|shared| shared.state.try_lock().is_ok())
        });
        assert!(self.lock.set(free).is_ok());
    }

    fn look(&self, here: &'static str) {
        if let Some(free) = self.lock.get().and_then(|free| free()) {
            let _ = self.free.send((here, free));
        }
    }
}

/// Upload memory that looks at the lock when it is dropped.
struct Probed(Probe, &'static str);

impl Drop for Probed {
    fn drop(&mut self) {
        self.0.look(self.1);
    }
}

#[test]
fn nothing_is_called_or_dropped_under_the_lock() {
    let (probe, looked) = Probe::new();
    let (calls, called) = mpsc::channel::<Sender<bool>>();
    let load = {
        let probe = probe.clone();
        move |wanted: &Wanted, _: &Interrupt| {
            probe.look("load");
            let (end, ended) = mpsc::channel();
            let _ = calls.send(end);
            let dropped_as = match wanted.id.key().as_ref() {
                "b" => "dropped by a new list",
                _ => "the result of an interrupted load",
            };
            match ended.recv_timeout(LIMIT) {
                Ok(true) => Loaded::Ready {
                    staged: Probed(probe.clone(), dropped_as),
                    bytes: 4,
                },
                _ => Loaded::Missing,
            }
        }
    };
    let wake = probe.clone();
    let missing = probe.clone();
    let mut service: Artwork<Probed, ()> = Artwork::start(
        load,
        move || wake.look("wake"),
        move |_| missing.look("missing"),
    )
    .unwrap();
    probe.watch(&service);
    let call = || called.recv_timeout(LIMIT).expect("a load");
    // Whether the lock was free there. One worker is held in a load all the time and the test holds nothing while it
    // waits, so only the worker that looks can hold the lock.
    let seen = |here: &str| loop {
        let (at, free) = looked.recv_timeout(LIMIT).expect("a look at the lock");
        if at == here {
            break free;
        }
    };
    service.want(9, rows(&["held"]));
    let held = call();
    wait_until(|| resting(&service) == 1);
    // What the two looked at while they could meet at the lock.
    while looked.try_recv().is_ok() {}

    service.want(1, rows(&["a"]));
    let a = call();
    assert!(seen("load"));
    a.send(false).unwrap();
    assert!(seen("missing"));
    service.want(1, rows(&["b"]));
    call().send(true).unwrap();
    assert!(seen("wake"));
    // The other worker is the only one that moves, and it is done when it sleeps.
    wait_until(|| resting(&service) == 1);
    service.want(1, rows(&["c"]));
    assert!(seen("dropped by a new list"));
    let c = call();
    service.want(1, Vec::new());
    c.send(true).unwrap();
    assert!(seen("the result of an interrupted load"));
    service
        .bin()
        .drop_later(Box::new(Probed(probe.clone(), "bin")));
    assert!(seen("bin"));
    drop(held);
}

#[test]
fn a_second_thread_that_cannot_start_ends_the_first() {
    let (ended, first) = mpsc::channel();
    let mut spawned = 0;
    let started = Artwork::<u32, u32>::start_with(
        TEXTURE_BYTES,
        Box::new(|_, _| Loaded::Failed),
        Box::new(|| {}),
        Box::new(|_| {}),
        &mut |name, run| {
            spawned += 1;
            if spawned == 2 {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            let ended = ended.clone();
            thread::Builder::new().name(name).spawn(move || {
                run();
                let _ = ended.send(());
            })
        },
    );
    assert_eq!(
        started.err().map(|error| error.kind()),
        Some(io::ErrorKind::WouldBlock)
    );
    first.recv_timeout(LIMIT).expect("the first thread ends");
}

/// What one frame did. A shown picture is its upload memory's number plus 100.
#[derive(Debug, PartialEq, Eq)]
struct Frame {
    arrived: Vec<String>,
    uploaded: Option<Vec<u32>>,
    retired: Option<Vec<u32>>,
}

fn nothing() -> Frame {
    Frame {
        arrived: Vec::new(),
        uploaded: None,
        retired: None,
    }
}

impl Harness {
    /// One frame whose upload fails for the pictures of `fails`.
    fn frame_failing(&mut self, fails: &[u32]) -> Frame {
        let (mut uploaded, mut retired) = (None, None);
        let arrived = self.service.before_frame(
            |staged| {
                uploaded = Some(staged.clone());
                staged
                    .into_iter()
                    .map(|number| (!fails.contains(&number)).then_some(number + 100))
                    .collect()
            },
            |mut pictures| {
                pictures.sort_unstable();
                retired = Some(pictures);
            },
        );
        Frame {
            arrived: arrived.iter().map(|id| id.key().to_string()).collect(),
            uploaded,
            retired,
        }
    }

    fn frame(&mut self) -> Frame {
        self.frame_failing(&[])
    }

    /// Ends the next loads, each with the number and the bytes of its key, and waits until they are done.
    fn arrive(&self, pictures: &[(&str, u32, u64)]) {
        let mut calls = Vec::new();
        for _ in pictures {
            let call = self.call();
            let &(_, staged, bytes) = pictures
                .iter()
                .find(|(key, ..)| *key == call.key())
                .expect("a load of one of these");
            call.end(Loaded::Ready { staged, bytes });
            calls.push(call);
        }
        self.asleep();
    }

    /// Takes a page's list, lets its pictures of 10 bytes arrive and draws a frame.
    fn show(&mut self, page: u64, key: &str, number: u32) -> Frame {
        self.service.want(page, rows(&[key]));
        self.arrive(&[(key, number, 10)]);
        self.frame()
    }

    fn shown(&self, key: &str) -> Option<u32> {
        self.service.picture(&row(key).id).copied()
    }

    fn wake_count(&self) -> usize {
        self.wakes.try_iter().count()
    }
}

const MIB: u64 = 1024 * 1024;

#[test]
fn a_frame_without_pictures_does_nothing() {
    let mut h = Harness::new();
    h.asleep();
    assert_eq!(h.frame(), nothing());
    assert_eq!(h.wake_count(), 0);
}

#[test]
fn arrived_pictures_can_be_shown() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["b", "a"]));
    h.arrive(&[("a", 1, 10), ("b", 2, 20)]);
    assert_eq!(h.shown("a"), None);
    let frame = h.frame();
    // In the order of the list.
    assert_eq!(frame.arrived, ["b", "a"]);
    assert_eq!(frame.uploaded, Some(vec![2, 1]));
    assert_eq!(frame.retired, None);
    assert_eq!((h.shown("a"), h.shown("b")), (Some(101), Some(102)));
    // What is shown is not loaded again.
    h.service.want(1, rows(&["b", "a"]));
    h.no_call();
}

#[test]
fn the_rest_comes_with_the_next_frame() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c"]));
    h.arrive(&[("a", 1, 3 * MIB), ("b", 2, 3 * MIB), ("c", 3, 3 * MIB)]);
    assert_eq!(h.wake_count(), 1);
    assert_eq!(h.frame().arrived, ["a"]);
    assert_eq!(h.wake_count(), 1, "more is ready");
    // The frame that was asked for has not begun: another picture asks for none.
    h.service.want(1, rows(&["a", "b", "c", "d"]));
    h.arrive(&[("d", 4, MIB)]);
    assert_eq!(h.wake_count(), 0);
    assert_eq!(h.frame().arrived, ["b"]);
    assert_eq!(h.wake_count(), 1);
    assert_eq!(h.frame().arrived, ["c", "d"]);
    assert_eq!(h.wake_count(), 0, "nothing is left");
}

#[test]
fn a_frame_takes_at_most_its_number_of_pictures() {
    let mut h = Harness::new();
    let keys: Vec<String> = (0..=FRAME_PICTURES).map(|n| format!("k{n:02}")).collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let pictures: Vec<(&str, u32, u64)> =
        keys.iter().zip(1..).map(|(key, n)| (*key, n, 1)).collect();
    h.service.want(1, rows(&keys));
    h.arrive(&pictures);
    assert_eq!(h.frame().arrived.len(), FRAME_PICTURES);
    assert_eq!(h.frame().arrived.len(), 1);
}

#[test]
fn a_picture_leaves_one_frame_later() {
    let mut h = Harness::with_budget(10);
    h.show(1, "a", 1);
    let frame = h.show(1, "b", 2);
    assert_eq!(frame.arrived, ["b"]);
    assert_eq!(frame.retired, None, "not in the frame in which it leaves");
    assert_eq!(h.shown("a"), None);
    assert_eq!(
        h.frame(),
        Frame {
            retired: Some(vec![101]),
            ..nothing()
        }
    );
    assert_eq!(h.frame(), nothing());
}

#[test]
fn visible_pictures_stay() {
    let mut h = Harness::with_budget(20);
    h.show(3, "a", 1);
    h.show(7, "b", 2);
    let frame = h.show(5, "c", 3);
    assert_eq!(frame.arrived, [""; 0]);
    assert_eq!(
        (h.shown("a"), h.shown("b"), h.shown("c")),
        (Some(101), Some(102), None)
    );
    assert_eq!(h.frame().retired, Some(vec![103]));
}

#[test]
fn the_page_left_last_leaves_last() {
    let mut h = Harness::with_budget(30);
    h.service.want(1, rows(&["a"]));
    h.service.want(2, rows(&["b"]));
    h.service.want(3, rows(&["c"]));
    h.arrive(&[("a", 1, 10), ("b", 2, 10), ("c", 3, 10)]);
    // They arrive as c, b, a, and their pages are left as 2, 3, 1.
    assert_eq!(h.frame().arrived, ["c", "b", "a"]);
    for page in [2, 3, 1] {
        h.service.want(page, Vec::new());
    }
    for (page, key, number) in [(4, "d", 4), (5, "e", 5), (6, "f", 6)] {
        h.show(page, key, number);
    }
    assert_eq!(
        (h.shown("b"), h.shown("c"), h.shown("a")),
        (None, None, None)
    );
    // One after the other left, and each a frame later.
    let mut h = Harness::with_budget(30);
    h.service.want(1, rows(&["a"]));
    h.service.want(2, rows(&["b"]));
    h.service.want(3, rows(&["c"]));
    h.arrive(&[("a", 1, 10), ("b", 2, 10), ("c", 3, 10)]);
    h.frame();
    for page in [2, 3, 1] {
        h.service.want(page, Vec::new());
    }
    h.show(4, "d", 4);
    assert_eq!(h.show(5, "e", 5).retired, Some(vec![102]));
    assert_eq!(h.show(6, "f", 6).retired, Some(vec![103]));
    assert_eq!(h.frame().retired, Some(vec![101]));
}

#[test]
fn a_failed_upload_keeps_the_placeholder() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c"]));
    h.arrive(&[("a", 1, 10), ("b", 2, 10), ("c", 3, 10)]);
    assert_eq!(h.frame_failing(&[2]).arrived, ["a", "c"]);
    assert_eq!(
        (h.shown("a"), h.shown("b"), h.shown("c")),
        (Some(101), None, Some(103))
    );
    // It is not asked for again while nothing leaves.
    h.service.want(1, rows(&["a", "b", "c"]));
    h.no_call();
}

#[test]
fn a_failed_upload_is_tried_again_after_scrolling() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b"]));
    h.arrive(&[("a", 1, 10), ("b", 2, 10)]);
    h.frame_failing(&[1]);
    h.service.want(1, rows(&["a"]));
    h.arrive(&[("a", 1, 10)]);
    assert_eq!(h.frame().arrived, ["a"]);
}

#[test]
fn a_picture_dropped_before_its_frame_does_not_block_the_next_wake() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a"]));
    h.arrive(&[("a", 1, 10)]);
    assert_eq!(h.wake_count(), 1);
    h.service.want(1, Vec::new());
    assert_eq!(h.frame(), nothing());
    h.service.want(1, rows(&["b"]));
    h.arrive(&[("b", 2, 10)]);
    assert_eq!(h.wake_count(), 1);
}

#[test]
fn a_refused_picture_waits_until_one_leaves() {
    let mut h = Harness::with_budget(20);
    h.service.want(1, rows(&["a", "b", "c"]));
    h.arrive(&[("a", 1, 10), ("b", 2, 10), ("c", 3, 10)]);
    assert_eq!(h.frame().arrived, ["a", "b"]);
    assert_eq!(h.frame().retired, Some(vec![103]));
    h.service.want(1, rows(&["a", "b", "c"]));
    h.no_call();
    h.service.want(1, rows(&["a", "c"]));
    h.arrive(&[("c", 3, 10)]);
    assert_eq!(h.frame().arrived, ["c"]);
    assert_eq!(
        (h.shown("a"), h.shown("b"), h.shown("c")),
        (Some(101), None, Some(103))
    );
}

#[test]
fn workers_go_on_after_a_frame() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b", "c"]));
    let [a, b] = h.two_calls();
    a.ready_with(koma_artwork::READY_BYTES);
    h.one_asleep();
    b.ready();
    h.no_call();
    h.frame();
    assert_eq!(h.call().key(), "c");
}

#[test]
fn clear_hands_over_everything() {
    let mut h = Harness::with_budget(10);
    h.show(1, "a", 1);
    h.show(1, "b", 2);
    let mut retired = None;
    h.service.clear(|mut pictures| {
        pictures.sort_unstable();
        retired = Some(pictures);
    });
    // "a" left in the frame before, "b" was in the cache.
    assert_eq!(retired, Some(vec![101, 102]));
    assert_eq!(h.shown("b"), None);
}

#[test]
fn after_clear_the_wanted_pictures_load_again() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a", "b"]));
    h.arrive(&[("a", 1, 10), ("b", 2, 10)]);
    h.frame_failing(&[1]);
    h.service.clear(|_| {});
    h.arrive(&[("a", 1, 10), ("b", 2, 10)]);
    assert_eq!(h.frame().arrived, ["a", "b"]);
}

#[test]
fn after_stop_and_clear_nothing_loads() {
    let mut h = Harness::new();
    h.show(1, "a", 1);
    h.service.stop();
    let mut retired = None;
    h.service.clear(|pictures| retired = Some(pictures));
    assert_eq!(retired, Some(vec![101]));
    assert!(h.service.join_within(LIMIT));
    assert!(h.calls.try_recv().is_err(), "a load after stop");
}

#[test]
fn the_frame_calls_without_the_lock() {
    let (probe, looked) = Probe::new();
    let (load, calls) = gated();
    let wake = probe.clone();
    let mut service: Artwork<u32, u32> = Artwork::start_with(
        3 * MIB,
        Box::new(load),
        Box::new(move || wake.look("wake")),
        Box::new(|_| {}),
        &mut |name, run| thread::Builder::new().name(name).spawn(run),
    )
    .unwrap();
    probe.watch(&service);
    let asleep = |service: &Artwork<u32, u32>| {
        wait_until(|| service.shared.lock().asleep == [true; WORKERS]);
    };
    let arrive = |count: usize| {
        for _ in 0..count {
            let call = calls.recv_timeout(LIMIT).expect("a load");
            call.ready_with(3 * MIB);
        }
    };
    let frame = |service: &mut Artwork<u32, u32>| {
        service.before_frame(
            |staged| {
                probe.look("upload");
                staged.into_iter().map(Some).collect()
            },
            |_| probe.look("retire"),
        );
    };
    service.want(1, rows(&["a"]));
    arrive(1);
    asleep(&service);
    frame(&mut service);
    service.want(1, rows(&["b", "c"]));
    arrive(2);
    asleep(&service);
    // The first frame evicts "a" and asks for another frame, the second one retires it.
    while looked.try_recv().is_ok() {}
    frame(&mut service);
    asleep(&service);
    frame(&mut service);
    asleep(&service);
    let seen: Vec<(&str, bool)> = looked.try_iter().collect();
    assert_eq!(
        seen,
        [
            ("upload", true),
            ("wake", true),
            ("retire", true),
            ("upload", true)
        ]
    );
}

#[test]
fn each_phase_of_the_renderer_does_its_part() {
    let mut h = Harness::new();
    h.service.want(1, rows(&["a"]));
    h.arrive(&[("a", 1, 10)]);
    let phase = |h: &mut Harness, phase| {
        let (mut uploaded, mut retired) = (None, None);
        let arrived = h.service.on_phase(
            phase,
            |staged| {
                uploaded = Some(staged.clone());
                staged
                    .into_iter()
                    .map(|number| Some(number + 100))
                    .collect()
            },
            |pictures| retired = Some(pictures),
        );
        (arrived, uploaded, retired)
    };
    let nothing = (Vec::new(), None, None);
    assert_eq!(phase(&mut h, RenderPhase::Setup), nothing);
    assert_eq!(phase(&mut h, RenderPhase::AfterRendering), nothing);
    assert_eq!(h.shown("a"), None);
    assert_eq!(
        phase(&mut h, RenderPhase::BeforeRendering),
        (vec![row("a").id], Some(vec![1]), None)
    );
    assert_eq!(h.shown("a"), Some(101));
    assert_eq!(
        phase(&mut h, RenderPhase::Teardown),
        (Vec::new(), None, Some(vec![101]))
    );
    assert_eq!(h.shown("a"), None);
}
