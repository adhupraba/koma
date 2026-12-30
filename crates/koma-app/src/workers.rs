//! What the worker threads of Koma share, and who starts and ends them.
//!
//! So far there is one thread, `koma-store`. The inboxes of the watch threads are here already, so that a wish for a
//! listing has its place; the threads that wait on them come with pull request 7d.
#![forbid(unsafe_code)]

use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use koma_core::{Source, SourceFolder, SourceId};
use koma_db::Databases;
use koma_library::source_states::SourceStates;
use koma_library::watch::{ListWish, WatchInbox};

use crate::damage::mark_damaged;
use crate::online::Online;
use crate::outbox::{Message, Outbox};
use crate::store_thread::{self, StoreInbox};

/// A source with what its watch thread needs.
pub(crate) struct WatchedSource {
    /// The source.
    pub source: Source,
    /// The folders for which something was chosen.
    pub folders: Vec<SourceFolder>,
    /// Whether the library has a file of it.
    pub has_files: bool,
}

/// What the worker threads share. Its two locks are never held together, and neither is held over a call to the
/// databases, an inbox of a watch thread or the outbox.
pub struct Workers {
    pub(crate) outbox: Arc<Outbox>,
    store: StoreInbox,
    pub(crate) states: Mutex<SourceStates>,
    state: Mutex<State>,
    /// The data folder, for the mark of damage.
    folder: PathBuf,
    /// The mark is written.
    marked: AtomicBool,
    /// The user was told of damage.
    told: AtomicBool,
}

#[derive(Default)]
struct State {
    /// Set once: no thread starts and no inbox is made after it.
    stopping: bool,
    store: Option<JoinHandle<()>>,
    watched: Vec<Watched>,
}

struct Watched {
    id: SourceId,
    inbox: Arc<WatchInbox>,
}

impl Workers {
    /// No thread runs yet. What is asked of `koma-store` waits until [`Workers::databases_open`].
    #[must_use]
    pub fn new(outbox: Arc<Outbox>, online: Arc<Online>, folder: PathBuf) -> Self {
        Self {
            outbox,
            store: StoreInbox::new(online),
            states: Mutex::default(),
            state: Mutex::default(),
            folder,
            marked: AtomicBool::new(false),
            told: AtomicBool::new(false),
        }
    }

    /// Notes that a database is damaged, so that the next start checks and repairs, and tells the user once. Any worker
    /// thread may call it, at any time: it takes no lock of the workers and waits for none. It writes a file, so the
    /// thread of the interface must not.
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
    }

    /// The first frame is on the screen and both files were checked: `sound` is false when one of them is damaged.
    pub fn first_frame_drawn(&self, sound: bool) {
        if !sound {
            self.damaged();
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

    /// Ends the watch threads and lets none begin. `koma-store` goes on until [`Workers::finish_store`].
    pub fn stop(&self) {
        let watched = {
            let mut state = lock(&self.state);
            state.stopping = true;
            std::mem::take(&mut state.watched)
        };
        for one in watched {
            one.inbox.stop();
        }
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

    /// The sources there are now: the states and the inboxes follow them. A choice of folders that changed counts from
    /// `now`.
    pub(crate) fn set_sources(&self, sources: Vec<WatchedSource>, now: Instant) {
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
            let mut stay = Vec::new();
            for one in sources {
                let id = one.source.id;
                match watched.iter().find(|old| old.id == id) {
                    Some(old) => stay.push((Arc::clone(&old.inbox), one.folders)),
                    None => watched.push(Watched {
                        id,
                        inbox: Arc::new(WatchInbox::new(id, one.folders)),
                    }),
                }
            }
            state.watched = watched;
            (removed, stay)
        };
        for one in removed {
            one.inbox.stop();
        }
        for (inbox, folders) in stay {
            inbox.set_left_out(folders, now);
        }
    }

    /// Asks the watch thread of `source` for a listing. Nothing for a source that is not watched.
    pub(crate) fn list(&self, source: SourceId, wish: ListWish) {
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

    /// Gives the states of the sources at `now` to the outbox, which drops what is equal or older.
    pub(crate) fn publish(&self, now: Instant) {
        let states = lock(&self.states).all(now);
        self.outbox.put_sources(states);
    }
}

/// Locks a mutex, also one that a panic has poisoned.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
