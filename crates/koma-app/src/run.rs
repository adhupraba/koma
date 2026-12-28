//! Joins the parts: Koma starts and ends safely. Pull request 2 of step 11 shows the window between the two.

use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Context;
use koma_core::Redacted;
use koma_platform::{AppDirs, DirsError, InstanceError};
use tracing::Level;

use crate::cli::Launch;
use crate::crash::CrashFolder;
use crate::logfile::{LOG_FILE_BYTES, LOG_FILES, LogFiles};
use crate::logging::{LogLines, LogThread, WAITING_LINES};
use crate::session::Session;
use crate::shutdown::{SHUTDOWN_LIMIT, Shutdown, Stage, start_watchdog};
use crate::startup::{Answer, DataFolder, Question, open_databases};

/// What the program takes from outside, so that a test can give its own.
pub struct Host<'a> {
    /// Where the folders are.
    pub dirs: &'a dyn Fn() -> Result<AppDirs, DirsError>,
    /// Installs the crash reporter, with the version.
    pub on_panic: &'a dyn Fn(CrashFolder, &str),
    /// Makes these lines the log of the program, up to this level.
    pub subscribe: &'a dyn Fn(LogLines, Level),
    /// Asks the user about `user.db`.
    pub ask: &'a dyn Fn(Question) -> Answer,
    /// Called on the watchdog's thread 3 s after the shutdown began, unless the process has ended by then.
    pub expired: fn(),
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Koma started and ended.
    Normally,
    /// Another Koma runs. Nothing was touched.
    AlreadyRunning,
    /// The user quit at the question about `user.db`.
    Quit,
}

/// Starts Koma and ends it again.
///
/// The order is fixed: folders, crash reporter, the single-instance lock, log, session marker, databases; then the
/// shutdown, the end of the log, and last the lock.
///
/// # Errors
/// What stops Koma from starting. The messages hold no path.
pub fn run(launch: &Launch, version: &str, host: &Host<'_>) -> anyhow::Result<Ended> {
    let dirs = (host.dirs)()?;
    let reports = CrashFolder::new(&dirs.crashes);
    (host.on_panic)(reports.clone(), version);
    let data = match DataFolder::take(&dirs.data) {
        Ok(data) => data,
        Err(InstanceError::AlreadyRunning) => return Ok(Ended::AlreadyRunning),
        Err(error) => return Err(error).context("cannot use the data folder"),
    };
    // Without a usable log folder Koma goes on without a log.
    let log = LogFiles::open(&dirs.logs, LOG_FILE_BYTES, LOG_FILES)
        .and_then(|files| LogThread::start(Box::new(files), WAITING_LINES))
        .ok();
    if let Some(log) = &log {
        (host.subscribe)(log.lines(), launch.log_level.unwrap_or(Level::INFO));
    }
    let ended = session(launch, version, host, &data, &reports);
    if let Some(log) = log {
        log.finish();
    }
    // The lock is the last to go.
    drop(data);
    ended
}

/// The part of the run that has a session marker: from the start of the databases to the end of the shutdown.
fn session(
    launch: &Launch,
    version: &str,
    host: &Host<'_>,
    data: &DataFolder,
    reports: &CrashFolder,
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
    let since = Instant::now();
    let clock = move || since.elapsed();
    let mut shutdown = Shutdown::new(SHUTDOWN_LIMIT, &clock);
    let ended = match open_databases(data, &mut |question| (host.ask)(question)) {
        Ok(Some(opened)) => {
            session.started();
            shutdown.on(Stage::Databases, move |_| {
                // Nothing is lost when it fails: the logs of the databases are read at the next start.
                let closed = opened.databases.close();
                tracing::info!(?closed, "databases closed");
            });
            Ok(Ended::Normally)
        }
        Ok(None) => Ok(Ended::Quit),
        Err(error) => {
            tracing::error!(%error, "cannot open the databases");
            Err(error).context("cannot open the databases")
        }
    };
    // Also when the start failed: only a crash leaves the marker.
    shutdown.on(Stage::End, move |_| session.end());
    let watchdog = start_watchdog(SHUTDOWN_LIMIT, host.expired).err();
    let panicked = shutdown.run_through(Stage::End);
    let watchdog_failed = watchdog.as_ref().map(io::Error::kind);
    tracing::info!(?panicked, ?watchdog_failed, "shut down");
    ended
}

/// The exit code and the line for the terminal: `Koma <version>`, or why it did not start (exit code 1).
pub fn finish(ended: anyhow::Result<Ended>, version: &str, out: &mut dyn Write) -> ExitCode {
    let (code, line) = match ended {
        Ok(Ended::Normally) => (ExitCode::SUCCESS, format!("Koma {version}")),
        Ok(Ended::AlreadyRunning) => (ExitCode::FAILURE, "Koma is already running.".to_owned()),
        Ok(Ended::Quit) => (
            ExitCode::FAILURE,
            "Koma did not start: user.db is missing or damaged. Nothing was changed.".to_owned(),
        ),
        Err(error) => (ExitCode::FAILURE, format!("error: {error:#}")),
    };
    let _ = writeln!(out, "{line}");
    code
}

#[cfg(test)]
mod tests;
