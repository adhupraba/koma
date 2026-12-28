use std::cell::{Cell, RefCell};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use super::*;

fn dirs_below(folder: &Path) -> AppDirs {
    AppDirs {
        data: folder.join("data"),
        cache: folder.join("cache"),
        logs: folder.join("logs"),
        crashes: folder.join("crashes"),
    }
}

struct Case {
    dir: TempDir,
    subscribed: RefCell<Vec<Level>>,
    asked: Cell<u32>,
}

impl Case {
    fn new() -> Case {
        Case {
            dir: tempfile::tempdir().unwrap(),
            subscribed: RefCell::new(Vec::new()),
            asked: Cell::new(0),
        }
    }

    fn dirs(&self) -> AppDirs {
        dirs_below(self.dir.path())
    }

    /// Runs with fakes that record; `ask` answers Quit and `expired` does nothing.
    fn run(&self, launch: &Launch) -> anyhow::Result<Ended> {
        let dirs = || Ok(self.dirs());
        let on_panic = |_: CrashFolder, _: &str| {};
        let subscribe = |_: LogLines, level: Level| self.subscribed.borrow_mut().push(level);
        let ask = |_: Question| {
            self.asked.set(self.asked.get() + 1);
            // A mistake that asks again and again must fail here and not run for ever.
            assert_eq!(self.asked.get(), 1);
            Answer::Quit
        };
        let host = Host {
            dirs: &dirs,
            on_panic: &on_panic,
            subscribe: &subscribe,
            ask: &ask,
            expired: || {},
        };
        run(launch, "0.1.0", &host)
    }
}

#[test]
fn a_run_opens_the_databases_and_leaves_no_marker() {
    let case = Case::new();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::Normally);
    let dirs = case.dirs();
    assert!(dirs.data.join("user.db").exists() && dirs.data.join("library.db").exists());
    assert!(!dirs.data.join("session").exists());
    assert_eq!(*case.subscribed.borrow(), [Level::INFO]);
    assert!(
        DataFolder::take(&dirs.data).is_ok(),
        "the lock is free again"
    );
}

#[test]
fn the_log_level_comes_from_the_command_line() {
    let case = Case::new();
    let launch = Launch {
        log_level: Some(Level::DEBUG),
        ..Launch::default()
    };
    case.run(&launch).unwrap();
    assert_eq!(*case.subscribed.borrow(), [Level::DEBUG]);
}

#[test]
fn a_second_launch_touches_nothing() {
    let case = Case::new();
    let dirs = case.dirs();
    let first = DataFolder::take(&dirs.data).unwrap();
    fs::write(dirs.data.join("session"), "running").unwrap();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::AlreadyRunning);
    assert_eq!(
        fs::read_to_string(dirs.data.join("session")).unwrap(),
        "running"
    );
    assert!(!dirs.logs.exists() && !dirs.data.join("user.db").exists());
    assert!(case.subscribed.borrow().is_empty());
    drop(first);
}

#[test]
fn an_unusable_log_folder_does_not_stop_koma() {
    let case = Case::new();
    fs::write(case.dirs().logs, "a file in the way").unwrap();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::Normally);
    assert!(case.subscribed.borrow().is_empty());
}

#[test]
fn quitting_at_the_question_is_an_orderly_end() {
    let case = Case::new();
    let backups = case.dirs().data.join("backups");
    fs::create_dir_all(&backups).unwrap();
    fs::write(backups.join("user-1.db"), "").unwrap();
    assert_eq!(case.run(&Launch::default()).unwrap(), Ended::Quit);
    assert_eq!(case.asked.get(), 1);
    assert!(!case.dirs().data.join("session").exists());
}

#[test]
fn a_start_that_fails_is_an_orderly_end() {
    let case = Case::new();
    fs::create_dir_all(case.dirs().data).unwrap();
    fs::write(case.dirs().data.join("backups"), "").unwrap();
    assert!(case.run(&Launch::default()).is_err());
    assert!(!case.dirs().data.join("session").exists());
}

#[test]
fn errors_name_no_path() {
    let case = Case::new();
    fs::write(case.dirs().data, "a file in the way").unwrap();
    let error = format!("{:#}", case.run(&Launch::default()).unwrap_err());
    assert!(
        !error.contains(case.dir.path().to_str().unwrap()),
        "{error}"
    );
}

#[test]
fn without_folders_koma_does_not_start() {
    let dirs = || Err(DirsError::NoHome);
    let host = Host {
        dirs: &dirs,
        on_panic: &|_, _| unreachable!(),
        subscribe: &|_, _| unreachable!(),
        ask: &|_| unreachable!(),
        expired: || {},
    };
    let error = run(&Launch::default(), "0.1.0", &host).unwrap_err();
    assert_eq!(format!("{error:#}"), "the user's home folder is not known");
}

#[test]
fn the_terminal_hears_how_it_ended() {
    let said = |ended| {
        let mut out = Vec::new();
        let code = finish(ended, "0.1.0", &mut out);
        (code, String::from_utf8(out).unwrap())
    };
    assert_eq!(
        said(Ok(Ended::Normally)),
        (ExitCode::SUCCESS, "Koma 0.1.0\n".to_owned())
    );
    assert_eq!(
        said(Ok(Ended::AlreadyRunning)),
        (ExitCode::FAILURE, "Koma is already running.\n".to_owned())
    );
    let quit = "Koma did not start: user.db is missing or damaged. Nothing was changed.\n";
    assert_eq!(said(Ok(Ended::Quit)), (ExitCode::FAILURE, quit.to_owned()));
    assert_eq!(
        said(Err(anyhow::anyhow!("made up"))),
        (ExitCode::FAILURE, "error: made up\n".to_owned())
    );
}

const CHILD: &str = "KOMA_TEST_RUN_FOLDER";

#[test]
fn the_real_log_holds_no_file_name() {
    let file = "/films/Glass Harbour.mkv";
    if let Some(folder) = env::var_os(CHILD) {
        let folder = PathBuf::from(folder);
        let dirs = || Ok(dirs_below(&folder));
        let host = Host {
            dirs: &dirs,
            on_panic: &|_, _| {},
            subscribe: &crate::logging::subscribe,
            ask: &|_| Answer::Quit,
            expired: || {},
        };
        let launch = Launch {
            file: Some(file.into()),
            ..Launch::default()
        };
        assert_eq!(run(&launch, "0.1.0", &host).unwrap(), Ended::Normally);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(env::current_exe().unwrap())
        .args(["run::tests::the_real_log_holds_no_file_name", "--exact"])
        .env(CHILD, dir.path())
        .output()
        .unwrap();
    assert!(child.status.success());
    let log = fs::read_to_string(dirs_below(dir.path()).logs.join("koma.log")).unwrap();
    let shown = Redacted::path(Path::new(file)).to_string();
    assert!(log.contains(&shown), "{log}");
    assert!(log.contains("0.1.0") && !log.contains("Glass"), "{log}");
    assert!(!log.contains(dir.path().to_str().unwrap()), "{log}");
    // The end is logged too: the log ends after the shutdown.
    assert!(log.contains("shut down"), "{log}");
    assert!(log.contains("watchdog_failed=None"), "{log}");
}
