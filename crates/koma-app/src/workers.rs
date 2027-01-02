//! What the worker threads of Koma share, and who starts and ends them.
//!
//! `koma-store` does what the user changed and reads the pages. Once the first frame is drawn it starts `koma-scan`,
//! which scans the sources, `koma-jobs`, `koma-open`, which prepares films to be played, and one `koma-watch-<n>` for
//! each source, which looks at its folder, watches and lists it.
#![forbid(unsafe_code)]

use std::io;
use std::mem;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use koma_core::{ItemId, Source, SourceFolder, SourceId};
use koma_db::Databases;
use koma_library::source_states::SourceStates;
use koma_library::watch::{ListWish, WatchAction, WatchInbox};
use koma_platform::PickError;

use crate::crash::catch_non_fatal;
use crate::damage::mark_damaged;
use crate::film::PlayTarget;
use crate::job_thread::{self, JobInbox, JobParts};
use crate::new_source;
use crate::online::Online;
use crate::open_thread::{self, OpenInbox};
use crate::outbox::{Message, Outbox, PickedFolder};
use crate::scan_thread::{self, ScanInbox};
use crate::source_root::{SourceMaker, SourceRoot};
use crate::store_thread::{self, StoreInbox};
use crate::threads::ThreadGroup;
use crate::watch_thread::Watch;

/// How often a watch thread does what nobody asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Times {
    /// From one look at the root to the next.
    pub look: Duration,
    /// From one full scan of a watched source to the next.
    pub scan: Duration,
    /// The same for a source that cannot be watched.
    pub hourly: Duration,
    /// Quiet time before a watch thread scans a changed folder.
    pub settle: Duration,
}

impl Default for Times {
    fn default() -> Self {
        Self {
            look: Duration::from_secs(30),
            scan: Duration::from_hours(6),
            hourly: Duration::from_hours(1),
            settle: koma_library::watch_plan::SETTLE,
        }
    }
}

/// A source with what its watch thread needs.
pub(crate) struct WatchedSource {
    /// The source.
    pub source: Source,
    /// The folders for which something was chosen.
    pub folders: Vec<SourceFolder>,
    /// Whether the library has a file of it.
    pub has_files: bool,
}

/// What the worker threads share. No two of its locks are held together, those of the inboxes included, and none is
/// held over a call to the databases, a source or the outbox.
pub struct Workers {
    pub(crate) outbox: Arc<Outbox>,
    store: StoreInbox,
    pub(crate) scans: ScanInbox,
    pub(crate) jobs: JobInbox,
    pub(crate) opens: OpenInbox,
    pub(crate) parts: JobParts,
    pub(crate) states: Mutex<SourceStates>,
    state: Mutex<State>,
    /// Makes the root of a source.
    make_root: SourceMaker,
    pub(crate) times: Times,
    /// The data folder, for the mark of damage.
    folder: PathBuf,
    /// The mark is written.
    marked: AtomicBool,
    /// The user was told of damage.
    told: AtomicBool,
    /// Whether an item is currently playing (watch threads defer timed scans and watcher renewals).
    playing: AtomicBool,
    /// Whether a detached folder picker dialog is currently open.
    picking: Arc<AtomicBool>,
}

/// Clears the `picking` flag when the picker thread finishes, panics, or fails to spawn.
struct ClearOnDrop(Arc<AtomicBool>);

impl Drop for ClearOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Whether a thread was started. It is not started again after it has ended.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Start {
    #[default]
    Due,
    /// The system refused the last try, and that was logged.
    Refused,
    Started,
}

impl Start {
    /// Starts `run` in `group` and notes how it went. Gives what is to be logged: the first refusal only, not each step
    /// that tries again.
    fn begin(
        &mut self,
        group: &mut Option<ThreadGroup>,
        name: String,
        run: Box<dyn FnOnce() + Send>,
    ) -> Option<(String, io::ErrorKind)> {
        let started = group
            .get_or_insert_with(ThreadGroup::system)
            .start(name.clone(), run);
        match started {
            Ok(()) => {
                *self = Start::Started;
                None
            }
            Err(error) => {
                (mem::replace(self, Start::Refused) != Start::Refused).then(|| (name, error.kind()))
            }
        }
    }
}

#[derive(Default)]
struct State {
    /// Set once: no thread starts and no inbox is made after it.
    stopping: bool,
    /// The first frame is on the screen: threads that read the folders of the sources may start.
    may_run: bool,
    store: Option<JoinHandle<()>>,
    scanning: Start,
    jobs: Start,
    opening: Start,
    /// The threads that write to the databases, besides `koma-store`.
    writers: Option<ThreadGroup>,
    /// The threads of the sources. They write nothing.
    watchers: Option<ThreadGroup>,
    watched: Vec<Watched>,
    /// Current sources for validating a picked folder off the UI thread.
    sources: Vec<Source>,
}

struct Watched {
    id: SourceId,
    inbox: Arc<WatchInbox>,
    root: Arc<dyn SourceRoot>,
    /// Of its watch thread.
    start: Start,
}

impl Workers {
    /// No thread runs yet. What is asked of `koma-store` waits until [`Workers::databases_open`].
    #[must_use]
    pub fn new(
        outbox: Arc<Outbox>,
        online: Arc<Online>,
        folder: PathBuf,
        make_root: SourceMaker,
        times: Times,
        parts: JobParts,
    ) -> Self {
        Self {
            outbox,
            store: StoreInbox::new(online),
            scans: ScanInbox::default(),
            jobs: JobInbox::default(),
            opens: OpenInbox::default(),
            parts,
            states: Mutex::default(),
            state: Mutex::default(),
            make_root,
            times,
            folder,
            marked: AtomicBool::new(false),
            told: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            picking: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Records whether playback is active so watch threads defer timed scans and watcher renewals.
    pub(crate) fn set_playing(&self, playing: bool) {
        self.playing.store(playing, Ordering::Relaxed);
    }

    /// Whether playback is currently active.
    pub(crate) fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }

    /// Notes that a database is damaged, so that the next start checks and repairs, tells the user once and ends
    /// `koma-scan` and `koma-jobs`. Any worker thread may call it, at any time: it only takes inbox locks, which are
    /// never held over anything that waits. It writes a file, so the thread of the interface must not.
    pub fn damaged(&self) {
        // A mark that could not be written is tried again at the next damage.
        if !self.marked.load(Ordering::Relaxed) {
            match mark_damaged(&self.folder) {
                Ok(()) => self.marked.store(true, Ordering::Relaxed),
                Err(error) => {
                    let kind = error.kind();
                    tracing::error!(?kind, "cannot note the damage for the next start");
                }
            }
        }
        if !self.told.swap(true, Ordering::Relaxed) {
            self.outbox
                .put(|updates| updates.messages.push(Message::Damaged));
        }
        self.scans.stop();
        self.jobs.stop();
    }

    /// The first frame is on the screen and both files were checked: `sound` is false when one of them is damaged. From
    /// now on the threads that read the folders of the sources may start.
    pub fn first_frame_drawn(&self, sound: bool) {
        if !sound {
            self.damaged();
        }
        lock(&self.state).may_run = true;
        // `koma-store` starts the threads, because it has the databases.
        self.store.nudge();
    }

    /// Starts `koma-scan`, `koma-jobs`, `koma-open` and a watch thread for each source that has none, once the first
    /// frame was drawn and until Koma ends. `koma-store` calls it in each step, so that a thread the system refused is
    /// tried again.
    pub(crate) fn start_threads(self: &Arc<Self>, databases: &Arc<Databases>) {
        let mut refused = Vec::new();
        // One hold for the flags and the starts, so that no thread starts after `stop`.
        let mut state = lock(&self.state);
        if !state.may_run || state.stopping {
            return;
        }
        let State {
            scanning,
            jobs,
            opening,
            writers,
            watchers,
            watched,
            ..
        } = &mut *state;
        if *scanning != Start::Started {
            let (databases, workers) = (Arc::clone(databases), Arc::clone(self));
            refused.extend(scanning.begin(
                writers,
                "koma-scan".to_owned(),
                Box::new(move || scan_thread::run(databases, workers)),
            ));
        }
        if *jobs != Start::Started {
            let (databases, workers) = (Arc::clone(databases), Arc::clone(self));
            refused.extend(jobs.begin(
                writers,
                "koma-jobs".to_owned(),
                Box::new(move || job_thread::run(databases, workers)),
            ));
        }
        if *opening != Start::Started {
            let (databases, workers) = (Arc::clone(databases), Arc::clone(self));
            refused.extend(opening.begin(
                writers,
                "koma-open".to_owned(),
                Box::new(move || open_thread::run(databases, workers)),
            ));
        }
        for one in watched.iter_mut().filter(|one| one.start != Start::Started) {
            let watch = Watch::new(
                one.id,
                Arc::clone(&one.root),
                Arc::clone(&one.inbox),
                Arc::clone(self),
                Box::new(Instant::now),
            );
            let name = format!("koma-watch-{}", one.id.0);
            let run = Box::new(move || watch.run());
            refused.extend(one.start.begin(watchers, name, run));
        }
        drop(state);
        for (thread, kind) in refused {
            tracing::error!(?kind, thread, "cannot start a thread");
        }
    }

    /// The user asks for a scan of `source`, or of each source when it is `None`. `ScanDone` answers when it has ended;
    /// a source that cannot be used waits until it can. After damage the user is told of the damage again instead.
    pub fn scan(&self, source: Option<SourceId>) {
        let wanted: Vec<SourceId> = {
            let state = lock(&self.state);
            if state.stopping {
                return;
            }
            state
                .watched
                .iter()
                .map(|one| one.id)
                .filter(|&id| source.is_none_or(|wanted| wanted == id))
                .collect()
        };
        if self.told.load(Ordering::Relaxed) {
            self.outbox
                .put(|updates| updates.messages.push(Message::Damaged));
            return;
        }
        for id in wanted {
            self.scans.ask(id, WatchAction::FullRescan, true);
        }
    }

    /// Asks the watch thread of `source` to look at its root now.
    pub fn look_again(&self, source: SourceId) {
        if let Some(inbox) = self.inbox(source) {
            inbox.look_now();
        }
    }

    /// Opens the system folder dialog on a detached `"koma-folder-picker"` thread and posts the validated result to
    /// the outbox. Does nothing after [`Workers::stop`] or while another dialog is already open.
    pub fn pick_folder(
        self: &Arc<Self>,
        title: String,
        pick: impl FnOnce(&str) -> Result<Option<PathBuf>, PickError> + Send + 'static,
    ) {
        self.pick_folder_with(title, Box::new(move |t| pick(&t)), spawn_picker);
    }

    pub(crate) fn pick_folder_with(
        self: &Arc<Self>,
        title: String,
        pick: Box<dyn FnOnce(String) -> Result<Option<PathBuf>, PickError> + Send>,
        spawn: SpawnFn,
    ) {
        let sources = {
            let state = lock(&self.state);
            if state.stopping || self.picking.swap(true, Ordering::AcqRel) {
                return;
            }
            state.sources.clone()
        };
        let guard = ClearOnDrop(Arc::clone(&self.picking));
        let outbox = Arc::clone(&self.outbox);
        let task = Box::new(move || {
            let _guard = guard;
            let result = catch_non_fatal(|| {
                pick(title).map(|chosen| chosen.map(|path| new_source::check_root(&path, &sources)))
            });
            match result {
                Ok(Ok(Some(Ok(stored)))) => {
                    let default_name = new_source::default_source_name(&stored);
                    outbox.put(|updates| {
                        updates.picked = Some(PickedFolder::Chosen {
                            path: stored,
                            default_name,
                        });
                    });
                }
                Ok(Ok(Some(Err(reason)))) => {
                    outbox.put(|updates| {
                        updates.picked = Some(PickedFolder::Cancelled);
                        updates.messages.push(Message::FolderRefused(reason));
                    });
                }
                Ok(Ok(None)) => {
                    outbox.put(|updates| updates.picked = Some(PickedFolder::Cancelled));
                }
                Ok(Err(_)) | Err(_) => {
                    outbox.put(|updates| {
                        updates.picked = Some(PickedFolder::Cancelled);
                        updates.messages.push(Message::CannotPickFolder);
                    });
                }
            }
        });
        if let Err(error) = spawn("koma-folder-picker".to_owned(), task) {
            let kind = error.kind();
            tracing::warn!(?kind, "cannot start the folder picker thread");
            self.outbox.put(|updates| {
                updates.picked = Some(PickedFolder::Cancelled);
                updates.messages.push(Message::CannotPickFolder);
            });
        }
    }

    /// Where the interface leaves what `koma-store` has to do.
    #[must_use]
    pub fn store(&self) -> &StoreInbox {
        &self.store
    }

    /// Starts `koma-store`. Does nothing after [`Workers::stop`], or while the thread is there.
    ///
    /// # Errors
    /// When the system cannot start the thread.
    pub fn databases_open(self: &Arc<Self>, databases: &Arc<Databases>) -> io::Result<()> {
        // One hold for the flag and the handle, so that no thread starts after `stop`.
        let mut state = lock(&self.state);
        if state.stopping || state.store.is_some() {
            return Ok(());
        }
        store_thread::start(Arc::clone(databases), Arc::clone(self))
            .map(|handle| state.store = Some(handle))
    }

    /// Tells `koma-jobs` that a stored picture of `item` is missing.
    pub fn picture_missing(&self, item: ItemId) {
        self.jobs.missing(item);
    }

    /// Tells `koma-jobs` which titles are on screen, so that their waiting details are fetched first.
    pub fn visible(&self, items: &[ItemId]) {
        self.jobs.visible(items);
    }

    /// Asks `koma-jobs` to fetch the details of every matched and kept title again. After damage the user is told of
    /// the damage instead.
    pub fn refresh_details(&self) {
        if self.told.load(Ordering::Relaxed) {
            self.outbox
                .put(|updates| updates.messages.push(Message::Damaged));
            return;
        }
        self.jobs.refresh();
    }

    /// Asks `koma-open` to prepare a film. The answer comes in [`Updates::opened`](crate::outbox::Updates) with this
    /// `number`. A wish that waits or is being prepared is over.
    pub fn open_film(&self, number: u64, target: PlayTarget) {
        self.opens.ask(number, target);
    }

    /// No film is wanted any more.
    pub fn cancel_open(&self) {
        self.opens.cancel();
    }

    /// Ends the watch threads, `koma-scan`, `koma-jobs` and `koma-open` and lets none begin. `koma-store` goes on until
    /// [`Workers::finish_store`].
    pub fn stop(&self) {
        let watched = {
            let mut state = lock(&self.state);
            state.stopping = true;
            std::mem::take(&mut state.watched)
        };
        for one in watched {
            one.inbox.stop();
        }
        self.scans.stop();
        self.jobs.stop();
        self.opens.stop();
    }

    /// Waits until `koma-store` has done every change that waits, and ends it. No view is read any more. Without a
    /// thread the changes are dropped, so that nobody waits for an answer. There is no limit of its own: the watchdog
    /// of the end of the program is one.
    ///
    /// Call it from one thread only: a second call during the first one would find no thread and drop the changes that
    /// the thread still works on.
    pub fn finish_store(&self) {
        // The lock is released before the join: the thread may be waiting for it.
        let handle = lock(&self.state).store.take();
        self.store.finish();
        if let Some(handle) = handle {
            // It catches its own panics.
            let _ = handle.join();
        }
        self.store.clear();
    }

    /// Whether the threads that write to the databases ended within `limit`. Call it after [`Workers::stop`]. A late one
    /// keeps the databases, so they must not be closed then (ADR-0066).
    pub(crate) fn join_writers(&self, limit: Duration) -> bool {
        // Taken out first: a thread that ends may want the lock.
        let group = lock(&self.state).writers.take();
        group.is_none_or(|group| group.join_within(limit))
    }

    /// Whether the threads of the sources ended within `limit`. A late one holds no databases, so it is only logged.
    pub(crate) fn join_watchers(&self, limit: Duration) -> bool {
        let group = lock(&self.state).watchers.take();
        group.is_none_or(|group| group.join_within(limit))
    }

    /// Puts `writers` in the place of the threads that the system would start, for a test.
    #[cfg(test)]
    pub(crate) fn set_writers(&self, writers: ThreadGroup) {
        lock(&self.state).writers = Some(writers);
    }

    /// The same for the threads of the sources.
    #[cfg(test)]
    pub(crate) fn set_watchers(&self, watchers: ThreadGroup) {
        lock(&self.state).watchers = Some(watchers);
    }

    /// The sources there are now: the states, the inboxes and the roots follow them. A choice of folders that changed
    /// counts from `now`. A removed source loses its scan, and the clean-up is asked for.
    pub(crate) fn set_sources(&self, sources: Vec<WatchedSource>, now: Instant) {
        // Before any lock. Making a root touches no disk, and a source that stays keeps the one it has.
        let roots: Vec<Arc<dyn SourceRoot>> = sources
            .iter()
            .map(|one| (self.make_root)(&one.source))
            .collect();
        {
            let ids: Vec<SourceId> = sources.iter().map(|one| one.source.id).collect();
            let mut states = lock(&self.states);
            states.set_sources(&ids);
            // Never `false`: a scan may have found files after `has_files` was read.
            for one in sources.iter().filter(|one| one.has_files) {
                states.set_has_files(one.source.id, true);
            }
        }
        let (removed, stay) = {
            let mut state = lock(&self.state);
            if state.stopping {
                return;
            }
            let (mut watched, removed): (Vec<_>, Vec<_>) = std::mem::take(&mut state.watched)
                .into_iter()
                .partition(|old| sources.iter().any(|one| one.source.id == old.id));
            state.sources = sources.iter().map(|one| one.source.clone()).collect();
            let mut stay = Vec::new();
            for (one, root) in sources.into_iter().zip(roots) {
                let id = one.source.id;
                match watched.iter().find(|old| old.id == id) {
                    Some(old) => stay.push((Arc::clone(&old.inbox), one.folders)),
                    None => watched.push(Watched {
                        id,
                        inbox: Arc::new(WatchInbox::with_settle(
                            id,
                            one.folders,
                            self.times.settle,
                        )),
                        root,
                        start: Start::Due,
                    }),
                }
            }
            state.watched = watched;
            (removed, stay)
        };
        for one in &removed {
            one.inbox.stop();
            self.scans.forget(one.id);
        }
        // After the scans were ended: the clean-up runs on their thread, so it takes what they still wrote.
        if !removed.is_empty() {
            self.scans.ask_clean_up();
        }
        for (inbox, folders) in stay {
            inbox.set_left_out(folders, now);
        }
    }

    /// Asks the watch thread of `source` for a listing. Nothing for a source that is not watched.
    pub fn list(&self, source: SourceId, wish: ListWish) {
        if let Some(inbox) = self.inbox(source) {
            inbox.list(wish);
        }
    }

    /// The inbox of the watch thread of `source`.
    pub(crate) fn inbox(&self, source: SourceId) -> Option<Arc<WatchInbox>> {
        lock(&self.state)
            .watched
            .iter()
            .find(|one| one.id == source)
            .map(|one| Arc::clone(&one.inbox))
    }

    /// The root of `source`.
    pub(crate) fn root(&self, source: SourceId) -> Option<Arc<dyn SourceRoot>> {
        lock(&self.state)
            .watched
            .iter()
            .find(|one| one.id == source)
            .map(|one| Arc::clone(&one.root))
    }

    /// Every source that is watched right now, with its root.
    pub(crate) fn roots(&self) -> Vec<(SourceId, Arc<dyn SourceRoot>)> {
        lock(&self.state)
            .watched
            .iter()
            .map(|one| (one.id, Arc::clone(&one.root)))
            .collect()
    }

    /// Gives the states of the sources at `now` to the outbox, which drops what is equal or older.
    pub(crate) fn publish(&self, now: Instant) {
        let states = lock(&self.states).all(now);
        self.outbox.put_sources(states);
    }
}

type SpawnFn = fn(String, Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// Spawns the detached folder picker thread.
fn spawn_picker(name: String, run: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    thread::Builder::new().name(name).spawn(run).map(|_| ())
}

/// Locks a mutex, also one that a panic has poisoned.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
