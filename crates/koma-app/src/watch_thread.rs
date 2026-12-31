//! The threads `koma-watch-<n>`, one for each source (D15 and D18 of the plan of step 11, pull request 7): each looks at
//! the folder of its source, watches it, lists its folders for the Folder page and asks `koma-scan` for scans. It holds
//! no databases, so one that the system holds in a dead folder keeps nothing open (ADR-0074).
//!
//! What the interface gets of a listing: a `FolderListing` with the number of the visit, once the folder was read. A
//! listing that fails, that hangs or that is wished for a source that is Away sends nothing: the folder page shows
//! "No answer from the disk" by itself after 10 s without one, and a listing that comes later takes its place. A wish
//! that a newer one replaces before it was taken is never listed.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Instant;

use koma_core::{EntryKind, SourceId, SourceState, VPath};
use koma_library::scan::is_ignored_folder;
use koma_library::source_states::{Seen, WatchCall};
use koma_library::watch::{ListWish, WatchAction, WatchError, WatchInbox, WatchWork};
use koma_ui::data::FolderListing;

use crate::crash::catch_non_fatal;
use crate::outbox::Message;
use crate::source_root::SourceRoot;
use crate::workers::{Times, Workers, lock};

/// One watch thread: what it holds between two turns. It never reads the clock itself.
pub(crate) struct Watch {
    id: SourceId,
    root: Arc<dyn SourceRoot>,
    inbox: Arc<WatchInbox>,
    workers: Arc<Workers>,
    times: Times,
    clock: Box<dyn Fn() -> Instant + Send>,
    /// Dropped by `let_go` only.
    watcher: Option<Box<dyn Send>>,
    next_look: Instant,
    next_scan: Instant,
    /// The source cannot be watched completely, so it is scanned every hour.
    hourly: bool,
    /// The last try to watch found no folder.
    not_found: bool,
    /// The user was told that the source is not watched.
    told: bool,
}

impl Watch {
    /// The first look is due at once, the first scan by time after `times.scan`.
    pub(crate) fn new(
        id: SourceId,
        root: Arc<dyn SourceRoot>,
        inbox: Arc<WatchInbox>,
        workers: Arc<Workers>,
        clock: Box<dyn Fn() -> Instant + Send>,
    ) -> Self {
        let times = workers.times;
        let now = clock();
        Self {
            id,
            root,
            inbox,
            workers,
            times,
            clock,
            watcher: None,
            next_look: now,
            next_scan: now + times.scan,
            hourly: false,
            not_found: false,
            told: false,
        }
    }

    /// Does one turn after the other until the inbox is stopped.
    pub(crate) fn run(mut self) {
        // Without a rest: the first look is due, and a thread that was stopped already does nothing.
        let mut work = self.inbox.wait(Instant::now());
        while !work.stop {
            self.turn_caught(work);
            work = self.inbox.wait(self.until());
        }
        self.end();
    }

    /// The watcher goes, and whatever this thread asked for of a source that was removed meanwhile.
    fn end(&mut self) {
        self.let_go();
        self.workers.scans.forget(self.id);
    }

    /// When the next turn is due, if nothing arrives before.
    fn until(&self) -> Instant {
        if self.workers.is_playing() {
            self.next_look
        } else {
            self.next_look.min(self.next_scan)
        }
    }

    /// A turn that panics is given up, and the thread goes on.
    fn turn_caught(&mut self, work: WatchWork) {
        if catch_non_fatal(|| self.turn(work)).is_err() {
            tracing::warn!(
                source = self.id.0,
                "a watch thread gave up a turn that panicked"
            );
            // The call that panicked has ended: it must not count as hanging.
            lock(&self.workers.states).call_ended(self.id);
        }
    }

    /// Does what `work` says and what is due by the clock. It does not look at `work.stop`.
    fn turn(&mut self, work: WatchWork) {
        // `koma-scan` takes nothing of this source before the turn is over: a request that waits runs only once the
        // watcher is there, and all that this turn asks for is one scan.
        let workers = Arc::clone(&self.workers);
        let _held = workers.scans.hold(self.id);
        // First: these speak of the watcher there is now, not of one that this turn makes.
        if work.ended {
            self.let_go();
        }
        let failed = work.ended || work.incomplete;
        if failed {
            self.cannot_watch();
        }
        if work.error {
            // Events are lost, and on Windows the watcher may be dead without saying so.
            self.next_scan = self.next_scan.min(self.now() + self.times.hourly);
        }
        let mut seen = None;
        let now = self.now();
        if work.look || work.rewatch || now >= self.next_look {
            seen = Some(self.look(now));
        }
        // Before the watcher, because a page waits for it.
        if let Some(wish) = &work.list {
            self.list(wish);
        }
        // Only after a look: a watcher that could not be made is tried again with the next one.
        let watch = seen.is_some_and(|seen| {
            self.state() == SourceState::Connected
                && (seen != Seen::AsBefore
                    || work.rewatch
                    || (self.watcher.is_none() && !self.hourly))
        });
        let now = self.now();
        let due = now >= self.next_scan && !self.workers.is_playing();
        if due {
            // Before the calls, so that one that panics is not repeated at once.
            self.next_scan = now
                + if self.hourly {
                    self.times.hourly
                } else {
                    self.times.scan
                };
        }
        // A scan by time comes with a new watcher: one can die without saying so.
        let renew = due && !failed && self.state() == SourceState::Connected;
        let scan_now = (watch || renew) && self.new_watcher();
        if watch && scan_now {
            self.workers.scans.ask_back(self.id);
        }
        if due {
            // Not `ask_back`: else the waits of the jobs would be reset each time.
            self.ask(WatchAction::FullRescan);
        }
        // After the watcher is there, so that nothing that changes during the scan is lost.
        if let Some(action) = work.scan {
            self.ask(action);
        }
        self.publish();
    }

    /// Looks at the root and notes what it found.
    fn look(&mut self, now: Instant) -> Seen {
        // Before the call, so that one that panics is not repeated at once.
        self.next_look = now + self.times.look;
        let was = self.state();
        lock(&self.workers.states).look_begins(self.id, now);
        let look = self.root.look();
        // Once, when it goes, and not at every look.
        if let Err(error) = &look
            && was != SourceState::Away
        {
            tracing::warn!(source = self.id.0, %error, "cannot reach a source");
        }
        let now = self.now();
        // From the end: a look that takes longer than that would else be followed by the next at once, and the scans of
        // this source, which wait while the turn runs, could starve.
        self.next_look = now + self.times.look;
        let seen = lock(&self.workers.states).look_ended(self.id, look.ok(), now);
        self.publish();
        seen
    }

    /// Reads the folders of the wish from the disk, also those that are left out.
    fn list(&mut self, wish: &ListWish) {
        if self.state() == SourceState::Away {
            return;
        }
        self.call_begins(WatchCall::List);
        let listed = self.root.list(wish.folder.as_ref());
        lock(&self.workers.states).call_ended(self.id);
        let entries = match listed {
            Ok(entries) => entries,
            Err(error) => {
                tracing::warn!(source = self.id.0, %error, "cannot list a folder");
                return;
            }
        };
        let folders = entries
            .into_iter()
            .filter(|entry| entry.kind == EntryKind::Folder && !is_ignored_folder(&entry.name))
            .filter_map(|entry| {
                let path = match &wish.folder {
                    Some(folder) => format!("{}/{}", folder.path(), entry.name),
                    None => entry.name,
                };
                VPath::new(self.id, path).ok()
            })
            .collect();
        if self.watched() {
            self.workers.outbox.put_listing(FolderListing {
                visit: wish.visit,
                folders,
            });
        }
    }

    /// Lets the old watcher go and makes a new one. `true`: the source has to be scanned now.
    fn new_watcher(&mut self) -> bool {
        self.call_begins(WatchCall::Watch);
        self.let_go();
        let made = self.root.watch(&self.inbox);
        lock(&self.workers.states).call_ended(self.id);
        match made {
            Ok(watcher) => {
                self.watcher = Some(watcher);
                self.hourly = false;
                self.not_found = false;
                lock(&self.workers.states).set_hourly(self.id, false);
                self.next_scan = self.now() + self.times.scan;
                true
            }
            // The look found the folder, so it may be there at the next one. A source that is scanned every hour is not
            // tried again before that, so it is scanned now.
            Err(WatchError::PathNotFound) if !self.not_found => {
                self.not_found = true;
                self.hourly
            }
            Err(error) => {
                tracing::warn!(source = self.id.0, %error, "cannot watch a source");
                self.cannot_watch();
                true
            }
        }
    }

    /// Scans the source every hour from now on, and tells the user once.
    fn cannot_watch(&mut self) {
        self.hourly = true;
        lock(&self.workers.states).set_hourly(self.id, true);
        self.next_scan = self.next_scan.min(self.now() + self.times.hourly);
        if !self.told && self.watched() {
            self.told = true;
            let message = Message::NotWatched(self.id);
            self.workers
                .outbox
                .put(|updates| updates.messages.push(message));
        }
    }

    /// The only place where a watcher is dropped. A dead one of Linux panics then, and one of macOS joins a thread.
    fn let_go(&mut self) {
        let watcher = self.watcher.take();
        if catch_non_fatal(|| drop(watcher)).is_err() {
            tracing::warn!(
                source = self.id.0,
                "a folder watcher panicked when it was dropped"
            );
        }
    }

    fn ask(&self, action: WatchAction) {
        self.workers.scans.ask(self.id, action, false);
    }

    /// Whether the source was not removed meanwhile, and Koma does not end. Nothing is sent otherwise.
    fn watched(&self) -> bool {
        self.workers.inbox(self.id).is_some()
    }

    fn call_begins(&self, call: WatchCall) {
        let now = self.now();
        lock(&self.workers.states).call_begins(self.id, call, now);
    }

    fn state(&self) -> SourceState {
        let now = self.now();
        lock(&self.workers.states).state(self.id, now)
    }

    fn publish(&self) {
        self.workers.publish(self.now());
    }

    fn now(&self) -> Instant {
        (self.clock)()
    }
}

#[cfg(test)]
mod tests;
