//! The artwork service: two threads that load the pictures the pages want, and the hand-over to the frame (step 11
//! design, sections 4.1 to 4.4; ADR-0031, ADR-0066).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;
use std::fmt;
use std::io;
use std::mem;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Once, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use koma_artwork::{
    Added, DecodedImage, FRAME_BYTES, FRAME_PICTURES, PictureCache, PictureId, PictureQueue,
    TEXTURE_BYTES, Wanted, decode_full,
};
use koma_core::{Interrupt, ItemId};
use koma_net::DiskCache;

use crate::crash::catch_non_fatal;
use crate::notifier::RenderPhase;

/// How many threads load pictures.
const WORKERS: usize = 2;

/// How the load of a picture ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Loaded<S> {
    /// The picture is in upload memory.
    Ready {
        /// The picture.
        staged: S,
        /// The bytes of its texture.
        bytes: u64,
    },
    /// No usable file: the item's enrichment has to bring it.
    Missing,
    /// It could not be put into upload memory, the load was interrupted, or it panicked.
    Failed,
}

/// Reads the picture from the store, decodes it, crops and scales it to its size and hands it to `stage`, which puts it
/// into upload memory. A file that is not there, has expired or cannot be decoded is [`Loaded::Missing`]. Blocking:
/// call it on a worker.
pub fn load_picture<S>(
    store: &DiskCache,
    wanted: &Wanted,
    now: SystemTime,
    interrupt: &Interrupt,
    stage: impl FnOnce(&DecodedImage) -> Option<S>,
) -> Loaded<S> {
    load_until(store, wanted, now, &|| interrupt.is_triggered(), stage)
}

/// [`load_picture`], with the interrupt as a question, so that a test can answer it between two steps.
fn load_until<S>(
    store: &DiskCache,
    wanted: &Wanted,
    now: SystemTime,
    stopped: &dyn Fn() -> bool,
    stage: impl FnOnce(&DecodedImage) -> Option<S>,
) -> Loaded<S> {
    if stopped() {
        return Loaded::Failed;
    }
    let Some(entry) = store.get_named(wanted.id.key(), now) else {
        return Loaded::Missing;
    };
    if stopped() {
        return Loaded::Failed;
    }
    let Ok(full) = decode_full(&entry.body) else {
        return Loaded::Missing;
    };
    drop(entry);
    // Decoding takes most of the time: the largest accepted picture alone takes longer than shutdown waits.
    if stopped() {
        return Loaded::Failed;
    }
    let picture = full.fit_to(wanted.id.size());
    if stopped() {
        return Loaded::Failed;
    }
    stage(&picture).map_or(Loaded::Failed, |staged| Loaded::Ready {
        staged,
        bytes: picture.rgba.len() as u64,
    })
}

/// The value of a step that puts a picture on the screen, or None with a warning that says the kind of the error. Only
/// the first error that `told` sees is logged: a step that fails once can fail for every picture of every frame.
/// `Debug` of `E` must hold no path, title or address.
pub fn warn_first<T, E: fmt::Debug>(
    told: &Once,
    step: &'static str,
    result: Result<T, E>,
) -> Option<T> {
    result
        .inspect_err(|error| {
            told.call_once(|| tracing::warn!(step, ?error, "a picture cannot be shown"));
        })
        .ok()
}

/// Where what the GPU has finished with is sent to be dropped, away from the UI thread (D13).
#[derive(Clone)]
pub struct Bin(Arc<dyn Fn(Box<dyn Send>) + Send + Sync>);

impl Bin {
    /// Gives the value to a worker, which drops it before it loads another picture. When the workers have ended, it is
    /// dropped here.
    pub fn drop_later(&self, value: Box<dyn Send>) {
        (self.0)(value);
    }
}

type Load<S> = Box<dyn Fn(&Wanted, &Interrupt) -> Loaded<S> + Send + Sync>;
type Wake = Box<dyn Fn() + Send + Sync>;
type Missing = Box<dyn Fn(ItemId) + Send + Sync>;
type Spawn<'a> = dyn FnMut(String, Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>> + 'a;

/// What the UI thread and the workers share, behind one lock.
struct State<S> {
    queue: PictureQueue<S>,
    /// What each worker loads now.
    running: [Option<(PictureId, Interrupt)>; WORKERS],
    /// The items that were told as being without the picture of a key (D15).
    reported: HashMap<Arc<str>, HashSet<ItemId>>,
    /// A frame was asked for and has not begun.
    woken: bool,
    stopped: bool,
    /// What waits to be dropped.
    bin: Vec<Box<dyn Send>>,
    /// The workers that have not ended. Without one, nothing is put into the bin.
    alive: usize,
    /// Which workers have found nothing to do since the last notification, so that a test knows that they rest.
    #[cfg(test)]
    asleep: [bool; WORKERS],
}

/// Counts a worker as alive until it goes, also by a panic: without a worker nothing may wait in the bin.
struct Alive<'a, S>(&'a Shared<S>);

impl<S> Drop for Alive<'_, S> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.alive -= 1;
        // What came in since this worker last looked is not left behind when it was the last one.
        let left = if state.alive == 0 {
            mem::take(&mut state.bin)
        } else {
            Vec::new()
        };
        drop(state);
        drop(left);
    }
}

struct Shared<S> {
    state: Mutex<State<S>>,
    /// Told whenever there may be something for a worker to do.
    work: Condvar,
    load: Load<S>,
    wake: Wake,
    missing: Missing,
}

impl<S> Shared<S> {
    /// A lock that a panic has poisoned is used as it is: no callback runs under it.
    fn lock(&self) -> MutexGuard<'_, State<S>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Tells the workers that there may be something to do. Every call follows a change of the state.
    fn notify(&self) {
        // A test must not take a worker for one that rests before it has seen the change.
        #[cfg(test)]
        {
            self.lock().asleep = [false; WORKERS];
        }
        self.work.notify_all();
    }

    fn sleep<'a>(
        &self,
        #[cfg_attr(not(test), allow(unused_mut))] mut state: MutexGuard<'a, State<S>>,
        worker: usize,
    ) -> MutexGuard<'a, State<S>> {
        #[cfg(test)]
        {
            state.asleep[worker] = true;
        }
        #[cfg(not(test))]
        let _ = worker;
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut state = self
            .work
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner);
        #[cfg(test)]
        {
            state.asleep[worker] = false;
        }
        state
    }

    /// A worker: drops what is in the bin, then loads the next picture, until it is stopped.
    fn work(&self, worker: usize) {
        // Before the lock, so that it goes after it.
        let _alive = Alive(self);
        let mut state = self.lock();
        loop {
            if !state.bin.is_empty() {
                let values = mem::take(&mut state.bin);
                drop(state);
                drop(values);
                state = self.lock();
            } else if state.stopped {
                break;
            } else if let Some(wanted) = state.queue.next() {
                let interrupt = Interrupt::new();
                state.running[worker] = Some((wanted.id.clone(), interrupt.clone()));
                drop(state);
                self.load_one(worker, &wanted, &interrupt);
                state = self.lock();
            } else {
                state = self.sleep(state, worker);
            }
        }
    }

    /// Asks for a frame. A panic there must end neither a worker nor the UI thread.
    fn ask_for_frame(&self) {
        let _ = catch_non_fatal(|| (self.wake)());
    }

    /// Loads one picture and tells what came of it.
    fn load_one(&self, worker: usize, wanted: &Wanted, interrupt: &Interrupt) {
        let loaded = catch_non_fatal(|| (self.load)(wanted, interrupt)).unwrap_or(Loaded::Failed);
        let mut state = self.lock();
        state.running[worker] = None;
        // The end of an interrupted load says nothing: the entry may be that of a newer load of this picture (D16).
        if interrupt.is_triggered() {
            drop(state);
            drop(loaded);
            return;
        }
        let mut wake = false;
        let mut lost = Vec::new();
        let unused = match loaded {
            Loaded::Ready { staged, bytes } => {
                state.reported.remove(wanted.id.key());
                wake = !mem::replace(&mut state.woken, true);
                state.queue.finish(&wanted.id, Some((staged, bytes)))
            }
            Loaded::Missing => {
                let items = state.queue.items(&wanted.id).to_vec();
                let key = Arc::clone(wanted.id.key());
                let reported = state.reported.entry(key).or_default();
                lost = items;
                lost.retain(|item| reported.insert(*item));
                state.queue.finish(&wanted.id, None)
            }
            Loaded::Failed => state.queue.finish(&wanted.id, None),
        };
        drop(state);
        drop(unused);
        if wake {
            self.ask_for_frame();
        }
        for item in lost {
            let _ = catch_non_fatal(|| (self.missing)(item));
        }
    }

    fn drop_later(&self, value: Box<dyn Send>) {
        let mut state = self.lock();
        if state.alive > 0 {
            state.bin.push(value);
            drop(state);
            self.notify();
        } else {
            drop(state);
            drop(value);
        }
    }

    fn stop(&self) {
        let mut state = self.lock();
        state.stopped = true;
        for (_, interrupt) in state.running.iter().flatten() {
            interrupt.trigger();
        }
        drop(state);
        self.notify();
    }
}

/// The artwork service, used by the UI thread. `S` is a picture in upload memory, `T` one that can be shown.
pub struct Artwork<S, T> {
    shared: Arc<Shared<S>>,
    cache: PictureCache<T>,
    /// What each page wants. The page with the highest number goes first.
    pages: BTreeMap<u64, Vec<Wanted>>,
    /// The pictures of all pages: what the cache keeps.
    wanted: HashSet<PictureId>,
    /// Wanted pictures that are not asked for until a picture leaves the wanted ones (D9).
    set_aside: HashSet<PictureId>,
    /// What left the cache in the last frame and is retired in the next one (D13).
    left: Vec<T>,
    handles: Vec<JoinHandle<()>>,
    /// Nothing is sent: it closes when the last worker has ended.
    ended: Receiver<Infallible>,
}

impl<S: Send + 'static, T> Artwork<S, T> {
    /// Starts the threads `koma-art-1` and `koma-art-2`. `load` loads one picture on one of them, `wake` asks for a
    /// frame, and `missing` names an item without its picture. None of them is called under the lock, and `missing`
    /// only sends a message.
    ///
    /// # Errors
    /// When a thread cannot be started; the other one is stopped.
    pub fn start(
        load: impl Fn(&Wanted, &Interrupt) -> Loaded<S> + Send + Sync + 'static,
        wake: impl Fn() + Send + Sync + 'static,
        missing: impl Fn(ItemId) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::start_with(
            TEXTURE_BYTES,
            Box::new(load),
            Box::new(wake),
            Box::new(missing),
            &mut |name, run| thread::Builder::new().name(name).spawn(run),
        )
    }

    /// [`Self::start`] with a texture budget of `limit` bytes and its own way to start a thread.
    fn start_with(
        limit: u64,
        load: Load<S>,
        wake: Wake,
        missing: Missing,
        spawn: &mut Spawn<'_>,
    ) -> io::Result<Self> {
        let state = State {
            queue: PictureQueue::new(),
            running: [const { None }; WORKERS],
            reported: HashMap::new(),
            woken: false,
            stopped: false,
            bin: Vec::new(),
            alive: WORKERS,
            #[cfg(test)]
            asleep: [false; WORKERS],
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            work: Condvar::new(),
            load,
            wake,
            missing,
        });
        let (alive, ended) = mpsc::channel::<Infallible>();
        let mut service = Self {
            shared,
            cache: PictureCache::new(limit),
            pages: BTreeMap::new(),
            wanted: HashSet::new(),
            set_aside: HashSet::new(),
            left: Vec::new(),
            handles: Vec::new(),
            ended,
        };
        for worker in 0..WORKERS {
            let shared = Arc::clone(&service.shared);
            let alive = alive.clone();
            let run = Box::new(move || {
                shared.work(worker);
                drop(alive);
            });
            // Dropping the service stops the thread that runs already.
            service
                .handles
                .push(spawn(format!("koma-art-{}", worker + 1), run)?);
        }
        Ok(service)
    }

    /// All pictures that the page wants now, the most important first. An empty list: the page is gone. Pages with a
    /// higher number are loaded first.
    pub fn want(&mut self, page: u64, wanted: Vec<Wanted>) {
        if wanted.is_empty() {
            self.pages.remove(&page);
        } else {
            self.pages.insert(page, wanted);
        }
        let now: HashSet<PictureId> = self
            .pages
            .values()
            .flatten()
            .map(|wanted| wanted.id.clone())
            .collect();
        // A picture that leaves can make room for one that was set aside.
        if !self.wanted.is_subset(&now) {
            self.set_aside.clear();
        }
        self.wanted = now;
        self.ask();
    }

    /// Marks what the cache has as used, gives the queue the rest, and interrupts the loads that nobody wants.
    fn ask(&mut self) {
        let mut list = Vec::new();
        for wanted in self.pages.values().rev().flatten() {
            if !self.cache.touch(&wanted.id) && !self.set_aside.contains(&wanted.id) {
                list.push(wanted.clone());
            }
        }
        let mut state = self.shared.lock();
        let dropped = state.queue.ask(list);
        for (id, interrupt) in state.running.iter().flatten() {
            if !state.queue.is_asked(id) {
                interrupt.trigger();
            }
        }
        drop(state);
        // Upload memory is costly to free, so a worker does it (D13). This also tells the workers of the new list.
        self.shared.drop_later(Box::new(dropped));
    }

    /// The picture that can be shown, when it is there.
    #[must_use]
    pub fn picture(&self, id: &PictureId) -> Option<&T> {
        self.cache.get(id)
    }

    /// Where what the GPU has finished with is sent to be dropped (D13).
    #[must_use]
    pub fn bin(&self) -> Bin {
        let shared = Arc::clone(&self.shared);
        Bin(Arc::new(move |value| shared.drop_later(value)))
    }

    /// The item's enrichment has ended: its missing pictures are loaded again.
    pub fn retry(&self, item: ItemId) {
        self.shared.lock().queue.retry(item);
        self.shared.notify();
    }

    /// Called at the start of each frame, before anything is drawn. Returns the pictures that can be shown from now on.
    ///
    /// `upload` gets the pictures of this frame and gives one result for each, None when it failed. `retire` gets the
    /// textures that left the cache in the frame before. Neither is called with nothing to do, and neither under the
    /// lock.
    pub fn before_frame(
        &mut self,
        upload: impl FnOnce(Vec<S>) -> Vec<Option<T>>,
        retire: impl FnOnce(Vec<T>),
    ) -> Vec<PictureId> {
        let taken = {
            let mut state = self.shared.lock();
            // Also when nothing is taken: what was ready can be gone again, and the next picture must ask anew.
            state.woken = false;
            state.queue.take(FRAME_BYTES, FRAME_PICTURES)
        };
        // Since the frame before, Slint has replaced its images of these.
        let left = mem::take(&mut self.left);
        if !left.is_empty() {
            retire(left);
        }
        if taken.is_empty() {
            return Vec::new();
        }
        let (pictures, staged): (Vec<_>, Vec<_>) = taken
            .into_iter()
            .map(|(id, staged, bytes)| ((id, bytes), staged))
            .unzip();
        let mut uploaded = Vec::with_capacity(pictures.len());
        for ((id, bytes), picture) in pictures.into_iter().zip(upload(staged)) {
            match picture {
                Some(picture) => uploaded.push((id, picture, bytes)),
                None => {
                    self.set_aside.insert(id);
                }
            }
        }
        let mut arrived: Vec<PictureId> = uploaded.iter().map(|(id, ..)| id.clone()).collect();
        let Added { left, refused } = self.cache.add(uploaded, &self.wanted);
        self.left = left;
        arrived.retain(|id| !refused.contains(id));
        self.set_aside.extend(refused);
        let more = {
            let mut state = self.shared.lock();
            state.queue.has_ready() && !mem::replace(&mut state.woken, true)
        };
        if more {
            self.shared.ask_for_frame();
        }
        // There is room for more in upload memory again.
        self.shared.notify();
        arrived
    }

    /// What the hook of the renderer does in each phase: the pictures of a frame before it is drawn, everything at
    /// teardown, nothing else. Returns the pictures that can be shown from now on, as [`Self::before_frame`] does.
    pub fn on_phase(
        &mut self,
        phase: RenderPhase,
        upload: impl FnOnce(Vec<S>) -> Vec<Option<T>>,
        retire: impl FnOnce(Vec<T>),
    ) -> Vec<PictureId> {
        match phase {
            RenderPhase::BeforeRendering => self.before_frame(upload, retire),
            RenderPhase::Teardown => {
                self.clear(retire);
                Vec::new()
            }
            RenderPhase::Setup | RenderPhase::AfterRendering => Vec::new(),
        }
    }

    /// At teardown: hands over every texture, and asks again for the pictures that pages want.
    pub fn clear(&mut self, retire: impl FnOnce(Vec<T>)) {
        let mut all = mem::take(&mut self.left);
        all.extend(self.cache.drain());
        retire(all);
        self.set_aside.clear();
        self.ask();
    }
}

impl<S, T> Artwork<S, T> {
    /// Shutdown stage 1: starts nothing new and interrupts what runs.
    pub fn stop(&self) {
        self.shared.stop();
    }

    /// Shutdown stage 3: whether both threads ended within the limit. A late one is logged by its name.
    pub fn join_within(&mut self, limit: Duration) -> bool {
        // Nothing is ever sent: this returns when the last worker has ended, or with the limit.
        if self.ended.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            let late: Vec<&str> = self
                .handles
                .iter()
                .filter(|handle| !handle.is_finished())
                .filter_map(|handle| handle.thread().name())
                .collect();
            tracing::warn!(?late, "artwork workers did not exit in time");
            return false;
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
        tracing::info!("artwork workers ended");
        true
    }
}

/// Dropping the service stops the threads without waiting for them.
impl<S, T> Drop for Artwork<S, T> {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests;
