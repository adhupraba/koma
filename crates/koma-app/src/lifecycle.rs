//! Window-lifecycle coordination that stays pure and unit-tested without a real GPU or window:
//! missing-GPU messages, the restore-question bridge between `koma-startup` and the UI thread,
//! bounded worker join with post-first-frame hooks, and what becomes of the databases at the end
//! (step 11 design §4.5, §4.6; ADR-0066, ADR-0074).
#![forbid(unsafe_code)]

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use koma_db::{Databases, DbError};

use crate::crash::catch_non_fatal;
use crate::run::Ended;
use crate::shutdown::{Shutdown, Stage};
use crate::startup::{Answer, Opened, Question};
use crate::workers::{Workers, lock};

/// Documentation URL shown when no supported graphics API (hardware or software) can be opened.
pub const PLATFORMS_DOC_URL: &str =
    "https://github.com/adhupraba/koma/blob/main/docs/platforms.md#when-a-requirement-is-not-met";

/// Maximum time shutdown stage 3 waits for non-store workers (ADR-0066).
pub const WORKER_JOIN_LIMIT: Duration = Duration::from_millis(500);

/// Title and body for the native error dialog when no supported GPU API is available.
#[must_use]
pub fn no_gpu_message(os: &str) -> (&'static str, String) {
    let api = match os {
        "windows" => "Direct3D 12",
        "macos" => "Metal",
        _ => "Vulkan",
    };
    let body = format!(
        "Koma needs a working {api} graphics driver (hardware or software) to open its window. \
         See {PLATFORMS_DOC_URL} for platform requirements."
    );
    ("Koma cannot start", body)
}

/// Outcome returned by the `koma-startup` worker thread.
pub enum StartupOutcome {
    /// Both databases opened successfully.
    Opened(Box<Opened>),
    /// The user quit at the database recovery question, or shutdown cancelled start-up.
    Quit,
    /// The startup worker panicked before reporting an outcome.
    Panicked,
    /// Opening the databases failed.
    Failed(DbError),
    /// The databases opened, but `koma-store` could not be started. They are closed again.
    NoStore(io::ErrorKind),
}

struct BridgeState {
    cancelled: bool,
    pending: Option<SyncSender<Answer>>,
}

/// One-shot request/reply bridge forwarding restore questions from `koma-startup` to the UI thread.
///
/// Cancelling in shutdown stage 1 immediately unblocks any waiting question with [`Answer::Quit`]
/// and answers every subsequent question with [`Answer::Quit`] without touching the UI.
pub struct QuestionBridge {
    state: Mutex<BridgeState>,
    on_question: Box<dyn Fn(Question) + Send + Sync>,
}

impl QuestionBridge {
    /// Creates a bridge whose `on_question` callback schedules the recovery sheet on the UI thread.
    #[must_use]
    pub fn new(on_question: impl Fn(Question) + Send + Sync + 'static) -> Self {
        Self {
            state: Mutex::new(BridgeState {
                cancelled: false,
                pending: None,
            }),
            on_question: Box::new(on_question),
        }
    }

    /// Asks the user about `user.db`, blocking the worker thread until the UI answers or cancels.
    #[must_use]
    pub fn ask(&self, question: Question) -> Answer {
        let rx = {
            let mut state = lock(&self.state);
            if state.cancelled {
                return Answer::Quit;
            }
            let (tx, rx) = mpsc::sync_channel(1);
            state.pending = Some(tx);
            rx
        };
        (self.on_question)(question);
        rx.recv().unwrap_or(Answer::Quit)
    }

    /// Delivers the user's answer to the currently waiting question, if any.
    pub fn answer(&self, answer: Answer) {
        let pending = lock(&self.state).pending.take();
        if let Some(tx) = pending {
            let _ = tx.send(answer);
        }
    }

    /// Cancels waiting and future questions with [`Answer::Quit`] (shutdown stage 1).
    pub fn cancel(&self) {
        let pending = {
            let mut state = lock(&self.state);
            state.cancelled = true;
            state.pending.take()
        };
        if let Some(tx) = pending {
            let _ = tx.send(Answer::Quit);
        }
    }

    /// Whether [`cancel`](Self::cancel) has already been called.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        lock(&self.state).cancelled
    }
}

/// Owns the `koma-startup` worker thread, its first-frame gate, and its bounded join channel.
pub struct StartupDriver {
    first_frame_tx: Option<SyncSender<bool>>,
    done_rx: Receiver<StartupOutcome>,
    thread: Option<JoinHandle<()>>,
}

impl StartupDriver {
    /// Spawns `koma-startup` to run `open`, report completion via `on_done`, wait for the first
    /// frame (or cancellation), and run `after_first_frame` off the UI thread before exiting.
    ///
    /// # Errors
    /// Returns an IO error when the system cannot spawn the thread.
    pub fn start(
        open: impl FnOnce() -> StartupOutcome + Send + 'static,
        on_ready: impl FnOnce(&StartupOutcome) + Send + 'static,
        after_first_frame: impl FnOnce(&Opened) + Send + 'static,
    ) -> io::Result<Self> {
        start_boxed(
            Box::new(open),
            Box::new(on_ready),
            Box::new(after_first_frame),
        )
    }

    /// Signals that the first frame has been drawn so post-first-frame work (integrity check) may run.
    pub fn signal_first_frame(&mut self) {
        if let Some(tx) = self.first_frame_tx.take() {
            let _ = tx.send(true);
        }
    }

    /// Unblocks the worker without running post-first-frame work (shutdown stage 1).
    pub fn cancel_wait(&mut self) {
        if let Some(tx) = self.first_frame_tx.take() {
            let _ = tx.send(false);
        }
    }

    /// Waits up to `limit` for `koma-startup` to exit.
    ///
    /// Returns `(true, Some(outcome))` when joined cleanly, `(true, None)` if already joined or
    /// the worker panicked, or `(false, None)` when the deadline expired (the thread is kept
    /// unjoined per ADR-0066).
    pub fn join_within(&mut self, limit: Duration) -> (bool, Option<StartupOutcome>) {
        self.cancel_wait();
        let Some(handle) = self.thread.take() else {
            return (true, None);
        };
        match self.done_rx.recv_timeout(limit) {
            Ok(outcome) => {
                let _ = handle.join();
                (true, Some(outcome))
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = handle.join();
                (true, Some(StartupOutcome::Panicked))
            }
            Err(RecvTimeoutError::Timeout) => {
                self.thread = Some(handle);
                (false, None)
            }
        }
    }
}

/// Joins the workers, all within one `limit`, in the order of ADR-0074: the start-up worker, those that write to the
/// databases (`koma-scan`), the artwork workers and the threads of the sources.
///
/// The result is `false` when the start-up worker or a writer is late, because either keeps the databases. A late
/// artwork worker (ADR-0072) or thread of a source keeps nothing open; its own join logs it.
pub fn join_workers(
    limit: Duration,
    startup: impl FnOnce(Duration) -> (bool, Option<StartupOutcome>),
    writers: impl FnOnce(Duration) -> bool,
    artwork: impl FnOnce(Duration) -> bool,
    watchers: impl FnOnce(Duration),
) -> (bool, Option<StartupOutcome>) {
    let began = Instant::now();
    let left = || limit.saturating_sub(began.elapsed());
    let (started, outcome) = startup(limit);
    let wrote = writers(left());
    artwork(left());
    watchers(left());
    (started && wrote, outcome)
}

/// Stages 1 to 3 of the end for the threads that can hold the databases, and the result of [`join_workers`]. Call it
/// once, from one thread.
///
/// The order matters. No thread may start once `koma-store` is being ended, or nobody would join it. The open question is
/// answered before the start-up worker is joined, or that worker would be late. `koma-store` ends before [`settle`], or
/// its hold of the databases would keep them open.
pub fn end_workers(
    workers: &Workers,
    question: &QuestionBridge,
    driver: &mut StartupDriver,
    artwork: impl FnOnce(Duration) -> bool,
) -> (bool, Option<StartupOutcome>) {
    workers.stop();
    question.cancel();
    // Stage 2: what the user changed is saved.
    workers.finish_store();
    join_workers(
        WORKER_JOIN_LIMIT,
        |limit| driver.join_within(limit),
        |limit| workers.join_writers(limit),
        artwork,
        |limit| {
            workers.join_watchers(limit);
        },
    )
}

/// What `open_databases_in` gave, as the outcome of the start-up worker. Logs an error.
///
/// `serve` starts `koma-store`, which uses the databases while Koma runs. Without it no page would get data and nothing
/// that the user changes would be saved, so Koma does not go on, and the databases are closed.
pub fn outcome_of(
    result: Result<Option<Opened>, DbError>,
    // Not generic: the coverage gate counts the arms of each instance of a generic function on their own.
    serve: &dyn Fn(&Arc<Databases>) -> io::Result<()>,
) -> StartupOutcome {
    match result {
        // Without the thread `opened` is dropped here, which closes the databases.
        Ok(Some(opened)) => match serve(&opened.databases) {
            Ok(()) => StartupOutcome::Opened(Box::new(opened)),
            Err(error) => {
                let kind = error.kind();
                tracing::error!(?kind, "cannot start koma-store");
                StartupOutcome::NoStore(kind)
            }
        },
        Ok(None) => StartupOutcome::Quit,
        Err(error) => {
            tracing::error!(%error, "cannot open the databases");
            StartupOutcome::Failed(error)
        }
    }
}

/// Takes the databases back from the start-up worker, to be closed by [`close_databases`], and says how the run ended.
/// `joined` says whether the start-up worker has ended. Call it after every thread that holds the databases was joined.
///
/// The run is [`Ended::Unjoined`] when a worker is late or a clone of the databases is left: they stay open, and the
/// session marker and the lock stay (ADR-0066, ADR-0074).
///
/// The second value is an error when the databases could not be opened or the start-up worker panicked.
pub fn settle(
    joined: bool,
    outcome: Option<StartupOutcome>,
) -> (Option<Databases>, anyhow::Result<Ended>) {
    if !joined {
        tracing::warn!("a worker did not exit in time; keeping databases and lock");
        return (None, Ok(Ended::Unjoined));
    }
    match outcome {
        Some(StartupOutcome::Opened(opened)) => {
            // The proof that no thread is left that could write.
            if let Some(databases) = Arc::into_inner(opened.databases) {
                (Some(databases), Ok(Ended::Normally))
            } else {
                tracing::error!("a thread still holds the databases; keeping them and the lock");
                (None, Ok(Ended::Unjoined))
            }
        }
        Some(StartupOutcome::Quit) | None => (None, Ok(Ended::Quit)),
        Some(StartupOutcome::Panicked) => (
            None,
            Err(anyhow::anyhow!("database startup worker panicked")),
        ),
        Some(StartupOutcome::Failed(error)) => {
            (None, Err(error).context("cannot open the databases"))
        }
        Some(StartupOutcome::NoStore(kind)) => (
            None,
            Err(anyhow::anyhow!(
                "cannot start the thread koma-store: {kind}"
            )),
        ),
    }
}

/// Adds stage 6 of the end: the databases that [`settle`] gave, if any, are closed.
pub fn close_databases(shutdown: &mut Shutdown<'_>, databases: Option<Databases>) {
    if let Some(databases) = databases {
        shutdown.on(Stage::Databases, move |_| {
            // Nothing is lost when it fails: the logs of the databases are read at the next start.
            let closed = databases.close();
            tracing::info!(?closed, "databases closed");
        });
    }
}

/// How the run ended when the event loop gave `looped`. A worker that is left counts before an error of the loop: the
/// databases, the session marker and the lock must then stay (ADR-0066). That the loop failed is logged then.
///
/// # Errors
/// That of the event loop, or else that of `ended`.
pub fn ended_with(
    looped: anyhow::Result<()>,
    ended: anyhow::Result<Ended>,
) -> anyhow::Result<Ended> {
    match ended {
        Ok(Ended::Unjoined) => {
            if looped.is_err() {
                // No error text: that of the window system can hold a path.
                tracing::error!("the event loop failed");
            }
            ended
        }
        ended => looped.and(ended),
    }
}

type OpenFn = Box<dyn FnOnce() -> StartupOutcome + Send>;
type ReadyFn = Box<dyn FnOnce(&StartupOutcome) + Send>;
type AfterFrameFn = Box<dyn FnOnce(&Opened) + Send>;

fn start_boxed(
    open: OpenFn,
    on_ready: ReadyFn,
    after_first_frame: AfterFrameFn,
) -> io::Result<StartupDriver> {
    let (first_frame_tx, first_frame_rx) = mpsc::sync_channel(1);
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("koma-startup".to_owned())
        .spawn(move || {
            // A panic is caught, so that the splash ends and the outcome, with the databases, is not lost (ADR-0066).
            let outcome = catch_non_fatal(open).unwrap_or(StartupOutcome::Panicked);
            on_ready(&outcome);
            if let StartupOutcome::Opened(ref opened) = outcome
                && first_frame_rx.recv() == Ok(true)
            {
                let _ = catch_non_fatal(|| after_first_frame(opened));
            }
            let _ = done_tx.send(outcome);
        })
        .map(|thread| StartupDriver {
            first_frame_tx: Some(first_frame_tx),
            done_rx,
            thread: Some(thread),
        })
}

#[cfg(test)]
mod tests;
