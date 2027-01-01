//! Plays scripted scenes over Koma's own window, on a made-up library of 5,000 films and 5,000 shows with posters, and
//! writes what every frame took to a sample file. `cargo xtask perf` runs it three times and judges the samples; by
//! hand, from the root of the repository: `cargo run --release -p koma-app --example perf -- <sample file>`.
//!
//! `--check <log file>` does not measure: it frees pictures under a covered page while the window changes its scale, and
//! logs it; see `check.rs`.
//!
//! It opens a normal window and needs an untouched desktop while it runs: leave the pointer outside the window. It takes
//! Koma's activation name on the session bus, so do not run it beside Koma. Everything it makes lies below
//! `target/perf/`.

#![cfg(not(test))]
#![deny(unsafe_code)]

// The program's own window, so that the real wiring is measured.
mod check;
#[path = "../../src/gpu.rs"]
mod gpu;
mod record;
mod script;
mod seed;
#[path = "../../src/window.rs"]
mod window;

use std::cell::RefCell;
use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use anyhow::{Context as _, ensure};
use koma_app::cli::Launch;
use koma_app::run::{self, Host};
use koma_platform::{AppDirs, HandoverError};

use record::Record;

const USAGE: &str = "usage: perf <sample file> | perf --check <log file>";

/// Where the made-up libraries and the logs go; git ignores it.
const FOLDER: &str = "target/perf";

/// The folders of one run below `root`. The log outlives the run, so it lies beside it.
fn folders(root: &Path) -> AppDirs {
    let logs = root.parent().unwrap_or(root).join("logs");
    AppDirs {
        data: root.join("data"),
        cache: root.join("cache"),
        logs,
        crashes: root.join("crashes"),
    }
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        // The process that makes the library, so that its memory is not counted as Koma's.
        [flag, root] if flag == "--seed" => {
            let root = PathBuf::from(root);
            seed::seed(&root, &folders(&root)).map(|()| ExitCode::SUCCESS)
        }
        [sample] if !sample.as_encoded_bytes().starts_with(b"-") => {
            play(&Job::Measure(PathBuf::from(sample)))
        }
        [flag, log] if flag == "--check" => play(&Job::Check(PathBuf::from(log))),
        _ => {
            say(USAGE);
            return ExitCode::from(2);
        }
    };
    result.unwrap_or_else(|error| {
        say(&format!("perf: {error:#}"));
        ExitCode::FAILURE
    })
}

/// What is done in the window.
enum Job {
    /// Play the scenes and write the sample, which is only written after a good run.
    Measure(PathBuf),
    /// Check that pictures are freed, and write the log.
    Check(PathBuf),
}

/// Makes the library and does the job over it.
fn play(job: &Job) -> anyhow::Result<ExitCode> {
    std::fs::create_dir_all(FOLDER).context("cannot create the folder of the runs")?;
    let temporary = tempfile::Builder::new()
        .prefix("library-")
        .tempdir_in(FOLDER)
        .context("cannot create the folder of the library")?;
    // A source's root is stored in full.
    let root = std::fs::canonicalize(temporary.path()).context("cannot resolve a folder")?;
    let dirs = folders(&root);
    let before = record::resident_kib();
    let seeded = Command::new(std::env::current_exe().context("cannot find the program")?)
        .arg("--seed")
        .arg(&root)
        .status()
        .context("cannot start the seed")?;
    ensure!(seeded.success(), "the library was not made");
    say(&format!(
        "perf: library made; resident memory {before} KiB before, {} KiB after",
        record::resident_kib()
    ));

    let record = Record::new();
    let log = match job {
        Job::Check(path) => Some(check::Log::create(path)?),
        Job::Measure(_) => None,
    };
    let observer = RefCell::new(Some(match &log {
        Some(log) => check::observer(log),
        None => script::observer(&record, dirs.data.clone()),
    }));
    let version = env!("CARGO_PKG_VERSION");
    let host = Host {
        dirs: &|| Ok(dirs.clone()),
        on_panic: &koma_app::crash::install_hook,
        subscribe: &koma_app::logging::subscribe,
        activation_token: &|| None,
        // Never asked: the data folder is this run's own. A running Koma is not spoken to.
        notify_running: &|_, _| Err(HandoverError::Unavailable),
        run_session: &|context| {
            let ended = window::run(context, observer.borrow_mut().take())?;
            match (job, &log) {
                (Job::Measure(sample), _) => record.write(sample)?,
                (Job::Check(_), Some(log)) => log.outcome()?,
                (Job::Check(_), None) => {}
            }
            Ok(ended)
        },
        expired: || std::process::abort(),
    };
    let ended = run::run(&Launch::default(), version, &host);
    Ok(run::finish(ended, version, &mut std::io::stderr()))
}

/// A line for whoever runs this.
fn say(line: &str) {
    // Nobody reads it when the pipe is closed.
    let _ = writeln!(std::io::stderr(), "{line}");
}
