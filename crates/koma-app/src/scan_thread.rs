//! The thread `koma-scan` (D15 of the plan of step 11, pull request 7): it scans the sources and cleans up the library,
//! one request after the other. Other sources wait while the system holds it in a folder that does not answer.
#![forbid(unsafe_code)]

use std::mem;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use koma_core::{
    Entry, FileStat, Interrupt, JobStore, MediaSource, RandomAccess, SourceError, SourceId,
    SourceState, StoreError, VPath,
};
use koma_db::{Databases, DbError};
use koma_library::scan::{ScanReport, scan_folders, scan_source};
use koma_library::scan_queue::{ScanQueue, ScanTask};
use koma_library::source_states::SourceStates;
use koma_library::watch::WatchAction;
use koma_ui::data::ScanSummary;

use crate::crash::catch_non_fatal;
use crate::outbox::Message;
use crate::workers::{Workers, lock};

/// Longest rest: the end of playback and a slow look that came back are noticed by the clock only.
const REST: Duration = Duration::from_secs(30);

/// Where the other threads leave what `koma-scan` has to do, and how they end what it does.
///
/// A request is in the queue or it runs with its [`Interrupt`] noted here, and it goes from one to the other under one
/// hold of the lock. So a removal or the end of the program always finds it.
#[derive(Default)]
pub(crate) struct ScanInbox {
    state: Mutex<Slots>,
    news: Condvar,
}

#[derive(Default)]
struct Slots {
    queue: ScanQueue,
    /// What runs, and how to end it. No source: the clean-up.
    running: Option<(Option<SourceId>, Interrupt)>,
    /// The sources whose watch thread takes a turn.
    held: Vec<SourceId>,
    /// The queue may hold something that was not there at the last wait.
    news: bool,
    stopped: bool,
    /// Lets a test tell that the thread waits for news.
    #[cfg(test)]
    asleep: bool,
}

impl ScanInbox {
    /// Asks for a scan. Nothing after [`ScanInbox::stop`].
    pub(crate) fn ask(&self, source: SourceId, action: WatchAction, by_user: bool) {
        if let Some(mut slots) = self.open() {
            slots.queue.ask(source, action, by_user);
        }
    }

    /// Asks for a scan of a source that is back after it was away: the waits of its jobs are reset first. Nothing after
    /// [`ScanInbox::stop`].
    pub(crate) fn ask_back(&self, source: SourceId) {
        if let Some(mut slots) = self.open() {
            slots.queue.ask_back(source);
        }
    }

    /// Asks for the clean-up. Nothing after [`ScanInbox::stop`].
    pub(crate) fn ask_clean_up(&self) {
        if let Some(mut slots) = self.open() {
            slots.queue.ask_clean_up();
        }
    }

    /// Until the guard is dropped, [`ScanInbox::take`] gives no scan of `source`.
    pub(crate) fn hold(&self, source: SourceId) -> Held<'_> {
        lock(&self.state).held.push(source);
        Held {
            inbox: self,
            source,
        }
    }

    /// Drops what waits for a removed source and ends its scan.
    pub(crate) fn forget(&self, source: SourceId) {
        let mut slots = lock(&self.state);
        slots.queue.forget(source);
        if let Some((Some(running), interrupt)) = &slots.running
            && *running == source
        {
            interrupt.trigger();
        }
    }

    /// Ends what runs and the thread. No request is taken or given after it.
    pub(crate) fn stop(&self) {
        let mut slots = lock(&self.state);
        slots.stopped = true;
        if let Some((_, interrupt)) = &slots.running {
            interrupt.trigger();
        }
        self.news.notify_one();
    }

    /// Waits until there is news or until `until`. `false`: the thread has to end.
    pub(crate) fn wait(&self, until: Instant) -> bool {
        let mut slots = lock(&self.state);
        loop {
            if slots.stopped {
                return false;
            }
            if mem::take(&mut slots.news) {
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            #[cfg(test)]
            {
                slots.asleep = true;
            }
            slots = self
                .news
                .wait_timeout(slots, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Takes what is next, as [`ScanQueue::next`] does with the sources in `usable`, and notes it as running with a new
    /// [`Interrupt`]. Give it back with [`ScanInbox::done`].
    pub(crate) fn take(&self, playing: bool, usable: &[SourceId]) -> Option<(ScanTask, Interrupt)> {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return None;
        }
        let Slots { queue, held, .. } = &mut *slots;
        let task = queue.next(playing, |source| {
            usable.contains(&source) && !held.contains(&source)
        })?;
        let source = match &task {
            ScanTask::CleanUp => None,
            ScanTask::Scan { source, .. } => Some(*source),
        };
        let interrupt = Interrupt::new();
        slots.running = Some((source, interrupt.clone()));
        // So that the next wait returns at once and the queue is looked at again.
        slots.news = true;
        Some((task, interrupt))
    }

    /// What was taken has ended.
    pub(crate) fn done(&self) {
        lock(&self.state).running = None;
    }

    /// The slots, to add a request to their queue, and the thread is told. `None` once stopped.
    fn open(&self) -> Option<MutexGuard<'_, Slots>> {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return None;
        }
        slots.news = true;
        // The thread cannot go on before the request is added: it needs the lock.
        self.news.notify_one();
        Some(slots)
    }
}

/// What [`ScanInbox::hold`] gives.
#[must_use]
pub(crate) struct Held<'a> {
    inbox: &'a ScanInbox,
    source: SourceId,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut slots = lock(&self.inbox.state);
        slots.held.retain(|&one| one != self.source);
        // The wait that passed it over has taken its news.
        if slots.queue.waits(self.source) {
            slots.news = true;
            self.inbox.news.notify_one();
        }
    }
}

/// Runs `koma-scan` until [`ScanInbox::stop`].
pub(crate) fn run(databases: Arc<Databases>, workers: Arc<Workers>) {
    let scans = Scans {
        databases,
        workers,
        rest: REST,
    };
    while scans.step_caught() {}
}

/// One step without a rest, for the tests of the watch threads.
#[cfg(test)]
pub(crate) fn step_once(databases: &Arc<Databases>, workers: &Arc<Workers>) -> bool {
    let scans = Scans {
        databases: Arc::clone(databases),
        workers: Arc::clone(workers),
        rest: Duration::ZERO,
    };
    scans.step_caught()
}

/// What the thread holds between two steps.
struct Scans {
    databases: Arc<Databases>,
    workers: Arc<Workers>,
    rest: Duration,
}

impl Scans {
    /// A step that panics is given up, and the thread goes on. The request left the queue before it ran, so it is not
    /// repeated.
    fn step_caught(&self) -> bool {
        catch_non_fatal(|| self.step()).unwrap_or_else(|_| {
            lock(&self.workers.states).set_scanning(None);
            self.workers.scans.done();
            true
        })
    }

    /// Waits for news and does one request. `false` ends the thread.
    fn step(&self) -> bool {
        let workers = &self.workers;
        if !workers.scans.wait(Instant::now() + self.rest) {
            return false;
        }
        // After the wait took the news: what changes from here on is news for the next one.
        let playing = self.databases.playing_item().is_some();
        let usable: Vec<SourceId> = lock(&workers.states)
            .all(Instant::now())
            .sources
            .into_iter()
            .filter(|one| one.state == SourceState::Connected)
            .map(|one| one.id)
            .collect();
        if let Some((task, interrupt)) = workers.scans.take(playing, &usable) {
            match task {
                ScanTask::CleanUp => self.clean_up(),
                ScanTask::Scan {
                    source,
                    action,
                    by_user,
                    back,
                } => self.scan(source, &action, by_user, back, &interrupt),
            }
        }
        true
    }

    fn scan(
        &self,
        source: SourceId,
        action: &WatchAction,
        by_user: bool,
        back: bool,
        interrupt: &Interrupt,
    ) {
        let workers = &self.workers;
        // Removed since it was taken.
        let Some(root) = workers.root(source) else {
            workers.scans.done();
            return;
        };
        lock(&workers.states).set_scanning(Some(source));
        workers.publish(Instant::now());
        if back {
            let reset = self.databases.retry_source(source).map(|()| true);
            if self.noted(Some(source), reset).is_some() {
                // Even when the scan finds nothing new, jobs that waited for this source are ready now.
                workers.jobs.wake();
            }
        }
        // Read for each scan, so that shows that were copied one after the other keep their order in Recently added.
        let now = SystemTime::now();
        let report = catch_non_fatal(|| {
            let media = Timed {
                media: root.media(),
                states: &workers.states,
            };
            let databases: &Databases = &self.databases;
            match action {
                WatchAction::FullRescan => scan_source(source, &media, databases, now, interrupt),
                WatchAction::ScanFolders(folders) => {
                    scan_folders(folders, &media, databases, now, interrupt)
                }
            }
        });
        lock(&workers.states).set_scanning(None);
        workers.scans.done();
        workers.publish(Instant::now());
        self.ended_scan(source, by_user, report, interrupt);
    }

    /// What follows the end of a scan.
    fn ended_scan(
        &self,
        source: SourceId,
        by_user: bool,
        report: thread::Result<Result<ScanReport, StoreError>>,
        interrupt: &Interrupt,
    ) {
        let workers = &self.workers;
        // Also of a scan that was stopped: the library is damaged all the same.
        if matches!(report, Ok(Err(StoreError::Damaged))) {
            workers.damaged();
        }
        // Before the report is looked at: a scan that was stopped looks like one of a source that is away.
        if interrupt.is_triggered() {
            return;
        }
        // Of a scan that failed it is only known that batches may be saved.
        let failed = ScanReport {
            available: true,
            ..ScanReport::default()
        };
        match report {
            Ok(Ok(report)) => {
                let counts = [report.added, report.changed, report.returned, report.gone];
                let changed = counts.iter().any(|&count| count > 0);
                self.ended(source, by_user, report, changed);
            }
            // No `ScanDone`: the message about the damage ends the wait of the user.
            Ok(Err(StoreError::Damaged)) => self.library_changed(),
            Ok(Err(error)) => {
                tracing::warn!(source = source.0, %error, "the scan failed");
                self.ended(source, by_user, failed, true);
            }
            Err(_) => {
                tracing::warn!(source = source.0, "the scan panicked");
                self.ended(source, by_user, failed, true);
            }
        }
    }

    /// Tells what follows a scan that was not stopped. One that is incomplete is repeated with the next scan of the
    /// source, not at once.
    fn ended(&self, source: SourceId, by_user: bool, report: ScanReport, changed: bool) {
        let workers = &self.workers;
        if report.available {
            let found = self.databases.has_files(source);
            if let Some(has_files) = self.noted(Some(source), found) {
                lock(&workers.states).set_has_files(source, has_files);
            }
        }
        if changed {
            self.library_changed();
        }
        if by_user {
            let summary = ScanSummary {
                source,
                available: report.available,
                added: report.added,
                returned: report.returned,
                missing: report.gone,
                complete: report.complete,
            };
            workers
                .outbox
                .put(|updates| updates.messages.push(Message::ScanDone(summary)));
        }
        // So that the state follows at once. A look asks for a scan only of a source that was not Connected, so this is
        // no loop.
        if !report.available {
            workers.look_again(source);
        }
    }

    /// One step of the clean-up for each round, so that stop, damage and playback act between two steps. After an error
    /// it is not asked for again.
    fn clean_up(&self) {
        let more = self.databases.clean_up(SystemTime::now());
        self.workers.scans.done();
        if self.noted(None, more) == Some(true) {
            self.workers.scans.ask_clean_up();
        }
    }

    fn library_changed(&self) {
        self.workers
            .outbox
            .put(|updates| updates.library_changed = true);
        self.workers.jobs.wake();
    }

    /// What the databases gave. An error is logged, and damage is noted.
    fn noted(&self, source: Option<SourceId>, result: Result<bool, DbError>) -> Option<bool> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                let source = source.map(|id| id.0);
                tracing::warn!(source, %error, "koma-scan could not use the databases");
                if matches!(error, DbError::Damaged(_)) {
                    self.workers.damaged();
                }
                None
            }
        }
    }
}

/// The source of a scan, which notes when a listing begins and ends, so that one that hangs is shown. No lock is held
/// during the listing.
struct Timed<'a> {
    media: &'a dyn MediaSource,
    states: &'a Mutex<SourceStates>,
}

impl MediaSource for Timed<'_> {
    fn list_with_stat(
        &self,
        dir: Option<&VPath>,
    ) -> Result<Vec<(Entry, Option<FileStat>)>, SourceError> {
        lock(self.states).listing_begins(Instant::now());
        let listed = self.media.list_with_stat(dir);
        lock(self.states).listing_ended();
        listed
    }

    fn open(
        &self,
        path: &VPath,
        interrupt: Interrupt,
    ) -> Result<Box<dyn RandomAccess>, SourceError> {
        self.media.open(path, interrupt)
    }
}

#[cfg(test)]
pub(crate) mod tests;
