//! The thread `koma-scan` (D15 of the plan of step 11, pull request 7). So far only its inbox is here.
#![forbid(unsafe_code)]

use std::mem;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use koma_core::{Interrupt, SourceId};
use koma_library::scan_queue::{ScanQueue, ScanTask};
use koma_library::watch::WatchAction;

use crate::workers::lock;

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
    /// The queue may hold something that was not there at the last wait.
    news: bool,
    stopped: bool,
    /// Lets a test tell that the thread waits for news.
    #[cfg(test)]
    asleep: bool,
}

impl ScanInbox {
    /// Asks for a scan. Nothing after [`ScanInbox::stop`].
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Workers::scan, in the next commit, calls it")
    )]
    pub(crate) fn ask(&self, source: SourceId, action: WatchAction, by_user: bool) {
        if let Some(mut slots) = self.open() {
            slots.queue.ask(source, action, by_user);
        }
    }

    /// Asks for the clean-up. Nothing after [`ScanInbox::stop`].
    pub(crate) fn ask_clean_up(&self) {
        if let Some(mut slots) = self.open() {
            slots.queue.ask_clean_up();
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

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "koma-scan, in the next commit, waits here")
    )]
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

    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "koma-scan, in the next commit, takes here")
    )]
    /// Takes what is next, as [`ScanQueue::next`] does with the sources in `usable`, and notes it as running with a new
    /// [`Interrupt`]. Give it back with [`ScanInbox::done`].
    pub(crate) fn take(&self, playing: bool, usable: &[SourceId]) -> Option<(ScanTask, Interrupt)> {
        let mut slots = lock(&self.state);
        if slots.stopped {
            return None;
        }
        let task = slots
            .queue
            .next(playing, |source| usable.contains(&source))?;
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
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "koma-scan, in the next commit, calls it")
    )]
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

#[cfg(test)]
mod tests;
