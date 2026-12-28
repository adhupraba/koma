use std::env;
use std::panic::catch_unwind;
use std::process::Command;
use std::time::Duration;

use super::*;

#[test]
fn a_report_has_what_a_developer_needs() {
    let crash = Crash {
        version: "0.1.0",
        thread: "koma-jobs",
        fatal: false,
        place: Some(("crates/koma-app/src/a.rs", 12)),
        message: "no page 7",
        backtrace: "0: koma_app::a",
    };
    let expected = "Koma 0.1.0\nthread: koma-jobs\nended Koma: no\nplace: crates/koma-app/src/a.rs:12\nmessage: no page 7\n\n0: koma_app::a\n";
    assert_eq!(report(&crash), expected);
    let text = report(&Crash {
        fatal: true,
        place: None,
        ..crash
    });
    assert!(text.contains("ended Koma: yes\nplace: unknown\n"), "{text}");
}

#[test]
fn a_message_ends_before_anything_quoted() {
    for (message, shown) in [
        (
            "index out of bounds: the len is 3 but the index is 7",
            "index out of bounds: the len is 3 but the index is 7",
        ),
        (
            "byte index 99 is out of bounds of `Glass Harbour`",
            "byte index 99 is out of bounds of ",
        ),
        ("no file \"Glass Harbour\"", "no file "),
        (
            "not a boundary; it is inside 'é' of Glass",
            "not a boundary; it is inside ",
        ),
        ("cannot open /films/Glass Harbour.mkv", "cannot open "),
        (r"cannot open C:\films", "cannot open C:"),
        ("first\nGlass Harbour", "first"),
    ] {
        assert_eq!(safe_message(message), shown);
    }
}

#[test]
fn places_do_not_show_the_folders_of_the_build() {
    for (path, shown) in [
        ("crates/koma-app/src/a.rs", "crates/koma-app/src/a.rs"),
        (
            "/home/someone/src/koma/crates/koma-app/src/a.rs",
            "crates/koma-app/src/a.rs",
        ),
        (
            r"C:\Users\someone\koma\crates\koma-db\src\a.rs",
            "crates/koma-db/src/a.rs",
        ),
        (
            "/home/someone/.cargo/registry/src/index.crates.io-0a1b/dep-1.0.0/src/lib.rs",
            "dep-1.0.0/src/lib.rs",
        ),
        (
            "/rustc/0a1b2c/library/std/src/panicking.rs",
            "library/std/src/panicking.rs",
        ),
        ("/home/someone/crates/other/build.rs", "build.rs"),
        ("/home/someone/registry/build.rs", "build.rs"),
        ("/home/someone/rustc", "rustc"),
        ("a.rs", "a.rs"),
    ] {
        assert_eq!(safe_place(path), shown, "{path}");
    }
}

#[test]
fn a_report_shows_no_folder_of_the_build() {
    let backtrace = "   0: koma_app::a\n             at /home/someone/koma/crates/koma-app/src/a.rs:12:5\n   1: dep::b\n             at ./home/someone/b.rs:3:1\n   2: at_home\n";
    let shown = "   0: koma_app::a\n             at crates/koma-app/src/a.rs:12:5\n   1: dep::b\n             at b.rs:3:1\n   2: at_home\n";
    assert_eq!(safe_backtrace(backtrace), shown);
    let place = Some((
        "/home/someone/.cargo/registry/src/index.crates.io-0a1b/dep-1.0.0/src/lib.rs",
        3,
    ));
    let text = report(&Crash {
        version: "0.1.0",
        thread: "main",
        fatal: true,
        place,
        message: "made up",
        backtrace,
    });
    assert!(
        text.contains("place: dep-1.0.0/src/lib.rs:3\n") && text.contains(shown),
        "{text}"
    );
    assert!(!text.contains("someone"), "{text}");
}

#[test]
fn reports_are_kept_apart_and_only_the_newest_stay() {
    let dir = tempfile::tempdir().unwrap();
    let folder = CrashFolder::new(&dir.path().join("crashes"));
    let at = |seconds: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + seconds);
    let name = |path: PathBuf| path.file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(
        name(folder.save("a", true, at(0)).unwrap()),
        "crash-1800000000.txt"
    );
    assert_eq!(
        name(folder.save("b", true, at(0)).unwrap()),
        "crash-1800000000-2.txt"
    );
    for seconds in 1..=11 {
        folder.save("c", false, at(seconds)).unwrap();
    }
    let has = |name: &str| dir.path().join("crashes").join(name).exists();
    assert!(
        has("crash-1800000000.txt"),
        "errors do not push out crashes"
    );
    assert!(!has("error-1800000001.txt"));
    assert!(has("error-1800000002.txt") && has("error-1800000011.txt"));
}

#[test]
fn files_that_are_no_reports_stay() {
    let dir = tempfile::tempdir().unwrap();
    let others = ["error-notes", "error-x.txt", "error-1-x.txt", "notes.txt"];
    for name in others {
        fs::write(dir.path().join(name), "").unwrap();
    }
    let folder = CrashFolder::new(dir.path());
    for seconds in 0..=10 {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        folder.save("a", false, now).unwrap();
    }
    for name in others {
        assert!(dir.path().join(name).exists(), "{name}");
    }
    assert!(!dir.path().join("error-0.txt").exists());
}

#[test]
fn the_report_just_written_stays_when_the_clock_was_set_back() {
    let dir = tempfile::tempdir().unwrap();
    let folder = CrashFolder::new(dir.path());
    let at = |seconds: u64| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
    for seconds in 100..110 {
        folder.save("old", true, at(seconds)).unwrap();
    }
    let new = folder.save("new", true, at(1)).unwrap();
    assert_eq!(fs::read_to_string(new).unwrap(), "new");
    assert!(!dir.path().join("crash-100.txt").exists());
    assert!(dir.path().join("crash-101.txt").exists());
}

#[test]
fn old_reports_go_also_when_a_report_cannot_be_saved() {
    let dir = tempfile::tempdir().unwrap();
    // Every name for this second is taken.
    fs::write(dir.path().join("error-5.txt"), "").unwrap();
    for number in 2..=NAMES_PER_SECOND {
        fs::write(dir.path().join(format!("error-5-{number}.txt")), "").unwrap();
    }
    let folder = CrashFolder::new(dir.path());
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(5);
    let error = folder.save("a", false, now).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), REPORTS_KEPT);
}

#[test]
fn a_report_that_cannot_be_written_is_removed() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::StorageFull.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("crash-1.txt");
    fs::write(&path, "").unwrap();
    let error = fill(&mut Full, path.clone(), "a").unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn the_folder_of_the_reports_is_only_for_its_user() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("crashes");
    CrashFolder::new(&folder)
        .save("a", false, SystemTime::UNIX_EPOCH)
        .unwrap();
    let mode = fs::metadata(folder).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn a_folder_that_cannot_be_made_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("crashes"), "").unwrap();
    let folder = CrashFolder::new(&dir.path().join("crashes"));
    assert!(folder.save("a", true, SystemTime::UNIX_EPOCH).is_err());
    assert!(!folder.take_unseen());
}

#[test]
fn a_crash_is_told_once_and_an_error_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let folder = CrashFolder::new(dir.path());
    folder.save("a", false, SystemTime::UNIX_EPOCH).unwrap();
    assert!(!folder.take_unseen());
    folder.save("b", true, SystemTime::UNIX_EPOCH).unwrap();
    assert!(folder.take_unseen());
    assert!(!folder.take_unseen());
}

const CHILD: &str = "KOMA_TEST_CRASH_FOLDER";

#[test]
fn the_hook_reports_panics_of_all_threads() {
    if let Some(folder) = env::var_os(CHILD) {
        install_hook(CrashFolder::new(Path::new(&folder)), "0.1.0");
        let worker = thread::Builder::new().name("koma-jobs".to_owned());
        worker
            .spawn(|| panic!("in a worker /films/Glass Harbour.mkv"))
            .unwrap()
            .join()
            .unwrap_err();
        catch_non_fatal(|| {
            catch_non_fatal(|| panic!("nested shutdown step")).unwrap_err();
            assert!(in_non_fatal());
            panic!("during shutdown");
        })
        .unwrap_err();
        assert!(!in_non_fatal());
        catch_unwind(|| panic!("in the interface")).unwrap_err();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(env::current_exe().unwrap())
        .args([
            "crash::tests::the_hook_reports_panics_of_all_threads",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD, dir.path())
        .output()
        .unwrap();
    assert!(child.status.success());
    let texts: Vec<(String, String)> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().into_string().unwrap(),
                fs::read_to_string(entry.path()).unwrap(),
            )
        })
        .collect();
    let find = |start: &str| {
        texts
            .iter()
            .find(|(name, _)| name.starts_with(start))
            .unwrap()
            .1
            .as_str()
    };
    let find_containing = |needle: &str| {
        texts
            .iter()
            .find(|(_, text)| text.contains(needle))
            .unwrap()
            .clone()
    };
    assert!(
        find("error-").contains("ended Koma: no\n"),
        "{}",
        find("error-")
    );
    let (worker_name, worker_text) = find_containing("thread: koma-jobs\n");
    assert!(
        worker_name.starts_with("error-") && worker_text.contains("ended Koma: no\n"),
        "{worker_name}: {worker_text}"
    );
    let (nested_name, nested_text) = find_containing("message: nested shutdown step\n");
    assert!(
        nested_name.starts_with("error-") && nested_text.contains("ended Koma: no\n"),
        "{nested_name}: {nested_text}"
    );
    let (shutdown_name, shutdown_text) = find_containing("message: during shutdown\n");
    assert!(
        shutdown_name.starts_with("error-") && shutdown_text.contains("ended Koma: no\n"),
        "{shutdown_name}: {shutdown_text}"
    );
    assert!(
        find("crash-").contains("ended Koma: yes\n"),
        "{}",
        find("crash-")
    );
    assert_eq!(
        texts
            .iter()
            .filter(|(name, _)| name.starts_with("crash-"))
            .count(),
        1,
        "only the uncaught main-thread panic is fatal"
    );
    assert!(find("crash-").contains("message: in the interface\n\n"));
    let printed = String::from_utf8_lossy(&child.stderr);
    // The backtrace goes into the report only.
    assert!(find("crash-").contains("   0: "), "{}", find("crash-"));
    assert!(!printed.contains("   0: "), "{printed}");
    assert!(printed.contains("message: in a worker \n"), "{printed}");
    for text in texts
        .iter()
        .map(|(_, text)| text.as_str())
        .chain([&*printed])
    {
        assert!(!text.contains("Glass Harbour"), "{text}");
    }
}

const CHILD_NON_FATAL: &str = "KOMA_TEST_CRASH_NON_FATAL";

#[test]
fn a_caught_non_fatal_main_thread_panic_sets_no_unseen_marker() {
    if let Some(folder) = env::var_os(CHILD_NON_FATAL) {
        install_hook(CrashFolder::new(Path::new(&folder)), "0.1.0");
        catch_non_fatal(|| panic!("caught shutdown panic")).unwrap_err();
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let child = Command::new(env::current_exe().unwrap())
        .args([
            "crash::tests::a_caught_non_fatal_main_thread_panic_sets_no_unseen_marker",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD_NON_FATAL, dir.path())
        .output()
        .unwrap();
    assert!(child.status.success());
    let folder = CrashFolder::new(dir.path());
    assert!(!folder.take_unseen());
    let names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].starts_with("error-"), "{names:?}");
}
