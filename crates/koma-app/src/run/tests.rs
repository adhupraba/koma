use std::cell::{Cell, RefCell};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

use super::*;
use crate::logging;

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
    notified: RefCell<Vec<(Option<PathBuf>, Option<String>)>>,
}

impl Case {
    fn new() -> Case {
        Case {
            dir: tempfile::tempdir().unwrap(),
            subscribed: RefCell::new(Vec::new()),
            asked: Cell::new(0),
            notified: RefCell::new(Vec::new()),
        }
    }

    fn dirs(&self) -> AppDirs {
        dirs_below(self.dir.path())
    }

    /// Runs headlessly with fakes that record.
    fn run_with_handover(
        &self,
        launch: &Launch,
        handover: Result<(), HandoverError>,
    ) -> anyhow::Result<Ended> {
        let dirs = || Ok(self.dirs());
        let on_panic = |_: CrashFolder, _: &str| {};
        let subscribe = |_: LogLines, level: Level| self.subscribed.borrow_mut().push(level);
        let activation_token = || Some("tok-1".to_owned());
        let notify_running = |file: Option<&Path>, token: Option<&str>| {
            self.notified
                .borrow_mut()
                .push((file.map(Path::to_path_buf), token.map(str::to_owned)));
            handover
        };
        let run_session = |context: SessionContext<'_>| {
            run_headless(context, &|_: Question| {
                self.asked.set(self.asked.get() + 1);
                // A mistake that asks again and again must fail here and not run for ever.
                assert_eq!(self.asked.get(), 1);
                Answer::Quit
            })
        };
        let host = Host {
            dirs: &dirs,
            on_panic: &on_panic,
            subscribe: &subscribe,
            activation_token: &activation_token,
            notify_running: &notify_running,
            run_session: &run_session,
            expired: || {},
        };
        run(launch, "0.1.0", &host)
    }

    fn run(&self, launch: &Launch) -> anyhow::Result<Ended> {
        self.run_with_handover(launch, Err(HandoverError::Unsupported))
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
fn a_second_launch_hands_over_or_fails_without_touching_anything() {
    let case = Case::new();
    let dirs = case.dirs();
    let first = DataFolder::take(&dirs.data).unwrap();
    fs::write(dirs.data.join("session"), "running").unwrap();
    let launch = Launch {
        file: Some(PathBuf::from("rel/film.mkv")),
        ..Launch::default()
    };
    assert_eq!(
        case.run_with_handover(&launch, Ok(())).unwrap(),
        Ended::HandedOver
    );
    let sent = case.notified.borrow();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].0.as_ref().unwrap().is_absolute());
    assert!(sent[0].0.as_ref().unwrap().ends_with("rel/film.mkv"));
    assert_eq!(sent[0].1.as_deref(), Some("tok-1"));
    drop(sent);
    assert_eq!(
        case.run_with_handover(&Launch::default(), Err(HandoverError::Unavailable))
            .unwrap(),
        Ended::AlreadyRunning
    );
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
        activation_token: &|| unreachable!(),
        notify_running: &|_, _| unreachable!(),
        run_session: &|_| unreachable!(),
        expired: || {},
    };
    let error = run(&Launch::default(), "0.1.0", &host).unwrap_err();
    assert_eq!(format!("{error:#}"), "the user's home folder is not known");
}

/// Runs with a session runner of the test's own.
fn run_session_with(
    folder: &Path,
    run_session: &dyn Fn(SessionContext<'_>) -> anyhow::Result<Ended>,
) -> anyhow::Result<Ended> {
    let host = Host {
        dirs: &|| Ok(dirs_below(folder)),
        on_panic: &|_, _| {},
        subscribe: &|_, _| {},
        activation_token: &|| None,
        notify_running: &|_, _| Err(HandoverError::Unsupported),
        run_session,
        expired: || {},
    };
    run(&Launch::default(), "0.1.0", &host)
}

/// The window, its GPU or its start-up thread cannot be made: the session runner gives up before the end of a session.
#[test]
fn a_session_that_gives_up_early_leaves_no_marker() {
    let dir = tempfile::tempdir().unwrap();
    let data = dirs_below(dir.path()).data;
    // More often than a marker that was left would need to offer safe mode.
    for _ in 0..3 {
        let ended = run_session_with(dir.path(), &|_| {
            Err(anyhow::anyhow!("cannot create the main window"))
        });
        assert!(ended.is_err());
        assert!(!data.join("session").exists());
    }
}

#[test]
fn a_session_that_panics_leaves_the_marker() {
    let dir = tempfile::tempdir().unwrap();
    let data = dirs_below(dir.path()).data;
    let panicked = std::panic::catch_unwind(|| {
        run_session_with(dir.path(), &|context| {
            context.session.started();
            panic!("simulated crash")
        })
    });
    assert!(panicked.is_err());
    assert_eq!(fs::read_to_string(data.join("session")).unwrap(), "running");
}

#[test]
fn a_headless_run_says_that_it_started_only_with_open_databases() {
    for (backups_is_a_file, content) in [(false, "running"), (true, "starting 0")] {
        let dir = tempfile::tempdir().unwrap();
        if backups_is_a_file {
            fs::write(dir.path().join("backups"), "").unwrap();
        }
        let (session, _) = Session::begin(dir.path());
        let launch = Launch::default();
        let context = SessionContext {
            data_path: dir.path(),
            version: "0.1.0",
            launch: &launch,
            session: Arc::new(session),
            expired: || {},
            answers: None,
            pictures: None,
        };
        let ended = run_headless(context, &|_| Answer::Quit);
        assert_eq!(ended.is_err(), backups_is_a_file);
        let marker = fs::read_to_string(dir.path().join("session")).unwrap();
        assert_eq!(marker, content);
    }
}

#[test]
fn an_unjoined_worker_keeps_the_lock_held() {
    let dir = tempfile::tempdir().unwrap();
    let data = dirs_below(dir.path()).data;
    let host = Host {
        dirs: &|| Ok(dirs_below(dir.path())),
        on_panic: &|_, _| {},
        subscribe: &|_, _| {},
        activation_token: &|| None,
        notify_running: &|_, _| Err(HandoverError::Unsupported),
        run_session: &|_| Ok(Ended::Unjoined),
        expired: || {},
    };
    assert_eq!(
        run(&Launch::default(), "0.1.0", &host).unwrap(),
        Ended::Unjoined
    );
    assert_eq!(
        DataFolder::take(&data).unwrap_err(),
        InstanceError::AlreadyRunning
    );
    // The marker stays too: the next start tells that this run was cut short.
    assert!(data.join("session").exists());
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
        said(Ok(Ended::HandedOver)),
        (ExitCode::SUCCESS, String::new())
    );
    assert_eq!(
        said(Ok(Ended::AlreadyRunning)),
        (ExitCode::FAILURE, "Koma is already running.\n".to_owned())
    );
    let quit = "Koma did not start: user.db is missing or damaged. Nothing was changed.\n";
    assert_eq!(said(Ok(Ended::Quit)), (ExitCode::FAILURE, quit.to_owned()));
    assert_eq!(
        said(Ok(Ended::Unjoined)),
        (
            ExitCode::FAILURE,
            "Koma did not finish shutting down cleanly.\n".to_owned()
        )
    );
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
            activation_token: &|| None,
            notify_running: &|_, _| Err(HandoverError::Unsupported),
            run_session: &|context| run_headless(context, &|_| Answer::Quit),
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
    assert!(log.contains("databases closed closed=Ok(())"), "{log}");
    assert!(log.contains("shut down"), "{log}");
    assert!(log.contains("watchdog_failed=None"), "{log}");
}

/// Runs with a session that looks at both caches and then starts headlessly.
fn run_and_look_caches(
    case: &Case,
    look: &dyn Fn(Option<&DiskCache>, Option<&DiskCache>),
) -> Ended {
    let host = Host {
        dirs: &|| Ok(case.dirs()),
        on_panic: &|_, _| {},
        subscribe: &|_, _| {},
        activation_token: &|| None,
        notify_running: &|_, _| Err(HandoverError::Unsupported),
        run_session: &|context| {
            look(context.pictures.as_ref(), context.answers.as_ref());
            run_headless(context, &|_| Answer::Quit)
        },
        expired: || {},
    };
    run(&Launch::default(), "0.1.0", &host).unwrap()
}

fn run_and_look(case: &Case, look: &dyn Fn(Option<&DiskCache>)) -> Ended {
    run_and_look_caches(case, &|pictures, _| look(pictures))
}

#[cfg(unix)]
#[test]
fn the_cache_folder_is_private() {
    use std::os::unix::fs::PermissionsExt as _;

    let case = Case::new();
    run_and_look(&case, &|_| {});
    let mode = fs::metadata(case.dirs().cache)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn the_session_gets_the_picture_store() {
    let case = Case::new();
    let picture = RefCell::new(String::new());
    let answer = RefCell::new(String::new());
    let ended = run_and_look_caches(&case, &|pictures, answers| {
        let pictures = pictures.expect("a picture store");
        *picture.borrow_mut() = pictures
            .put_content(b"a picture", Duration::from_hours(1), SystemTime::now())
            .unwrap();
        let answers = answers.expect("an answer cache");
        *answer.borrow_mut() = answers
            .put_content(b"{}", Duration::from_hours(1), SystemTime::now())
            .unwrap();
    });
    assert_eq!(ended, Ended::Normally);
    let pic_file = format!("{}.cache", picture.borrow());
    let ans_file = format!("{}.cache", answer.borrow());
    assert!(case.dirs().cache.join("artwork").join(pic_file).is_file());
    assert!(case.dirs().cache.join("answers").join(ans_file).is_file());
    assert_eq!(ANSWERS_BYTES, 134_217_728);
    assert!(!case.dirs().data.join("artwork").exists());
    assert!(!case.dirs().data.join("answers").exists());
}

#[test]
fn caches_fail_independently_without_stopping_koma() {
    let case = Case::new();
    fs::create_dir_all(case.dirs().cache).unwrap();
    fs::write(case.dirs().cache.join("answers"), "a file in the way").unwrap();
    let file = case.dir.path().join("answers.log");
    let out = fs::File::create(&file).unwrap();
    let log = LogThread::start(Box::new(out), 16).unwrap();
    let ended =
        tracing::subscriber::with_default(logging::subscriber(log.lines(), Level::INFO), || {
            run_and_look_caches(&case, &|pictures, answers| {
                assert!(pictures.is_some());
                assert!(answers.is_none());
            })
        });
    log.finish();
    assert_eq!(ended, Ended::Normally);
    let written = fs::read_to_string(file).unwrap();
    assert!(written.contains("cannot use the answer cache"), "{written}");
    assert!(
        !written.contains(case.dir.path().to_str().unwrap()),
        "{written}"
    );
}

#[test]
fn an_unusable_cache_folder_starts_with_no_caches() {
    let case = Case::new();
    fs::write(case.dirs().cache, "a file in the way").unwrap();
    let file = case.dir.path().join("cache.log");
    let out = fs::File::create(&file).unwrap();
    let log = LogThread::start(Box::new(out), 16).unwrap();
    let ended =
        tracing::subscriber::with_default(logging::subscriber(log.lines(), Level::INFO), || {
            run_and_look_caches(&case, &|pictures, answers| {
                assert!(pictures.is_none());
                assert!(answers.is_none());
            })
        });
    log.finish();
    assert_eq!(ended, Ended::Normally);
    let written = fs::read_to_string(file).unwrap();
    assert!(written.contains("cannot use the cache folder"), "{written}");
}

#[test]
fn koma_starts_without_a_picture_store() {
    let case = Case::new();
    fs::create_dir_all(case.dirs().cache).unwrap();
    fs::write(case.dirs().cache.join("artwork"), "a file in the way").unwrap();
    let file = case.dir.path().join("koma.log");
    let out = fs::File::create(&file).unwrap();
    let log = LogThread::start(Box::new(out), 16).unwrap();
    let looked = Cell::new(false);
    let ended =
        tracing::subscriber::with_default(logging::subscriber(log.lines(), Level::INFO), || {
            run_and_look(&case, &|store| {
                assert!(store.is_none());
                looked.set(true);
            })
        });
    log.finish();
    assert_eq!(ended, Ended::Normally);
    assert!(looked.get());
    // The kind of the error is logged, and no path.
    let written = fs::read_to_string(file).unwrap();
    assert!(
        written.contains("cannot use the picture store"),
        "{written}"
    );
    assert!(written.contains("Io("), "{written}");
    assert!(
        !written.contains(case.dir.path().to_str().unwrap()),
        "{written}"
    );
}
