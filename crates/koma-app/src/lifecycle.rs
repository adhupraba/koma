//! Window-lifecycle coordination that stays pure and unit-tested without a real GPU or window:
//! missing-GPU messages, the restore-question bridge between `koma-startup` and the UI thread,
//! and bounded worker join with post-first-frame hooks (step 11 design §4.5, §4.6; ADR-0066).
#![forbid(unsafe_code)]

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use koma_db::DbError;

use crate::startup::{Answer, Opened, Question};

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

/// Joins the start-up worker and then the artwork workers, both within one `limit`. A late artwork worker keeps nothing
/// open (ADR-0072) and is only logged, by the service: the result is that of the start-up worker, whatever `artwork`
/// answers.
pub fn join_workers(
    limit: Duration,
    startup: impl FnOnce(Duration) -> (bool, Option<StartupOutcome>),
    artwork: impl FnOnce(Duration) -> bool,
) -> (bool, Option<StartupOutcome>) {
    let began = Instant::now();
    let result = startup(limit);
    artwork(limit.saturating_sub(began.elapsed()));
    result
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
            let outcome = open();
            on_ready(&outcome);
            if let StartupOutcome::Opened(ref opened) = outcome
                && first_frame_rx.recv() == Ok(true)
            {
                after_first_frame(opened);
            }
            let _ = done_tx.send(outcome);
        })
        .map(|thread| StartupDriver {
            first_frame_tx: Some(first_frame_tx),
            done_rx,
            thread: Some(thread),
        })
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests;
