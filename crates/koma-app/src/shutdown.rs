//! The shutdown sequence (ADR-0066): what has to happen, in the order of its stages, with one time limit for all.

use std::io;
use std::thread;
use std::time::Duration;

/// ADR-0066: Koma ends after this time in any case.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(3);

/// The stages, in the order in which they run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    /// No new commands are taken, and the workers are interrupted.
    Commands,
    /// The position is saved and the player stops.
    Playback,
    /// The workers are joined.
    Workers,
    /// The images and the renderer go.
    Pictures,
    /// The player goes.
    Player,
    /// The databases are closed.
    Databases,
    /// The window and the GPU device go.
    Window,
    /// The last stage. No part adds a step to it: the session marker, the log and the lock go after the shutdown, in
    /// `run::run`.
    End,
}

/// What one part does in its stage, with the time that is left.
type StageStep<'a> = Box<dyn FnOnce(Duration) + 'a>;

/// What is left to do, and the time it has. The steps run on the calling thread, because Slint's images and the window
/// belong to it.
pub struct Shutdown<'a> {
    limit: Duration,
    clock: &'a dyn Fn() -> Duration,
    begun: Option<Duration>,
    steps: Vec<(Stage, StageStep<'a>)>,
}

impl<'a> Shutdown<'a> {
    /// A shutdown that may take `limit`. `clock` tells the time since any fixed moment.
    #[must_use]
    pub fn new(limit: Duration, clock: &'a dyn Fn() -> Duration) -> Shutdown<'a> {
        Shutdown {
            limit,
            clock,
            begun: None,
            steps: Vec::new(),
        }
    }

    /// Adds what to do in `stage`. It gets the time that is left. Steps of one stage run in the order they were added.
    pub fn on(&mut self, stage: Stage, step: impl FnOnce(Duration) + 'a) {
        self.steps.push((stage, Box::new(step)));
    }

    /// Runs the steps up to and with `last` that have not run yet, and returns the stages in which one panicked. A panic
    /// stops no other step. The time counts from the first call.
    pub fn run_through(&mut self, last: Stage) -> Vec<Stage> {
        let begun = *self.begun.get_or_insert_with(self.clock);
        // Stable, so the steps of one stage keep their order.
        self.steps.sort_by_key(|(stage, _)| *stage);
        let due = self.steps.partition_point(|(stage, _)| *stage <= last);
        let mut failed = Vec::new();
        for (stage, step) in self.steps.drain(..due) {
            let spent = (self.clock)().saturating_sub(begun);
            let left = self.limit.saturating_sub(spent);
            if crate::crash::catch_non_fatal(|| step(left)).is_err() {
                failed.push(stage);
            }
        }
        failed.dedup();
        failed
    }
}

/// Starts the thread `koma-watchdog`, which calls `expired` after `limit`. Nothing disarms it: it ends with the
/// process.
///
/// # Errors
/// When the thread cannot be started.
pub fn start_watchdog(limit: Duration, expired: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new()
        .name("koma-watchdog".to_owned())
        .spawn(move || {
            thread::sleep(limit);
            expired();
        })
        .map(|_| ())
}

#[cfg(test)]
mod tests;
