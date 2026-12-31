//! Joins the parts: Koma starts, opens its window (or runs headlessly in tests), and ends safely.

use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Context;
use koma_artwork::STORE_BYTES;
use koma_core::Redacted;
use koma_net::{CacheError, DiskCache};
use koma_platform::{
    AppDirs, DirsError, HandoverError, InstanceError, create_private, resolve_launch_path,
};
use tracing::Level;

use crate::cli::Launch;
use crate::crash::CrashFolder;
use crate::lifecycle::{StartupOutcome, close_databases, outcome_of, settle};
use crate::logfile::{LOG_FILE_BYTES, LOG_FILES, LogFiles};
use crate::logging::{LogLines, LogThread, WAITING_LINES};
use crate::session::Session;
use crate::shutdown::{SHUTDOWN_LIMIT, Shutdown, Stage, start_watchdog};
use crate::startup::{Answer, DataFolder, Question, open_databases_in};

/// Size limit for the provider answer cache (24-hour entries, Task 23 **[Call]**).
const ANSWERS_BYTES: u64 = 128 * 1024 * 1024;

/// Context passed to the session runner once folders, lock, log, and session marker are ready.
pub struct SessionContext<'a> {
    /// Path to the locked data folder.
    pub data_path: &'a Path,
    /// Product version string.
    pub version: &'a str,
    /// Command-line launch options.
    pub launch: &'a Launch,
    /// Marks the start-up as succeeded after databases open and the first frame renders. [`run`] ends it, so the
    /// session runner has no end of its own to remember.
    pub session: Arc<Session>,
    /// Called on the watchdog thread if shutdown exceeds 3 s.
    pub expired: fn(),
    /// The cache of provider answers, when its folder can be used.
    pub answers: Option<DiskCache>,
    /// The store of pictures, when its folder can be used.
    pub pictures: Option<DiskCache>,
}

/// Callback that notifies an already-running Koma instance of a second launch.
type NotifyFn<'a> = &'a dyn Fn(Option<&Path>, Option<&str>) -> Result<(), HandoverError>;

/// What the program takes from outside, so that a test can give its own.
pub struct Host<'a> {
    /// Where the folders are.
    pub dirs: &'a dyn Fn() -> Result<AppDirs, DirsError>,
    /// Installs the crash reporter, with the version.
    pub on_panic: &'a dyn Fn(CrashFolder, &str),
    /// Makes these lines the log of the program, up to this level.
    pub subscribe: &'a dyn Fn(LogLines, Level),
    /// Reads the activation token from the launching environment.
    pub activation_token: &'a dyn Fn() -> Option<String>,
    /// Notifies an already-running Koma instance to raise its window and optionally open `file`.
    pub notify_running: NotifyFn<'a>,
    /// Runs the application session (real window or headless fake).
    pub run_session: &'a dyn Fn(SessionContext<'_>) -> anyhow::Result<Ended>,
    /// Called on the watchdog's thread 3 s after the shutdown began, unless the process has ended by then.
    pub expired: fn(),
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Koma started and ended cleanly.
    Normally,
    /// Another Koma runs and could not be reached. Nothing was touched.
    AlreadyRunning,
    /// Another Koma runs and received the activation request. Nothing was touched.
    HandedOver,
    /// The user quit at the question about `user.db`.
    Quit,
    /// A worker did not exit within the shutdown limit; databases and lock stay held until exit.
    Unjoined,
}

/// Starts Koma and ends it again.
///
/// The order is fixed: folders, crash reporter, the single-instance lock (handing over to the
/// running instance when already held), log, session marker, session runner, end of the session marker,
/// end of the log, and last the lock. A worker that could not be joined keeps the marker and the lock
/// (ADR-0066).
///
/// # Errors
/// What stops Koma from starting. The messages hold no path.
pub fn run(launch: &Launch, version: &str, host: &Host<'_>) -> anyhow::Result<Ended> {
    let dirs = (host.dirs)()?;
    let reports = CrashFolder::new(&dirs.crashes);
    (host.on_panic)(reports.clone(), version);
    let data = match DataFolder::take(&dirs.data) {
        Ok(data) => data,
        Err(InstanceError::AlreadyRunning) => {
            let cwd = std::env::current_dir().ok();
            let file = launch
                .file
                .as_deref()
                .map(|path| resolve_launch_path(path, cwd.as_deref()));
            let token = (host.activation_token)();
            return if (host.notify_running)(file.as_deref(), token.as_deref()).is_ok() {
                Ok(Ended::HandedOver)
            } else {
                Ok(Ended::AlreadyRunning)
            };
        }
        Err(error) => return Err(error).context("cannot use the data folder"),
    };
    // Without a usable log folder Koma goes on without a log.
    let log = LogFiles::open(&dirs.logs, LOG_FILE_BYTES, LOG_FILES)
        .and_then(|files| LogThread::start(Box::new(files), WAITING_LINES))
        .ok();
    if let Some(log) = &log {
        (host.subscribe)(log.lines(), launch.log_level.unwrap_or(Level::INFO));
    }
    let ended = run_in_session(launch, version, host, &data, &reports, &dirs.cache);
    if let Some(log) = log {
        log.finish();
    }
    // The lock is the last to go; an unjoined worker keeps it until process exit (ADR-0066).
    if matches!(ended, Ok(Ended::Unjoined)) {
        std::mem::forget(data);
    } else {
        drop(data);
    }
    ended
}

/// The part of the run that has a session marker.
fn run_in_session(
    launch: &Launch,
    version: &str,
    host: &Host<'_>,
    data: &DataFolder,
    reports: &CrashFolder,
    cache: &Path,
) -> anyhow::Result<Ended> {
    let (session, previous) = Session::begin(data.path());
    let crashed = reports.take_unseen();
    // Values are worked out before the macros: with tracing's `log` feature, which the workspace build turns on, a field
    // expression is written out twice and the coverage gate counts the copy that never runs.
    let file = launch.file.as_deref().map(Redacted::path);
    tracing::info!(
        version,
        safe_mode = launch.safe_mode,
        ?file,
        ?previous,
        crashed,
        "starting"
    );
    let session = Arc::new(session);
    let (pictures, answers) = open_caches(cache);
    let context = SessionContext {
        data_path: data.path(),
        version,
        launch,
        session: Arc::clone(&session),
        expired: host.expired,
        answers,
        pictures,
    };
    let ended = (host.run_session)(context);
    // Every orderly end takes the marker away, also a start that failed before there was a window. A crash does not
    // get here, and a worker that is left keeps the marker.
    if !matches!(ended, Ok(Ended::Unjoined)) {
        session.end();
    }
    ended
}

/// Opens the picture store (`artwork`) and provider answer cache (`answers`) under the private cache folder.
/// Either cache failing to open is logged and yields `None` so Koma still starts.
fn open_caches(cache: &Path) -> (Option<DiskCache>, Option<DiskCache>) {
    if let Err(error) = create_private(cache).map_err(CacheError::from) {
        tracing::warn!(?error, "cannot use the cache folder");
        return (None, None);
    }
    let pictures = DiskCache::open(&cache.join("artwork"), STORE_BYTES)
        .inspect_err(|error| tracing::warn!(?error, "cannot use the picture store"))
        .ok();
    let answers = DiskCache::open(&cache.join("answers"), ANSWERS_BYTES)
        .inspect_err(|error| tracing::warn!(?error, "cannot use the answer cache"))
        .ok();
    (pictures, answers)
}

/// Runs the database start-up and orderly shutdown without opening a window (used by tests and
/// headless callers).
///
/// # Errors
/// Returns an error when the databases cannot be opened.
pub fn run_headless(
    context: SessionContext<'_>,
    ask: &dyn Fn(Question) -> Answer,
) -> anyhow::Result<Ended> {
    let since = Instant::now();
    let clock = move || since.elapsed();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    let SessionContext {
        data_path,
        session,
        expired,
        ..
    } = context;
    // Nothing is drawn here, so no thread uses the databases.
    let opened = open_databases_in(data_path, &mut |question| ask(question));
    let outcome = outcome_of(opened, &|_| Ok(()));
    if matches!(outcome, StartupOutcome::Opened(_)) {
        session.started();
    }
    let (databases, ended) = settle(true, Some(outcome));
    close_databases(&mut shutdown, databases);
    let watchdog = start_watchdog(SHUTDOWN_LIMIT, expired).err();
    let panicked = shutdown.run_through(Stage::End);
    let watchdog_failed = watchdog.as_ref().map(io::Error::kind);
    tracing::info!(?panicked, ?watchdog_failed, "shut down");
    ended
}

/// The exit code and optional line for the terminal.
pub fn finish(ended: anyhow::Result<Ended>, version: &str, out: &mut dyn Write) -> ExitCode {
    let (code, line) = match ended {
        Ok(Ended::Normally) => (ExitCode::SUCCESS, Some(format!("Koma {version}"))),
        Ok(Ended::HandedOver) => (ExitCode::SUCCESS, None),
        Ok(Ended::AlreadyRunning) => (
            ExitCode::FAILURE,
            Some("Koma is already running.".to_owned()),
        ),
        Ok(Ended::Quit) => (
            ExitCode::FAILURE,
            Some(
                "Koma did not start: user.db is missing or damaged. Nothing was changed."
                    .to_owned(),
            ),
        ),
        Ok(Ended::Unjoined) => (
            ExitCode::FAILURE,
            Some("Koma did not finish shutting down cleanly.".to_owned()),
        ),
        Err(error) => (ExitCode::FAILURE, Some(format!("error: {error:#}"))),
    };
    if let Some(line) = line {
        let _ = writeln!(out, "{line}");
    }
    code
}

#[cfg(test)]
mod tests;
