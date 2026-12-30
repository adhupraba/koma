//! Worker threads that can be waited for with a limit (ADR-0066).
#![forbid(unsafe_code)]

use std::convert::Infallible;
use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Starts one thread with this name. Replaced by the tests, which need a system that refuses.
type Spawn = Box<dyn Fn(String, Box<dyn FnOnce() + Send>) -> io::Result<JoinHandle<()>> + Send>;

/// Threads that are waited for together.
pub(crate) struct ThreadGroup {
    spawn: Spawn,
    handles: Vec<JoinHandle<()>>,
    /// Each thread holds a clone until it has ended.
    alive: Sender<Infallible>,
    /// Nothing is sent: it closes when the last clone of `alive` is gone.
    ended: Receiver<Infallible>,
}

impl ThreadGroup {
    /// A group without threads, which starts them with `spawn`.
    pub(crate) fn new(spawn: Spawn) -> Self {
        let (alive, ended) = mpsc::channel();
        Self {
            spawn,
            handles: Vec::new(),
            alive,
            ended,
        }
    }

    /// A group whose threads the system starts.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "koma-scan, in the next commit, is started by it")
    )]
    pub(crate) fn system() -> Self {
        Self::new(Box::new(|name, run| {
            thread::Builder::new().name(name).spawn(run)
        }))
    }

    /// Starts a thread that runs `run`. Handles of threads that have finished are dropped first, so that a group that
    /// lives long does not keep one for each thread it ever had.
    ///
    /// # Errors
    /// When the system cannot start the thread. `run` is dropped then.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "koma-scan, in the next commit, is started by it")
    )]
    pub(crate) fn start(&mut self, name: String, run: Box<dyn FnOnce() + Send>) -> io::Result<()> {
        self.handles.retain(|handle| !handle.is_finished());
        let alive = self.alive.clone();
        let run = Box::new(move || {
            // What `run` holds, such as the databases, is dropped when this call returns: before `alive`, so that a
            // thread that counts as ended holds nothing.
            run();
            drop(alive);
        });
        (self.spawn)(name, run).map(|handle| self.handles.push(handle))
    }

    /// Whether all threads ended within `limit`. Late ones are logged by their name, and are not waited for any more.
    pub(crate) fn join_within(self, limit: Duration) -> bool {
        let Self {
            handles,
            alive,
            ended,
            ..
        } = self;
        drop(alive);
        // Nothing is ever sent: this returns when the last thread has ended, or with the limit.
        if ended.recv_timeout(limit) == Err(RecvTimeoutError::Timeout) {
            let late: Vec<&str> = handles
                .iter()
                .filter(|handle| !handle.is_finished())
                .filter_map(|handle| handle.thread().name())
                .collect();
            tracing::warn!(?late, "worker threads did not exit in time");
            return false;
        }
        for handle in handles {
            // A panic of a worker was caught or reported by the crash hook.
            let _ = handle.join();
        }
        true
    }
}

#[cfg(test)]
mod tests;
